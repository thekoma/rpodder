//! The analysis worker: claim a job, download and fingerprint the episode,
//! match it against the podcast's and other podcasts' fingerprints, derive
//! and store segments, finish the job.

use std::collections::{BTreeSet, HashMap, HashSet};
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
    DerivedSegment, EpisodeInput, Evidence, Kind, derive_segments, merge_slots,
};
use rpodder_audio::time::{ALGO_VERSION, items_for_ms};
use rpodder_core::error::AppError;
use rpodder_core::repo::{AnalysisRepo, CopyRepo, EpisodeRepo, PodcastRepo, SegmentRepo};
use rpodder_core::types::{
    AnalysisJob, EpisodeSegment, FingerprintMatch, FingerprintMeta, JobOrigin, JobOutcome,
    JobStatus, MatchView, NewFingerprint, PRIORITY_LOW, PRIORITY_PLAYING, PRIORITY_SOON,
    SegmentKind, is_analysable,
};
use rpodder_db::Db;
use rpodder_feed::MediaFetcher;

use super::copies;
use super::copy_queue::CopyQueue;
use super::pipeline::{Downloaded, PipelineError, download_and_fingerprint};
use super::thread::AnalysisThread;
use super::{
    AnalysisSettings, FINGERPRINT_UNUSED_DAYS, MATCH_LOCK, MAX_FINGERPRINTS_PER_PODCAST, budget,
    from_feed, metrics, podcast_is_private,
};

const P: AlgoParams = AlgoParams::V1;
const LEASE_MINUTES: i64 = 45;
const RENEW_EVERY: Duration = Duration::from_secs(10 * 60);
const IDLE_POLL: Duration = Duration::from_secs(60);
/// A retryable failure gets this many attempts in all.
const MAX_ATTEMPTS: i32 = 3;
const RETRY_BASE_MINUTES: i64 = 10;
const CONFLICT_RETRY_MINUTES: i64 = 1;
/// A recomputed segment keeps the id of one with the same kind and both
/// edges this close.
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
    pub(super) s: Arc<AnalysisSettings>,
    pub(super) fetcher: MediaFetcher,
    pub(super) thread: AnalysisThread,
    start_at: tokio::time::Instant,
    copies: Arc<CopyQueue>,
}

