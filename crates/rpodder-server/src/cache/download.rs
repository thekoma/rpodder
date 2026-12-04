//! Download jobs: fetch an episode for a listener, store it and mark the
//! entry ready (docs/specs/episode-cache.md, "Preparing and matching").

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use uuid::Uuid;

use rpodder_core::repo::{EpisodeCacheRepo, EpisodeRepo, PodcastRepo};
use rpodder_core::types::{CacheEntry, CacheState, ReadyFile};

use super::{EpisodeCache, Progress, key_ext, lock, mime};
use crate::analysis::{self, pipeline};

/// shortcut: a cache download gets 2 hours in all.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(2 * 3600);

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
        cache.run_download(entry_id).await;
        cache.job_done(entry_id);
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
    async fn run_download(self: &Arc<Self>, entry_id: Uuid) {
        // 1. The row, still preparing.
        let found = with_repo!(&*self.db, |repo| EpisodeCacheRepo::entry_by_id(
            &repo, entry_id
        )
        .await);
        let entry = match found {
            Ok(Some(entry)) if entry.state == CacheState::Preparing => entry,
            Ok(_) => return,
            Err(e) => {
                warn!(%entry_id, error = %e, "cache: cannot load the entry to download");
                return;
            }
        };
        if !self.enabled() {
            // Switched off since the claim: nothing is fetched or stored.
            self.fail(entry_id, &entry.storage_key, "off").await;
            return;
        }
        let key = entry.storage_key.clone();
        let pair = (entry_id, key.clone());
        if !lock(&self.running).insert(pair.clone()) {
            // The same download is already running.
            return;
        }
        let _running = Running { cache: self, pair };
        lock(&self.progress).insert(entry_id, Progress::default());

        // 2. What to fetch.
        let Some(url) = self.resolve(&entry).await else {
            self.fail(entry_id, &key, "download").await;
            return;
        };

        // 3. Download, into a file of this job only.
        let tmp = self.tmp.join(format!("dl-{}", Uuid::now_v7()));
        let max_bytes = self.settings.analysis().max_episode_bytes;
        let report = |received: u64, total: Option<u64>| {
            lock(&self.progress).insert(entry_id, Progress { received, total });
        };
        let fetched = tokio::time::timeout(
            DOWNLOAD_TIMEOUT,
            pipeline::download_to_file(&self.fetcher, &url, max_bytes, &tmp, &report),
        )
        .await;
        let file = match fetched {
            Ok(Ok(file)) => file,
            Ok(Err(pipeline::PipelineError::TooLarge)) => {
                self.fail(entry_id, &key, "too_large").await;
                return;
            }
            Ok(Err(e)) => {
                debug!(%entry_id, reason = ?e, "cache: download failed");
                self.fail(entry_id, &key, "download").await;
                return;
            }
            Err(_) => {
                remove(&tmp).await;
                self.fail(entry_id, &key, "download").await;
                return;
            }
        };

        // 4. Still wanted? Switched off during the transfer: thrown away.
        if !self.enabled() {
            remove(&tmp).await;
            self.fail(entry_id, &key, "off").await;
            return;
        }
        if !self.still_preparing(entry_id, &key).await {
            remove(&tmp).await;
            return;
        }

        // 5. Store.
        let mime = mime::safe_mime(file.content_type.as_deref(), key_ext(&key));
        if let Err(e) = self.store.put_file(&key, &tmp, mime).await {
            warn!(%entry_id, error = format!("{e:#}"), "cache: cannot store the download");
            remove(&tmp).await;
            self.fail(entry_id, &key, "store").await;
            self.note_store(false);
            return;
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
            return;
        }
        self.note_store(true);
        info!(%entry_id, bytes, "cache: episode stored");

        // 7. Hand over: the stored file on disk, the kept temp file on S3.
        let local = self.store.local_path(&key).unwrap_or(tmp);
        self.send_match(entry_id, key, Some(local)).await;
        self.evict_wake.notify_one();
    }

    /// The episode's primary URL, when it still exists and came from a feed
    /// read.
    async fn resolve(&self, entry: &CacheEntry) -> Option<String> {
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
            Ok(url) => url,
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
