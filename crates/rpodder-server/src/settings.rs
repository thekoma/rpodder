//! Instance settings an admin can change at run time (docs/specs/episode-cache.md,
//! "Part 1: settings"). The configuration (env, TOML or the built-in default)
//! is the default, and a row in `instance_settings` overrides it. Readers take
//! a snapshot with [`LiveSettings::analysis`], [`LiveSettings::cache`] or
//! [`LiveSettings::images`]; an
//! admin update rebuilds it, so no restart is needed. There is no periodic
//! reload: the only writers are this process's admin PUT and the cache's
//! `state.*` warning, which is ignored here.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};

use anyhow::Context;
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::InstanceSettingsRepo;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

use crate::analysis::AnalysisSettings;
use crate::config::AppConfig;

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

const GIB: i64 = 1 << 30;
const MIB: i64 = 1 << 20;
/// Groups a patch may hold. `state.*` keys belong to the server.
const GROUPS: [&str; 3] = ["analysis", "cache", "images"];
const STATE_PREFIX: &str = "state.";

/// One admin-editable setting.
pub struct Setting {
    /// `<group>.<name>`, as stored and as an error's `field`.
    pub key: &'static str,
    pub min: i64,
    pub max: i64,
    get: fn(&AppConfig) -> i64,
    set: fn(&mut AppConfig, i64),
}

impl Setting {
    pub fn group(&self) -> &'static str {
        self.key
            .split_once('.')
            .map_or(self.key, |(group, _)| group)
    }

    pub fn name(&self) -> &'static str {
        self.key.split_once('.').map_or(self.key, |(_, name)| name)
    }

    fn contains(&self, v: i64) -> bool {
        (self.min..=self.max).contains(&v)
    }

    /// The value of `cfg`, clamped to the range.
    fn clamped(&self, cfg: &AppConfig) -> i64 {
        (self.get)(cfg).clamp(self.min, self.max)
    }
}

fn from_u64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Stored values are range-checked before they are set, so these never saturate.
fn to_u32(v: i64) -> u32 {
    u32::try_from(v.max(0)).unwrap_or(u32::MAX)
}

fn to_u64(v: i64) -> u64 {
    u64::try_from(v.max(0)).unwrap_or(0)
}

static BACKFILL_EPISODES: Setting = Setting {
    key: "analysis.backfill_episodes",
    min: 1,
    max: 50,
    get: |c| i64::from(c.analysis_backfill_episodes),
    set: |c, v| c.analysis_backfill_episodes = to_u32(v),
};
static EPISODES_PER_PODCAST: Setting = Setting {
    key: "analysis.episodes_per_podcast",
    min: 3,
    max: 200,
    get: |c| i64::from(c.analysis_episodes_per_podcast),
    set: |c, v| c.analysis_episodes_per_podcast = to_u32(v),
};
static DAILY_MB: Setting = Setting {
    key: "analysis.daily_mb",
    min: -1,
    max: 1_000_000,
    get: |c| c.analysis_daily_mb,
    set: |c, v| c.analysis_daily_mb = v,
};
static USER_DAILY_MB: Setting = Setting {
    key: "analysis.user_daily_mb",
    min: -1,
    max: 1_000_000,
    get: |c| c.analysis_user_daily_mb,
    set: |c, v| c.analysis_user_daily_mb = v,
};
static MAX_RATE_KB: Setting = Setting {
    key: "analysis.max_rate_kb",
    min: 0,
    max: 1_000_000,
    get: |c| from_u64(c.analysis_max_rate_kb),
    set: |c, v| c.analysis_max_rate_kb = to_u64(v),
};
static MAX_EPISODE_MB: Setting = Setting {
    key: "analysis.max_episode_mb",
    min: 1,
    max: 4096,
    get: |c| from_u64(c.analysis_max_episode_mb),
    set: |c, v| c.analysis_max_episode_mb = to_u64(v),
};
static RETENTION_DAYS: Setting = Setting {
    key: "cache.retention_days",
    min: 1,
    max: 365,
    get: |c| from_u64(c.cache_retention_days),
    set: |c, v| c.cache_retention_days = to_u64(v),
};
static MAX_GB: Setting = Setting {
    key: "cache.max_gb",
    min: 1,
    max: 100_000,
    get: |c| from_u64(c.cache_max_gb),
    set: |c, v| c.cache_max_gb = to_u64(v),
};
static LOW_SPACE_GB: Setting = Setting {
    key: "cache.low_space_gb",
    min: 0,
    max: 100_000,
    get: |c| from_u64(c.cache_low_space_gb),
    set: |c, v| c.cache_low_space_gb = to_u64(v),
};
static PREFETCH_EPISODES: Setting = Setting {
    key: "cache.prefetch_episodes",
    min: 0,
    max: 50,
    get: |c| i64::from(c.cache_prefetch_episodes),
    set: |c, v| c.cache_prefetch_episodes = to_u32(v),
};