impl Worker {
    pub fn new(
        db: Arc<Db>,
        s: Arc<AnalysisSettings>,
        fetcher: MediaFetcher,
        thread: AnalysisThread,
        start_at: tokio::time::Instant,
        copies: Arc<CopyQueue>,
    ) -> Self {
        Self {
            db,
            s,
            fetcher,
            thread,
            start_at,
            copies,
        }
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
        let max_priority = self.max_priority(today).await?;
        // Jobs charged to a user over their daily cap wait for the next day.
        let excluded = self
            .s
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
    async fn max_priority(&self, today: NaiveDate) -> Result<i16, AppError> {
        let before_start = tokio::time::Instant::now() < self.start_at;
        let capped = match self.s.daily_cap_bytes {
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
        let downloaded = download_and_fingerprint(
            &self.fetcher,
            &self.thread,
            &target.url,
            target.mime.as_deref(),
            &self.s,
        )
        .await;
        self.account(&downloaded, Some(job.origin), job.requested_by, clock)
            .await?;
        let Downloaded {
            result,
            content_length,
            etag,
            ..
        } = downloaded;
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
        let meta = DownloadMeta {
            content_length,
            etag,
        };
        let outcome = match self.analyse(job, &target, own, meta, clock).await {
            Ok(Some(duration_ms)) => done(duration_ms),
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
        let Some((fp_id, private)) = self
            .store_and_link(job, target, &own, &postings, &pairs, meta, clock)
            .await?
        else {
            return Ok(None);
        };
        // The new fingerprint may change what a failed copy request would see.
        self.copies.forget(target.episode_id);
        let affected = self
            .affected_after_prune(target, fp_id, private, &peers, &pairs, clock)
            .await?;
        self.recompute(&affected, clock).await?;
        Ok(Some(own.duration_ms))
    }

    /// Store the new fingerprint with its postings and matches. Returns its
    /// id and privacy, or `None` when the job is no longer current.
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
    ) -> Result<Option<(i64, bool)>, AppError> {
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
        let Some(fp_id) = stored else {
            return Ok(None);
        };
        let matches = match_rows(fp_id, pairs);
        with_repo!(db, |repo| {
            AnalysisRepo::replace_matches(&repo, fp_id, &matches).await
        })?;
        Ok(Some((fp_id, private)))
    }

    /// Prune the podcast (the newest `keep` stay, then the most recently
    /// used up to [`MAX_FINGERPRINTS_PER_PODCAST`]; unused for
    /// [`FINGERPRINT_UNUSED_DAYS`] goes) and return the fingerprints whose
    /// segments must be recomputed: the new one, its same-podcast `peers`, the
    /// cross-matched ones (unless the new one is private) and the partners of
    /// the pruned ones, minus the pruned ones.
    async fn affected_after_prune(
        &self,
        target: &Target,
        fp_id: i64,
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
                self.s.keep,
                MAX_FINGERPRINTS_PER_PODCAST,
                unused_before,
            )
            .await
        })?;
        let mut affected: BTreeSet<i64> = peers.iter().copied().collect();
        affected.insert(fp_id);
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
        let keep = self.s.keep;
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
        let keep = self.s.keep;
        let mut jobs = Vec::new();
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
        self.derive_and_write(jobs, clock).await
    }

    /// [`Self::recompute`] for tests, with the current time.
    #[cfg(test)]
    pub(crate) async fn recompute_for_tests(&self, affected: &BTreeSet<i64>) -> anyhow::Result<()> {
        let clock = Clock {
            base: Utc::now(),
            started: Instant::now(),
        };
        self.recompute(affected, &clock).await.map_err(|e| match e {
            StepError::Db(e) => anyhow::anyhow!(e),
            StepError::Panic(msg) => anyhow::anyhow!(msg),
        })
    }

    async fn derive_and_write(&self, jobs: Vec<DeriveJob>, clock: &Clock) -> Result<(), StepError> {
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
        let now = clock.now();
        for (episode_id, segments) in derived {
            self.write_segments(episode_id, &segments, now).await?;
        }
        Ok(())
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
/// with the same kind and both edges within [`SAME_EDGE_MS`] (X10).
fn stable_segments(
    episode_id: Uuid,
    derived: &[DerivedSegment],
    existing: &[EpisodeSegment],
    now: DateTime<Utc>,
) -> Vec<EpisodeSegment> {
    let mut used = HashSet::new();
    derived
        .iter()
        .map(|d| {
            let kind = segment_kind(d.kind);
            let same = existing.iter().find(|e| {
                !used.contains(&e.id)
                    && e.kind == kind
                    && (e.start_ms - d.start_ms).abs() <= SAME_EDGE_MS
                    && (e.end_ms - d.end_ms).abs() <= SAME_EDGE_MS
            });
            if let Some(e) = same {
                used.insert(e.id);
            }
            EpisodeSegment {
                id: same.map_or_else(Uuid::now_v7, |e| e.id),
                episode_id,
                start_ms: d.start_ms,
                end_ms: d.end_ms,
                kind,
                confidence: d.confidence,
                algo_version: ALGO_VERSION,
                created_at: same.map_or(now, |e| e.created_at),
            }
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
        // Same edges, other kind: a new segment.
        assert_ne!(new[1].id, old[1].id);
        assert_eq!(new[1].created_at, now);
        // An edge moved by more than a second: a new segment.
        assert_ne!(new[2].id, old[1].id);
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
            other_fp: 2,
            other_episode,
            other_podcast,
            other_private: false,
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
            other_fp: 2,
            other_episode: Uuid::now_v7(),
            other_podcast,
            other_private,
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
