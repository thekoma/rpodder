//! The analysis worker: claim a job, download and fingerprint the episode,
//! match it against the podcast's and other podcasts' fingerprints, derive
//! and store segments, finish the job.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use tracing::{debug, info, warn};
use uuid::Uuid;

use rpodder_audio::AnalyzeError;
use rpodder_audio::blob::{decode_fingerprint, encode_fingerprint};
use rpodder_audio::matching::{
    AlgoParams, Run, cross_candidates, match_pair, sample_postings, verify_at_offset,
};
use rpodder_audio::segments::{
    DerivedSegment, EpisodeInput, Evidence, Kind, PREROLL_CONFIDENCE, add_preroll, derive_segments,
    merge_slots,
};
use rpodder_audio::time::{ALGO_VERSION, items_for_ms, run_end_ms, run_start_ms};
use rpodder_core::error::AppError;
use rpodder_core::repo::{AnalysisRepo, CopyRepo, EpisodeRepo, PodcastRepo, SegmentRepo};
use rpodder_core::types::{
    AnalysisJob, EpisodeSegment, FingerprintMatch, FingerprintMeta, JobOrigin, JobOutcome,
    JobStatus, MatchView, NewFingerprint, PRIORITY_LOW, PRIORITY_PLAYING, PRIORITY_SOON,
    SegmentKind, StoredFingerprint, is_analysable,
};
use rpodder_db::Db;
use rpodder_feed::MediaFetcher;

use super::copies;
use super::copy_queue::CopyQueue;
use super::pipeline::{
    Downloaded, PipelineError, download_and_fingerprint, fingerprint_file, url_extension,
};
use super::thread::AnalysisThread;
use super::{
    AnalysisSettings, FINGERPRINT_UNUSED_DAYS, MATCH_LOCK, MAX_FINGERPRINTS_PER_PODCAST, budget,
    from_feed, metrics, podcast_is_private,
};
use crate::cache::EpisodeCache;
use crate::settings::LiveSettings;

const P: AlgoParams = AlgoParams::V1;
const LEASE_MINUTES: i64 = 45;
const RENEW_EVERY: Duration = Duration::from_secs(10 * 60);
const IDLE_POLL: Duration = Duration::from_secs(60);
/// A retryable failure gets this many attempts in all.
const MAX_ATTEMPTS: i32 = 3;
const RETRY_BASE_MINUTES: i64 = 10;
const CONFLICT_RETRY_MINUTES: i64 = 1;
/// A recomputed segment keeps the id of an existing one with both edges this
/// close, one of the same kind first (see [`stable_segments`]).
const SAME_EDGE_MS: i64 = 1000;

fn lease() -> chrono::Duration {
    chrono::Duration::minutes(LEASE_MINUTES)
}

/// The `now` a job was claimed at, advanced by the real time spent since.
pub(super) struct Clock {
    pub(super) base: DateTime<Utc>,
    pub(super) started: Instant,
}

impl Clock {
    pub(super) fn now(&self) -> DateTime<Utc> {
        self.base + chrono::Duration::from_std(self.started.elapsed()).unwrap_or_default()
    }
}

/// Extends the job's lease every 10 minutes until dropped.
struct LeaseRenewer(tokio::task::JoinHandle<()>);

impl LeaseRenewer {
    fn spawn(db: Arc<Db>, episode_id: Uuid, attempts: i32) -> Self {
        Self(tokio::spawn(async move {
            loop {
                tokio::time::sleep(RENEW_EVERY).await;
                let until = Utc::now() + lease();
                let renewed = with_repo!(&*db, |repo| {
                    AnalysisRepo::renew_lease(&repo, episode_id, attempts, until).await
                });
                match renewed {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(e) => warn!(%episode_id, error = %e, "analysis lease renewal failed"),
                }
            }
        }))
    }
}

impl Drop for LeaseRenewer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A failure in the matching step.
pub(super) enum StepError {
    Db(AppError),
    Panic(String),
}

impl From<AppError> for StepError {
    fn from(e: AppError) -> Self {
        StepError::Db(e)
    }
}

/// What the job analyses.
struct Target {
    episode_id: Uuid,
    podcast_id: Uuid,
    mime: Option<String>,
    url: String,
}

/// The new episode's fingerprint, shared with the analysis thread.
struct Own {
    fingerprint: Vec<u32>,
    energy: Vec<u8>,
    duration_ms: i64,
}

/// What the download told about the file.
struct DownloadMeta {
    content_length: Option<i64>,
    etag: Option<String>,
}

/// A file this job owns, removed when dropped unless taken.
struct TempFile(Option<PathBuf>);

