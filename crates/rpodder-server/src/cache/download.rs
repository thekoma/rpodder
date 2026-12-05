//! Download jobs: fetch an episode for a listener, store it and mark the
//! entry ready (docs/specs/episode-cache.md, "Preparing and matching").

use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, EpisodeCacheRepo, EpisodeRepo, PodcastRepo};
use rpodder_core::types::{CacheEntry, CacheMatch, CacheState, ReadyFile};

use super::{DOWNLOAD_TIMEOUT, EpisodeCache, Progress, key_ext, lock, mime};
use crate::analysis::{self, pipeline};
use crate::providers::media::{self, MediaFailure, PluginEpisode};

/// Where an entry's audio comes from.
enum Source {
    /// The publisher's file at the episode's primary URL.
    Url(String),
    /// A plugin writes it (the primary URL is an own media URL).
    Plugin(PluginEpisode),
}

/// What a download wrote to its temporary file.
struct Fetched {
    bytes: u64,
    mime: &'static str,
    etag: Option<String>,
    content_length: Option<u64>,
}

/// Take entry ids off the queue, one job at a time.
pub(super) async fn worker(
    cache: Arc<EpisodeCache>,
    queue: Arc<tokio::sync::Mutex<mpsc::Receiver<Uuid>>>,
) {
    loop {
        let next = queue.lock().await.recv().await;
        let Some(entry_id) = next else {
            break;
        };
        let plugin_ready = cache.run_download(entry_id).await;
        cache.job_done(entry_id);
        if plugin_ready {
            cache.prefetch_wake.notify_one();
        }
    }
}

/// Removes the (entry, key) pair from `running` when the job ends.
struct Running<'a> {
    cache: &'a EpisodeCache,
    pair: (Uuid, String),
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        lock(&self.cache.running).remove(&self.pair);
    }
}

async fn remove(path: &Path) {
    let _ = tokio::fs::remove_file(path).await;
}

