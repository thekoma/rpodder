//! Up next (docs/specs/player-phase-c.md): one ordered list per user under
//! `/api/2/me/up-next`. Every success returns the whole list; POST, PUT and
//! DELETE of one item first queue the head of the list for analysis (FR-21).
//!
//! Logs carry ids only, never URLs or titles.

use std::collections::{HashMap, HashSet};

use axum::{
    Extension, Json,
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, EpisodeRepo, PodcastRepo, SubscriptionRepo, UpNextRepo};
use rpodder_core::types::{
    AnalysisJob, Episode, JobOrigin, JobStatus, PRIORITY_SOON, Podcast, REQUEST_RANK,
    UP_NEXT_ANALYSED, UP_NEXT_MAX, UpNextAdd, UpNextAt, UpNextEntry,
};

use crate::analysis::{self, REQUEST_QUEUE_MAX};
use crate::middleware::auth::AuthUser;
use crate::routes::analysis_requests::{AnalysisView, analysis_views, enqueue};
use crate::routes::directory::primary_is_media;
use crate::routes::segments::{find_episode, start_backfill};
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
struct AddBody {
    podcast: String,
    episode: String,
    at: UpNextAt,
}

#[derive(Deserialize)]
struct ReorderBody {
    episode_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct UpNextItem {
    pub episode_id: Uuid,
    pub podcast_id: Uuid,
    pub podcast_url: String,
    pub podcast_title: String,
    /// The podcast's cover through the image cache.
    pub podcast_logo_url: Option<String>,
    pub episode_url: String,
    pub title: String,
    /// The episode's own cover through the image cache; absent when the item
    /// has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    pub duration: Option<i64>,
    pub released: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<AnalysisView>,
}

#[derive(Debug, Serialize)]
pub struct UpNextList {
    pub items: Vec<UpNextItem>,
    pub max: usize,
    /// POST only: added, moved or unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<&'static str>,
}

/// GET /api/2/me/up-next
pub async fn list(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> Result<Json<UpNextList>, StatusCode> {
    build(&state, auth_user.0.id, false, None).await
}

/// POST /api/2/me/up-next `{"podcast": "<feed url>", "episode": "<episode url>", "at": "next" | "end"}`
pub async fn add(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Result<Json<UpNextList>, StatusCode> {
    let req: AddBody = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let user_id = auth_user.0.id;
    let (podcast, episode) = find_episode(&state, user_id, &req.podcast, &req.episode).await?;
    let subscribed = with_repo!(state, |repo| {
        SubscriptionRepo::is_subscribed(&repo, user_id, podcast.id).await
    })
    .map_err(internal)?;
    if !subscribed {
        return Err(StatusCode::FORBIDDEN);
    }
    let primary = with_repo!(state, |repo| {
        EpisodeRepo::primary_urls(&repo, &[episode.id]).await
    })
    .map_err(internal)?
    .remove(&episode.id);
    if !primary.is_some_and(|url| primary_is_media(&episode, &url)) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let outcome = with_repo!(state, |repo| {
        UpNextRepo::up_next_add(&repo, user_id, episode.id, req.at, UP_NEXT_MAX, Utc::now()).await
    })
    .map_err(internal)?;
    let result = match outcome {
        UpNextAdd::Added => "added",
        UpNextAdd::Moved => "moved",
        UpNextAdd::Unchanged => "unchanged",
        UpNextAdd::Full => return Err(StatusCode::CONFLICT),
    };
    tracing::info!(%user_id, podcast_id = %podcast.id, episode_id = %episode.id, result,
        "up next add");
    build(&state, user_id, true, Some(result)).await
}

/// PUT /api/2/me/up-next `{"episode_ids": ["<uuid>", …]}` (R12: last write wins)
pub async fn reorder(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Result<Json<UpNextList>, StatusCode> {
    let req: ReorderBody = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    // A parsing bound, counted as sent: repeats and unknown ids are dropped later.
    if req.episode_ids.len() > 2 * UP_NEXT_MAX {
        return Err(StatusCode::BAD_REQUEST);
    }
    let user_id = auth_user.0.id;
    with_repo!(state, |repo| {
        UpNextRepo::up_next_reorder(&repo, user_id, &req.episode_ids).await
    })
    .map_err(internal)?;
    build(&state, user_id, true, None).await
}

/// DELETE /api/2/me/up-next/{episode_id}; an id not in the list is not an error.
pub async fn remove(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path(episode_id): Path<String>,
) -> Result<Json<UpNextList>, StatusCode> {
    let episode_id: Uuid = episode_id.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
    let user_id = auth_user.0.id;
    with_repo!(state, |repo| {
        UpNextRepo::up_next_remove(&repo, user_id, episode_id).await
    })
    .map_err(internal)?;
    build(&state, user_id, true, None).await
}

/// DELETE /api/2/me/up-next: Clear.
pub async fn clear(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> Result<Json<UpNextList>, StatusCode> {
    let user_id = auth_user.0.id;
    with_repo!(state, |repo| UpNextRepo::up_next_clear(&repo, user_id)
        .await)
    .map_err(internal)?;
    build(&state, user_id, false, None).await
}

/// The list every handler answers with: the stored items, their podcasts, the
/// head's analysis (when `analyse_head`), then the `analysis` views per podcast.
async fn build(
    state: &AppState,
    user_id: Uuid,
    analyse_head: bool,
    result: Option<&'static str>,
) -> Result<Json<UpNextList>, StatusCode> {
    let stored =
        with_repo!(state, |repo| UpNextRepo::up_next(&repo, user_id).await).map_err(internal)?;
    let podcasts = load_podcasts(state, &stored).await?;
    let entries: Vec<UpNextEntry> = stored
        .into_iter()
        .filter(|e| podcasts.contains_key(&e.episode.podcast_id))
        .collect();
    let analysis_on = analysis::enabled(&state.config);
    if analysis_on && analyse_head {
        queue_head(state, user_id, &entries, &podcasts).await;
    }
    let mut views = if analysis_on {
        views_by_podcast(state, &entries, &podcasts).await?
    } else {
        HashMap::new()
    };
    let items = entries
        .into_iter()
        .map(|e| {
            let podcast = &podcasts[&e.episode.podcast_id];
            let images = state.images.as_deref();
            UpNextItem {
                cover_url: crate::images::cover_for(images, e.episode.image_url.as_deref()),
                episode_id: e.episode.id,
                podcast_id: podcast.id,
                podcast_url: e.podcast_url,
                podcast_title: podcast.title.clone(),
                podcast_logo_url: crate::images::cover_for(images, podcast.logo_url.as_deref()),
                episode_url: e.episode_url,
                title: e.episode.title,
                duration: e.episode.duration,
                released: e.episode.released.map(|r| r.to_rfc3339()),
                analysis: views.remove(&e.episode.id),
            }
        })
        .collect();
    Ok(Json(UpNextList {
        items,
        max: UP_NEXT_MAX,
        result,
    }))
}

/// Each distinct podcast once; a podcast that is gone leaves its items out.
async fn load_podcasts(
    state: &AppState,
    entries: &[UpNextEntry],
) -> Result<HashMap<Uuid, Podcast>, StatusCode> {
    let mut podcasts = HashMap::new();
    let ids: HashSet<Uuid> = entries.iter().map(|e| e.episode.podcast_id).collect();
    for id in ids {
        let found =
            with_repo!(state, |repo| PodcastRepo::find_by_id(&repo, id).await).map_err(internal)?;
        if let Some(p) = found {
            podcasts.insert(id, p);
        }
    }
    Ok(podcasts)
}

/// Today's `analysis_views`, called once per podcast of the list.
async fn views_by_podcast(
    state: &AppState,
    entries: &[UpNextEntry],
    podcasts: &HashMap<Uuid, Podcast>,
) -> Result<HashMap<Uuid, AnalysisView>, StatusCode> {
    let s = state.settings.analysis();
    let today = Utc::now().date_naive();
    let mut groups: HashMap<Uuid, Vec<(&Episode, Option<&str>)>> = HashMap::new();
    for e in entries {
        groups
            .entry(e.episode.podcast_id)
            .or_default()
            .push((&e.episode, Some(e.episode_url.as_str())));
    }
    let mut views = HashMap::new();
    for (podcast_id, episodes) in groups {
        let podcast = &podcasts[&podcast_id];
        views.extend(analysis_views(state, &s, today, podcast, &episodes).await?);
    }
    Ok(views)
}

/// FR-21: queue the first `UP_NEXT_ANALYSED` items at level soon with origin
/// `queue`. Errors are logged and never fail the request: the list change is
/// already stored.
async fn queue_head(
    state: &AppState,
    user_id: Uuid,
    entries: &[UpNextEntry],
    podcasts: &HashMap<Uuid, Podcast>,
) {
    let head = &entries[..entries.len().min(UP_NEXT_ANALYSED)];
    if head.is_empty() {
        return;
    }
    let ids: Vec<Uuid> = head.iter().map(|e| e.episode.id).collect();
    let jobs = match with_repo!(state, |repo| {
        AnalysisRepo::jobs_for_episodes(&repo, &ids).await
    }) {
        Ok(jobs) => jobs
            .into_iter()
            .map(|j| (j.episode_id, j))
            .collect::<HashMap<_, _>>(),
        Err(e) => {
            tracing::warn!(%user_id, error = %e, "up next: reading the head's jobs failed");
            return;
        }
    };
    let mut charged = match with_repo!(state, |repo| {
        AnalysisRepo::queued_requests_for(&repo, user_id).await
    }) {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!(%user_id, error = %e, "up next: counting the user's queued jobs failed");
            return;
        }
    };
    let mut changed = false;
    let mut backfilled = HashSet::new();
    for (i, entry) in head.iter().enumerate() {
        let podcast = &podcasts[&entry.episode.podcast_id];
        if !analysis::episode_analysable(podcast, &entry.episode, Some(&entry.episode_url)) {
            continue;
        }
        let rank = REQUEST_RANK - i64::try_from(i).unwrap_or(0);
        let job = jobs.get(&entry.episode.id);
        match queue_one(state, user_id, podcast, entry, job, rank, &mut charged).await {
            Ok(did) => changed |= did,
            Err(error) => tracing::warn!(%user_id, episode_id = %entry.episode.id,
                podcast_id = %podcast.id, %error, "up next: queueing an item failed"),
        }
        if backfilled.insert(podcast.id)
            && let Err(status) = start_backfill(state, podcast).await
        {
            tracing::warn!(%user_id, podcast_id = %podcast.id, %status,
                "up next: starting the backfill failed");
        }
    }
    if changed {
        analysis::notify_work();
    }
}

/// One head item: promote a queued job to soon (it keeps its origin, rank and
/// requester), or queue a new `queue` job charged to the user while they have
/// fewer than `REQUEST_QUEUE_MAX` queued. True when a job changed.
async fn queue_one(
    state: &AppState,
    user_id: Uuid,
    podcast: &Podcast,
    entry: &UpNextEntry,
    job: Option<&AnalysisJob>,
    rank: i64,
    charged: &mut i64,
) -> Result<bool, String> {
    let episode_id = entry.episode.id;
    if let Some(job) = job {
        if job.status != JobStatus::Queued {
            return Ok(false);
        }
        return with_repo!(state, |repo| {
            AnalysisRepo::promote(&repo, episode_id, PRIORITY_SOON).await
        })
        .map_err(|e| e.to_string());
    }
    if *charged >= REQUEST_QUEUE_MAX {
        return Ok(false);
    }
    let inserted = enqueue(
        state,
        podcast.id,
        episode_id,
        (PRIORITY_SOON, rank),
        user_id,
        JobOrigin::Queue,
    )
    .await
    .map_err(|status| status.to_string())?;
    *charged += i64::try_from(inserted).unwrap_or(0);
    Ok(inserted > 0)
}
