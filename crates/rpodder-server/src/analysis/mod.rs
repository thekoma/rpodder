//! Recurring-segment detection (docs/specs/skip-segments-phase1.md): settings,
//! wake signals, the job scheduler and, with the `audio-analysis` feature, the
//! workers that download, fingerprint and match episodes.
//!
//! Logs from this module carry ids and reason codes only, never feed or
//! enclosure URLs (they can hold tokens of paid feeds).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::privacy::is_likely_private_url;
use rpodder_core::types::{Episode, Podcast, is_analysable};
use rpodder_db::Db;

use crate::config::AppConfig;

/// `with_repo!(db, |repo| body)`: run `body` with the repo of `db` (a `&Db`).
macro_rules! with_repo {
    ($db:expr, |$repo:ident| $body:expr) => {
        match $db {
            rpodder_db::Db::Postgres(pool) => {
                let $repo = rpodder_db::postgres::PgRepo::new(pool.clone());
                $body
            }
            rpodder_db::Db::Sqlite(pool) => {
                let $repo = rpodder_db::sqlite::SqliteRepo::new(pool.clone());
                $body
            }
        }
    };
}

pub mod budget;
pub mod copy_queue;
pub mod limiter;
pub mod metrics;
pub mod scheduler;

#[cfg(feature = "audio-analysis")]
mod copies;
pub mod pipeline;
#[cfg(feature = "audio-analysis")]
pub mod thread;
#[cfg(feature = "audio-analysis")]
pub mod worker;

/// Analysis settings, clamped from [`AppConfig`]. The server reads them
/// through [`crate::settings::LiveSettings`], which applies admin overrides
/// first.
#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub struct AnalysisSettings {
    /// Concurrent downloads and decodes (1..=8).
    pub workers: usize,
    /// Newest analysable episodes queued when a podcast enters analysis.
    pub backfill: i64,
    /// Newest fingerprints always kept per podcast, and how many neighbours
    /// each episode is compared with (at least 3).
    pub keep: i64,
    /// Daily download cap; `None` = no cap.
    pub daily_cap_bytes: Option<i64>,
    /// Daily download cap per user, for analyses that user requested; `None`
    /// = no cap.
    pub user_cap_bytes: Option<i64>,
    /// Per-transfer rate limit in bytes per second; `None` = no limit.
    pub max_rate_bytes: Option<u64>,
    /// Downloads above this size are aborted.
    pub max_episode_bytes: u64,
    /// Background work starts 10 s plus a random delay up to this.
    pub start_delay_max: Duration,
}

/// Fingerprints kept per podcast at most: the newest `keep`, plus the most
/// recently used of the older ones.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub const MAX_FINGERPRINTS_PER_PODCAST: i64 = 200;
/// A fingerprint outside the newest `keep` unused for this long is removed.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub const FINGERPRINT_UNUSED_DAYS: i64 = 20;
/// The most queued requested jobs one user may have.
pub const REQUEST_QUEUE_MAX: i64 = 20;

const MAX_WORKERS: usize = 8;
/// The learning gate needs 3 analysed episodes, so fewer are never kept.
const MIN_KEEP: u32 = 3;
const MIB: u64 = 1024 * 1024;

/// A daily cap in MB as bytes; 0 or a negative value (the default -1) means no cap.
fn cap_bytes(mb: i64) -> Option<i64> {
    (mb > 0).then(|| mb.saturating_mul(1024 * 1024))
}

impl From<&AppConfig> for AnalysisSettings {
    fn from(cfg: &AppConfig) -> Self {
        Self {
            workers: cfg.analysis_workers.clamp(1, MAX_WORKERS),
            backfill: i64::from(cfg.analysis_backfill_episodes),
            keep: i64::from(cfg.analysis_episodes_per_podcast.max(MIN_KEEP)),
            daily_cap_bytes: cap_bytes(cfg.analysis_daily_mb),
            user_cap_bytes: cap_bytes(cfg.analysis_user_daily_mb),
            max_rate_bytes: (cfg.analysis_max_rate_kb > 0)
                .then(|| cfg.analysis_max_rate_kb.saturating_mul(1024)),
            max_episode_bytes: cfg.analysis_max_episode_mb.max(1).saturating_mul(MIB),
            start_delay_max: Duration::from_secs(
                cfg.analysis_start_delay_max_minutes.saturating_mul(60),
            ),
        }
    }
}

