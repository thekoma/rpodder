//! `GET /api/2/me/segments`: the recurring segments (intro, outro, ads) found
//! in an episode by audio analysis, and the state of its analysis.

use std::collections::HashMap;

use axum::{
    Extension, Json,
    extract::{Query, State},
    http::StatusCode,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, EpisodeRepo, PodcastRepo, SegmentRepo, SubscriptionRepo};
use rpodder_core::types::{
    AnalysisJob, Episode, EpisodeSegment, JobStatus, PRIORITY_LOW, PRIORITY_PLAYING, Podcast,
    SegmentKind, is_analysable,
};
use rpodder_core::url::normalize_url;

use crate::analysis::{self, AnalysisSettings, limiter, scheduler};
use crate::middleware::auth::AuthUser;
use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

macro_rules! with_repo {
    ($state:expr, |$repo:ident| $body:expr) => {
        match &*$state.db {
            Db::Postgres(pool) => {
                let $repo = PgRepo::new(pool.clone());
                $body
            }
            Db::Sqlite(pool) => {
                let $repo = SqliteRepo::new(pool.clone());
                $body
            }
        }
    };
}

fn internal<E>(_: E) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

#[derive(Deserialize)]
pub struct SegmentsQuery {
    pub podcast: String,
    pub episode: String,
}

#[derive(Serialize)]
pub struct SegmentView {
    pub id: Uuid,
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: SegmentKind,
    pub confidence: f32,
    /// The caller reported it as wrongly marked.
    pub reported_by_me: bool,
    /// Reported by 2 users or by an admin: skipped for nobody.
    pub suppressed: bool,
}

#[derive(Serialize)]
pub struct SegmentsResponse {
    pub status: &'static str,
    pub reason: Option<String>,
    pub analysed_duration_ms: Option<i64>,
    pub algo_version: Option<i16>,
    pub segments: Vec<SegmentView>,
}

impl SegmentsResponse {
    fn disabled() -> Self {
        Self {
            status: "disabled",
            reason: None,
            analysed_duration_ms: None,
            algo_version: None,
            segments: Vec::new(),
        }
    }
}

/// Where an episode's analysis stands, as the API reports it.
struct Status {
    status: &'static str,
    reason: Option<String>,
}

impl Status {
    fn new(status: &'static str, reason: Option<&str>) -> Self {
        Self {
            status,
            reason: reason.map(str::to_string),
        }
    }
}

/// GET /api/2/me/segments?podcast=<feed url>&episode=<episode url>
pub async fn me_segments(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<SegmentsQuery>,
) -> Result<Json<SegmentsResponse>, StatusCode> {
    if !analysis::enabled(&state.config) {
        return Ok(Json(SegmentsResponse::disabled()));
    }
    let user_id = auth_user.0.id;
    let (podcast, episode) = find_episode(&state, user_id, &params).await?;
    start_backfill(&state, &podcast).await?;

    let job = with_repo!(state, |repo| {
        AnalysisRepo::job_for_episode(&repo, episode.id).await
    })
    .map_err(internal)?;
    let segments = with_repo!(state, |repo| {
        SegmentRepo::list_for_episode(&repo, episode.id).await
    })
    .map_err(internal)?;
    let states = report_states(&state, episode.id, user_id, &segments).await?;
    let status = match &job {
        None => {
            let analysable = episode_is_analysable(&state, &episode, &params.episode).await?;
            status_without_job(&state, user_id, &podcast, &episode, analysable).await?
        }
        Some(job) => status_of_job(&state, user_id, job).await?,
    };

    Ok(Json(SegmentsResponse {
        status: status.status,
        reason: status.reason,
        analysed_duration_ms: job.and_then(|j| j.analysed_duration_ms),
        algo_version: segments.first().map(|s| s.algo_version),
        segments: segments
            .into_iter()
            .map(|s| {
                let (reported_by_me, suppressed) = states.get(&s.id).copied().unwrap_or_default();
                SegmentView {
                    id: s.id,
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    kind: s.kind,
                    confidence: s.confidence,
                    reported_by_me,
                    suppressed,
                }
            })
            .collect(),
    }))
}

/// (reported_by_me, suppressed) of each segment, in one query (none when
/// there are no segments).
pub(crate) async fn report_states(
    state: &AppState,
    episode_id: Uuid,
    user_id: Uuid,
    segments: &[EpisodeSegment],
) -> Result<HashMap<Uuid, (bool, bool)>, StatusCode> {
    if segments.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = with_repo!(state, |repo| {
        SegmentRepo::report_states(&repo, episode_id, user_id).await
    })
    .map_err(internal)?;
    Ok(rows
        .into_iter()
        .map(|(id, mine, suppressed)| (id, (mine, suppressed)))
        .collect())
}

