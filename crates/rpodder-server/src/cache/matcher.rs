//! The matcher: one task that fingerprints a ready entry and aligns it with
//! the analysed copy (docs/specs/episode-cache.md, "Preparing and matching").
//! It is the only writer of matches, except `analysed_from` and `adopt`,
//! which only write `identical` for the file the analysis itself read. It
//! never enqueues analysis jobs and never touches `episode_copies`.

use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc;
use tracing::warn;
use uuid::Uuid;

use rpodder_core::repo::EpisodeCacheRepo;
use rpodder_core::types::{CacheEntry, CacheState};

use super::EpisodeCache;

/// One entry to match: its key when queued, and a local file to read when
/// the sender has one (the stored file on disk, a temp file on S3).
pub(super) struct MatchJob {
    pub entry_id: Uuid,
    pub key: String,
    pub local: Option<PathBuf>,
}

/// Jobs run one at a time, so a later job never races an earlier one.
pub(super) async fn run(cache: Arc<EpisodeCache>, mut queue: mpsc::Receiver<MatchJob>) {
    while let Some(job) = queue.recv().await {
        cache.run_match(job).await;
    }
}

impl EpisodeCache {
    pub(super) async fn run_match(&self, job: MatchJob) {
        let entry_id = job.entry_id;
        let found = with_repo!(&*self.db, |repo| EpisodeCacheRepo::entry_by_id(
            &repo, entry_id
        )
        .await);
        let current: Option<CacheEntry> = match found {
            Ok(Some(e)) if e.state == CacheState::Ready && e.storage_key == job.key => Some(e),
            Ok(_) => None,
            Err(e) => {
                warn!(%entry_id, error = %e, "cache: cannot load the entry to match");
                None
            }
        };
        if !self.enabled() {
            // Switched off: no file is read. `resume()` redoes the match.
            if let Some(entry) = &current {
                self.mark_pending(entry).await;
            }
            self.discard_local(job.local.as_deref()).await;
            return;
        }
        #[cfg(feature = "audio-analysis")]
        if let Some(entry) = &current {
            self.match_entry(entry, job.local.as_deref()).await;
        }
        // Without analysis the entry stays `pending`.
        #[cfg(not(feature = "audio-analysis"))]
        let _ = current;
        self.discard_local(job.local.as_deref()).await;
    }
}

#[cfg(feature = "audio-analysis")]
mod analysed {
    use std::path::{Path, PathBuf};

    use chrono::Utc;
    use tracing::{debug, warn};
    use uuid::Uuid;

    use rpodder_audio::blob::decode_fingerprint;
    use rpodder_audio::copies::{CopyAlignment, CopyInput, align_copies};
    use rpodder_audio::matching::AlgoParams;
    use rpodder_core::error::AppError;
    use rpodder_core::repo::{AnalysisRepo, EpisodeCacheRepo, EpisodeRepo};
    use rpodder_core::types::{
        CacheAlignment, CacheEntry, CacheMatch, CopyPiece, CopySlot, JobStatus,
    };

    use super::super::{EpisodeCache, key_ext};
    use crate::analysis::{metrics, pipeline};

    const P: AlgoParams = AlgoParams::V1;

    /// What to write: the match, the entry's duration, the alignment.
    type Matched = (CacheMatch, Option<i64>, Option<CacheAlignment>);

    /// The analysed copy of an episode.
    struct Analysed {
        fingerprint: Vec<u32>,
        energy: Vec<u8>,
        duration_ms: i64,
    }

    fn unmatched(duration_ms: Option<i64>) -> Option<Matched> {
        Some((CacheMatch::Unmatched, duration_ms, None))
    }

    /// The entry's pieces and copy-only slots, mapped as copy requests map
    /// them (without primary slots).
    fn alignment(a: &CopyAlignment) -> CacheAlignment {
        CacheAlignment {
            pieces: a
                .pieces
                .iter()
                .map(|p| CopyPiece {
                    start_ms: p.start_ms,
                    end_ms: p.end_ms,
                    offset_ms: p.offset_ms,
                })
                .collect(),
            copy_slots: a
                .copy_slots
                .iter()
                .map(|&(start_ms, end_ms)| CopySlot {
                    id: Uuid::now_v7(),
                    start_ms,
                    end_ms,
                })
                .collect(),
        }
    }

    impl EpisodeCache {
        pub(super) async fn match_entry(&self, entry: &CacheEntry, local: Option<&Path>) {
            let Some((m, duration_ms, alignment)) = self.compute_match(entry, local).await else {
                return;
            };
            let entry_id = entry.id;
            let written = with_repo!(&*self.db, |repo| {
                EpisodeCacheRepo::entry_matched(
                    &repo,
                    entry_id,
                    &entry.storage_key,
                    m,
                    duration_ms,
                    alignment.as_ref(),
                )
                .await
            });
            match written {
                Ok(true) => debug!(%entry_id, result = m.as_str(), "cache: entry matched"),
                Ok(false) => debug!(%entry_id, "cache: match dropped, the entry changed"),
                Err(e) => warn!(%entry_id, error = %e, "cache: cannot record the match"),
            }
        }