/// Whether audio analysis runs on this instance: the Cargo feature is built
/// in and `RPODDER_AUDIO_ANALYSIS_ENABLED` is not false.
pub fn enabled(cfg: &AppConfig) -> bool {
    cfg!(feature = "audio-analysis") && cfg.audio_analysis_enabled
}

/// Fired by [`notify_podcast_updated`], awaited only by the scheduler.
static SCHEDULER_WAKE: Notify = Notify::const_new();
/// Fired by [`notify_work`], awaited only by the workers.
static WORK_WAKE: Notify = Notify::const_new();
/// Podcasts waiting for the scheduler (bounded by the number of podcasts).
static PENDING: LazyLock<Mutex<HashSet<Uuid>>> = LazyLock::new(Default::default);
/// Set once the scheduler runs; until then podcast updates are not recorded.
static SCHEDULER_RUNNING: AtomicBool = AtomicBool::new(false);

/// Serialises fingerprint store / match / prune / recompute across workers
/// and the admin purge (one process).
pub static MATCH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn pending() -> MutexGuard<'static, HashSet<Uuid>> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A feed read found new episodes of `podcast_id`: let the scheduler queue
/// them. A no-op while the scheduler is not running.
pub fn notify_podcast_updated(podcast_id: Uuid) {
    if !SCHEDULER_RUNNING.load(Ordering::SeqCst) {
        return;
    }
    pending().insert(podcast_id);
    SCHEDULER_WAKE.notify_one();
}

/// Jobs were queued or re-queued: wake idle workers.
pub fn notify_work() {
    WORK_WAKE.notify_waiters();
}

/// Whether any address of the podcast looks like a tokenized (paid) feed.
/// Its fingerprints never count as evidence for other podcasts, and its
/// segments are shown only to its subscribers.
pub async fn podcast_is_private(db: &Db, podcast_id: Uuid) -> Result<bool, AppError> {
    let urls = podcast_urls_ordered(db, podcast_id).await?;
    Ok(urls.iter().any(|url| is_likely_private_url(url)))
}

/// Whether the podcast's primary address (the one it was created with) looks
/// private. A provider sync adopts episodes only from such podcasts: a
/// tokenized alias added to a public podcast does not make its episodes
/// adoptable (docs/specs/provider-plugins.md, "Episodes that belong to another
/// podcast").
pub(crate) async fn primary_url_is_private(db: &Db, podcast_id: Uuid) -> Result<bool, AppError> {
    let urls = podcast_urls_ordered(db, podcast_id).await?;
    Ok(urls.first().is_some_and(|url| is_likely_private_url(url)))
}

/// Every address of the podcast, the primary one (lowest `order`) first.
async fn podcast_urls_ordered(db: &Db, podcast_id: Uuid) -> Result<Vec<String>, AppError> {
    let urls: Vec<(String,)> = match db {
        Db::Postgres(pool) => {
            sqlx::query_as("SELECT url FROM podcast_urls WHERE podcast_id = $1 ORDER BY \"order\"")
                .bind(podcast_id)
                .fetch_all(pool)
                .await
        }
        Db::Sqlite(pool) => {
            sqlx::query_as("SELECT url FROM podcast_urls WHERE podcast_id = ? ORDER BY \"order\"")
                .bind(podcast_id.to_string())
                .fetch_all(pool)
                .await
        }
    }
    .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(urls.into_iter().map(|(url,)| url).collect())
}

/// Whether a request about `podcast_id` concerns a private feed: the URL the
/// client sent looks private, or any stored address of the podcast does (a
/// clean alias must not reveal what the tokenized feed hides).
pub async fn feed_is_private(
    db: &Db,
    request_url: &str,
    podcast_id: Uuid,
) -> Result<bool, AppError> {
    if is_likely_private_url(request_url) {
        return Ok(true);
    }
    podcast_is_private(db, podcast_id).await
}