/// The podcast and episode the request names. Unknown ones are 404, and so
/// is a private feed (by any of its addresses) the user doesn't subscribe to.
async fn find_episode(
    state: &AppState,
    user_id: Uuid,
    params: &SegmentsQuery,
) -> Result<(Podcast, Episode), StatusCode> {
    let podcast_url = normalize_url(&params.podcast);
    let episode_url = normalize_url(&params.episode);
    let podcast = with_repo!(state, |repo| {
        PodcastRepo::find_by_url(&repo, &podcast_url).await
    })
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let episode = with_repo!(state, |repo| {
        EpisodeRepo::find_by_url(&repo, podcast.id, &episode_url).await
    })
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let private = analysis::feed_is_private(&state.db, &params.podcast, podcast.id)
        .await
        .map_err(internal)?;
    if private {
        let subscribed = with_repo!(state, |repo| {
            SubscriptionRepo::is_subscribed(&repo, user_id, podcast.id).await
        })
        .map_err(internal)?;
        if !subscribed {
            return Err(StatusCode::NOT_FOUND);
        }
    }
    Ok((podcast, episode))
}

/// Whether the episode's primary URL (what the worker downloads) can be
/// analysed.
async fn episode_is_analysable(
    state: &AppState,
    episode: &Episode,
    requested_url: &str,
) -> Result<bool, StatusCode> {
    let primary = with_repo!(state, |repo| {
        EpisodeRepo::primary_urls(&repo, &[episode.id]).await
    })
    .map_err(internal)?
    .remove(&episode.id)
    .unwrap_or_else(|| normalize_url(requested_url));
    Ok(is_analysable(episode.mimetype.as_deref(), Some(&primary)))
}

/// A subscribed podcast seen for the first time gets its backfill queued.
async fn start_backfill(state: &AppState, podcast: &Podcast) -> Result<(), StatusCode> {
    // Nothing is analysed before the feed was read.
    if podcast.subscribers == 0 || podcast.last_update.is_none() {
        return Ok(());
    }
    let started = with_repo!(state, |repo| {
        AnalysisRepo::analysis_started_at(&repo, podcast.id).await
    })
    .map_err(internal)?;
    if started.is_some() {
        return Ok(());
    }
    let settings = AnalysisSettings::from(&*state.config);
    if let Err(e) =
        scheduler::ensure_jobs_for_podcast(&state.db, &settings, podcast.id, Utc::now()).await
    {
        tracing::warn!(podcast_id = %podcast.id, error = %e, "analysis backfill failed");
    }
    Ok(())
}

/// No job yet: unless the episode can't be analysed (podcast not subscribed,
/// episode not from a feed read, not audio), queue one at priority 1 (the
/// user is playing it), or at priority 4 once the user's hourly promotions
/// are used up.
async fn status_without_job(
    state: &AppState,
    user_id: Uuid,
    podcast: &Podcast,
    episode: &Episode,
    analysable: bool,
) -> Result<Status, StatusCode> {
    if podcast.subscribers == 0 {
        return Ok(Status::new("unsupported", Some("not_subscribed")));
    }
    if !analysis::from_feed(podcast, episode) {
        return Ok(Status::new("unsupported", Some("not_in_feed")));
    }
    if !analysable {
        return Ok(Status::new("unsupported", Some("not_audio")));
    }
    let priority = if limiter::try_take(user_id, std::time::Instant::now()) {
        PRIORITY_PLAYING
    } else {
        PRIORITY_LOW
    };
    with_repo!(state, |repo| {
        AnalysisRepo::enqueue(&repo, episode.id, podcast.id, priority, 0, Utc::now()).await
    })
    .map_err(internal)?;
    analysis::notify_work();
    Ok(Status::new("queued", None))
}

async fn status_of_job(
    state: &AppState,
    user_id: Uuid,
    job: &AnalysisJob,
) -> Result<Status, StatusCode> {
    let status = match job.status {
        JobStatus::Queued => {
            if job.priority > PRIORITY_PLAYING
                && limiter::try_take(user_id, std::time::Instant::now())
            {
                with_repo!(state, |repo| {
                    AnalysisRepo::promote(&repo, job.episode_id, PRIORITY_PLAYING).await
                })
                .map_err(internal)?;
                analysis::notify_work();
            }
            Status::new("queued", None)
        }
        JobStatus::Running => Status::new("running", None),
        JobStatus::Failed | JobStatus::Unsupported => {
            Status::new(job.status.as_str(), job.reason.as_deref())
        }
        JobStatus::Done => {
            let analysed = with_repo!(state, |repo| {
                SegmentRepo::analysed_count(&repo, job.podcast_id).await
            })
            .map_err(internal)?;
            if analysed < scheduler::LEARNING_EPISODES {
                Status::new("learning", None)
            } else {
                Status::new("done", None)
            }
        }
    };
    Ok(status)
}
