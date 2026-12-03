//! The shared episode cache for the web player (docs/specs/episode-cache.md,
//! "User routes"): `POST` and `GET /api/2/me/cache`, `GET /api/2/me/cache/{id}`
//! and its `/audio`. Entries have no owner: access is access to the episode
//! (a private feed only for its subscribers), checked on every request.
//! Views never carry the publisher URL or who started a download, and
//! nothing here logs a feed, enclosure or presigned URL.

use std::sync::Arc;
use std::time::Instant;

use axum::{
    Extension, Json,
    body::{Body, Bytes},
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use tower::Service;
use tower_http::services::ServeFile;
use uuid::Uuid;

use rpodder_core::repo::{EpisodeCacheRepo, EpisodeRepo};
use rpodder_core::types::{CacheEntry, CacheState, ClaimOutcome, Episode, Podcast};
use rpodder_core::url::normalize_url;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

use crate::analysis::{self, pipeline::url_extension};
use crate::cache::store::{Playback, Presence, new_key};
use crate::cache::{EpisodeCache, MAX_PREPARING_PER_USER};
use crate::middleware::auth::AuthUser;
use crate::routes::segments::{episode_access, episode_is_analysable, find_episode};
use crate::state::AppState;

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

const OCTET_STREAM: &str = "application/octet-stream";

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "not found")
}