/// Whether the episode came from a read of its podcast's feed: the feed was
/// read at least once, and the episode has a field a feed read sets (media
/// type, guid, release date). Episodes created by episode-action uploads carry
/// a URL the client chose and none of those fields; analysing them would let
/// any user make the server download any public URL.
///
/// `AnalysisRepo::episode_candidates` applies the episode half in SQL
/// (`FROM_FEED_SQL` in `crates/rpodder-db/src/lib.rs`): change both together.
/// The podcast half is enforced there by `scheduler::ensure_jobs_for_podcast`,
/// which returns early while `last_update` is None, and re-checked here by the
/// worker.
pub fn from_feed(podcast: &Podcast, episode: &Episode) -> bool {
    podcast.last_update.is_some()
        && (episode.mimetype.is_some() || episode.guid.is_some() || episode.released.is_some())
}

/// Whether the episode can be analysed: it came from a feed read and its
/// primary URL (no fallback) is audio.
pub fn episode_analysable(podcast: &Podcast, episode: &Episode, primary: Option<&str>) -> bool {
    primary.is_some()
        && from_feed(podcast, episode)
        && is_analysable(episode.mimetype.as_deref(), primary)
}

/// When jobs held by a daily cap resume: the next 00:00 UTC after `today`,
/// in RFC 3339.
pub fn resumes_at(today: chrono::NaiveDate) -> String {
    today
        .succ_opt()
        .unwrap_or(today)
        .and_time(chrono::NaiveTime::MIN)
        .and_utc()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Take the podcasts waiting for the scheduler.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
fn take_pending() -> Vec<Uuid> {
    pending().drain().collect()
}

/// Start the scheduler and the workers. They read `live` at each pass, claim
/// and download, so admin changes apply without a restart; the worker count
/// and the start delay are configuration-only and read once here. With the
/// episode `cache`, workers read ready entries instead of downloading and
/// add the files they download.
#[cfg(feature = "audio-analysis")]
pub async fn start(
    db: std::sync::Arc<rpodder_db::Db>,
    live: std::sync::Arc<crate::settings::LiveSettings>,
    cache: Option<std::sync::Arc<crate::cache::EpisodeCache>>,
    copies: std::sync::Arc<copy_queue::CopyQueue>,
) -> anyhow::Result<()> {
    use rpodder_core::repo::AnalysisRepo;

    let settings = live.analysis();
    let now = chrono::Utc::now();
    let reset = with_repo!(&*db, |repo| AnalysisRepo::reset_running(&repo, now).await)?;
    let outdated = with_repo!(&*db, |repo| {
        AnalysisRepo::requeue_outdated(&repo, rpodder_audio::time::ALGO_VERSION, now).await
    })?;

    let delay = Duration::from_secs(10) + random_delay(settings.start_delay_max);
    let start_at = tokio::time::Instant::now() + delay;

    SCHEDULER_RUNNING.store(true, Ordering::SeqCst);
    tokio::spawn(scheduler::run(db.clone(), live.clone(), start_at));

    for n in 0..settings.workers {
        let thread = thread::AnalysisThread::spawn(&format!("rpodder-analysis-{n}"))?;
        let fetcher = rpodder_feed::MediaFetcher::new(&rpodder_feed::analysis_user_agent());
        let worker = worker::Worker::new(
            db.clone(),
            live.clone(),
            fetcher,
            thread,
            start_at,
            copies.clone(),
        )
        .with_cache(cache.clone());
        tokio::spawn(worker.run());
    }

    tracing::info!(
        workers = settings.workers,
        backfill = settings.backfill,
        keep = settings.keep,
        daily_cap_bytes = settings.daily_cap_bytes,
        user_cap_bytes = settings.user_cap_bytes,
        max_rate_bytes = settings.max_rate_bytes,
        max_episode_bytes = settings.max_episode_bytes,
        start_in_secs = delay.as_secs(),
        reset_jobs = reset,
        outdated_jobs = outdated,
        "audio analysis started"
    );
    Ok(())
}

/// Re-derive segments from the stored matches, without downloading anything:
/// for `podcast`, or every podcast with fingerprints when `None` (subscribed
/// or not: a public feed's segments are served to anyone). Each podcast is
/// one batch with all its fingerprints, so peers learn from each other in the
/// same pass (the learned pre-roll). Returns the podcasts that had
/// fingerprints and the fingerprints recomputed.
///
/// The `rpodder analysis recompute` CLI runs it as a separate process.
/// [`MATCH_LOCK`] only covers one process, so if the server analyses an
/// episode meanwhile, this run can write a neighbour's segments from the
/// matches it read before, and that neighbour stays stale until it is
/// recomputed again. Run it while analysis is idle, or run it again
/// afterwards. Each episode's segments are still written in one transaction.
#[cfg(feature = "audio-analysis")]
pub async fn recompute_scope(
    db: std::sync::Arc<rpodder_db::Db>,
    settings: std::sync::Arc<crate::settings::LiveSettings>,
    podcast: Option<Uuid>,
) -> anyhow::Result<(usize, usize)> {
    use rpodder_core::repo::AnalysisRepo;
    use std::collections::BTreeSet;

    let podcasts: Vec<Uuid> = match podcast {
        Some(id) => vec![id],
        None => with_repo!(&*db, |repo| AnalysisRepo::fingerprinted_podcasts(&repo)
            .await)?,
    };
    // Built as the server builds its workers; nothing is fetched.
    let worker = worker::Worker::new(
        db.clone(),
        settings,
        rpodder_feed::MediaFetcher::new(&rpodder_feed::analysis_user_agent()),
        thread::AnalysisThread::spawn("rpodder-recompute")?,
        tokio::time::Instant::now(),
        std::sync::Arc::new(copy_queue::CopyQueue::default()),
    );
    let (mut recomputed, mut fingerprints) = (0, 0);
    for podcast_id in podcasts {
        let ids: BTreeSet<i64> = with_repo!(&*db, |repo| {
            AnalysisRepo::fingerprints_for_podcast(&repo, podcast_id).await
        })?
        .into_iter()
        .map(|m| m.id)
        .collect();
        if ids.is_empty() {
            continue;
        }
        worker.recompute_now(&ids).await?;
        recomputed += 1;
        fingerprints += ids.len();
    }
    Ok((recomputed, fingerprints))
}

/// A random delay in `0..=max`, at one-second resolution.
#[cfg(feature = "audio-analysis")]
fn random_delay(max: Duration) -> Duration {
    use rand::RngExt;
    let secs = max.as_secs();
    if secs == 0 {
        return Duration::ZERO;
    }
    Duration::from_secs(rand::rng().random_range(0..=secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: serde_json::Value) -> AppConfig {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn settings_are_clamped() {
        let s = AnalysisSettings::from(&config(serde_json::json!({
            "analysis_workers": 50,
            "analysis_episodes_per_podcast": 1,
            "analysis_daily_mb": 0,
            "analysis_max_rate_kb": 0,
            "analysis_max_episode_mb": 0,
        })));
        assert_eq!(s.workers, MAX_WORKERS);
        assert_eq!(s.keep, 3);
        assert_eq!(s.daily_cap_bytes, None);
        assert_eq!(s.max_rate_bytes, None);
        assert_eq!(s.max_episode_bytes, MIB);
        assert_eq!(
            AnalysisSettings::from(&config(serde_json::json!({"analysis_user_daily_mb": 0})))
                .user_cap_bytes,
            None
        );

        let d = AnalysisSettings::from(&config(serde_json::json!({})));
        assert_eq!(d.workers, 1);
        assert_eq!(d.backfill, 10);
        assert_eq!(d.keep, 20);
        // No daily caps unless configured (-1 by default).
        assert_eq!(d.daily_cap_bytes, None);
        assert_eq!(d.user_cap_bytes, None);
        let capped = AnalysisSettings::from(&config(serde_json::json!({
            "analysis_daily_mb": 2048,
            "analysis_user_daily_mb": -1,
        })));
        assert_eq!(capped.daily_cap_bytes, Some(2048 * 1024 * 1024));
        assert_eq!(capped.user_cap_bytes, None);
        assert_eq!(d.max_rate_bytes, Some(2048 * 1024));
        assert_eq!(d.max_episode_bytes, 512 * MIB);
        assert_eq!(d.start_delay_max, Duration::from_secs(3600));
    }

    #[test]
    fn resumes_at_next_utc_midnight() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(resumes_at(day), "2027-01-01T00:00:00Z");
    }
}
