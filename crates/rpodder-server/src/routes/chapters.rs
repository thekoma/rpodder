use std::collections::HashMap;

use axum::{
    Extension,
    extract::{Json, Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use chrono::{TimeZone, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rpodder_core::own_feeds::parse_own_feed;
use rpodder_core::repo::{ChapterRepo, EpisodeRepo, PodcastRepo, SegmentRepo, SubscriptionRepo};
use rpodder_core::types::{Chapter, Episode, EpisodeSegment, Podcast, SegmentKind};
use rpodder_core::url::{normalize_url, podcast_key};

use crate::middleware::auth::AuthUser;
use crate::routes::helpers::{UploadGate, podcast_provider, require_podcast_access};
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

fn strip_json(s: &str) -> &str {
    s.strip_suffix(".json").unwrap_or(s)
}

#[derive(Deserialize)]
pub struct ChapterQuery {
    pub podcast: String,
    pub episode: String,
    pub since: Option<i64>,
}

#[derive(Deserialize)]
pub struct ChapterInput {
    pub podcast: String,
    pub episode: String,
    pub start: i32,
    pub end: i32,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub advertisement: bool,
}

#[derive(Deserialize)]
pub struct ChapterDeleteInput {
    pub podcast: String,
    pub episode: String,
    pub start: i32,
    pub end: i32,
}

#[derive(Deserialize)]
pub struct ChapterUpload {
    pub add: Option<Vec<ChapterInput>>,
    pub remove: Option<Vec<ChapterDeleteInput>>,
}

#[derive(Serialize, PartialEq)]
pub struct ChapterResponse {
    pub start: i32,
    pub end: i32,
    pub label: String,
    pub advertisement: bool,
}

#[derive(Serialize)]
pub struct ChaptersResponse {
    pub chapters: Vec<ChapterResponse>,
    pub timestamp: i64,
}

/// GET /api/2/chapters/{username}.json?podcast=X&episode=Y&since=T
pub async fn get_chapters(
    State(state): State<AppState>,
    Path(username_json): Path<String>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<ChapterQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let username = strip_json(&username_json);
    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let key = podcast_key(&params.podcast);
    let podcast = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &key).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    require_podcast_access(&state, auth_user.0.id, podcast.id).await?;

    // Under a provider podcast only an existing episode is read; elsewhere
    // the episode is created as before, and must not belong to a provider
    // podcast the user cannot access.
    let episode = if podcast_provider(&state, podcast.id).await?.is_some() {
        existing_episode(&state, podcast.id, &params.episode)
            .await?
            .ok_or(StatusCode::NOT_FOUND)?
    } else {
        let (episode, _) = with_repo!(state, |repo| {
            EpisodeRepo::get_or_create_for_url(&repo, podcast.id, &params.episode).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        require_podcast_access(&state, auth_user.0.id, episode.podcast_id).await?;
        episode
    };

    let since = params
        .since
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single());

    let chapters = with_repo!(state, |repo| {
        ChapterRepo::list_for_episode(&repo, auth_user.0.id, episode.id, since).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut results: Vec<ChapterResponse> = chapters
        .into_iter()
        .map(|c| ChapterResponse {
            start: c.start_sec,
            end: c.end_sec,
            label: c.label,
            advertisement: c.advertisement,
        })
        .collect();
    // The user's own chapters first, then the detected segments by start,
    // leaving out the ones the user reported and the suppressed ones.
    let user_id = auth_user.0.id;
    let segments =
        mirrored_segments(&state, user_id, &params.podcast, podcast.id, episode.id).await?;
    let states =
        crate::routes::segments::report_states(&state, episode.id, user_id, &segments).await?;
    let mirrored = segments
        .iter()
        .filter(|s| since.is_none_or(|t| s.created_at > t))
        .filter(|s| {
            !states
                .get(&s.id)
                .is_some_and(|(mine, suppressed)| *mine || *suppressed)
        })
        .map(segment_chapter);
    results.extend(mirrored);

    Ok(Json(ChaptersResponse {
        chapters: results,
        timestamp: Utc::now().timestamp(),
    }))
}

/// POST /api/2/chapters/{username}.json
pub async fn update_chapters(
    State(state): State<AppState>,
    Path(username_json): Path<String>,
    Extension(auth_user): Extension<AuthUser>,
    Json(body): Json<ChapterUpload>,
) -> Result<impl IntoResponse, StatusCode> {
    let username = strip_json(&username_json);
    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    // Add chapters
    let mirror = crate::analysis::enabled(&state.config);
    let mut echo_cache = HashMap::new();
    let mut gate = UploadGate::new(auth_user.0.id);
    if let Some(adds) = &body.add {
        for input in adds {
            let Some(key) = gate.accept(&state, &input.podcast).await? else {
                continue;
            };
            let podcast = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &key).await)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .ok_or(StatusCode::NOT_FOUND)?;

            let Some(episode) =
                upload_episode(&state, &mut gate, &key, &podcast, &input.episode).await?
            else {
                continue;
            };

            // A client writing back what it read creates no user chapter.
            if mirror
                && is_echo(
                    &state,
                    auth_user.0.id,
                    input,
                    podcast.id,
                    episode.id,
                    &mut echo_cache,
                )
                .await?
            {
                continue;
            }

            let chapter = Chapter {
                id: Uuid::now_v7(),
                user_id: auth_user.0.id,
                episode_id: episode.id,
                start_sec: input.start,
                end_sec: input.end,
                label: input.label.clone(),
                advertisement: input.advertisement,
                created_at: Utc::now(),
            };

            with_repo!(state, |repo| ChapterRepo::upsert(&repo, &chapter).await)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }

    // Remove chapters
    if let Some(removes) = &body.remove {
        for input in removes {
            let Some(key) = gate.accept(&state, &input.podcast).await? else {
                continue;
            };
            let podcast = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &key).await)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

            if let Some(podcast) = podcast {
                let Some(episode) =
                    upload_episode(&state, &mut gate, &key, &podcast, &input.episode).await?
                else {
                    continue;
                };

                with_repo!(state, |repo| {
                    ChapterRepo::delete(&repo, auth_user.0.id, episode.id, input.start, input.end)
                        .await
                })
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            }
        }
    }

    Ok(Json(
        serde_json::json!({ "timestamp": Utc::now().timestamp() }),
    ))
}

/// The episode of `podcast_id` with this URL, as given or normalized; never
/// creates one.
async fn existing_episode(
    state: &AppState,
    podcast_id: Uuid,
    url: &str,
) -> Result<Option<Episode>, StatusCode> {
    let normalized = normalize_url(url);
    with_repo!(state, |repo| EpisodeRepo::find_by_url(
        &repo,
        podcast_id,
        &normalized
    )
    .await)
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// The episode a chapter upload names, under the podcast `UploadGate`
/// accepted; None drops the item. Under an own feed URL (a provider podcast)
/// only an existing episode takes it; elsewhere the episode is created as
/// before, and the item is dropped when it belongs to a provider podcast the
/// user cannot access.
async fn upload_episode(
    state: &AppState,
    gate: &mut UploadGate,
    key: &str,
    podcast: &Podcast,
    url: &str,
) -> Result<Option<Episode>, StatusCode> {
    if parse_own_feed(key).is_some() {
        return existing_episode(state, podcast.id, url).await;
    }
    let (episode, _) = with_repo!(state, |repo| {
        EpisodeRepo::get_or_create_for_url(&repo, podcast.id, url).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if gate.accept_episode(state, episode.podcast_id).await? {
        Ok(Some(episode))
    } else {
        Ok(None)
    }
}

/// Mirrored segments of each (podcast URL, episode URL) seen in one request.
type EchoCache = HashMap<(String, String), Vec<EpisodeSegment>>;

/// Whether `input` repeats a segment of this episode the mirror may show,
/// reported or not (a client writing back an older read creates nothing).
async fn is_echo(
    state: &AppState,
    user_id: Uuid,
    input: &ChapterInput,
    podcast_id: Uuid,
    episode_id: Uuid,
    cache: &mut EchoCache,
) -> Result<bool, StatusCode> {
    let key = (input.podcast.clone(), input.episode.clone());
    if !cache.contains_key(&key) {
        let segments =
            mirrored_segments(state, user_id, &input.podcast, podcast_id, episode_id).await?;
        cache.insert(key.clone(), segments);
    }
    let echoed = ChapterResponse {
        start: input.start,
        end: input.end,
        label: input.label.clone(),
        advertisement: input.advertisement,
    };
    Ok(cache
        .get(&key)
        .is_some_and(|segments| segments.iter().any(|s| segment_chapter(s) == echoed)))
}

/// The episode's intro, outro and ad segments the user may see, sorted by
/// start: none when analysis is off, and none of a private feed (by any of
/// its addresses) unless the user subscribes to it.
async fn mirrored_segments(
    state: &AppState,
    user_id: Uuid,
    podcast_param: &str,
    podcast_id: Uuid,
    episode_id: Uuid,
) -> Result<Vec<EpisodeSegment>, StatusCode> {
    if !crate::analysis::enabled(&state.config) {
        return Ok(Vec::new());
    }
    let private = crate::analysis::feed_is_private(&state.db, podcast_param, podcast_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if private {
        let subscribed = with_repo!(state, |repo| {
            SubscriptionRepo::is_subscribed(&repo, user_id, podcast_id).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if !subscribed {
            return Ok(Vec::new());
        }
    }
    let mut segments = with_repo!(state, |repo| {
        SegmentRepo::list_for_episode(&repo, episode_id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    segments.retain(|s| s.kind != SegmentKind::Unknown);
    segments.sort_by_key(|s| s.start_ms);
    Ok(segments)
}

/// A segment as a chapter: whole seconds covering it.
fn segment_chapter(s: &EpisodeSegment) -> ChapterResponse {
    let seconds = |ms: i64| i32::try_from(ms).unwrap_or(i32::MAX);
    let label = match s.kind {
        SegmentKind::Intro => "Intro",
        SegmentKind::Outro => "Outro",
        SegmentKind::Ad => "Ad",
        SegmentKind::Unknown => "Segment",
    };
    ChapterResponse {
        start: seconds(s.start_ms.div_euclid(1000)),
        end: seconds((s.end_ms + 999).div_euclid(1000)),
        label: label.to_string(),
        advertisement: s.kind == SegmentKind::Ad,
    }
}
