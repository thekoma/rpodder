//! Which episodes get analysed: the backfill when a podcast enters analysis,
//! new episodes afterwards, and a bounded top-up when the backfill failed.

use chrono::{DateTime, Utc};
use tracing::warn;
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{AnalysisRepo, PodcastRepo, SegmentRepo};
use rpodder_core::types::{
    EpisodeCandidate, JobOrigin, PRIORITY_BACKFILL, PRIORITY_NEW, Podcast, is_analysable,
};
use rpodder_db::Db;

use super::{AnalysisSettings, notify_work};

type Result<T> = std::result::Result<T, AppError>;

/// Analysed episodes a podcast needs before segments are derived.
pub const LEARNING_EPISODES: i64 = 3;

fn analysable(c: &&EpisodeCandidate) -> bool {
    is_analysable(c.mimetype.as_deref(), c.url.as_deref())
}

/// Queue the analysis jobs `podcast_id` needs now; returns how many were
/// inserted. Nothing happens for a podcast nobody subscribes to, or whose
/// feed was never read (a first read may still be inserting episodes).
pub async fn ensure_jobs_for_podcast(
    db: &Db,
    s: &AnalysisSettings,
    podcast_id: Uuid,
    now: DateTime<Utc>,
) -> Result<u64> {
    let Some(podcast) = with_repo!(db, |repo| PodcastRepo::find_by_id(&repo, podcast_id).await)?
    else {
        return Ok(0);
    };
    if podcast.subscribers == 0 || podcast.last_update.is_none() {
        return Ok(0);
    }
    let started = with_repo!(db, |repo| {
        AnalysisRepo::analysis_started_at(&repo, podcast_id).await
    })?;
    let mut inserted = match started {
        None => backfill(db, s, &podcast, now).await?,
        Some(since) => queue_new(db, s, &podcast, since, now).await?,
    };
    inserted += top_up(db, s, &podcast, now).await?;
    if inserted > 0 {
        notify_work();
    }
    Ok(inserted)
}

/// Enqueue `candidates` with `priority`, `sort_rank` and `origin`, charged to
/// nobody.
async fn enqueue_all<'a>(
    db: &Db,
    podcast_id: Uuid,
    candidates: impl Iterator<Item = &'a EpisodeCandidate>,
    (priority, sort_rank): (i16, i64),
    origin: JobOrigin,
    now: DateTime<Utc>,
) -> Result<u64> {
    let mut inserted = 0;
    for c in candidates {
        let new = with_repo!(db, |repo| {
            AnalysisRepo::enqueue(
                &repo, c.id, podcast_id, priority, sort_rank, origin, None, now,
            )
            .await
        })?;
        inserted += u64::from(new);
    }
    Ok(inserted)
}

/// First visit: queue the newest `backfill` analysable episodes and mark the
/// podcast as started, so later reads queue only episodes created after now.
async fn backfill(
    db: &Db,
    s: &AnalysisSettings,
    podcast: &Podcast,
    now: DateTime<Utc>,
) -> Result<u64> {
    let window = s.backfill.saturating_mul(4);
    let candidates = with_repo!(db, |repo| {
        AnalysisRepo::episode_candidates(&repo, podcast.id, None, false, window).await
    })?;
    let take = usize::try_from(s.backfill).unwrap_or(0);
    let chosen = candidates.iter().filter(analysable).take(take);
    let inserted = enqueue_all(
        db,
        podcast.id,
        chosen,
        (PRIORITY_BACKFILL, podcast.subscribers),
        JobOrigin::Backfill,
        now,
    )
    .await?;
    with_repo!(db, |repo| {
        AnalysisRepo::mark_analysis_started(&repo, podcast.id, now).await
    })?;
    Ok(inserted)
}

