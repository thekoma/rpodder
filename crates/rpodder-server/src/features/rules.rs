//! The state rules of each feature (docs/specs/server-status-settings.md,
//! "State per feature"): whether the env asks for it, its lamp, its reason
//! and its requirements.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use tracing::warn;

use rpodder_core::repo::AnalysisRepo;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

use super::{
    EVIDENCE_WINDOW_HOURS, Failure, FeatureId, MIB, Requirement, RequirementKind, State,
    TestOutcome, cache_evidence, fmt_bytes, test_failure,
};
use crate::analysis;
use crate::cache::{self, EpisodeCache};
use crate::config::AppConfig;
use crate::state::AppState;

mod plugins;

/// What a feature's rules decided.
pub(super) struct Eval {
    pub(super) in_build: bool,
    pub(super) configured: bool,
    pub(super) state: State,
    pub(super) reason: String,
    pub(super) since: Option<DateTime<Utc>>,
    pub(super) requirements: Vec<Requirement>,
}

impl Eval {
    fn new(
        configured: bool,
        state: State,
        reason: impl Into<String>,
        requirements: Vec<Requirement>,
    ) -> Self {
        Self {
            in_build: true,
            configured,
            state,
            reason: reason.into(),
            since: None,
            requirements,
        }
    }

    fn failing(configured: bool, (reason, since): Failure, requirements: Vec<Requirement>) -> Self {
        Self::new(configured, State::Failing, reason, requirements).since(since)
    }

    fn since(self, since: Option<DateTime<Utc>>) -> Self {
        Self { since, ..self }
    }

    fn not_in_build() -> Self {
        Self {
            in_build: false,
            ..Self::new(false, State::Off, "Not in this build", Vec::new())
        }
    }
}

fn needs(label: impl Into<String>, met: bool) -> Requirement {
    Requirement {
        kind: RequirementKind::Needs,
        label: label.into(),
        met: Some(met),
    }
}

fn better_with(label: impl Into<String>, met: bool) -> Requirement {
    Requirement {
        kind: RequirementKind::BetterWith,
        label: label.into(),
        met: Some(met),
    }
}

/// Off when not configured, then a failed Test, then the first unmet need,
/// then on. `better_with` never changes the state.
fn standard(
    configured: bool,
    off: &str,
    failure: Option<Failure>,
    requirements: Vec<Requirement>,
    on: String,
) -> Eval {
    if !configured {
        return Eval::new(false, State::Off, off, requirements);
    }
    if let Some(failure) = failure {
        return Eval::failing(true, failure, requirements);
    }
    let unmet = requirements
        .iter()
        .find(|r| r.kind == RequirementKind::Needs && r.met == Some(false))
        .map(|r| r.label.clone());
    match unmet {
        Some(label) => Eval::new(true, State::Attention, needs_reason(&label), requirements),
        None => Eval::new(true, State::On, on, requirements),
    }
}

/// "A sender address (…)" → "Needs a sender address (…)", as Server settings says "Off · needs …".
fn needs_reason(label: &str) -> String {
    let mut chars = label.chars();
    let first = chars
        .next()
        .map(|c| c.to_lowercase().to_string())
        .unwrap_or_default();
    format!("Needs {first}{}", chars.as_str())
}

/// `RPODDER_CACHE_BACKEND` trimmed and lowercased, as the cache reads it.
pub(crate) fn cache_backend(cfg: &AppConfig) -> String {
    cfg.cache_backend.trim().to_ascii_lowercase()
}

/// The env asks for the feature (a broken feature is configured too).
pub fn configured(id: FeatureId, cfg: &AppConfig) -> bool {
    match id {
        FeatureId::Cache => !matches!(cache_backend(cfg).as_str(), "" | "off"),
        FeatureId::Analysis => analysis::enabled(cfg),
        FeatureId::Sso => cfg.oauth_configured(),
        FeatureId::Email => cfg.smtp_configured(),
        FeatureId::Registration | FeatureId::Directory => true,
        // The Providers section of Server settings always exists.
        FeatureId::Plugins => true,
        FeatureId::PodcastIndex => cfg.podcastindex_configured(),
        FeatureId::Metrics => cfg.metrics_enabled,
        FeatureId::WebUi => cfg!(feature = "web-ui"),
    }
}