static CACHE_ENABLED: Setting = Setting {
    key: "cache.enabled",
    min: 0,
    max: 1,
    get: |c| i64::from(c.cache_enabled),
    set: |c, v| c.cache_enabled = v == 1,
};

static IMAGES_MAX_MB: Setting = Setting {
    key: "images.max_mb",
    min: 16,
    max: 100_000,
    get: |c| from_u64(c.images_max_mb),
    set: |c, v| c.images_max_mb = to_u64(v),
};
static IMAGES_RETENTION_DAYS: Setting = Setting {
    key: "images.retention_days",
    min: 1,
    max: 365,
    get: |c| i64::from(c.images_retention_days),
    set: |c, v| c.images_retention_days = to_u32(v),
};

/// Every editable setting, in the order the admin API lists them.
pub static SETTINGS: [&Setting; 13] = [
    &BACKFILL_EPISODES,
    &EPISODES_PER_PODCAST,
    &DAILY_MB,
    &USER_DAILY_MB,
    &MAX_RATE_KB,
    &MAX_EPISODE_MB,
    &RETENTION_DAYS,
    &MAX_GB,
    &LOW_SPACE_GB,
    &CACHE_ENABLED,
    &PREFETCH_EPISODES,
    &IMAGES_RETENTION_DAYS,
    &IMAGES_MAX_MB,
];

fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().copied().find(|s| s.key == key)
}

/// The cache limits in effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheLimits {
    pub retention_days: i64,
    pub max_bytes: i64,
    /// Disk only; 0 = off.
    pub low_space_bytes: i64,
    /// The instance switch: off stops every read and store, not eviction.
    pub enabled: bool,
    /// Newest plugin episodes without a public audio link downloaded ahead
    /// per followed podcast; 0 = only on play (docs/specs/provider-media.md).
    pub prefetch_episodes: u32,
}

/// Configuration values outside the range are clamped to it.
impl From<&AppConfig> for CacheLimits {
    fn from(cfg: &AppConfig) -> Self {
        Self {
            retention_days: RETENTION_DAYS.clamped(cfg),
            max_bytes: MAX_GB.clamped(cfg).saturating_mul(GIB),
            low_space_bytes: LOW_SPACE_GB.clamped(cfg).saturating_mul(GIB),
            enabled: CACHE_ENABLED.clamped(cfg) == 1,
            prefetch_episodes: to_u32(PREFETCH_EPISODES.clamped(cfg)),
        }
    }
}

/// The image cache limits in effect (docs/specs/image-cache.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageLimits {
    pub max_bytes: u64,
    pub retention_days: u32,
}

/// Configuration values outside the range are clamped to it.
impl From<&AppConfig> for ImageLimits {
    fn from(cfg: &AppConfig) -> Self {
        Self {
            max_bytes: to_u64(IMAGES_MAX_MB.clamped(cfg).saturating_mul(MIB)),
            retention_days: to_u32(IMAGES_RETENTION_DAYS.clamped(cfg)),
        }
    }
}

/// One snapshot of the settings in effect.
#[derive(Clone)]
pub struct Effective {
    pub analysis: AnalysisSettings,
    pub cache: CacheLimits,
    pub images: ImageLimits,
    /// Keys with a stored override.
    pub overridden: BTreeSet<&'static str>,
    /// Each key's value as stored, or else as configured, in the units of
    /// its name and before any clamping (`-1` and 0 stay as they are).
    pub values: BTreeMap<&'static str, i64>,
}

/// A patch was refused; nothing was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsError {
    /// The dotted key (or the top-level key) at fault; `None` when the patch
    /// is not an object.
    pub field: Option<String>,
    pub message: String,
}

impl SettingsError {
    fn at(field: &str, message: impl Into<String>) -> Self {
        Self {
            field: Some(field.to_string()),
            message: message.into(),
        }
    }
}

/// Why [`LiveSettings::update`] failed.
#[derive(Debug)]
pub enum UpdateError {
    /// The patch was refused; nothing was written.
    Invalid(SettingsError),
    Db(AppError),
}

