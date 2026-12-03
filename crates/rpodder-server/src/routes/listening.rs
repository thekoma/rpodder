//! `GET /api/2/me/listening`: the signed-in user's listening stats
//! (docs/specs/player-phase-d.md). Audio hours come from the play actions
//! every client synced; skipped time from the web player's counters.
//!
//! Only the caller's own rows are read. The response carries podcast titles
//! and ids, never a feed or episode URL.

use axum::{
    Extension, Json,
    extract::{Query, State},
    http::StatusCode,
};
use chrono::Utc;
use serde::Deserialize;

use rpodder_core::listening::{Period, Summary, summarize};
use rpodder_core::repo::ListeningRepo;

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

#[derive(Deserialize)]
pub struct ListeningQuery {
    period: Option<String>,
}

/// GET /api/2/me/listening?period=30d|year|all
///
/// `period` defaults to `year`; any other value is `400`. `500` on a
/// database error.
pub async fn listening(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Query(q): Query<ListeningQuery>,
) -> Result<Json<Summary>, StatusCode> {
    let period = match q.period.as_deref() {
        None => Period::Year,
        Some(s) => Period::parse(s).ok_or(StatusCode::BAD_REQUEST)?,
    };
    let today = Utc::now().date_naive();
    let user_id = auth_user.0.id;
    let data = with_repo!(state, |repo| {
        ListeningRepo::listening_data(&repo, user_id, period.first_day(today)).await
    })
    .map_err(|e| {
        tracing::warn!(error = %e, "listening stats failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(Json(summarize(period, today, data)))
}
