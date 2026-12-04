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

use rpodder_core::repo::{
    AnalysisRepo, CopyRepo, EpisodeCacheRepo, EpisodeRepo, PodcastRepo, SegmentRepo,
    SubscriptionRepo,
};
use rpodder_core::types::{
    AnalysisJob, COPY_MIN_SEGMENT_MS, COPY_QUEUE_MAX, COPY_SLOT_CONFIDENCE, COPY_TOLERANCE_MS,
    CacheEntry, CacheMatch, CacheState, CopyPiece, CopySlot, Episode, EpisodeCopy, EpisodeSegment,
    JobOrigin, JobStatus, MAX_COPY_DURATION_MS, MAX_COPY_URL_LEN, PRIORITY_LOW, PRIORITY_PLAYING,
    Podcast, SegmentKind, is_analysable, translate_pieces,
};
use rpodder_core::url::{normalize_url, podcast_key};

use crate::analysis::copy_queue::{CopyRequest, CopyState, Pushed};
use crate::analysis::{self, limiter, scheduler};
use crate::middleware::auth::AuthUser;
use crate::routes::helpers::require_podcast_access;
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
    /// The player's duration; parsed leniently (an invalid value is ignored).
    pub duration_ms: Option<String>,
    /// The final URL of the player's source. Never logged, stored or returned.
    pub copy_url: Option<String>,
    /// `Content-Length` of `copy_url`; parsed leniently.
    pub copy_bytes: Option<String>,
    /// The id of the cache entry the player plays. Used only when it is
    /// ready and belongs to this episode; otherwise ignored.
    pub cache: Option<String>,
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
    /// False for an ad found only in the player's copy: it cannot be reported.
    pub reportable: bool,
}

/// How the player's copy of the episode stands, when it differs from the
/// analysed one.
#[derive(Serialize)]
pub struct CopyView {
    pub status: &'static str,
    pub reason: Option<&'static str>,
}

#[derive(Serialize)]
pub struct SegmentsResponse {
    pub status: &'static str,
    pub reason: Option<String>,
    pub analysed_duration_ms: Option<i64>,
    pub algo_version: Option<i16>,
    pub segments: Vec<SegmentView>,
    pub copy: Option<CopyView>,
    /// `true` when the segments refer to the `cache` entry; absent when the
    /// id was not used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_entry: Option<bool>,
    /// The podcast's id, the key of its per-podcast skip preferences;
    /// absent when analysis is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub podcast_id: Option<Uuid>,
}