fn internal_status<E: std::fmt::Display>(e: E) -> StatusCode {
    tracing::warn!(error = %e, "cache route failed");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn internal<E: std::fmt::Display>(e: E) -> Response {
    internal_status(e).into_response()
}

/// A status from the shared episode helpers: 404 gets the JSON body.
fn from_status(status: StatusCode) -> Response {
    if status == StatusCode::NOT_FOUND {
        not_found()
    } else {
        status.into_response()
    }
}

fn off() -> Response {
    Json(json!({ "state": "off" })).into_response()
}

#[derive(Deserialize)]
pub struct EpisodeRef {
    podcast: String,
    episode: String,
}

#[derive(Deserialize)]
pub struct LookupQuery {
    podcast: Option<String>,
    episode: Option<String>,
}

/// The entry as the player sees it. `None` only when a ready entry has no
/// valid key (logged).
fn view(cache: &EpisodeCache, entry: &CacheEntry) -> Option<Value> {
    let id = entry.id;
    Some(match entry.state {
        CacheState::Ready => {
            let mime = entry.mime.as_deref().unwrap_or(OCTET_STREAM);
            let (url, expires_at) = match cache.store().playback(
                &entry.storage_key,
                mime,
                Utc::now(),
            ) {
                Ok(Playback::Local { .. }) => (format!("/api/2/me/cache/{id}/audio"), None),
                Ok(Playback::Url { url, expires_at }) => (
                    url,
                    Some(expires_at.to_rfc3339_opts(SecondsFormat::Secs, true)),
                ),
                Err(e) => {
                    tracing::warn!(entry_id = %id, error = format!("{e:#}"), "cache: no playback for the entry");
                    return None;
                }
            };
            json!({
                "state": "ready",
                "id": id,
                "url": url,
                "expires_at": expires_at,
                "match": entry.match_kind.as_str(),
            })
        }
        CacheState::Preparing => {
            let progress = cache.progress(id).unwrap_or_default();
            json!({
                "state": "preparing",
                "id": id,
                "received": progress.received,
                "total": progress.total,
            })
        }
        CacheState::Failed => json!({
            "state": "failed",
            "id": id,
            "error": entry.error.as_deref().unwrap_or("download"),
        }),
    })
}

fn respond(status: StatusCode, cache: &EpisodeCache, entry: &CacheEntry) -> Response {
    match view(cache, entry) {
        Some(body) => (status, Json(body)).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The cache, when it exists, its switch is on, and the episode may go
/// through it: from a feed read and analysable audio (by its primary URL,
/// else `episode_url`).
async fn usable(
    state: &AppState,
    podcast: &Podcast,
    episode: &Episode,
    episode_url: &str,
) -> Result<Option<Arc<EpisodeCache>>, StatusCode> {
    let Some(cache) = state.cache_on() else {
        return Ok(None);
    };
    if !analysis::from_feed(podcast, episode) {
        return Ok(None);
    }
    let analysable = episode_is_analysable(state, episode, episode_url).await?;
    Ok(analysable.then_some(cache))
}

async fn touch(state: &AppState, entry_id: Uuid) {
    let now = Utc::now();
    let touched = with_repo!(state, |repo| EpisodeCacheRepo::touch_entry(
        &repo, entry_id, now
    )
    .await);
    if let Err(e) = touched {
        tracing::warn!(%entry_id, error = %e, "cache: cannot touch the entry");
    }
}

/// Queue the entry's download. A full queue marks it `failed: busy`.
async fn enqueue(state: &AppState, cache: &EpisodeCache, entry: &CacheEntry) -> bool {
    if cache.enqueue(entry.id).is_ok() {
        return true;
    }
    let (id, key) = (entry.id, entry.storage_key.as_str());
    let failed = with_repo!(state, |repo| EpisodeCacheRepo::entry_failed(
        &repo, id, key, "busy"
    )
    .await);
    if let Err(e) = failed {
        tracing::warn!(entry_id = %id, error = %e, "cache: cannot mark the entry busy");
    }
    false
}

/// POST /api/2/me/cache `{"podcast": "<feed URL>", "episode": "<episode URL>"}`:
/// the episode's entry, starting its download when there is none (or its
/// file is gone). 200 ready, 202 preparing, 200 `{"state":"off"}` (no
/// backend, or the switch is off), 404, 429
/// (two downloads of this user in progress), 503 (queue full).
pub async fn prepare(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Response {
    let Ok(target) = serde_json::from_slice::<EpisodeRef>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid body");
    };
    let user_id = auth_user.0.id;
    let (podcast, episode) =
        match find_episode(&state, user_id, &target.podcast, &target.episode).await {
            Ok(found) => found,
            Err(status) => return from_status(status),
        };
    let cache = match usable(&state, &podcast, &episode, &target.episode).await {
        Ok(Some(cache)) => cache,
        Ok(None) => return off(),
        Err(status) => return from_status(status),
    };

    // A ready entry whose file is definitely gone is downloaded again.
    let existing = with_repo!(state, |repo| EpisodeCacheRepo::entry_for_episode(
        &repo, episode.id
    )
    .await);
    let existing = match existing {
        Ok(existing) => existing,
        Err(e) => return internal(e),
    };
    let reset_ready = match &existing {
        Some(e) if e.state == CacheState::Ready => {
            cache.store().presence(&e.storage_key).await == Presence::Absent
        }
        _ => false,
    };
    let primary = with_repo!(state, |repo| EpisodeRepo::primary_urls(
        &repo,
        &[episode.id]
    )
    .await);
    let primary = match primary {
        Ok(mut urls) => urls
            .remove(&episode.id)
            .unwrap_or_else(|| normalize_url(&target.episode)),
        Err(e) => return internal(e),
    };
    let key = new_key(url_extension(&primary).as_deref());
    let now = Utc::now();
    let claimed = with_repo!(state, |repo| {
        EpisodeCacheRepo::claim_entry(
            &repo,
            user_id,
            episode.id,
            Uuid::now_v7(),
            &key,
            reset_ready,
            MAX_PREPARING_PER_USER,
            now,
        )
        .await
    });
    let (entry, started) = match claimed {
        Ok(ClaimOutcome::Claimed { entry, started }) => (entry, started),
        Ok(ClaimOutcome::LimitReached) => {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                "too many downloads in progress",
            );
        }
        Err(e) => return internal(e),
    };
    let preparing = entry.state == CacheState::Preparing;
    if (started || (preparing && !cache.is_active(entry.id)))
        && !enqueue(&state, &cache, &entry).await
    {
        return error(StatusCode::SERVICE_UNAVAILABLE, "busy");
    }
    match entry.state {
        CacheState::Ready => {
            touch(&state, entry.id).await;
            respond(StatusCode::OK, &cache, &entry)
        }
        CacheState::Preparing => respond(StatusCode::ACCEPTED, &cache, &entry),
        // A failed row always restarts in the claim.
        CacheState::Failed => respond(StatusCode::OK, &cache, &entry),
    }
}

/// GET /api/2/me/cache?podcast=&episode=: the episode's entry, read-only
/// (the restore after a reload). Never starts a download. `{"state":"none"}`
/// when there is no entry, or a ready one whose file is gone.
pub async fn lookup(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Query(query): Query<LookupQuery>,
) -> Response {
    let (Some(podcast_url), Some(episode_url)) = (query.podcast, query.episode) else {
        return error(StatusCode::BAD_REQUEST, "invalid query");
    };
    let user_id = auth_user.0.id;
    let (podcast, episode) = match find_episode(&state, user_id, &podcast_url, &episode_url).await {
        Ok(found) => found,
        Err(status) => return from_status(status),
    };
    let cache = match usable(&state, &podcast, &episode, &episode_url).await {
        Ok(Some(cache)) => cache,
        Ok(None) => return off(),
        Err(status) => return from_status(status),
    };
    let found = with_repo!(state, |repo| EpisodeCacheRepo::entry_for_episode(
        &repo, episode.id
    )
    .await);
    let entry = match found {
        Ok(Some(entry)) => entry,
        Ok(None) => return Json(json!({ "state": "none" })).into_response(),
        Err(e) => return internal(e),
    };
    if entry.state == CacheState::Ready
        && cache.store().presence(&entry.storage_key).await == Presence::Absent
    {
        return Json(json!({ "state": "none" })).into_response();
    }
    respond(StatusCode::OK, &cache, &entry)
}

/// The entry `id` names, when the caller may play its episode. No backend,
/// the switch off, a malformed, unknown or orphaned id, or a private feed the
/// caller doesn't subscribe to: 404 (the entry stays for other subscribers).
async fn accessible(
    state: &AppState,
    user_id: Uuid,
    id: &str,
) -> Result<(Arc<EpisodeCache>, CacheEntry), StatusCode> {
    let cache = state.cache_on().ok_or(StatusCode::NOT_FOUND)?;
    let id = Uuid::parse_str(id).map_err(|_| StatusCode::NOT_FOUND)?;
    let entry = with_repo!(state, |repo| EpisodeCacheRepo::entry_by_id(&repo, id).await)
        .map_err(internal_status)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let episode_id = entry.episode_id.ok_or(StatusCode::NOT_FOUND)?;
    episode_access(state, user_id, episode_id).await?;
    Ok((cache, entry))
}

/// GET /api/2/me/cache/{id}: the entry's view. A ready entry is touched (and
/// gets a fresh presigned URL on S3); a `preparing` one without a job is
/// queued again. No backend, or the switch off: `{"state":"off"}`, before
/// any id check, so a polling player moves to the publisher.
pub async fn by_id(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    if state.cache_on().is_none() {
        return off();
    }
    let (cache, mut entry) = match accessible(&state, auth_user.0.id, &id).await {
        Ok(found) => found,
        Err(status) => return from_status(status),
    };
    if entry.state == CacheState::Ready {
        touch(&state, entry.id).await;
    }
    let lost = entry.state == CacheState::Preparing && !cache.is_active(entry.id);
    if lost && !enqueue(&state, &cache, &entry).await {
        entry.state = CacheState::Failed;
        entry.error = Some("busy".to_string());
    }
    respond(StatusCode::OK, &cache, &entry)
}

/// GET /api/2/me/cache/{id}/audio, disk backend only: the stored file, with
/// Range, as its safe audio or video type. The access check runs on every
/// request; the entry is touched at most once a minute.
pub async fn audio(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (cache, entry) = match accessible(&state, auth_user.0.id, &id).await {
        Ok(found) => found,
        Err(status) => return from_status(status),
    };
    if entry.state != CacheState::Ready {
        return not_found();
    }
    let Some(path) = cache.store().local_path(&entry.storage_key) else {
        // S3: the browser plays the presigned URL.
        return not_found();
    };
    if cache.throttle(entry.id, Instant::now()) {
        touch(&state, entry.id).await;
    }
    let served = match ServeFile::new(&path).call(req).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    if served.status() == StatusCode::NOT_FOUND {
        return not_found();
    }
    let mut response = served.map(Body::new);
    let mime = entry.mime.as_deref().unwrap_or(OCTET_STREAM);
    let ext = entry
        .storage_key
        .rsplit_once('.')
        .map_or("bin", |(_, ext)| ext);
    let headers = response.headers_mut();
    let static_headers = [
        (header::CACHE_CONTROL, "private, max-age=0"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "sandbox"),
    ];
    for (name, value) in static_headers {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if let Ok(value) = HeaderValue::from_str(mime)
        && headers.contains_key(header::CONTENT_TYPE)
    {
        // Only a body response has one; it never keeps the guessed type.
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&format!("inline; filename=\"episode.{ext}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}