pub struct LiveSettings {
    inner: RwLock<Effective>,
    defaults: AppConfig,
    /// Serialises updates, so a slower rebuild never replaces a newer one.
    writes: tokio::sync::Mutex<()>,
}

impl LiveSettings {
    /// The configuration with the stored overrides applied.
    pub async fn load(cfg: &AppConfig, db: &Db) -> anyhow::Result<Arc<Self>> {
        let rows = all_settings(db)
            .await
            .context("reading instance settings")?;
        Ok(Arc::new(Self::build(cfg, &rows)))
    }

    /// The configuration alone, without reading the database (the CLI).
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    pub fn from_config(cfg: &AppConfig) -> Arc<Self> {
        Arc::new(Self::build(cfg, &[]))
    }

    /// `analysis` in place of the configured analysis settings (tests).
    #[cfg(test)]
    pub fn fixed(analysis: AnalysisSettings) -> Arc<Self> {
        let cfg: AppConfig =
            serde_json::from_value(serde_json::json!({})).expect("every field has a default");
        let live = Self::build(&cfg, &[]);
        live.inner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .analysis = analysis;
        Arc::new(live)
    }

    fn build(cfg: &AppConfig, rows: &[(String, String)]) -> Self {
        Self {
            inner: RwLock::new(effective(cfg, rows)),
            defaults: cfg.clone(),
            writes: tokio::sync::Mutex::new(()),
        }
    }

    fn read(&self) -> RwLockReadGuard<'_, Effective> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn analysis(&self) -> AnalysisSettings {
        self.read().analysis.clone()
    }

    pub fn cache(&self) -> CacheLimits {
        self.read().cache
    }

    pub fn images(&self) -> ImageLimits {
        self.read().images
    }

    pub fn snapshot(&self) -> Effective {
        self.read().clone()
    }

    /// The configured value of `setting`, which a reset returns to.
    pub fn config_value(&self, setting: &Setting) -> i64 {
        (setting.get)(&self.defaults)
    }

    /// `patch`: `{"analysis": {name: int|null}, "cache": {name: int|null},
    /// "images": {name: int|null}}`, every group optional; null removes the override. Everything is
    /// validated first, then written in one transaction, then the snapshot is
    /// rebuilt from the database. An empty patch writes nothing.
    pub async fn update(
        &self,
        db: &Db,
        patch: &serde_json::Value,
        by: Uuid,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), UpdateError> {
        let (sets, removes) = validate(patch).map_err(UpdateError::Invalid)?;
        if sets.is_empty() && removes.is_empty() {
            return Ok(());
        }
        let _writes = self.writes.lock().await;
        with_repo!(db, |repo| {
            InstanceSettingsRepo::apply_settings(&repo, &sets, &removes, Some(by), now).await
        })
        .map_err(UpdateError::Db)?;
        let rows = all_settings(db).await.map_err(UpdateError::Db)?;
        *self.inner.write().unwrap_or_else(PoisonError::into_inner) =
            effective(&self.defaults, &rows);
        let set: Vec<&str> = sets.iter().map(|(key, _)| key.as_str()).collect();
        tracing::info!(%by, ?set, reset = ?removes, "instance settings updated");
        Ok(())
    }
}

/// Every stored row of `instance_settings` as (key, JSON text).
pub(crate) async fn all_settings(db: &Db) -> Result<Vec<(String, String)>, AppError> {
    with_repo!(db, |repo| InstanceSettingsRepo::all_settings(&repo).await)
}

/// `cfg` with every valid stored override applied. A stored value that is
/// not an integer in range, or an unknown key, is skipped with a warning;
/// `state.*` keys are skipped silently.
fn effective(cfg: &AppConfig, rows: &[(String, String)]) -> Effective {
    let mut merged = cfg.clone();
    let mut overridden = BTreeSet::new();
    for (key, json) in rows {
        if key.starts_with(STATE_PREFIX) {
            continue;
        }
        let Some(setting) = find(key) else {
            tracing::warn!(%key, "unknown instance setting skipped");
            continue;
        };
        let stored = serde_json::from_str::<serde_json::Value>(json)
            .ok()
            .and_then(|v| v.as_i64())
            .filter(|&v| setting.contains(v));
        match stored {
            Some(v) => {
                (setting.set)(&mut merged, v);
                overridden.insert(setting.key);
            }
            None => tracing::warn!(%key, "invalid instance setting skipped"),
        }
    }
    Effective {
        analysis: AnalysisSettings::from(&merged),
        cache: CacheLimits::from(&merged),
        images: ImageLimits::from(&merged),
        values: SETTINGS.iter().map(|s| (s.key, (s.get)(&merged))).collect(),
        overridden,
    }
}