/// Later visits: episodes created since the podcast entered analysis.
async fn queue_new(
    db: &Db,
    s: &AnalysisSettings,
    podcast: &Podcast,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<u64> {
    let candidates = with_repo!(db, |repo| {
        AnalysisRepo::episode_candidates(&repo, podcast.id, Some(since), true, s.keep).await
    })?;
    enqueue_all(
        db,
        podcast.id,
        candidates.iter().filter(analysable),
        (PRIORITY_NEW, 0),
        JobOrigin::New,
        now,
    )
    .await
}

/// A podcast with fewer than 3 analysed episodes and nothing in the queue
/// (its backfill partly failed) gets up to the missing number of jobs from
/// its newest `backfill + 3` episodes without a job: at most 3 extra
/// downloads per podcast, ever, so it doesn't stay in "learning".
async fn top_up(
    db: &Db,
    s: &AnalysisSettings,
    podcast: &Podcast,
    now: DateTime<Utc>,
) -> Result<u64> {
    let analysed = with_repo!(db, |repo| SegmentRepo::analysed_count(&repo, podcast.id)
        .await)?;
    if analysed >= LEARNING_EPISODES {
        return Ok(0);
    }
    let waiting = with_repo!(db, |repo| {
        AnalysisRepo::queued_or_running_for_podcast(&repo, podcast.id).await
    })?;
    if waiting > 0 {
        return Ok(0);
    }
    let window = s.backfill.saturating_add(LEARNING_EPISODES);
    let candidates = with_repo!(db, |repo| {
        AnalysisRepo::episode_candidates(&repo, podcast.id, None, true, window).await
    })?;
    let missing = usize::try_from(LEARNING_EPISODES - analysed).unwrap_or(0);
    enqueue_all(
        db,
        podcast.id,
        candidates.iter().filter(analysable).take(missing),
        (PRIORITY_BACKFILL, podcast.subscribers),
        JobOrigin::Backfill,
        now,
    )
    .await
}

/// Drop the queue of podcasts nobody subscribes to any more (a resubscribed
/// podcast starts afresh), ensure the jobs of every subscribed podcast, then
/// remove old fingerprints nobody used for a while.
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub async fn full_pass(db: &Db, s: &AnalysisSettings, now: DateTime<Utc>) -> Result<()> {
    with_repo!(db, |repo| AnalysisRepo::drop_queued_for_unsubscribed(&repo)
        .await)?;
    let podcasts = with_repo!(db, |repo| AnalysisRepo::subscribed_podcasts(&repo).await)?;
    for (podcast_id, _) in podcasts {
        if let Err(e) = ensure_jobs_for_podcast(db, s, podcast_id, now).await {
            warn!(%podcast_id, error = %e, "analysis scheduling failed");
        }
    }
    #[cfg(feature = "audio-analysis")]
    if let Err(e) = cleanup_fingerprints(db, s, now).await {
        warn!(error = %e, "fingerprint cleanup failed");
    }
    Ok(())
}

/// Prune every podcast: the newest `keep` fingerprints stay, then the most
/// recently used up to [`MAX_FINGERPRINTS_PER_PODCAST`]; one outside the
/// newest `keep` unused for [`FINGERPRINT_UNUSED_DAYS`] goes. Partners are not
/// recomputed: their segments stay as last derived until a neighbour is
/// analysed.
#[cfg(feature = "audio-analysis")]
async fn cleanup_fingerprints(db: &Db, s: &AnalysisSettings, now: DateTime<Utc>) -> Result<()> {
    let _guard = super::MATCH_LOCK.lock().await;
    let unused_before = now - chrono::Duration::days(super::FINGERPRINT_UNUSED_DAYS);
    let (deleted, _) = with_repo!(db, |repo| {
        AnalysisRepo::prune_fingerprints(
            &repo,
            None,
            s.keep,
            super::MAX_FINGERPRINTS_PER_PODCAST,
            unused_before,
        )
        .await
    })?;
    if !deleted.is_empty() {
        tracing::info!(deleted = deleted.len(), "old fingerprints removed");
    }
    Ok(())
}

/// How often the scheduler re-checks every subscribed podcast.
#[cfg(feature = "audio-analysis")]
const FULL_PASS_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The scheduler loop: a full pass at `start_at`, then the podcasts feed
/// reads report, and another full pass every 30 minutes. Each pass reads the
/// settings in effect. Errors are logged and never stop the loop.
#[cfg(feature = "audio-analysis")]
pub async fn run(
    db: std::sync::Arc<Db>,
    live: std::sync::Arc<crate::settings::LiveSettings>,
    start_at: tokio::time::Instant,
) {
    tokio::time::sleep_until(start_at).await;
    if let Err(e) = full_pass(&db, &live.analysis(), Utc::now()).await {
        warn!(error = %e, "analysis full pass failed");
    }
    let mut last_full = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = super::SCHEDULER_WAKE.notified() => {}
            _ = tokio::time::sleep(FULL_PASS_INTERVAL) => {}
        }
        let s = live.analysis();
        for podcast_id in super::take_pending() {
            if let Err(e) = ensure_jobs_for_podcast(&db, &s, podcast_id, Utc::now()).await {
                warn!(%podcast_id, error = %e, "analysis scheduling failed");
            }
        }
        if last_full.elapsed() >= FULL_PASS_INTERVAL {
            if let Err(e) = full_pass(&db, &s, Utc::now()).await {
                warn!(error = %e, "analysis full pass failed");
            }
            last_full = tokio::time::Instant::now();
        }
    }
}
