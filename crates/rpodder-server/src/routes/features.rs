//! `GET /api/admin/features` and `POST /api/admin/features/{id}/test`
//! (docs/specs/server-status-settings.md). Both sit in the `admin` router
//! group: anonymous callers get 401, non-admins 403.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use tracing::info;

use crate::features::{self, FeatureId, FeatureView, Snapshot, TestOutcome, probe};
use crate::state::AppState;

/// A Test gets this long; then it is `could_not_check` and nothing is
/// recorded.
const TEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Serialize)]
struct TestResponse {
    outcome: TestOutcome,
    /// RFC 3339, seconds, `Z`.
    at: String,
    /// The card recomputed after recording the outcome.
    feature: FeatureView,
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// GET /api/admin/features: the catalogue with each feature's state.
pub async fn list(State(state): State<AppState>) -> Json<Snapshot> {
    Json(features::snapshot(&state, Utc::now()).await)
}

/// POST /api/admin/features/{id}/test. No body: every endpoint and
/// credential comes from the configuration.
pub async fn test(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(feature) = FeatureId::parse(&id)
        .map(features::find)
        .filter(|f| f.has_test)
    else {
        return error(StatusCode::NOT_FOUND, "unknown feature");
    };
    if !features::configured(feature.id, &state.config) {
        return error(StatusCode::CONFLICT, "not configured");
    }
    let outcome = run_probe(feature.id, &state).await;
    let at = Utc::now();
    state.feature_tests.record(feature.id, outcome, at);
    // Never an error value: reqwest errors print URLs.
    info!(feature = feature.id.as_str(), outcome = ?outcome, "feature test");
    Json(TestResponse {
        outcome,
        at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
        feature: features::feature_view(&state, feature, Utc::now()).await,
    })
    .into_response()
}

/// The probe runs in its own task: when the timeout expires the task runs
/// on to its end (an S3 probe still deletes its object) and its result is
/// dropped. A timeout or a panic is `could_not_check`.
async fn run_probe(id: FeatureId, state: &AppState) -> TestOutcome {
    let task = tokio::spawn(probe::run(id, state.config.clone()));
    match tokio::time::timeout(TEST_TIMEOUT, task).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) | Err(_) => TestOutcome::CouldNotCheck,
    }
}