/// Upserts as (key, JSON text), and keys to remove.
type Changes = (Vec<(String, String)>, Vec<String>);

/// Check every entry of `patch`; the first fault refuses the whole patch.
fn validate(patch: &serde_json::Value) -> Result<Changes, SettingsError> {
    let Some(groups) = patch.as_object() else {
        return Err(SettingsError {
            field: None,
            message: "invalid body".to_string(),
        });
    };
    let (mut sets, mut removes) = (Vec::new(), Vec::new());
    for (group, names) in groups {
        if !GROUPS.contains(&group.as_str()) {
            return Err(SettingsError::at(group, "Unknown settings group"));
        }
        let Some(names) = names.as_object() else {
            return Err(SettingsError::at(group, "Expected an object of settings"));
        };
        for (name, value) in names {
            let key = format!("{group}.{name}");
            let Some(setting) = find(&key) else {
                return Err(SettingsError::at(&key, "Unknown setting"));
            };
            if value.is_null() {
                removes.push(key);
                continue;
            }
            let Some(v) = value.as_i64() else {
                return Err(SettingsError::at(
                    &key,
                    "Must be a whole number, or null to reset",
                ));
            };
            if !setting.contains(v) {
                let range = format!("Must be between {} and {}", setting.min, setting.max);
                return Err(SettingsError::at(&key, range));
            }
            sets.push((key, v.to_string()));
        }
    }
    Ok((sets, removes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(json: serde_json::Value) -> AppConfig {
        serde_json::from_value(json).unwrap()
    }

    fn rows(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn keys_are_unique_and_in_known_groups() {
        let keys: BTreeSet<&str> = SETTINGS.iter().map(|s| s.key).collect();
        assert_eq!(keys.len(), SETTINGS.len());
        for s in SETTINGS {
            assert!(GROUPS.contains(&s.group()), "{}", s.key);
            assert_eq!(format!("{}.{}", s.group(), s.name()), s.key);
            assert!(s.min <= s.max, "{}", s.key);
        }
    }

    #[test]
    fn config_defaults_without_rows() {
        let e = effective(&config(json!({})), &[]);
        assert!(e.overridden.is_empty());
        assert_eq!(e.values["analysis.backfill_episodes"], 10);
        assert_eq!(e.values["analysis.daily_mb"], -1);
        assert_eq!(e.analysis.daily_cap_bytes, None);
        assert_eq!(
            e.cache,
            CacheLimits {
                retention_days: 30,
                max_bytes: 20 * GIB,
                low_space_bytes: 2 * GIB,
                enabled: true,
                prefetch_episodes: 3,
            }
        );
        assert_eq!(e.values["cache.enabled"], 1);
        assert_eq!(
            e.images,
            ImageLimits {
                max_bytes: 512 << 20,
                retention_days: 90,
            }
        );
    }

    #[test]
    fn image_limits_follow_rows_and_clamp() {
        let e = effective(
            &config(json!({"images_max_mb": 1})),
            &rows(&[("images.retention_days", "7")]),
        );
        assert_eq!(e.images.max_bytes, 16 << 20, "clamped to 16");
        assert_eq!(e.images.retention_days, 7);
        assert_eq!(e.values["images.max_mb"], 1, "shown as configured");
        let e = effective(&config(json!({})), &rows(&[("images.max_mb", "1024")]));
        assert_eq!(e.images.max_bytes, 1024 << 20);
        assert!(e.overridden.contains("images.max_mb"));
        assert!(validate(&json!({"images": {"max_mb": 15}})).is_err());
        assert!(validate(&json!({"images": {"retention_days": 366}})).is_err());
        assert!(validate(&json!({"images": {"max_mb": 16, "retention_days": null}})).is_ok());
    }

    #[test]
    fn cache_enabled_follows_config_and_rows() {
        let off = effective(&config(json!({"cache_enabled": false})), &[]);
        assert!(!off.cache.enabled);
        assert_eq!(off.values["cache.enabled"], 0);

        let row = effective(&config(json!({})), &rows(&[("cache.enabled", "0")]));
        assert!(!row.cache.enabled);
        assert!(row.overridden.contains("cache.enabled"));

        let bad = effective(&config(json!({})), &rows(&[("cache.enabled", "2")]));
        assert!(bad.cache.enabled);
        assert!(bad.overridden.is_empty());
    }

    #[test]
    fn validate_cache_enabled() {
        let err = validate(&json!({"cache": {"enabled": 2}})).unwrap_err();
        assert_eq!(err.field, Some("cache.enabled".into()));
        for value in [json!(0), json!(1), json!(null)] {
            assert!(validate(&json!({"cache": {"enabled": value}})).is_ok());
        }
    }

    #[test]
    fn stored_values_override_and_clamp_like_config() {
        let e = effective(
            &config(json!({"analysis_daily_mb": 100})),
            &rows(&[
                ("analysis.daily_mb", "0"),
                ("analysis.user_daily_mb", "3"),
                ("analysis.max_rate_kb", "0"),
                ("analysis.max_episode_mb", "8"),
                ("cache.max_gb", "40"),
                ("cache.low_space_gb", "0"),
            ]),
        );
        // 0 and -1 mean no cap; shown as stored.
        assert_eq!(e.values["analysis.daily_mb"], 0);
        assert_eq!(e.analysis.daily_cap_bytes, None);
        assert_eq!(e.analysis.user_cap_bytes, Some(3 << 20));
        assert_eq!(e.analysis.max_rate_bytes, None);
        assert_eq!(e.analysis.max_episode_bytes, 8 << 20);
        assert_eq!(e.cache.max_bytes, 40 * GIB);
        assert_eq!(e.cache.low_space_bytes, 0);
        assert_eq!(e.overridden.len(), 6);
    }

    #[test]
    fn invalid_unknown_and_state_rows_are_skipped() {
        let e = effective(
            &config(json!({})),
            &rows(&[
                ("analysis.backfill_episodes", "1.5"),
                ("analysis.episodes_per_podcast", "2"),
                ("analysis.max_episode_mb", "\"8\""),
                ("analysis.gone", "1"),
                ("cache.retention_days", "not json"),
                ("state.cache_warning", "{\"deleted\": 1}"),
            ]),
        );
        assert!(e.overridden.is_empty(), "{:?}", e.overridden);
        assert_eq!(e.analysis.backfill, 10);
        assert_eq!(e.analysis.keep, 20);
        assert_eq!(e.cache.retention_days, 30);
    }

    #[test]
    fn out_of_range_config_is_clamped() {
        let e = effective(
            &config(json!({
                "analysis_episodes_per_podcast": 1,
                "cache_retention_days": 0,
                "cache_max_gb": 1_000_000,
            })),
            &[],
        );
        // As configured, but clamped where it takes effect.
        assert_eq!(e.values["analysis.episodes_per_podcast"], 1);
        assert_eq!(e.analysis.keep, 3);
        assert_eq!(e.cache.retention_days, 1);
        assert_eq!(e.cache.max_bytes, 100_000 * GIB);
    }

    #[test]
    fn validate_collects_sets_and_removes() {
        let (sets, removes) = validate(&json!({
            "analysis": {"daily_mb": -1, "user_daily_mb": 0, "backfill_episodes": null},
            "cache": {"max_gb": 40},
        }))
        .unwrap();
        assert_eq!(
            sets,
            vec![
                ("analysis.daily_mb".to_string(), "-1".to_string()),
                ("analysis.user_daily_mb".to_string(), "0".to_string()),
                ("cache.max_gb".to_string(), "40".to_string()),
            ]
        );
        assert_eq!(removes, vec!["analysis.backfill_episodes".to_string()]);
        assert_eq!(validate(&json!({})).unwrap(), (vec![], vec![]));
    }

    #[test]
    fn validate_names_the_field_at_fault() {
        let field = |patch: serde_json::Value| validate(&patch).unwrap_err().field;
        assert_eq!(field(json!([])), None);
        assert_eq!(
            field(json!({"state": {"cache_warning": 1}})),
            Some("state".into())
        );
        assert_eq!(field(json!({"cache": 5})), Some("cache".into()));
        assert_eq!(
            field(json!({"analysis": {"workers": 2}})),
            Some("analysis.workers".into())
        );
        assert_eq!(
            field(json!({"cache": {"max_gb": 1.5}})),
            Some("cache.max_gb".into())
        );
        assert_eq!(
            field(json!({"cache": {"max_gb": "40"}})),
            Some("cache.max_gb".into())
        );
        assert_eq!(
            field(json!({"cache": {"retention_days": 366}})),
            Some("cache.retention_days".into())
        );
        assert_eq!(
            field(json!({"analysis": {"daily_mb": -2}})),
            Some("analysis.daily_mb".into())
        );
    }
}
