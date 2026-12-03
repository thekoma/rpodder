//! `POST` and `DELETE /api/2/me/segments/report`: a user reports a detected
//! segment as wrongly marked, or withdraws the report
//! (docs/specs/skip-segments-phase2-3.md, phase 3). A segment reported by 2
//! users or by an admin is suppressed: skipped for nobody. Other users only
//! ever see that flag, never who reported.

use axum::{Extension, Json, body::Bytes, extract::State, http::StatusCode};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{EpisodeRepo, SegmentRepo, SubscriptionRepo};

use crate::analysis;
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
struct ReportBody {
    segment_id: String,
}

/// The segment the body names: 400 for a body that is not JSON of that shape
/// or a malformed UUID.
fn parse_segment_id(body: &[u8]) -> Result<Uuid, StatusCode> {
    let parsed: ReportBody = serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    Uuid::parse_str(parsed.segment_id.trim()).map_err(|_| StatusCode::BAD_REQUEST)
}

/// The segment the user may report: 404 when analysis is off, for an unknown
/// segment, for a segment of a provider podcast the user cannot access, and
/// for a segment of a private feed (by any of its stored addresses) the user
/// doesn't subscribe to.
async fn reportable(state: &AppState, user_id: Uuid, body: &[u8]) -> Result<Uuid, StatusCode> {
    if !analysis::enabled(&state.config) {
        return Err(StatusCode::NOT_FOUND);
    }
    let segment_id = parse_segment_id(body)?;
    let segment = with_repo!(state, |repo| SegmentRepo::find_segment(&repo, segment_id)
        .await)
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let episode = with_repo!(state, |repo| {
        EpisodeRepo::find_by_id(&repo, segment.episode_id).await
    })
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    require_podcast_access(state, user_id, episode.podcast_id).await?;
    let private = analysis::podcast_is_private(&state.db, episode.podcast_id)
        .await
        .map_err(internal)?;
    if private {
        let subscribed = with_repo!(state, |repo| {
            SubscriptionRepo::is_subscribed(&repo, user_id, episode.podcast_id).await
        })
        .map_err(internal)?;
        if !subscribed {
            return Err(StatusCode::NOT_FOUND);
        }
    }
    Ok(segment_id)
}

/// POST /api/2/me/segments/report `{"segment_id": "<uuid>"}`. Idempotent.
pub async fn report_segment(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let user_id = auth_user.0.id;
    let segment_id = reportable(&state, user_id, &body).await?;
    let added = with_repo!(state, |repo| {
        SegmentRepo::add_report(&repo, segment_id, user_id, Utc::now()).await
    });
    match added {
        Ok(_) => Ok(Json(json!({ "reported": true }))),
        // The segment was recomputed away meanwhile.
        Err(AppError::Conflict(_)) => Err(StatusCode::NOT_FOUND),
        Err(e) => Err(internal(e)),
    }
}

/// DELETE /api/2/me/segments/report `{"segment_id": "<uuid>"}`. Idempotent.
/// It only deletes the caller's own report, which reveals nothing, so it
/// skips the checks of `reportable`: a user who unsubscribed from a private
/// feed, or an instance with analysis off, can still withdraw a report.
pub async fn unreport_segment(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let user_id = auth_user.0.id;
    let segment_id = parse_segment_id(&body)?;
    with_repo!(state, |repo| {
        SegmentRepo::remove_report(&repo, segment_id, user_id).await
    })
    .map_err(internal)?;
    Ok(Json(json!({ "reported": false })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_parsing() {
        let id = Uuid::now_v7();
        let ok = format!("{{\"segment_id\": \"{id}\"}}");
        assert_eq!(parse_segment_id(ok.as_bytes()), Ok(id));
        for bad in [
            &b"not json"[..],
            b"",
            b"{}",
            b"{\"segment_id\": 42}",
            b"{\"segment_id\": \"not-a-uuid\"}",
        ] {
            assert_eq!(parse_segment_id(bad), Err(StatusCode::BAD_REQUEST));
        }
    }
}