impl TempFile {
    fn take(&mut self) -> Option<PathBuf> {
        self.0.take()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Where the job's audio came from, and what to tell the cache when it ends
/// `done`.
enum Source {
    /// A ready cache entry (id, storage key): it becomes `identical`.
    Entry(Uuid, String),
    /// The worker's own download; `kept` is its file, for the cache.
    Download {
        kept: TempFile,
        content_type: Option<String>,
        bytes: i64,
    },
}

/// The fingerprint of the job's audio, or why there is none, with its source.
struct Input {
    result: Result<rpodder_audio::Fingerprinted, PipelineError>,
    meta: DownloadMeta,
    source: Source,
}

/// A stored fingerprint to match against.
struct Other {
    meta: FingerprintMeta,
    fingerprint: Vec<u32>,
    energy: Vec<u8>,
}

enum Pairing {
    /// Same podcast: search every offset.
    Same,
    /// Other podcast: verify around the offset the postings point at.
    Cross { offset: i64 },
}

struct Candidate {
    other: Arc<Other>,
    pairing: Pairing,
}

/// Runs found between the new episode (side `a`) and one other fingerprint.
struct PairRuns {
    other: Arc<Other>,
    runs: Vec<Run>,
}

/// What the learned pre-roll needs about an episode derived in a batch.
struct HintInput {
    duration_ms: i64,
    /// Its matches with same-podcast episodes.
    views: Vec<MatchView>,
}

/// Input of one `derive_segments` call, owned so it can cross threads.
struct DeriveJob {
    episode_id: Uuid,
    /// Slots of the analysed copy found by aligning other copies of the episode.
    slots: Vec<(i64, i64)>,
    item_count: usize,
    duration_ms: i64,
    energy: Vec<u8>,
    evidence: Vec<Evidence>,
    podcast_episode_count: usize,
}

pub struct Worker {
    pub(super) db: Arc<Db>,
    /// Read at each claim and each download, so admin changes apply to the
    /// next job.
    pub(super) settings: Arc<LiveSettings>,
    pub(super) fetcher: MediaFetcher,
    pub(super) thread: AnalysisThread,
    start_at: tokio::time::Instant,
    copies: Arc<CopyQueue>,
    /// The episode cache: read before downloading, filled after.
    cache: Option<Arc<EpisodeCache>>,
}

impl Worker {
    pub fn new(
        db: Arc<Db>,
        settings: Arc<LiveSettings>,
        fetcher: MediaFetcher,
        thread: AnalysisThread,
        start_at: tokio::time::Instant,
        copies: Arc<CopyQueue>,
    ) -> Self {
        Self {
            db,
            settings,
            fetcher,
            thread,
            start_at,
            copies,
            cache: None,
        }
    }

    /// Read ready entries of `cache` instead of downloading, and add the
    /// files this worker downloads to it.
    pub fn with_cache(mut self, cache: Option<Arc<EpisodeCache>>) -> Self {
        self.cache = cache;
        self
    }

    /// The analysis settings in effect now.
    pub(super) fn s(&self) -> AnalysisSettings {
        self.settings.analysis()
    }

    /// Claim and process one job. True if a job was claimed.
    pub async fn run_once(&self, now: DateTime<Utc>) -> anyhow::Result<bool> {
        // A listener is waiting for a copy request: it goes first.
        if let Some((req, in_flight)) = self.copies.pop() {
            let clock = Clock {
                base: now,
                started: Instant::now(),
            };
            let (result, remember) = copies::process_copy(self, &req, &clock).await;
            in_flight.finish(remember, Instant::now());
            info!(
                episode_id = %req.episode_id,
                podcast_id = %req.podcast_id,
                result,
                "copy request finished"
            );
            metrics::record_copy_result(result);
            return Ok(true);
        }
        let today = now.date_naive();
        let s = self.s();
        let max_priority = self.max_priority(&s, today).await?;
        // Jobs charged to a user over their daily cap wait for the next day.
        let excluded = s
            .user_cap_bytes
            .map(|cap| budget::over_cap(today, cap))
            .unwrap_or_default();
        let claimed = with_repo!(&*self.db, |repo| {
            AnalysisRepo::claim_next(&repo, now, now + lease(), max_priority, &excluded).await
        })?;
        let Some(job) = claimed else {
            return Ok(false);
        };
        debug!(
            episode_id = %job.episode_id,
            priority = job.priority,
            origin = job.origin.as_str(),
            attempts = job.attempts,
            "analysis job claimed"
        );
        let _renewer = LeaseRenewer::spawn(self.db.clone(), job.episode_id, job.attempts);
        let clock = Clock {
            base: now,
            started: Instant::now(),
        };
        let result = self.process(&job, &clock).await;
        metrics::record_duration(clock.started.elapsed());
        result.map(|()| true)
    }

    /// Process jobs forever, waiting for work when the queue is empty.
    pub async fn run(self) {
        loop {
            // Armed before the check, so a wake during it is not lost.
            let wake = super::WORK_WAKE.notified();
            tokio::pin!(wake);
            wake.as_mut().enable();
            match self.run_once(Utc::now()).await {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => warn!(error = %e, "analysis job left running, retried after its lease"),
            }
            let before_start = self.start_at > tokio::time::Instant::now();
            tokio::select! {
                _ = &mut wake => {}
                _ = tokio::time::sleep(IDLE_POLL) => {}
                _ = tokio::time::sleep_until(self.start_at), if before_start => {}
            }
        }
    }

    /// The highest priority number this worker may claim now (see
    /// [`claim_ceiling`]).
    async fn max_priority(&self, s: &AnalysisSettings, today: NaiveDate) -> Result<i16, AppError> {
        let before_start = tokio::time::Instant::now() < self.start_at;
        let capped = match s.daily_cap_bytes {
            Some(cap) => {
                with_repo!(&*self.db, |repo| AnalysisRepo::usage_for(&repo, today)
                    .await)?
                    >= cap
            }
            None => false,
        };
        Ok(claim_ceiling(before_start, capped))
    }

    async fn process(&self, job: &AnalysisJob, clock: &Clock) -> anyhow::Result<()> {
        let Some(target) = self.load_target(job, clock).await? else {
            return Ok(());
        };
        let Input {
            result,
            meta,
            source,
        } = self.input(job, &target, clock).await?;
        let fingerprinted = match result {
            Ok(f) => f,
            Err(e) => {
                if let PipelineError::Panic(msg) = &e {
                    warn!(episode_id = %job.episode_id, panic = %msg, "analysis panicked");
                }
                return self
                    .finish(job, failure_outcome(&e, job.attempts, clock.now()), clock)
                    .await;
            }
        };
        let own = Own {
            fingerprint: fingerprinted.fingerprint,
            energy: fingerprinted.energy,
            duration_ms: fingerprinted.duration_ms,
        };
        let (etag, content_length) = (meta.etag.clone(), meta.content_length);
        let outcome = match self.analyse(job, &target, own, meta, clock).await {
            Ok(Some(duration_ms)) => {
                self.finish(job, done(duration_ms), clock).await?;
                self.fill_cache(&target, source, etag, content_length, duration_ms)
                    .await;
                return Ok(());
            }
            Ok(None) => {
                debug!(episode_id = %job.episode_id, "analysis job no longer current, results dropped");
                return Ok(());
            }
            Err(StepError::Db(AppError::Conflict(_))) => {
                let at = clock.now() + chrono::Duration::minutes(CONFLICT_RETRY_MINUTES);
                retry_at("conflict", at)
            }
            Err(StepError::Panic(msg)) => {
                warn!(episode_id = %job.episode_id, panic = %msg, "segment matching panicked");
                ended(JobStatus::Failed, "panic")
            }
            Err(StepError::Db(e)) => return Err(e.into()),
        };
        self.finish(job, outcome, clock).await
    }

    /// The job's audio: a ready cache entry when there is one (no download,
    /// no bytes accounted), else the worker's own download, kept for the
    /// cache when it is on. With the cache switched off, neither: the audio is
    /// downloaded and decoded in memory. A cached file that can't be read or decoded
    /// falls back to the download, so one bad entry never blocks the
    /// episode's analysis.
    async fn input(
        &self,
        job: &AnalysisJob,
        target: &Target,
        clock: &Clock,
    ) -> Result<Input, AppError> {
        let ext = url_extension(&target.url);
        let cache = self.cache.as_ref().filter(|c| c.enabled());
        if let Some(cache) = cache {
            let tmp = cache.analysis_tmp(Uuid::now_v7());
            if let Some((entry, path)) = cache.analysis_input(target.episode_id, &tmp).await {
                // A read-back (S3) is ours to remove; the stored file is not.
                let _read_back = TempFile((path == tmp).then(|| tmp.clone()));
                let result =
                    fingerprint_file(&self.thread, &path, target.mime.as_deref(), ext.as_deref())
                        .await;
                match result {
                    Ok(_) => {
                        debug!(episode_id = %job.episode_id, entry_id = %entry.id, "analysis read the cached file");
                        return Ok(Input {
                            result,
                            meta: DownloadMeta {
                                content_length: entry.content_length,
                                etag: entry.etag.clone(),
                            },
                            source: Source::Entry(entry.id, entry.storage_key),
                        });
                    }
                    Err(e) => {
                        warn!(episode_id = %job.episode_id, entry_id = %entry.id, error = ?e, "analysis can't read the cached file, downloading");
                    }
                }
            }
        }
        let keep = cache.map(|cache| cache.analysis_tmp(Uuid::now_v7()));
        let downloaded = download_and_fingerprint(
            &self.fetcher,
            &self.thread,
            &target.url,
            target.mime.as_deref(),
            &self.s(),
            keep.as_deref(),
        )
        .await;
        // Removed on every end but `done`.
        let kept = TempFile(downloaded.kept.clone());
        self.account(&downloaded, Some(job.origin), job.requested_by, clock)
            .await?;
        let Downloaded {
            result,
            bytes,
            content_length,
            etag,
            content_type,
            ..
        } = downloaded;
        Ok(Input {
            result,
            meta: DownloadMeta {
                content_length,
                etag,
            },
            source: Source::Download {
                kept,
                content_type,
                bytes,
            },
        })
    }

    /// The job ended `done`: the entry it read is the analysed copy; else its
    /// kept download joins the cache; else the episode's entry, if any, is
    /// matched against the new analysis.
    async fn fill_cache(
        &self,
        target: &Target,
        source: Source,
        etag: Option<String>,
        content_length: Option<i64>,
        duration_ms: i64,
    ) {
        let Some(cache) = &self.cache else {
            return;
        };
        match source {
            Source::Entry(entry_id, key) => {
                cache.analysed_from(entry_id, &key, duration_ms).await;
            }
            // Switched off since the job started: nothing is stored or
            // read; the kept file, if any, goes with its `TempFile`, and the
            // entry is re-matched against this analysis on `resume()`.
            Source::Download { .. } if !cache.enabled() => {
                cache.mark_episode_pending(target.episode_id).await;
            }
            Source::Download {
                mut kept,
                content_type,
                bytes,
            } => match kept.take() {
                Some(file) => {
                    cache
                        .adopt(
                            target.episode_id,
                            &file,
                            &target.url,
                            content_type.as_deref(),
                            etag.as_deref(),
                            content_length,
                            bytes,
                            duration_ms,
                        )
                        .await;
                }
                None => cache.match_episode(target.episode_id),
            },
        }
    }

    /// The episode, its podcast and primary URL; `None` when the job ended
    /// here (deleted, or finished as unsupported).
    async fn load_target(
        &self,
        job: &AnalysisJob,
        clock: &Clock,
    ) -> anyhow::Result<Option<Target>> {
        let db = &*self.db;
        let episode = with_repo!(db, |repo| {
            EpisodeRepo::find_by_id(&repo, job.episode_id).await
        })?;
        let podcast = with_repo!(db, |repo| {
            PodcastRepo::find_by_id(&repo, job.podcast_id).await
        })?;
        let (Some(episode), Some(podcast)) = (episode, podcast) else {
            with_repo!(db, |repo| AnalysisRepo::delete_job(&repo, job.episode_id)
                .await)?;
            return Ok(None);
        };
        if podcast.subscribers == 0 && job.priority != PRIORITY_PLAYING {
            with_repo!(db, |repo| AnalysisRepo::delete_job(&repo, job.episode_id)
                .await)?;
            return Ok(None);
        }
        // Never download a URL that didn't come from a feed read.
        if !from_feed(&podcast, &episode) {
            let outcome = ended(JobStatus::Unsupported, "not_in_feed");
            self.finish(job, outcome, clock).await?;
            return Ok(None);
        }
        let mut urls = with_repo!(db, |repo| {
            EpisodeRepo::primary_urls(&repo, &[episode.id]).await
        })?;
        let url = urls
            .remove(&episode.id)
            .filter(|u| is_analysable(episode.mimetype.as_deref(), Some(u)));
        let Some(url) = url else {
            let outcome = ended(JobStatus::Unsupported, "not_audio");
            self.finish(job, outcome, clock).await?;
            return Ok(None);
        };
        Ok(Some(Target {
            episode_id: episode.id,
            podcast_id: podcast.id,
            mime: episode.mimetype,
            url,
        }))
    }

    /// Count a download: the bytes metric by `origin` (`None`: a copy
    /// request), the instance's daily usage, and the requester's budget when
    /// the origin is charged.
    pub(super) async fn account(
        &self,
        d: &Downloaded,
        origin: Option<JobOrigin>,
        requested_by: Option<Uuid>,
        clock: &Clock,
    ) -> Result<(), AppError> {
        metrics::add_bytes(d.bytes, origin);
        metrics::add_cpu(d.cpu);
        if d.bytes > 0 {
            let today = clock.now().date_naive();
            if let (Some(user), true) = (requested_by, origin.is_some_and(JobOrigin::charged)) {
                budget::add(user, today, d.bytes);
            }
            with_repo!(&*self.db, |repo| AnalysisRepo::add_usage(
                &repo, today, d.bytes
            )
            .await)?;
        }
        Ok(())
    }

    async fn finish(
        &self,
        job: &AnalysisJob,
        outcome: JobOutcome,
        clock: &Clock,
    ) -> anyhow::Result<()> {
        let now = clock.now();
        let applied = with_repo!(&*self.db, |repo| {
            AnalysisRepo::finish_job(&repo, job.episode_id, job.attempts, &outcome, now).await
        })?;
        if applied {
            metrics::record_result(outcome.status, job.origin);
        }
        info!(
            episode_id = %job.episode_id,
            podcast_id = %job.podcast_id,
            status = outcome.status.as_str(),
            reason = outcome.reason.as_deref(),
            applied,
            "analysis job finished"
        );
        Ok(())
    }

    /// Match, store and derive under [`MATCH_LOCK`]. Returns the analysed
    /// duration, or `None` when the job was purged or reclaimed meanwhile
    /// (nothing is written then).
    async fn analyse(
        &self,
        job: &AnalysisJob,
        target: &Target,
        own: Own,
        meta: DownloadMeta,
        clock: &Clock,
    ) -> Result<Option<i64>, StepError> {
        let _guard = MATCH_LOCK.lock().await;
        let own = Arc::new(own);
        let postings = sample_postings(&own.fingerprint, &own.energy, &P);
        let candidates = self.load_candidates(target, &postings, clock).await?;
        let peers: Vec<i64> = candidates
            .iter()
            .filter(|c| matches!(c.pairing, Pairing::Same))
            .map(|c| c.other.meta.id)
            .collect();
        let pairs = self.run_matching(own.clone(), candidates).await?;

        // Every analysed episode is stored, old ones included.
        let Some((stored, private)) = self
            .store_and_link(job, target, &own, &postings, &pairs, meta, clock)
            .await?
        else {
            return Ok(None);
        };
        // The new fingerprint may change what a failed copy request would see.
        self.copies.forget(target.episode_id);
        let affected = self
            .affected_after_prune(target, &stored, private, &peers, &pairs, clock)
            .await?;
        self.recompute(&affected, clock).await?;
        Ok(Some(own.duration_ms))
    }

    /// Store the new fingerprint with its postings and matches. Returns what
    /// was stored and its privacy, or `None` when the job is no longer current.
    #[allow(clippy::too_many_arguments)]
    async fn store_and_link(
        &self,
        job: &AnalysisJob,
        target: &Target,
        own: &Own,
        postings: &[(u32, u32)],
        pairs: &[PairRuns],
        meta: DownloadMeta,
        clock: &Clock,
    ) -> Result<Option<(StoredFingerprint, bool)>, AppError> {
        let db = &*self.db;
        let private = podcast_is_private(db, target.podcast_id).await?;
        let fingerprint = NewFingerprint {
            episode_id: target.episode_id,
            podcast_id: target.podcast_id,
            private,
            algo_version: ALGO_VERSION,
            duration_ms: own.duration_ms,
            content_length: meta.content_length,
            etag: meta.etag,
            fingerprint: encode_fingerprint(&own.fingerprint),
            energy: own.energy.clone(),
        };
        let rows: Vec<(i64, i32)> = postings
            .iter()
            .filter_map(|(key, item)| Some((i64::from(*key), i32::try_from(*item).ok()?)))
            .collect();
        let now = clock.now();
        let stored = with_repo!(db, |repo| {
            AnalysisRepo::store_fingerprint(&repo, &fingerprint, &rows, job.attempts, now).await
        })?;
        let Some(stored) = stored else {
            return Ok(None);
        };
        let matches = match_rows(stored.id, pairs);
        with_repo!(db, |repo| {
            AnalysisRepo::replace_matches(&repo, stored.id, &matches).await
        })?;
        Ok(Some((stored, private)))
    }

    /// Prune the podcast (the newest `keep` stay, then the most recently
    /// used up to [`MAX_FINGERPRINTS_PER_PODCAST`]; unused for
    /// [`FINGERPRINT_UNUSED_DAYS`] goes) and return the fingerprints whose
    /// segments must be recomputed: the new one, its same-podcast `peers`, the
    /// cross-matched ones (unless the new one is private), the partners of the
    /// fingerprint it replaced (their matches went with it: the other feed of
    /// the same programme, say) and the partners of the pruned ones, minus the
    /// pruned ones.
    async fn affected_after_prune(
        &self,
        target: &Target,
        stored: &StoredFingerprint,
        private: bool,
        peers: &[i64],
        pairs: &[PairRuns],
        clock: &Clock,
    ) -> Result<BTreeSet<i64>, AppError> {
        let unused_before = clock.now() - chrono::Duration::days(FINGERPRINT_UNUSED_DAYS);
        let (deleted, partners) = with_repo!(&*self.db, |repo| {
            AnalysisRepo::prune_fingerprints(
                &repo,
                Some(target.podcast_id),
                self.s().keep,
                MAX_FINGERPRINTS_PER_PODCAST,
                unused_before,
            )
            .await
        })?;
        let mut affected: BTreeSet<i64> = peers.iter().copied().collect();
        affected.insert(stored.id);
        affected.extend(stored.old_partners.iter().copied());
        if !private {
            // A private fingerprint never changes what other podcasts show.
            affected.extend(
                pairs
                    .iter()
                    .filter(|p| p.other.meta.podcast_id != target.podcast_id)
                    .map(|p| p.other.meta.id),
            );
        }
        affected.extend(partners);
        for id in &deleted {
            affected.remove(id);
        }
        Ok(affected)
    }

    /// The `keep` retained fingerprints of the podcast nearest by release
    /// date (its peers), plus the cross-podcast candidates the new episode's
    /// postings point at. Every loaded fingerprint counts as used.
    async fn load_candidates(
        &self,
        target: &Target,
        postings: &[(u32, u32)],
        clock: &Clock,
    ) -> Result<Vec<Candidate>, AppError> {
        let mut loaded: HashMap<i64, Arc<Other>> = HashMap::new();
        let mut out = self.load_peers(target, &mut loaded).await?;
        out.extend(self.load_cross(target, postings, &mut loaded).await?);
        let ids: Vec<i64> = loaded.keys().copied().collect();
        if !ids.is_empty() {
            let now = clock.now();
            with_repo!(&*self.db, |repo| {
                AnalysisRepo::touch_fingerprints(&repo, &ids, now).await
            })?;
        }
        Ok(out)
    }

    async fn load_peers(
        &self,
        target: &Target,
        loaded: &mut HashMap<i64, Arc<Other>>,
    ) -> Result<Vec<Candidate>, AppError> {
        let keep = self.s().keep;
        let metas = with_repo!(&*self.db, |repo| {
            AnalysisRepo::peer_fingerprints(&repo, target.podcast_id, target.episode_id, keep).await
        })?;
        let mut out = Vec::new();
        for meta in &metas {
            if let Some(other) = self.load_other(meta.id).await? {
                loaded.insert(meta.id, other.clone());
                out.push(Candidate {
                    other,
                    pairing: Pairing::Same,
                });
            }
        }
        Ok(out)
    }

    /// Cross-podcast candidates, as before: other podcasts' fingerprints the
    /// postings point at.
    async fn load_cross(
        &self,
        target: &Target,
        postings: &[(u32, u32)],
        loaded: &mut HashMap<i64, Arc<Other>>,
    ) -> Result<Vec<Candidate>, AppError> {
        let db = &*self.db;
        let mut out = Vec::new();
        let keys: Vec<i64> = postings
            .iter()
            .map(|(key, _)| i64::from(*key))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if keys.is_empty() {
            return Ok(out);
        }
        let cutoff = P.common_key_cutoff;
        let hits = with_repo!(db, |repo| {
            AnalysisRepo::lookup_postings(&repo, &keys, target.podcast_id, cutoff).await
        })?;
        let hits: Vec<(u32, i64, u32, Uuid)> = hits
            .iter()
            .filter_map(|h| {
                let key = u32::try_from(h.key).ok()?;
                let item = u32::try_from(h.item).ok()?;
                Some((key, h.fp_id, item, h.podcast_id))
            })
            .collect();
        for (fp_id, offset) in cross_candidates(postings, &hits, &P) {
            let other = match loaded.get(&fp_id) {
                Some(other) => other.clone(),
                None => match self.load_other(fp_id).await? {
                    Some(other) => {
                        loaded.insert(fp_id, other.clone());
                        other
                    }
                    None => continue,
                },
            };
            out.push(Candidate {
                other,
                pairing: Pairing::Cross { offset },
            });
        }
        Ok(out)
    }

    async fn load_other(&self, fp_id: i64) -> Result<Option<Arc<Other>>, AppError> {
        let data = with_repo!(&*self.db, |repo| AnalysisRepo::load_fingerprint(
            &repo, fp_id
        )
        .await)?;
        let Some(data) = data else {
            return Ok(None);
        };
        let Some(fingerprint) = decode_fingerprint(&data.fingerprint) else {
            warn!(fp_id, "stored fingerprint is malformed, skipped");
            return Ok(None);
        };
        Ok(Some(Arc::new(Other {
            meta: data.meta,
            fingerprint,
            energy: data.energy,
        })))
    }

    /// Match the new episode against every candidate on the analysis thread.
    async fn run_matching(
        &self,
        own: Arc<Own>,
        candidates: Vec<Candidate>,
    ) -> Result<Vec<PairRuns>, StepError> {
        let (pairs, cpu) = self
            .thread
            .run(move || {
                let cross_min_items = items_for_ms(P.cross_min_run_ms);
                candidates
                    .into_iter()
                    .map(|c| {
                        let (a, ae) = (&own.fingerprint, &own.energy);
                        let (b, be) = (&c.other.fingerprint, &c.other.energy);
                        let runs = match c.pairing {
                            Pairing::Same => match_pair(a, ae, b, be, &P),
                            Pairing::Cross { offset } => {
                                verify_at_offset(a, ae, b, be, offset, cross_min_items, &P)
                            }
                        };
                        PairRuns {
                            other: c.other,
                            runs,
                        }
                    })
                    .filter(|p| !p.runs.is_empty())
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(StepError::Panic)?;
        metrics::add_cpu(cpu);
        Ok(pairs)
    }

    /// Re-derive the segments of every fingerprint in `affected` from its
    /// stored matches with its peers (the `keep` nearest by release date) and
    /// with other podcasts. The jingle share is taken over the peers.
    pub(super) async fn recompute(
        &self,
        affected: &BTreeSet<i64>,
        clock: &Clock,
    ) -> Result<(), StepError> {
        let db = &*self.db;
        let keep = self.s().keep;
        let mut jobs = Vec::new();
        let mut hints = Vec::new();
        for &fp_id in affected {
            let data = with_repo!(db, |repo| AnalysisRepo::load_fingerprint(&repo, fp_id)
                .await)?;
            let Some(data) = data else {
                continue;
            };
            let views = with_repo!(db, |repo| AnalysisRepo::matches_for(&repo, fp_id).await)?;
            let (podcast_id, episode_id) = (data.meta.podcast_id, data.meta.episode_id);
            let peers = with_repo!(db, |repo| {
                AnalysisRepo::peer_fingerprints(&repo, podcast_id, episode_id, keep).await
            })?;
            let peer_episodes: HashSet<Uuid> = peers.iter().map(|m| m.episode_id).collect();
            let slots = with_repo!(db, |repo| CopyRepo::primary_slots(
                &repo,
                data.meta.episode_id
            )
            .await)?;
            hints.push(HintInput {
                duration_ms: data.meta.duration_ms,
                views: views
                    .iter()
                    .filter(|v| v.other_podcast == podcast_id)
                    .copied()
                    .collect(),
            });
            jobs.push(DeriveJob {
                episode_id: data.meta.episode_id,
                slots,
                item_count: data.fingerprint.len() / 4,
                duration_ms: data.meta.duration_ms,
                evidence: peer_evidence(&data.meta, &views, &peer_episodes),
                energy: data.energy,
                podcast_episode_count: peers.len() + 1,
            });
        }
        self.derive_and_write(jobs, hints, clock).await
    }

    /// [`Self::recompute`] with the current time, for the `recompute` CLI
    /// ([`super::recompute_scope`]) and tests.
    pub(crate) async fn recompute_now(&self, affected: &BTreeSet<i64>) -> anyhow::Result<()> {
        let clock = Clock {
            base: Utc::now(),
            started: Instant::now(),
        };
        self.recompute(affected, &clock).await.map_err(|e| match e {
            StepError::Db(e) => anyhow::anyhow!(e),
            StepError::Panic(msg) => anyhow::anyhow!(msg),
        })
    }

    /// Derive every job on the analysis thread, keep the results in memory,
    /// add the learned pre-roll where the peers show one (peers in the batch
    /// from memory, the others from their stored segments), then write each
    /// episode once. `hints` is in the order of `jobs`.
    async fn derive_and_write(
        &self,
        jobs: Vec<DeriveJob>,
        hints: Vec<HintInput>,
        clock: &Clock,
    ) -> Result<(), StepError> {
        if jobs.is_empty() {
            return Ok(());
        }
        let (derived, cpu) = self
            .thread
            .run(move || {
                jobs.into_iter()
                    .map(|j| {
                        let input = EpisodeInput {
                            item_count: j.item_count,
                            duration_ms: j.duration_ms,
                            energy: &j.energy,
                            evidence: &j.evidence,
                            podcast_episode_count: j.podcast_episode_count,
                        };
                        let segments = derive_segments(&input, &P);
                        (
                            j.episode_id,
                            merge_slots(segments, &j.slots, j.duration_ms, &P),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(StepError::Panic)?;
        metrics::add_cpu(cpu);
        let batch: HashMap<Uuid, Vec<DerivedSegment>> = derived.iter().cloned().collect();
        let mut stored: HashMap<Uuid, Vec<DerivedSegment>> = HashMap::new();
        let now = clock.now();
        for ((episode_id, mut segments), hint) in derived.into_iter().zip(hints) {
            // Peers' segments are loaded only for an episode with an anchor.
            if let Some(anchor) = preroll_anchor(&segments, &hint.views) {
                let placed = anchor.places.iter().map(|(peer, _)| *peer);
                let peers = self.peer_segments(placed, &batch, &mut stored).await?;
                if let Some(end_ms) = preroll_hint(&anchor, &peers) {
                    add_preroll(&mut segments, end_ms, hint.duration_ms, &P);
                }
            }
            self.write_segments(episode_id, &segments, now).await?;
        }
        Ok(())
    }

    /// The segments of the `peers` episodes: from the batch being derived,
    /// else stored (cached in `stored` for the batch).
    async fn peer_segments(
        &self,
        peers: impl Iterator<Item = Uuid>,
        batch: &HashMap<Uuid, Vec<DerivedSegment>>,
        stored: &mut HashMap<Uuid, Vec<DerivedSegment>>,
    ) -> Result<HashMap<Uuid, Vec<DerivedSegment>>, AppError> {
        let mut out = HashMap::new();
        for peer in peers {
            if out.contains_key(&peer) {
                continue;
            }
            if let Some(segments) = batch.get(&peer) {
                out.insert(peer, segments.clone());
                continue;
            }
            let segments = match stored.get(&peer) {
                Some(segments) => segments.clone(),
                None => {
                    let rows = with_repo!(&*self.db, |repo| {
                        SegmentRepo::list_for_episode(&repo, peer).await
                    })?;
                    let segments: Vec<DerivedSegment> =
                        rows.iter().map(derived_from_stored).collect();
                    stored.insert(peer, segments.clone());
                    segments
                }
            };
            out.insert(peer, segments);
        }
        Ok(out)
    }

    async fn write_segments(
        &self,
        episode_id: Uuid,
        derived: &[DerivedSegment],
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let db = &*self.db;
        let existing = with_repo!(db, |repo| SegmentRepo::list_for_episode(&repo, episode_id)
            .await)?;
        let segments = stable_segments(episode_id, derived, &existing, now);
        with_repo!(db, |repo| {
            SegmentRepo::replace_for_episode(&repo, episode_id, &segments).await
        })
    }
}

/// The rows of `fingerprint_matches` for the new fingerprint.
fn match_rows(fp_id: i64, pairs: &[PairRuns]) -> Vec<FingerprintMatch> {
    pairs
        .iter()
        .flat_map(|p| {
            let other = p.other.meta.id;
            p.runs.iter().filter_map(move |r| {
                Some(FingerprintMatch {
                    fp_a: fp_id,
                    fp_b: other,
                    a_start: i32::try_from(r.a_start).ok()?,
                    a_end: i32::try_from(r.a_end).ok()?,
                    b_start: i32::try_from(r.b_start).ok()?,
                    b_end: i32::try_from(r.b_end).ok()?,
                })
            })
        })
        .collect()
}

/// Evidence for a stored fingerprint from its matches. A non-private
/// fingerprint ignores cross-podcast matches with private ones (X17).
fn evidence_for(meta: &FingerprintMeta, views: &[MatchView]) -> Vec<Evidence> {
    views
        .iter()
        .filter_map(|v| {
            let cross = v.other_podcast != meta.podcast_id;
            if cross && v.other_private && !meta.private {
                return None;
            }
            Some(Evidence {
                start: usize::try_from(v.start).ok()?,
                end: usize::try_from(v.end).ok()?,
                other_episode: v.other_episode,
                other_podcast: v.other_podcast,
                cross,
                other_start: usize::try_from(v.other_start).ok()?,
                other_duration_ms: v.other_duration_ms,
            })
        })
        .collect()
}

/// [`evidence_for`] restricted to the episode's peers: matches with other
/// podcasts, and with same-podcast episodes in `peers` (episode ids).
fn peer_evidence(
    meta: &FingerprintMeta,
    views: &[MatchView],
    peers: &HashSet<Uuid>,
) -> Vec<Evidence> {
    let kept: Vec<MatchView> = views
        .iter()
        .filter(|v| v.other_podcast != meta.podcast_id || peers.contains(&v.other_episode))
        .copied()
        .collect();
    evidence_for(meta, &kept)
}

/// A learned pre-roll ends at an anchor (the episode's first segment, not an
/// ad) that starts at least this far in; at most `cross_only_max_ms`.
const PREROLL_ANCHOR_MIN_MS: i64 = 8_000;
/// A peer's pre-roll is an `ad` starting at most this far from 0...
const PREROLL_PEER_START_MS: i64 = 1_000;
/// ...that covers at least this share of the peer's time before the anchor.
const PREROLL_PEER_COVER: f64 = 0.7;

/// A learned pre-roll's anchor: the episode's earliest segment, typically the
/// show's ident.
struct PrerollAnchor {
    /// Where the anchor starts in the episode: the end of its pre-roll.
    x0: i64,
    /// For each same-podcast match overlapping the anchor: the peer and where
    /// the anchor starts there (y0), in ms.
    places: Vec<(Uuid, i64)>,
}

/// Where a matched run's item starts, in ms (as segments are derived).
fn run_item_ms(item: i32) -> i64 {
    run_start_ms(usize::try_from(item).unwrap_or(0))
}

/// The anchor of a learned pre-roll (docs/specs/ad-detection-fixes.md,
/// change 4): the episode's earliest segment, not an `ad`, starting at x0
/// within 8 s..=`cross_only_max_ms`, with the same-podcast matches in `views`
/// that overlap it. `None` without such an anchor or match: then no peer's
/// segments are needed. An anchor starting before a match's run is placed at
/// the run's start in the peer.
fn preroll_anchor(own: &[DerivedSegment], views: &[MatchView]) -> Option<PrerollAnchor> {
    let anchor = own.iter().min_by_key(|s| s.start_ms)?;
    let in_slot = (PREROLL_ANCHOR_MIN_MS..=P.cross_only_max_ms).contains(&anchor.start_ms);
    if anchor.kind == Kind::Ad || !in_slot {
        return None;
    }
    let places: Vec<(Uuid, i64)> = views
        .iter()
        .filter_map(|v| {
            let start = run_item_ms(v.start);
            let end = run_end_ms(usize::try_from(v.end).unwrap_or(0), usize::MAX, i64::MAX);
            if start >= anchor.end_ms || anchor.start_ms >= end {
                return None;
            }
            let y0 = run_item_ms(v.other_start) + (anchor.start_ms - start).max(0);
            Some((v.other_episode, y0))
        })
        .collect();
    (!places.is_empty()).then_some(PrerollAnchor {
        x0: anchor.start_ms,
        places,
    })
}

/// Where the episode's pre-roll ends: `Some(x0)` when a peer `anchor` places
/// at y0 has an `ad` starting within 1 s that covers at least 70% of
/// `[0, y0)`. Its pre-roll may end a little before the anchor (a silent tail)
/// or run past it (merged into it): both pass. A peer's own learned pre-roll
/// does not count (see [`leading_ad_covers`]). `peer_segments` holds the
/// placed peers' segments by episode id.
fn preroll_hint(
    anchor: &PrerollAnchor,
    peer_segments: &HashMap<Uuid, Vec<DerivedSegment>>,
) -> Option<i64> {
    let found = anchor.places.iter().any(|(peer, y0)| {
        peer_segments
            .get(peer)
            .is_some_and(|segments| leading_ad_covers(segments, *y0))
    });
    found.then_some(anchor.x0)
}

/// Whether an `ad` found from audio evidence, starting within 1 s, covers at
/// least 70% of `[0, y0)`. A learned pre-roll (confidence
/// [`PREROLL_CONFIDENCE`], no audio evidence) does not count, so one wrong
/// guess cannot spread through the podcast; evidence-based segments always
/// have a higher confidence.
fn leading_ad_covers(segments: &[DerivedSegment], y0: i64) -> bool {
    if y0 <= 0 {
        return false;
    }
    segments.iter().any(|s| {
        let covered = s.end_ms.min(y0) - s.start_ms.max(0);
        s.kind == Kind::Ad
            && s.confidence > PREROLL_CONFIDENCE
            && s.start_ms <= PREROLL_PEER_START_MS
            && covered as f64 >= PREROLL_PEER_COVER * y0 as f64
    })
}

/// A stored segment in the shape `derive_segments` returns.
fn derived_from_stored(s: &EpisodeSegment) -> DerivedSegment {
    let kind = match s.kind {
        SegmentKind::Intro => Kind::Intro,
        SegmentKind::Outro => Kind::Outro,
        SegmentKind::Ad => Kind::Ad,
        SegmentKind::Unknown => Kind::Unknown,
    };
    DerivedSegment {
        start_ms: s.start_ms,
        end_ms: s.end_ms,
        kind,
        confidence: s.confidence,
    }
}

/// The highest priority number a worker may claim: only playing jobs once
/// the instance's daily cap is reached, playing and soon (requested) ones
/// before the start delay ends, everything otherwise.
fn claim_ceiling(before_start: bool, capped: bool) -> i16 {
    if capped {
        PRIORITY_PLAYING
    } else if before_start {
        PRIORITY_SOON
    } else {
        PRIORITY_LOW
    }
}

fn segment_kind(kind: Kind) -> SegmentKind {
    match kind {
        Kind::Intro => SegmentKind::Intro,
        Kind::Outro => SegmentKind::Outro,
        Kind::Ad => SegmentKind::Ad,
        Kind::Unknown => SegmentKind::Unknown,
    }
}

/// Segments to store: each keeps the id and `created_at` of an existing one
/// with the same kind and both edges within [`SAME_EDGE_MS`] (X10). One left
/// unmatched then keeps the id of an existing one with both edges that close
/// and another kind: a rule change that relabels a segment (an intro read as
/// an ad, say) keeps its identity, so its reports and suppression stay, and
/// takes `now` as `created_at`, so an incremental chapter sync (`since`) sends
/// it again with its new label. Same-kind matches are made first, so a
/// relabel never takes a segment that another derived one would match by kind.
fn stable_segments(
    episode_id: Uuid,
    derived: &[DerivedSegment],
    existing: &[EpisodeSegment],
    now: DateTime<Utc>,
) -> Vec<EpisodeSegment> {
    let close = |e: &EpisodeSegment, d: &DerivedSegment| {
        (e.start_ms - d.start_ms).abs() <= SAME_EDGE_MS
            && (e.end_ms - d.end_ms).abs() <= SAME_EDGE_MS
    };
    let mut used = HashSet::new();
    // The existing segment each derived one keeps, and whether it has the same kind.
    let mut kept: Vec<Option<(&EpisodeSegment, bool)>> = derived
        .iter()
        .map(|d| {
            let kind = segment_kind(d.kind);
            let same = existing
                .iter()
                .find(|e| !used.contains(&e.id) && e.kind == kind && close(e, d));
            if let Some(e) = same {
                used.insert(e.id);
            }
            same.map(|e| (e, true))
        })
        .collect();
    for (d, slot) in derived.iter().zip(kept.iter_mut()) {
        if slot.is_none() {
            let relabelled = existing
                .iter()
                .find(|e| !used.contains(&e.id) && close(e, d));
            if let Some(e) = relabelled {
                used.insert(e.id);
            }
            *slot = relabelled.map(|e| (e, false));
        }
    }
    derived
        .iter()
        .zip(kept)
        .map(|(d, kept)| EpisodeSegment {
            id: kept.map_or_else(Uuid::now_v7, |(e, _)| e.id),
            episode_id,
            start_ms: d.start_ms,
            end_ms: d.end_ms,
            kind: segment_kind(d.kind),
            confidence: d.confidence,
            algo_version: ALGO_VERSION,
            created_at: match kept {
                Some((e, true)) => e.created_at,
                _ => now,
            },
        })
        .collect()
}

fn done(duration_ms: i64) -> JobOutcome {
    JobOutcome {
        status: JobStatus::Done,
        reason: None,
        not_before: None,
        analysed_duration_ms: Some(duration_ms),
    }
}

fn ended(status: JobStatus, reason: &str) -> JobOutcome {
    JobOutcome {
        status,
        reason: Some(reason.to_string()),
        not_before: None,
        analysed_duration_ms: None,
    }
}

fn retry_at(reason: &str, at: DateTime<Utc>) -> JobOutcome {
    JobOutcome {
        status: JobStatus::Queued,
        reason: Some(reason.to_string()),
        not_before: Some(at),
        analysed_duration_ms: None,
    }
}

/// Retry after 10 min × 3^(attempts − 1), or fail on the last attempt.
fn retry(reason: &str, attempts: i32, now: DateTime<Utc>) -> JobOutcome {
    if attempts >= MAX_ATTEMPTS {
        return ended(JobStatus::Failed, reason);
    }
    let exponent = u32::try_from(attempts.saturating_sub(1)).unwrap_or(0);
    let delay = chrono::Duration::minutes(RETRY_BASE_MINUTES.saturating_mul(3i64.pow(exponent)));
    retry_at(reason, now + delay)
}

/// The job outcome for a failed download or decode (see "Failure modes").
fn failure_outcome(e: &PipelineError, attempts: i32, now: DateTime<Utc>) -> JobOutcome {
    match e {
        PipelineError::Network => retry("network", attempts, now),
        PipelineError::Truncated => retry("truncated", attempts, now),
        PipelineError::Timeout => retry("timeout", attempts, now),
        PipelineError::Http(code) if *code >= 500 || *code == 429 => {
            retry(&format!("http_{code}"), attempts, now)
        }
        PipelineError::Http(code) => ended(JobStatus::Failed, &format!("http_{code}")),
        PipelineError::Forbidden => ended(JobStatus::Failed, "forbidden_address"),
        PipelineError::TooLarge => ended(JobStatus::Failed, "too_large"),
        PipelineError::Panic(_) => ended(JobStatus::Failed, "panic"),
        PipelineError::Io(_) => ended(JobStatus::Failed, "io_error"),
        PipelineError::Analyze(a) => analyze_outcome(a),
    }
}

fn analyze_outcome(e: &AnalyzeError) -> JobOutcome {
    match e {
        AnalyzeError::UnsupportedFormat => ended(JobStatus::Unsupported, "unsupported_format"),
        AnalyzeError::UnsupportedCodec => ended(JobStatus::Unsupported, "unsupported_codec"),
        AnalyzeError::Empty => ended(JobStatus::Unsupported, "empty_audio"),
        AnalyzeError::TooLong => ended(JobStatus::Failed, "too_long"),
        // Cancelled only follows a download-side failure, which wins.
        AnalyzeError::Cancelled | AnalyzeError::Io(_) | AnalyzeError::Decode(_) => {
            ended(JobStatus::Failed, "decode_error")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(kind: SegmentKind, start_ms: i64, end_ms: i64) -> EpisodeSegment {
        EpisodeSegment {
            id: Uuid::now_v7(),
            episode_id: Uuid::nil(),
            start_ms,
            end_ms,
            kind,
            confidence: 0.9,
            algo_version: ALGO_VERSION,
            created_at: Utc::now() - chrono::Duration::days(1),
        }
    }

    fn derived(kind: Kind, start_ms: i64, end_ms: i64) -> DerivedSegment {
        DerivedSegment {
            start_ms,
            end_ms,
            kind,
            confidence: 0.8,
        }
    }

    #[test]
    fn segments_keep_their_identity_within_a_second() {
        let old = vec![
            segment(SegmentKind::Intro, 800, 12_000),
            segment(SegmentKind::Ad, 40_000, 60_000),
        ];
        let now = Utc::now();
        let new = stable_segments(
            Uuid::nil(),
            &[
                derived(Kind::Intro, 1_500, 12_900),
                derived(Kind::Outro, 40_000, 60_000),
                derived(Kind::Ad, 40_000, 61_200),
            ],
            &old,
            now,
        );
        assert_eq!(new[0].id, old[0].id);
        assert_eq!(new[0].created_at, old[0].created_at);
        // Same edges, other kind (relabelled by a rule change): the same
        // segment, with its new kind and `now`, so a `since` sync sees it.
        assert_eq!(new[1].id, old[1].id);
        assert_eq!(new[1].kind, SegmentKind::Outro);
        assert_eq!(new[1].created_at, now);
        // An edge moved by more than a second: a new segment.
        assert_ne!(new[2].id, old[1].id);
        assert_eq!(new[2].created_at, now);
    }

    #[test]
    fn a_same_kind_match_wins_over_a_relabel() {
        let old = vec![segment(SegmentKind::Ad, 40_000, 60_000)];
        // The relabelled one comes first, but the ad still keeps the id.
        let new = stable_segments(
            Uuid::nil(),
            &[
                derived(Kind::Intro, 40_200, 60_100),
                derived(Kind::Ad, 40_100, 59_900),
            ],
            &old,
            Utc::now(),
        );
        assert_ne!(new[0].id, old[0].id);
        assert_eq!(new[1].id, old[0].id);
    }

    #[test]
    fn retries_back_off_then_fail() {
        let now = Utc::now();
        let first = failure_outcome(&PipelineError::Http(503), 1, now);
        assert_eq!(first.status, JobStatus::Queued);
        assert_eq!(first.reason.as_deref(), Some("http_503"));
        assert_eq!(first.not_before, Some(now + chrono::Duration::minutes(10)));
        let second = failure_outcome(&PipelineError::Network, 2, now);
        assert_eq!(second.not_before, Some(now + chrono::Duration::minutes(30)));
        let last = failure_outcome(&PipelineError::Network, 3, now);
        assert_eq!(last.status, JobStatus::Failed);
        assert_eq!(last.reason.as_deref(), Some("network"));

        let gone = failure_outcome(&PipelineError::Http(404), 1, now);
        assert_eq!(gone.status, JobStatus::Failed);
        assert_eq!(gone.reason.as_deref(), Some("http_404"));
        let codec = failure_outcome(
            &PipelineError::Analyze(AnalyzeError::UnsupportedCodec),
            1,
            now,
        );
        assert_eq!(codec.status, JobStatus::Unsupported);
        assert_eq!(codec.reason.as_deref(), Some("unsupported_codec"));
    }

    fn seg(kind: Kind, start_ms: i64, end_ms: i64) -> DerivedSegment {
        DerivedSegment {
            start_ms,
            end_ms,
            kind,
            confidence: 0.9,
        }
    }

    /// The run item that starts at `ms` (the inverse of `run_start_ms`).
    fn item(ms: i64) -> i32 {
        use rpodder_audio::time::{EDGE_PAD, HOP, SAMPLE_RATE};
        let samples = ms * i64::from(SAMPLE_RATE) / 1000 - i64::from(EDGE_PAD);
        i32::try_from((samples / i64::from(HOP)).max(0)).unwrap()
    }

    /// A match of the episode's ident (30–42 s) with the peer's ident, which
    /// starts at 28 s there.
    fn ident_view(peer: Uuid) -> MatchView {
        MatchView {
            start: item(30_000),
            end: item(42_000),
            other_start: item(28_000),
            other_fp: 2,
            other_episode: peer,
            other_podcast: Uuid::nil(),
            other_private: false,
            other_duration_ms: 150_000,
        }
    }

    /// Both steps, as `derive_and_write` runs them.
    fn hint_of(
        own: &[DerivedSegment],
        views: &[MatchView],
        peers: &HashMap<Uuid, Vec<DerivedSegment>>,
    ) -> Option<i64> {
        preroll_anchor(own, views).and_then(|anchor| preroll_hint(&anchor, peers))
    }

    fn hint(own_start_ms: i64, peer_segments: Vec<DerivedSegment>) -> Option<i64> {
        let peer = Uuid::now_v7();
        let own = [seg(Kind::Intro, own_start_ms, own_start_ms + 12_000)];
        hint_of(
            &own,
            &[ident_view(peer)],
            &HashMap::from([(peer, peer_segments)]),
        )
    }

    #[test]
    fn preroll_hint_from_a_peer_ad_before_its_ident() {
        let ident = seg(Kind::Intro, 28_000, 40_000);
        // The peer's pre-roll ends a few seconds before its ident (93%).
        let peer = vec![seg(Kind::Ad, 0, 26_000), ident.clone()];
        assert_eq!(hint(30_000, peer), Some(30_000));
        // Merged into the ident, it runs past it.
        assert_eq!(hint(30_000, vec![seg(Kind::Ad, 400, 35_000)]), Some(30_000));
        // Too short: 15 s of the 28 s before the ident.
        assert_eq!(
            hint(30_000, vec![seg(Kind::Ad, 0, 15_000), ident.clone()]),
            None
        );
        // Not at the start.
        assert_eq!(
            hint(30_000, vec![seg(Kind::Ad, 2_000, 27_000), ident.clone()]),
            None
        );
        // No peer ad.
        assert_eq!(hint(30_000, vec![ident.clone()]), None);
        // The peer's pre-roll was itself learned: no audio evidence, no hint.
        let learned = DerivedSegment {
            confidence: PREROLL_CONFIDENCE,
            ..seg(Kind::Ad, 0, 26_000)
        };
        assert_eq!(hint(30_000, vec![learned, ident]), None);
    }

    #[test]
    fn preroll_hint_needs_an_anchor_in_the_slot() {
        let peer = || vec![seg(Kind::Ad, 0, 26_000)];
        assert_eq!(hint(150_000, peer()), None, "anchor beyond 120 s");
        assert_eq!(hint(3_000, peer()), None, "anchor before 8 s");
        // An episode that already starts with an ad has no anchor.
        let peer_id = Uuid::now_v7();
        let own = [seg(Kind::Ad, 0, 20_000), seg(Kind::Intro, 30_000, 42_000)];
        assert!(preroll_anchor(&own, &[ident_view(peer_id)]).is_none());
        // A match elsewhere in the episode places nothing: no anchor, so no
        // peer's segments are loaded.
        let mut far = ident_view(peer_id);
        far.start = item(90_000);
        far.end = item(100_000);
        let own = [seg(Kind::Intro, 30_000, 42_000)];
        assert!(preroll_anchor(&own, &[far]).is_none());
        // Only the peers of matches over the anchor are placed (and loaded).
        let anchor = preroll_anchor(&own, &[far, ident_view(peer_id)]).expect("anchor");
        assert_eq!(anchor.x0, 30_000);
        assert_eq!(anchor.places.len(), 1);
        let (placed, y0) = anchor.places[0];
        assert_eq!(placed, peer_id);
        assert!(
            (y0 - 28_000).abs() < 200,
            "the anchor at the peer's ident: {y0}"
        );
    }

    #[test]
    fn preroll_hint_anchor_before_the_view_matches_through_overlap() {
        // The anchor starts 1 s before the matched run: placed at its start.
        let peer = vec![seg(Kind::Ad, 0, 26_000)];
        assert_eq!(hint(29_000, peer), Some(29_000));
    }

    #[test]
    fn claim_ceiling_soon_before_start() {
        assert_eq!(claim_ceiling(true, false), PRIORITY_SOON);
        assert_eq!(claim_ceiling(false, false), PRIORITY_LOW);
    }

    #[test]
    fn claim_ceiling_playing_when_capped() {
        assert_eq!(claim_ceiling(false, true), PRIORITY_PLAYING);
        assert_eq!(claim_ceiling(true, true), PRIORITY_PLAYING);
    }

    #[test]
    fn peer_evidence_keeps_cross_and_peer_matches_only() {
        let podcast = Uuid::now_v7();
        let meta = FingerprintMeta {
            id: 1,
            episode_id: Uuid::now_v7(),
            podcast_id: podcast,
            private: false,
            algo_version: ALGO_VERSION,
            duration_ms: 150_000,
        };
        let view = |other_episode, other_podcast| MatchView {
            start: 10,
            end: 90,
            other_start: 10,
            other_fp: 2,
            other_episode,
            other_podcast,
            other_private: false,
            other_duration_ms: 150_000,
        };
        let (peer, far, cross_episode) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let views = [
            view(peer, podcast),
            view(far, podcast),
            view(cross_episode, Uuid::now_v7()),
        ];
        let evidence = peer_evidence(&meta, &views, &HashSet::from([peer]));
        let others: Vec<Uuid> = evidence.iter().map(|e| e.other_episode).collect();
        assert_eq!(others, vec![peer, cross_episode]);
        assert!(!evidence[0].cross && evidence[1].cross);
    }

    #[test]
    fn private_cross_evidence_is_dropped_for_public_fingerprints() {
        let podcast = Uuid::now_v7();
        let meta = |private| FingerprintMeta {
            id: 1,
            episode_id: Uuid::now_v7(),
            podcast_id: podcast,
            private,
            algo_version: ALGO_VERSION,
            duration_ms: 150_000,
        };
        let view = |other_podcast, other_private| MatchView {
            start: 10,
            end: 90,
            other_start: 10,
            other_fp: 2,
            other_episode: Uuid::now_v7(),
            other_podcast,
            other_private,
            other_duration_ms: 150_000,
        };
        let views = [
            view(podcast, false),
            view(Uuid::now_v7(), false),
            view(Uuid::now_v7(), true),
        ];
        let public = evidence_for(&meta(false), &views);
        assert_eq!(public.len(), 2);
        assert!(!public[0].cross && public[1].cross);
        // A private fingerprint may use every match.
        assert_eq!(evidence_for(&meta(true), &views).len(), 3);
    }
}