impl EpisodeCache {
    /// Runs one download job. True when it was a plugin download that ended
    /// ready (the prefetch then looks for the next episode).
    async fn run_download(self: &Arc<Self>, entry_id: Uuid) -> bool {
        // 1. The row, still preparing.
        let found = with_repo!(&*self.db, |repo| EpisodeCacheRepo::entry_by_id(
            &repo, entry_id
        )
        .await);
        let entry = match found {
            Ok(Some(entry)) if entry.state == CacheState::Preparing => entry,
            Ok(_) => return false,
            Err(e) => {
                warn!(%entry_id, error = %e, "cache: cannot load the entry to download");
                return false;
            }
        };
        if !self.enabled() {
            // Switched off since the claim: nothing is fetched or stored.
            self.fail(entry_id, &entry.storage_key, "off").await;
            return false;
        }
        let key = entry.storage_key.clone();
        let pair = (entry_id, key.clone());
        if !lock(&self.running).insert(pair.clone()) {
            // The same download is already running.
            return false;
        }
        let _running = Running { cache: self, pair };
        lock(&self.progress).insert(entry_id, Progress::default());

        // 2. What to fetch.
        let Some(source) = self.resolve(&entry).await else {
            self.fail(entry_id, &key, "download").await;
            return false;
        };
        let is_plugin = matches!(source, Source::Plugin(_));
        let prefetch = entry.requested_by.is_none();

        // 3. Download, into a file of this job only.
        let tmp = self.tmp.join(format!("dl-{}", Uuid::now_v7()));
        let file = match self.fetch(entry_id, &key, source, &tmp, prefetch).await {
            Ok(file) => file,
            Err(code) => {
                remove(&tmp).await;
                self.fail(entry_id, &key, code).await;
                return false;
            }
        };

        // 4. Still wanted? Switched off during the transfer: thrown away.
        if !self.enabled() {
            remove(&tmp).await;
            self.fail(entry_id, &key, "off").await;
            return false;
        }
        if !self.still_preparing(entry_id, &key).await {
            remove(&tmp).await;
            return false;
        }

        // 5. Store.
        let mime = file.mime;
        if let Err(e) = self.store.put_file(&key, &tmp, mime).await {
            warn!(%entry_id, error = format!("{e:#}"), "cache: cannot store the download");
            remove(&tmp).await;
            self.fail(entry_id, &key, "store").await;
            self.note_store(false);
            return false;
        }

        // 6. Ready: playable from here.
        let bytes = i64::try_from(file.bytes).unwrap_or(i64::MAX);
        let ready = ReadyFile {
            bytes,
            mime: Some(mime.to_string()),
            etag: file.etag,
            content_length: file.content_length.and_then(|n| i64::try_from(n).ok()),
        };
        let marked = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_ready(&repo, entry_id, &key, &ready).await
        });
        if !matches!(marked, Ok(true)) {
            if let Err(e) = marked {
                warn!(%entry_id, error = %e, "cache: cannot mark the entry ready");
            }
            // Deleted or reset meanwhile: nothing refers to this object.
            if let Err(e) = self.store.delete(&key).await {
                warn!(%entry_id, error = format!("{e:#}"), "cache: cannot delete a stale object");
            }
            remove(&tmp).await;
            return false;
        }
        self.note_store(true);
        info!(%entry_id, bytes, "cache: episode stored");
        if prefetch {
            // A prefetch counts in the instance's daily download cap.
            let today = Utc::now().date_naive();
            let added = with_repo!(&*self.db, |repo| AnalysisRepo::add_usage(
                &repo, today, bytes
            )
            .await);
            if let Err(e) = added {
                warn!(%entry_id, error = %e, "cache: cannot count the prefetch download");
            }
        }

        // 7. Hand over: the stored file on disk, the kept temp file on S3.
        // A plugin's file has no analysed copy to match (plugin episodes are
        // never analysed), so it is unmatched at once, without a decode.
        if is_plugin {
            remove(&tmp).await;
            let matched = with_repo!(&*self.db, |repo| {
                EpisodeCacheRepo::entry_matched(
                    &repo,
                    entry_id,
                    &key,
                    CacheMatch::Unmatched,
                    None,
                    None,
                )
                .await
            });
            if let Err(e) = matched {
                warn!(%entry_id, error = %e, "cache: cannot mark the plugin file unmatched");
            }
        } else {
            let local = self.store.local_path(&key).unwrap_or(tmp);
            self.send_match(entry_id, key, Some(local)).await;
        }
        self.evict_wake.notify_one();
        is_plugin
    }

    /// Step 3 of a download: fetch `source` into `tmp`. Err is the entry's
    /// failure code. `tmp` may be left behind on failure.
    async fn fetch(
        &self,
        entry_id: Uuid,
        key: &str,
        source: Source,
        tmp: &Path,
        prefetch: bool,
    ) -> Result<Fetched, &'static str> {
        let limits = self.settings.analysis();
        let max_bytes = limits.max_episode_bytes;
        match source {
            Source::Url(url) => {
                let report = |received: u64, total: Option<u64>| {
                    lock(&self.progress).insert(entry_id, Progress { received, total });
                };
                let fetched = tokio::time::timeout(
                    DOWNLOAD_TIMEOUT,
                    pipeline::download_to_file(&self.fetcher, &url, max_bytes, tmp, &report),
                )
                .await;
                match fetched {
                    Ok(Ok(file)) => Ok(Fetched {
                        bytes: file.bytes,
                        mime: mime::safe_mime(file.content_type.as_deref(), key_ext(key)),
                        etag: file.etag,
                        content_length: file.content_length,
                    }),
                    Ok(Err(pipeline::PipelineError::TooLarge)) => Err("too_large"),
                    Ok(Err(e)) => {
                        debug!(%entry_id, reason = ?e, "cache: download failed");
                        Err("download")
                    }
                    Err(_) => Err("download"),
                }
            }
            Source::Plugin(target) => {
                let Some(handle) = &self.plugins else {
                    return Err("download");
                };
                let report = |received: u64| {
                    lock(&self.progress).insert(
                        entry_id,
                        Progress {
                            received,
                            total: None,
                        },
                    );
                };
                // Only a prefetch is slowed down: a listener is waiting.
                let rate = if prefetch {
                    limits.max_rate_bytes
                } else {
                    None
                };
                // fetch bounds the call with DOWNLOAD_TIMEOUT itself.
                match media::fetch(handle, &target, tmp, max_bytes, rate, &report).await {
                    Ok(file) => Ok(Fetched {
                        bytes: file.bytes,
                        mime: file.mime,
                        etag: None,
                        content_length: Some(file.bytes),
                    }),
                    Err(MediaFailure::TooLarge) => Err("too_large"),
                    Err(e) => {
                        debug!(%entry_id, reason = ?e, "cache: plugin download failed");
                        Err("download")
                    }
                }
            }
        }
    }

    /// Where the entry's audio comes from, when its episode still exists and
    /// came from a feed read (a plugin's included).
    async fn resolve(&self, entry: &CacheEntry) -> Option<Source> {
        let entry_id = entry.id;
        let episode_id = entry.episode_id?;
        let db = &*self.db;
        let looked_up = async {
            let Some(episode) =
                with_repo!(db, |repo| EpisodeRepo::find_by_id(&repo, episode_id).await)?
            else {
                return Ok(None);
            };
            let Some(podcast) = with_repo!(db, |repo| PodcastRepo::find_by_id(
                &repo,
                episode.podcast_id
            )
            .await)?
            else {
                return Ok(None);
            };
            if !analysis::from_feed(&podcast, &episode) {
                return Ok(None);
            }
            let mut urls = with_repo!(db, |repo| EpisodeRepo::primary_urls(&repo, &[episode_id])
                .await)?;
            Ok::<_, rpodder_core::error::AppError>(urls.remove(&episode_id))
        };
        match looked_up.await {
            Ok(url) => url.map(|url| match PluginEpisode::parse(&url) {
                Some(target) => Source::Plugin(target),
                None => Source::Url(url),
            }),
            Err(e) => {
                warn!(%entry_id, error = %e, "cache: cannot resolve the episode");
                None
            }
        }
    }

    /// The row is still `preparing` with `key`.
    async fn still_preparing(&self, entry_id: Uuid, key: &str) -> bool {
        let found = with_repo!(&*self.db, |repo| EpisodeCacheRepo::entry_by_id(
            &repo, entry_id
        )
        .await);
        matches!(found, Ok(Some(e)) if e.state == CacheState::Preparing && e.storage_key == key)
    }
}
