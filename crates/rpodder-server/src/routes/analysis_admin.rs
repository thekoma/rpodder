//! Admin view and controls of audio analysis: `GET /api/admin/analysis`,
//! `POST /api/admin/analysis/reanalyse` and `POST /api/admin/analysis/purge`.
//! The CLI (`rpodder analysis …`) shares the helpers below.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{AnalysisRepo, PodcastRepo, SegmentRepo};
use rpodder_core::types::{AnalysisStats, ReportedSegment};
use rpodder_core::url::normalize_url;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

use crate::analysis::{self, AnalysisSettings};
use crate::state::AppState;

macro_rules! with_repo {
    ($db:expr, |$repo:ident| $body:expr) => {
        match $db {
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

/// Failed or unsupported jobs listed in the admin view.
const RECENT_ERRORS: i64 = 10;
/// Reported segments listed in the admin view.
const RECENT_REPORTS: i64 = 10;

#[derive(Deserialize)]
pub struct PodcastParam {
    pub podcast: Option<String>,
}

#[derive(Serialize)]
pub struct AdminAnalysis {
    pub enabled: bool,
    pub workers: usize,
    pub daily_cap_bytes: Option<i64>,
    #[serde(flatten)]
    pub stats: AnalysisStats,
    /// The most recently reported segments (titles only).
    pub recent_reports: Vec<ReportedSegment>,
}

/// What a reanalyse or purge applies to.
pub enum Scope {
    All,
    Podcast(Uuid),
    /// A podcast URL that matches no podcast: never "all".
    Unknown,
}

impl Scope {
    pub(crate) fn podcast_id(&self) -> Option<Uuid> {
        match self {
            Scope::Podcast(id) => Some(*id),
            Scope::All | Scope::Unknown => None,
        }
    }
}

/// Resolve the optional `podcast` URL of a request.
pub async fn scope(db: &Db, podcast_url: Option<&str>) -> Result<Scope, AppError> {
    let Some(url) = podcast_url else {
        return Ok(Scope::All);
    };
    let url = normalize_url(url);
    let podcast = with_repo!(db, |repo| PodcastRepo::find_by_url(&repo, &url).await)?;
    Ok(podcast.map_or(Scope::Unknown, |p| Scope::Podcast(p.id)))
}

/// Statistics for the current UTC day, with the newest errors.
pub async fn stats(db: &Db) -> Result<AnalysisStats, AppError> {
    let today = Utc::now().date_naive();
    with_repo!(db, |repo| AnalysisRepo::stats(&repo, today, RECENT_ERRORS)
        .await)
}

/// Re-queue the analysed, failed and unsupported jobs in `scope`.
pub async fn requeue(db: &Db, scope: &Scope) -> Result<u64, AppError> {
    let podcast_id = scope.podcast_id();
    with_repo!(db, |repo| AnalysisRepo::requeue(
        &repo,
        podcast_id,
        Utc::now()
    )
    .await)
}

/// Delete the analysis data in `scope`.
pub async fn purge(db: &Db, scope: &Scope) -> Result<u64, AppError> {
    let podcast_id = scope.podcast_id();
    with_repo!(db, |repo| AnalysisRepo::purge(&repo, podcast_id).await)
}

fn internal<E: std::fmt::Display>(e: E) -> StatusCode {
    tracing::warn!(error = %e, "analysis admin request failed");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn resolve(state: &AppState, param: &PodcastParam) -> Result<Scope, StatusCode> {
    match scope(&state.db, param.podcast.as_deref())
        .await
        .map_err(internal)?
    {
        Scope::Unknown => Err(StatusCode::NOT_FOUND),
        known => Ok(known),
    }
}

/// GET /api/admin/analysis
pub async fn status(State(state): State<AppState>) -> Result<Json<AdminAnalysis>, StatusCode> {
    let settings = AnalysisSettings::from(&*state.config);
    let stats = stats(&state.db).await.map_err(internal)?;
    let recent_reports = with_repo!(&*state.db, |repo| {
        SegmentRepo::recent_reports(&repo, RECENT_REPORTS).await
    })
    .map_err(internal)?;
    Ok(Json(AdminAnalysis {
        enabled: analysis::enabled(&state.config),
        workers: settings.workers,
        daily_cap_bytes: settings.daily_cap_bytes,
        stats,
        recent_reports,
    }))
}

/// POST /api/admin/analysis/reanalyse?podcast=<url> (no podcast: all)
pub async fn reanalyse(
    State(state): State<AppState>,
    Query(param): Query<PodcastParam>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let scope = resolve(&state, &param).await?;
    let requeued = requeue(&state.db, &scope).await.map_err(internal)?;
    analysis::notify_work();
    Ok(Json(serde_json::json!({ "requeued": requeued })))
}

/// POST /api/admin/analysis/purge?podcast=<url> (no podcast: all)
pub async fn purge_analysis(
    State(state): State<AppState>,
    Query(param): Query<PodcastParam>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let scope = resolve(&state, &param).await?;
    let _guard = analysis::MATCH_LOCK.lock().await;
    let purged = purge(&state.db, &scope).await.map_err(internal)?;
    Ok(Json(serde_json::json!({ "purged": purged })))
}