impl SegmentsResponse {
    fn disabled() -> Self {
        Self {
            status: "disabled",
            reason: None,
            analysed_duration_ms: None,
            algo_version: None,
            segments: Vec::new(),
            copy: None,
            cache_entry: None,
            podcast_id: None,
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

/// What a segments request learns about the player's copy.
pub(crate) enum CopyOutcome {
    Matched(EpisodeCopy),
    Pending,
    Unavailable(&'static str),
}

impl CopyOutcome {
    fn view(&self) -> CopyView {
        match self {
            CopyOutcome::Matched(_) => CopyView {
                status: "matched",
                reason: None,
            },
            CopyOutcome::Pending => CopyView {
                status: "pending",
                reason: None,
            },
            CopyOutcome::Unavailable(reason) => CopyView {
                status: "unavailable",
                reason: Some(reason),
            },
        }
    }
}

/// GET /api/2/me/segments?podcast=<feed url>&episode=<episode url>
/// [&duration_ms=<int>&copy_url=<url>&copy_bytes=<int>][&cache=<entry id>]
pub async fn me_segments(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<SegmentsQuery>,
) -> Result<Json<SegmentsResponse>, StatusCode> {
    if !analysis::enabled(&state.config) {
        return Ok(Json(SegmentsResponse::disabled()));
    }
    let user_id = auth_user.0.id;
    let (podcast, episode) =
        find_episode(&state, user_id, &params.podcast, &params.episode).await?;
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

    let algo_version = segments.first().map(|s| s.algo_version);
    // The player plays a cache entry of this episode: the segments refer to
    // that file, and no copy of the publisher is asked for.
    if let Some(entry) = cache_entry(&state, params.cache.as_deref(), episode.id).await? {
        let (segments, copy) = cached_views(&entry, &segments, &states);
        return Ok(Json(SegmentsResponse {
            status: status.status,
            reason: status.reason,
            analysed_duration_ms: entry.duration_ms,
            algo_version,
            segments,
            copy: Some(copy),
            cache_entry: Some(true),
            podcast_id: Some(podcast.id),
        }));
    }

    let outcome = copy_outcome(&state, user_id, &podcast, &episode, job.as_ref(), &params).await?;
    let copy = outcome.as_ref().map(CopyOutcome::view);
    let mut analysed_duration_ms = job.and_then(|j| j.analysed_duration_ms);
    let segments = match outcome {
        Some(CopyOutcome::Matched(copy)) => {
            analysed_duration_ms = Some(copy.duration_ms);
            translated_views(&copy, &segments, &states)
        }
        _ => plain_views(&segments, &states),
    };

    Ok(Json(SegmentsResponse {
        status: status.status,
        reason: status.reason,
        analysed_duration_ms,
        algo_version,
        segments,
        copy,
        cache_entry: None,
        podcast_id: Some(podcast.id),
    }))
}

/// The entry `id` names, when it is ready and belongs to `episode_id` (the
/// caller already passed `find_episode` for it). A malformed or unknown id,
/// an entry not ready or of another episode: `None`.
async fn cache_entry(
    state: &AppState,
    id: Option<&str>,
    episode_id: Uuid,
) -> Result<Option<CacheEntry>, StatusCode> {
    let Some(id) = id.and_then(|id| Uuid::parse_str(id.trim()).ok()) else {
        return Ok(None);
    };
    let entry = with_repo!(state, |repo| EpisodeCacheRepo::entry_by_id(&repo, id).await)
        .map_err(internal)?;
    Ok(entry.filter(|e| e.state == CacheState::Ready && e.episode_id == Some(episode_id)))
}

/// The segments on a ready cache entry, and how its file stands.
fn cached_views(
    entry: &CacheEntry,
    segments: &[EpisodeSegment],
    states: &HashMap<Uuid, (bool, bool)>,
) -> (Vec<SegmentView>, CopyView) {
    let matched = CopyView {
        status: "matched",
        reason: None,
    };
    match (entry.match_kind, &entry.alignment, entry.duration_ms) {
        (CacheMatch::Identical, _, _) => (plain_views(segments, states), matched),
        (CacheMatch::Aligned, Some(a), Some(duration_ms)) => (
            translate_with(&a.pieces, &a.copy_slots, duration_ms, segments, states),
            matched,
        ),
        (CacheMatch::Pending, _, _) => (
            Vec::new(),
            CopyView {
                status: "pending",
                reason: None,
            },
        ),
        _ => (
            Vec::new(),
            CopyView {
                status: "unavailable",
                reason: Some("not_aligned"),
            },
        ),
    }
}

/// The analysed copy's segments as they are.
fn plain_views(
    segments: &[EpisodeSegment],
    states: &HashMap<Uuid, (bool, bool)>,
) -> Vec<SegmentView> {
    segments
        .iter()
        .map(|s| segment_view(s, s.start_ms, s.end_ms, states))
        .collect()
}

fn segment_view(
    s: &EpisodeSegment,
    start_ms: i64,
    end_ms: i64,
    states: &HashMap<Uuid, (bool, bool)>,
) -> SegmentView {
    let (reported_by_me, suppressed) = states.get(&s.id).copied().unwrap_or_default();
    SegmentView {
        id: s.id,
        start_ms,
        end_ms,
        kind: s.kind,
        confidence: s.confidence,
        reported_by_me,
        suppressed,
        reportable: true,
    }
}

/// The analysed copy's segments moved onto `copy` (see [`translate_with`]).
fn translated_views(
    copy: &EpisodeCopy,
    segments: &[EpisodeSegment],
    states: &HashMap<Uuid, (bool, bool)>,
) -> Vec<SegmentView> {
    translate_with(
        &copy.pieces,
        &copy.copy_slots,
        copy.duration_ms,
        segments,
        states,
    )
}

/// The analysed copy's segments moved onto another copy of `duration_ms`
/// through `pieces` (same ids, so reports carry over), plus the ads found
/// only in that copy (`copy_slots`), sorted by start.
fn translate_with(
    pieces: &[CopyPiece],
    copy_slots: &[CopySlot],
    duration_ms: i64,
    segments: &[EpisodeSegment],
    states: &HashMap<Uuid, (bool, bool)>,
) -> Vec<SegmentView> {
    let mut views: Vec<SegmentView> = segments
        .iter()
        .filter_map(|s| {
            let (start, end) = translate_pieces(
                pieces,
                duration_ms,
                s.start_ms,
                s.end_ms,
                COPY_MIN_SEGMENT_MS,
            )?;
            Some(segment_view(s, start, end, states))
        })
        .collect();
    views.extend(copy_slots.iter().map(|slot| SegmentView {
        id: slot.id,
        start_ms: slot.start_ms,
        end_ms: slot.end_ms,
        kind: SegmentKind::Ad,
        confidence: COPY_SLOT_CONFIDENCE,
        reported_by_me: false,
        suppressed: false,
        reportable: false,
    }));
    views.sort_by_key(|v| v.start_ms);
    views
}

/// A value of `duration_ms`, `copy_bytes` or the like: `None` unless it parses
/// as an integer in `min..=max`.
fn lenient(value: Option<&String>, min: i64, max: i64) -> Option<i64> {
    value?
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|n| (min..=max).contains(n))
}

/// The copy with the smallest `|duration_ms − d|` within `COPY_TOLERANCE_MS`;
/// ties go to the newest (the list is newest first).
fn closest(copies: Vec<EpisodeCopy>, d: i64) -> Option<EpisodeCopy> {
    let mut best: Option<(i64, EpisodeCopy)> = None;
    for copy in copies {
        let gap = (copy.duration_ms - d).abs();
        if gap <= COPY_TOLERANCE_MS && best.as_ref().is_none_or(|(g, _)| gap < *g) {
            best = Some((gap, copy));
        }
    }
    best.map(|(_, copy)| copy)
}

/// The state of the player's copy: `None` unless the player sent a valid
/// duration, the episode is analysed and the duration differs from the
/// analysed one by more than `COPY_TOLERANCE_MS`.
async fn copy_outcome(
    state: &AppState,
    user_id: Uuid,
    podcast: &Podcast,
    episode: &Episode,
    job: Option<&AnalysisJob>,
    params: &SegmentsQuery,
) -> Result<Option<CopyOutcome>, StatusCode> {
    let Some(d) = lenient(params.duration_ms.as_ref(), 1, MAX_COPY_DURATION_MS) else {
        return Ok(None);
    };
    let Some(job) = job.filter(|j| j.status == JobStatus::Done) else {
        return Ok(None);
    };
    let Some(a) = job.analysed_duration_ms else {
        return Ok(None);
    };
    if (d - a).abs() <= COPY_TOLERANCE_MS {
        return Ok(None);
    }
    let now = std::time::Instant::now();
    let copy_bytes = lenient(params.copy_bytes.as_ref(), 1, i64::MAX);
    if copy_bytes.is_some() {
        let analysed = with_repo!(state, |repo| {
            CopyRepo::analysed_content_length(&repo, episode.id).await
        })
        .map_err(internal)?;
        if copy_bytes == analysed {
            return Ok(Some(CopyOutcome::Unavailable("same_copy")));
        }
    }
    let copies = with_repo!(state, |repo| {
        CopyRepo::copies_for_episode(&repo, episode.id).await
    })
    .map_err(internal)?;
    if let Some(copy) = closest(copies, d) {
        return Ok(Some(CopyOutcome::Matched(copy)));
    }
    let copy_url = params
        .copy_url
        .as_ref()
        .filter(|u| !u.is_empty() && u.len() <= MAX_COPY_URL_LEN)
        .cloned();
    if let Some(known) = state.copies.state(episode.id, d, copy_url.as_deref(), now) {
        return Ok(Some(match known {
            CopyState::Pending => CopyOutcome::Pending,
            CopyState::Unavailable(reason) => CopyOutcome::Unavailable(reason),
        }));
    }
    if state.copies.len() >= COPY_QUEUE_MAX || !limiter::PROMOTIONS.try_take(user_id, now) {
        return Ok(Some(CopyOutcome::Unavailable("busy")));
    }
    // Already queued is still pending; a full queue (a race after the check
    // above) is busy.
    let pushed = state.copies.push(CopyRequest {
        episode_id: episode.id,
        podcast_id: podcast.id,
        mime: episode.mimetype.clone(),
        duration_ms: d,
        copy_url,
    });
    if pushed == Pushed::Full {
        return Ok(Some(CopyOutcome::Unavailable("busy")));
    }
    analysis::notify_work();
    Ok(Some(CopyOutcome::Pending))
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
/// is a provider podcast the user cannot access, and a private feed (by any
/// of its addresses) the user doesn't subscribe to.
pub(crate) async fn find_episode(
    state: &AppState,
    user_id: Uuid,
    podcast_url: &str,
    episode_url: &str,
) -> Result<(Podcast, Episode), StatusCode> {
    let podcast = find_podcast(state, user_id, podcast_url).await?;
    let episode = with_repo!(state, |repo| {
        EpisodeRepo::find_by_url(&repo, podcast.id, &normalize_url(episode_url)).await
    })
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    Ok((podcast, episode))
}

/// The podcast the request names. An unknown one is 404, and so is a private
/// feed (by any of its addresses) the user doesn't subscribe to.
pub(crate) async fn find_podcast(
    state: &AppState,
    user_id: Uuid,
    podcast_url: &str,
) -> Result<Podcast, StatusCode> {
    let podcast = with_repo!(state, |repo| {
        PodcastRepo::find_by_url(&repo, &podcast_key(podcast_url)).await
    })
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    require_podcast_access(state, user_id, podcast.id).await?;
    // The raw URL: a tokenized address the client sent counts as private.
    let private = analysis::feed_is_private(&state.db, podcast_url, podcast.id)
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
    Ok(podcast)
}

/// The episode `episode_id` and its podcast, for a request by `user_id`.
/// Unknown ones are 404, and so is a provider podcast the user cannot access,
/// and a private feed (by any of its addresses) the user doesn't subscribe to.
pub(crate) async fn episode_access(
    state: &AppState,
    user_id: Uuid,
    episode_id: Uuid,
) -> Result<(Podcast, Episode), StatusCode> {
    let episode = with_repo!(state, |repo| EpisodeRepo::find_by_id(&repo, episode_id)
        .await)
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    require_podcast_access(state, user_id, episode.podcast_id).await?;
    let podcast = with_repo!(state, |repo| {
        PodcastRepo::find_by_id(&repo, episode.podcast_id).await
    })
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let private = analysis::podcast_is_private(&state.db, podcast.id)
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
pub(crate) async fn episode_is_analysable(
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
pub(crate) async fn start_backfill(state: &AppState, podcast: &Podcast) -> Result<(), StatusCode> {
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
    let settings = state.settings.analysis();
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
    let priority = if limiter::PROMOTIONS.try_take(user_id, std::time::Instant::now()) {
        PRIORITY_PLAYING
    } else {
        PRIORITY_LOW
    };
    with_repo!(state, |repo| {
        AnalysisRepo::enqueue(
            &repo,
            episode.id,
            podcast.id,
            priority,
            0,
            JobOrigin::Playing,
            None,
            Utc::now(),
        )
        .await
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
                && limiter::PROMOTIONS.try_take(user_id, std::time::Instant::now())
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