pub(super) async fn evaluate(state: &AppState, id: FeatureId, now: DateTime<Utc>) -> Eval {
    let cfg = &*state.config;
    let on = configured(id, cfg);
    let test = || test_failure(state.feature_tests.last(id));
    match id {
        FeatureId::Cache => cache_eval(state, now).await,
        FeatureId::Analysis => analysis_eval(state, now).await,
        FeatureId::Sso => standard(
            on,
            "Not configured",
            test(),
            sso_requirements(cfg),
            format!("Provider: {}", cfg.oauth_provider_name),
        ),
        FeatureId::Email => standard(
            on,
            "Not configured",
            test(),
            vec![needs(
                "A sender address (RPODDER_SMTP_FROM)",
                !cfg.smtp_from.is_empty(),
            )],
            "SMTP server set".to_string(),
        ),
        FeatureId::Registration => registration_eval(cfg),
        FeatureId::Directory if cfg.public_directory => {
            Eval::new(true, State::On, "Open to visitors", Vec::new())
        }
        FeatureId::Directory => Eval::new(true, State::Off, "Behind sign-in", Vec::new()),
        FeatureId::PodcastIndex => standard(
            on,
            "Not configured",
            test(),
            Vec::new(),
            "Search and trending on".to_string(),
        ),
        FeatureId::Plugins => plugins::plugins_eval(state).await,
        FeatureId::Metrics => standard(
            on,
            "Off",
            None,
            Vec::new(),
            format!("Serving /metrics on port {}", cfg.metrics_port),
        ),
        FeatureId::WebUi if on => Eval::new(true, State::On, "Built in", Vec::new()),
        FeatureId::WebUi => Eval::not_in_build(),
    }
}

fn sso_requirements(cfg: &AppConfig) -> Vec<Requirement> {
    vec![
        needs(
            "Issuer URL, client id and client secret",
            !cfg.oauth_client_secret.is_empty(),
        ),
        needs(
            "A public base URL for the callback (RPODDER_BASE_URL)",
            !cfg.base_url.is_empty(),
        ),
    ]
}

/// Mirrors `routes::registration::register`: case-sensitive, untrimmed.
fn registration_eval(cfg: &AppConfig) -> Eval {
    let email = cfg.smtp_configured();
    let reset = || vec![better_with("Email for password reset", email)];
    match cfg.registration.as_str() {
        "closed" => Eval::new(
            true,
            State::Off,
            "Closed: admins create accounts",
            Vec::new(),
        ),
        "invite" => standard(
            true,
            "",
            None,
            vec![needs("Email (SMTP) for confirmation links", email)],
            "Invite: sign-up confirms by email".to_string(),
        ),
        "open" => Eval::new(true, State::On, "Open: anyone can sign up", reset()),
        _ => Eval::new(
            true,
            State::Attention,
            "RPODDER_REGISTRATION is not open, closed or invite, so sign-up is open",
            reset(),
        ),
    }
}

/// The same accessors as `GET /api/admin/cache`, so the lamp and the form
/// cannot disagree. First match wins.
async fn cache_eval(state: &AppState, now: DateTime<Utc>) -> Eval {
    let configured = configured(FeatureId::Cache, &state.config);
    let status = &state.cache_status;
    let test = state.feature_tests.last(FeatureId::Cache);
    let requirements = cache_requirements(&state.config, status.problem.is_none());
    if let Some(problem) = &status.problem {
        let passed = test.is_some_and(|t| t.outcome == TestOutcome::Ok);
        let tail = if passed {
            "The Test passes now: restart to apply."
        } else {
            "Fix it and restart."
        };
        let reason = format!("{problem}. {tail}");
        return Eval::new(configured, State::Failing, reason, requirements);
    }
    let Some(cache) = state.cache.as_ref().filter(|_| configured) else {
        let reason = "No cache backend: episodes play from the publisher";
        return Eval::new(false, State::Off, reason, requirements);
    };
    if !cache.enabled() {
        let reason = "Switched off in Server settings";
        return Eval::new(true, State::Off, reason, requirements);
    }
    if let Some(failure) = cache_evidence(cache.last_store(), test, now) {
        return Eval::failing(true, failure, requirements);
    }
    if let Some(reason) = low_space(state, cache) {
        return Eval::new(true, State::Attention, reason, requirements);
    }
    if let Some((reason, at)) = recent_warning(&state.db, now).await {
        return Eval::new(true, State::Attention, reason, requirements).since(Some(at));
    }
    let kind = if cache.store().is_disk() {
        "Disk"
    } else {
        "S3"
    };
    let location = status.location.as_deref().unwrap_or_default();
    Eval::new(
        true,
        State::On,
        format!("{kind} · {location}"),
        requirements,
    )
}

