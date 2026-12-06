//! Admin view and edit of the instance settings: `GET` and
//! `PUT /api/admin/settings` (docs/specs/episode-cache.md, "Part 1: settings"),
//! the episode cache card, `GET /api/admin/cache`, and the Images card,
//! `GET /api/admin/images` (docs/specs/image-cache.md).

use axum::{
    Extension, Json,
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::Utc;
use serde::{Serialize, Serializer};

use crate::analysis;
use crate::cache;
use crate::images;
use crate::middleware::auth::AuthUser;
use crate::settings::{SETTINGS, UpdateError};
use crate::state::AppState;

/// One editable setting, in the units of its name.
#[derive(Serialize)]
pub struct SettingField {
    pub value: i64,
    pub config: i64,
    /// `admin` when a stored override exists, `config` otherwise.
    pub source: &'static str,
    pub min: i64,
    pub max: i64,
}

/// The settings of one group, in table order.
pub struct Group(Vec<(&'static str, SettingField)>);

impl Serialize for Group {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(name, field)| (name, field)))
    }
}

/// Configuration-only values, shown for reference.
#[derive(Serialize)]
pub struct Fixed {
    pub analysis_enabled: bool,
    pub analysis_workers: usize,
    pub analysis_start_delay_max_minutes: u64,
    pub cache_backend: String,
}

#[derive(Serialize)]
pub struct AdminSettings {
    pub analysis: Group,
    pub cache: Group,
    pub images: Group,
    pub fixed: Fixed,
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<String>,
}

fn bad_request(error: impl Into<String>, field: Option<String>) -> Response {
    let body = ErrorBody {
        error: error.into(),
        field,
    };
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

fn view(state: &AppState) -> AdminSettings {
    let live = &state.settings;
    let snapshot = live.snapshot();
    let (mut analysis_group, mut cache_group, mut images_group) =
        (Vec::new(), Vec::new(), Vec::new());
    for setting in SETTINGS {
        let field = SettingField {
            value: snapshot
                .values
                .get(setting.key)
                .copied()
                .unwrap_or_else(|| live.config_value(setting)),
            config: live.config_value(setting),
            source: if snapshot.overridden.contains(setting.key) {
                "admin"
            } else {
                "config"
            },
            min: setting.min,
            max: setting.max,
        };
        let group = match setting.group() {
            "cache" => &mut cache_group,
            "images" => &mut images_group,
            _ => &mut analysis_group,
        };
        group.push((setting.name(), field));
    }
    AdminSettings {
        analysis: Group(analysis_group),
        cache: Group(cache_group),
        images: Group(images_group),
        fixed: Fixed {
            analysis_enabled: analysis::enabled(&state.config),
            analysis_workers: snapshot.analysis.workers,
            analysis_start_delay_max_minutes: state.config.analysis_start_delay_max_minutes,
            cache_backend: state.config.cache_backend.clone(),
        },
    }
}

/// GET /api/admin/settings
pub async fn get_settings(State(state): State<AppState>) -> Json<AdminSettings> {
    Json(view(&state))
}

/// PUT /api/admin/settings
/// `{"analysis": {name: int|null}, "cache": {name: int|null}, "images":
/// {name: int|null}}`; null resets to the configuration. Nothing is written unless every entry is valid.
pub async fn put_settings(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    body: Bytes,
) -> Response {
    let Ok(patch) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return bad_request("invalid body", None);
    };
    // Read outside `update`'s lock: two admins switching at once may miss
    // one `resume()`, which only delays pending matches (docs/specs/proxy-toggle.md).
    let before = state.settings.cache().enabled;
    match state
        .settings
        .update(&state.db, &patch, auth_user.0.id, Utc::now())
        .await
    {
        Ok(()) => {
            let after = state.settings.cache().enabled;
            if before != after {
                tracing::info!(by = %auth_user.0.id, enabled = after, "episode cache switched");
                if after && let Some(cache) = &state.cache {
                    cache.resume();
                }
            }
            Json(view(&state)).into_response()
        }
        Err(UpdateError::Invalid(e)) => bad_request(e.message, e.field),
        Err(UpdateError::Db(e)) => {
            tracing::warn!(error = %e, "admin settings update failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The cache limits in effect, in bytes and days.
#[derive(Serialize)]
pub struct CacheLimitsView {
    pub retention_days: i64,
    pub max_bytes: i64,
    pub low_space_bytes: i64,
}

/// The episode cache card.
#[derive(Serialize)]
pub struct AdminCache {
    /// `off`, `disk` or `s3`.
    pub backend: &'static str,
    pub problem: Option<String>,
    /// The cache dir, or `<endpoint>/<bucket>`; never keys.
    #[serde(rename = "where")]
    pub location: Option<String>,
    /// Ready entries and their bytes.
    pub entries: i64,
    pub bytes: i64,
    pub preparing: i64,
    pub oldest_used: Option<String>,
    /// Disk only.
    pub free_bytes: Option<u64>,
    pub limits: CacheLimitsView,
    /// Left by the last eviction pass that deleted entries for space.
    pub warning: Option<serde_json::Value>,
}

/// GET /api/admin/cache. The counts are zero, and the warning null, when the
/// cache is off.
pub async fn get_cache(State(state): State<AppState>) -> Result<Json<AdminCache>, StatusCode> {
    let status = &state.cache_status;
    let limits = state.settings.cache();
    let mut view = AdminCache {
        backend: status.backend,
        problem: status.problem.clone(),
        location: status.location.clone(),
        entries: 0,
        bytes: 0,
        preparing: 0,
        oldest_used: None,
        free_bytes: None,
        limits: CacheLimitsView {
            retention_days: limits.retention_days,
            max_bytes: limits.max_bytes,
            low_space_bytes: limits.low_space_bytes,
        },
        warning: None,
    };
    let Some(cache) = &state.cache else {
        return Ok(Json(view));
    };
    let failed = |e: rpodder_core::error::AppError| {
        tracing::warn!(error = %e, "admin cache view failed");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let usage = cache.usage().await.map_err(failed)?;
    view.entries = usage.entries;
    view.bytes = usage.bytes;
    view.preparing = usage.preparing;
    view.oldest_used = usage
        .oldest_used
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    view.free_bytes = cache.store().free_bytes();
    view.warning = cache::read_warning(&state.db).await.map_err(failed)?;
    Ok(Json(view))
}

/// Ready sources and the bytes of every row that still has files.
#[derive(Serialize)]
pub struct ImagesUsage {
    pub images: i64,
    pub bytes: i64,
}

/// The Images card: what `GET /api/admin/settings` lacks.
#[derive(Serialize)]
pub struct AdminImages {
    pub on: bool,
    pub problem: Option<String>,
    /// `disk` or `s3`; null when the cache is off.
    pub backend: Option<&'static str>,
    /// `RPODDER_IMAGES_DIR`, or `<endpoint>/<bucket>/images/`; never a key.
    #[serde(rename = "where")]
    pub location: Option<String>,
    pub usage: ImagesUsage,
}

/// GET /api/admin/images. The usage is read from the database whether the
/// cache is on or off.
pub async fn get_images(State(state): State<AppState>) -> Result<Json<AdminImages>, StatusCode> {
    let usage = images::usage(&state.db).await.map_err(|e| {
        tracing::warn!(error = %e, "admin images view failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let running = state.images.as_deref();
    Ok(Json(AdminImages {
        on: running.is_some(),
        problem: state.images_problem.clone(),
        backend: running.map(|c| c.backend()),
        location: running.map(|c| c.location()),
        usage: ImagesUsage {
            images: usage.images,
            bytes: usage.bytes,
        },
    }))
}