        /// `None`: nothing to write (a database error; the entry stays as it
        /// is and the next startup sweep retries a `pending` one).
        async fn compute_match(&self, entry: &CacheEntry, local: Option<&Path>) -> Option<Matched> {
            let entry_id = entry.id;
            let Some(episode_id) = entry.episode_id else {
                return unmatched(None);
            };
            if !self.analysis_enabled {
                return unmatched(None);
            }
            let (path, temp) = match self.match_input(entry, local).await {
                Some(found) => found,
                None => return unmatched(None),
            };
            #[cfg(test)]
            self.match_decodes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let ext = key_ext(&entry.storage_key);
            let fingerprinted =
                pipeline::fingerprint_file(&self.thread, &path, entry.mime.as_deref(), Some(ext))
                    .await;
            if let Some(temp) = temp {
                let _ = tokio::fs::remove_file(temp).await;
            }
            let own = match fingerprinted {
                Ok(f) => f,
                Err(e) => {
                    debug!(%entry_id, reason = ?e, "cache: entry fingerprint failed");
                    return unmatched(None);
                }
            };
            let duration_ms = Some(own.duration_ms);
            let analysed = match self.analysed(episode_id).await {
                Ok(found) => found,
                Err(e) => {
                    warn!(%entry_id, error = %e, "cache: cannot load the analysed copy");
                    return None;
                }
            };
            let Some(analysed) = analysed else {
                return self.without_fingerprint(episode_id, duration_ms).await;
            };
            let aligned = self
                .thread
                .run(move || {
                    align_copies(
                        &CopyInput {
                            fingerprint: &analysed.fingerprint,
                            energy: &analysed.energy,
                            duration_ms: analysed.duration_ms,
                        },
                        &CopyInput {
                            fingerprint: &own.fingerprint,
                            energy: &own.energy,
                            duration_ms: own.duration_ms,
                        },
                        &P,
                    )
                })
                .await;
            let found = match aligned {
                Ok((found, cpu)) => {
                    metrics::add_cpu(cpu);
                    found
                }
                Err(panic) => {
                    warn!(%entry_id, panic = %panic, "cache: alignment panicked");
                    None
                }
            };
            Some(match found {
                None => (CacheMatch::Unmatched, duration_ms, None),
                Some(a) if a.is_identity() => (CacheMatch::Identical, duration_ms, None),
                Some(a) => (CacheMatch::Aligned, duration_ms, Some(alignment(&a))),
            })
        }

        /// The file to fingerprint and the temp file to remove afterwards:
        /// `local`, else the stored file on disk, else a read-back of the S3
        /// object into `tmp/match-<entry_id>`. `None` when the read fails.
        async fn match_input(
            &self,
            entry: &CacheEntry,
            local: Option<&Path>,
        ) -> Option<(PathBuf, Option<PathBuf>)> {
            if let Some(path) = local {
                return Some((path.to_path_buf(), None));
            }
            if let Some(path) = self.store.local_path(&entry.storage_key) {
                return Some((path, None));
            }
            let temp = self.tmp.join(format!("match-{}", entry.id));
            match self.store.read_to_temp(&entry.storage_key, &temp).await {
                Ok(()) => Some((temp.clone(), Some(temp))),
                Err(e) => {
                    let entry_id = entry.id;
                    warn!(%entry_id, error = format!("{e:#}"), "cache: cannot read the entry to match");
                    None
                }
            }
        }

        /// No analysed fingerprint: `pending` while the episode's job is
        /// queued or running (its end calls `analysed_from` or
        /// `match_episode`), `unmatched` otherwise. Never enqueues a job.
        async fn without_fingerprint(
            &self,
            episode_id: Uuid,
            duration_ms: Option<i64>,
        ) -> Option<Matched> {
            let job = with_repo!(&*self.db, |repo| {
                AnalysisRepo::job_for_episode(&repo, episode_id).await
            });
            match job {
                Ok(Some(job)) if matches!(job.status, JobStatus::Queued | JobStatus::Running) => {
                    Some((CacheMatch::Pending, duration_ms, None))
                }
                Ok(_) => unmatched(duration_ms),
                Err(e) => {
                    warn!(%episode_id, error = %e, "cache: cannot read the analysis job");
                    None
                }
            }
        }

        /// The episode's analysed fingerprint, if one is stored. Reading it
        /// counts as a use (it keeps it from the unused cleanup).
        async fn analysed(&self, episode_id: Uuid) -> Result<Option<Analysed>, AppError> {
            let db = &*self.db;
            let Some(episode) =
                with_repo!(db, |repo| EpisodeRepo::find_by_id(&repo, episode_id).await)?
            else {
                return Ok(None);
            };
            let metas = with_repo!(db, |repo| AnalysisRepo::fingerprints_for_podcast(
                &repo,
                episode.podcast_id
            )
            .await)?;
            let Some(meta) = metas.into_iter().find(|m| m.episode_id == episode_id) else {
                return Ok(None);
            };
            let now = Utc::now();
            with_repo!(db, |repo| AnalysisRepo::touch_fingerprints(
                &repo,
                &[meta.id],
                now
            )
            .await)?;
            let Some(data) = with_repo!(db, |repo| AnalysisRepo::load_fingerprint(&repo, meta.id)
                .await)?
            else {
                return Ok(None);
            };
            let Some(fingerprint) = decode_fingerprint(&data.fingerprint) else {
                warn!(%episode_id, "stored fingerprint is malformed");
                return Ok(None);
            };
            Ok(Some(Analysed {
                fingerprint,
                energy: data.energy,
                duration_ms: data.meta.duration_ms,
            }))
        }
    }
}