fn cache_requirements(cfg: &AppConfig, no_problem: bool) -> Vec<Requirement> {
    let req = match cache_backend(cfg).as_str() {
        "" | "off" => needs("A disk volume or an S3 bucket", false),
        "disk" => needs(
            format!("A writable volume at {}", cfg.cache_dir),
            no_problem,
        ),
        "s3" => needs("Endpoint, bucket and keys that S3 accepts", no_problem),
        _ => needs("A known backend: disk or s3", false),
    };
    vec![req]
}

/// Disk, a margin above 0, and free space below it.
fn low_space(state: &AppState, cache: &EpisodeCache) -> Option<String> {
    if !cache.store().is_disk() {
        return None;
    }
    let margin = u64::try_from(state.settings.cache().low_space_bytes)
        .ok()
        .filter(|m| *m > 0)?;
    let free = cache.store().free_bytes().filter(|f| *f < margin)?;
    Some(format!(
        "Low disk space: {} free, margin {}",
        fmt_bytes(free),
        fmt_bytes(margin)
    ))
}

/// The eviction warning, when it is less than 24 h old. The reason carries
/// no time: the card appends `ago(since)`.
async fn recent_warning(db: &Db, now: DateTime<Utc>) -> Option<(String, DateTime<Utc>)> {
    let warning = match cache::read_warning(db).await {
        Ok(warning) => warning?,
        Err(e) => {
            warn!(error = %e, "feature status: cannot read the cache warning");
            return None;
        }
    };
    let at = DateTime::parse_from_rfc3339(warning["at"].as_str()?)
        .ok()?
        .with_timezone(&Utc);
    if now - at >= Duration::hours(EVIDENCE_WINDOW_HOURS) {
        return None;
    }
    let why = if warning["reason"] == "max_gb" {
        " (cap reached)"
    } else {
        " (disk below the margin)"
    };
    Some((format!("Copies deleted for space{why}"), at))
}

async fn analysis_eval(state: &AppState, now: DateTime<Utc>) -> Eval {
    if !cfg!(feature = "audio-analysis") {
        return Eval::not_in_build();
    }
    let requirements = vec![better_with(
        "Episode cache: a re-analysis reads the stored copy",
        state.cache_on().is_some(),
    )];
    if !analysis::enabled(&state.config) {
        let reason = "Off: RPODDER_AUDIO_ANALYSIS_ENABLED is false";
        return Eval::new(false, State::Off, reason, requirements);
    }
    let live = state.settings.analysis();
    let workers = match live.workers {
        1 => "1 worker".to_string(),
        n => format!("{n} workers"),
    };
    let Some(cap) = live.daily_cap_bytes else {
        return Eval::new(true, State::On, workers, requirements);
    };
    match usage_for(&state.db, now.date_naive()).await {
        Ok(used) if used >= cap => {
            let reason = format!(
                "Daily download cap reached ({} MB of {} MB today); resumes at 00:00 UTC",
                whole_mb(used),
                whole_mb(cap)
            );
            Eval::new(true, State::Attention, reason, requirements)
        }
        Ok(used) => {
            let today = format!("{} MB of {} MB today", whole_mb(used), whole_mb(cap));
            Eval::new(
                true,
                State::On,
                format!("{workers} · {today}"),
                requirements,
            )
        }
        Err(e) => {
            warn!(error = %e, "feature status: cannot read today's analysis usage");
            Eval::new(true, State::On, workers, requirements)
        }
    }
}

/// MiB, rounded down.
fn whole_mb(bytes: i64) -> u64 {
    u64::try_from(bytes).unwrap_or(0) / MIB
}

async fn usage_for(db: &Db, day: NaiveDate) -> rpodder_core::repo::Result<i64> {
    match db {
        Db::Postgres(pool) => AnalysisRepo::usage_for(&PgRepo::new(pool.clone()), day).await,
        Db::Sqlite(pool) => AnalysisRepo::usage_for(&SqliteRepo::new(pool.clone()), day).await,
    }
}
