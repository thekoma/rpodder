//! Server status by feature (docs/specs/server-status-settings.md): the
//! catalogue of optional features, the state of each one, the Test evidence
//! and the `rpodder_feature_state` metric.
//!
//! Nothing here returns or logs a secret, the SMTP host, the OIDC issuer, the
//! PostgreSQL URL, or a feed, enclosure or copy URL.

pub mod probe;
mod recipes;
mod rules;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::Serialize;

use crate::cache::StoreEvent;
use crate::state::AppState;

pub(crate) use rules::cache_backend;
pub use rules::configured;

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
/// Store events older than this are ignored, and so is an older eviction
/// warning.
const EVIDENCE_WINDOW_HOURS: i64 = 24;

/// An absolute URL under the published docs.
macro_rules! docs {
    ($path:literal) => {
        concat!("https://thekoma.github.io/rpodder/", $path)
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureId {
    Cache,
    Analysis,
    Sso,
    Email,
    Registration,
    Directory,
    PodcastIndex,
    Plugins,
    Metrics,
    WebUi,
}

impl FeatureId {
    pub fn as_str(self) -> &'static str {
        match self {
            FeatureId::Cache => "cache",
            FeatureId::Analysis => "analysis",
            FeatureId::Sso => "sso",
            FeatureId::Email => "email",
            FeatureId::Registration => "registration",
            FeatureId::Directory => "directory",
            FeatureId::PodcastIndex => "podcast_index",
            FeatureId::Plugins => "plugins",
            FeatureId::Metrics => "metrics",
            FeatureId::WebUi => "web_ui",
        }
    }

    pub fn parse(s: &str) -> Option<FeatureId> {
        CATALOGUE.iter().map(|f| f.id).find(|id| id.as_str() == s)
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Audio,
    Access,
    Integrations,
    Operations,
}

/// In metric order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Off,
    On,
    Attention,
    Failing,
}

impl State {
    const ALL: [State; 4] = [State::Off, State::On, State::Attention, State::Failing];

    fn as_str(self) -> &'static str {
        match self {
            State::Off => "off",
            State::On => "on",
            State::Attention => "attention",
            State::Failing => "failing",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestOutcome {
    Ok,
    Unreachable,
    Rejected,
    Misconfigured,
    CouldNotCheck,
}

impl TestOutcome {
    /// The words a reason shows after "Test: ".
    fn text(self) -> &'static str {
        match self {
            TestOutcome::Ok => "Ok",
            TestOutcome::Unreachable => "Unreachable",
            TestOutcome::Rejected => "Rejected",
            TestOutcome::Misconfigured => "Misconfigured",
            TestOutcome::CouldNotCheck => "Could not check",
        }
    }
}

/// One way to turn a feature on, as the card's tabs show it.
#[derive(Serialize)]
pub struct Recipe {
    /// e.g. "cache-disk".
    pub id: &'static str,
    /// e.g. "Disk volume"; "" when it is the feature's only recipe.
    pub label: &'static str,
    /// A Helm values file from `deploy/helm/rpodder/ci/`.
    pub helm: Option<&'static str>,
    /// A compose override from `deploy/compose/` (the disk cache only).
    pub compose: Option<&'static str>,
    /// `KEY=value` lines.
    pub env: &'static str,
}

pub struct Feature {
    pub id: FeatureId,
    pub group: Group,
    pub label: &'static str,
    pub summary: &'static str,
    /// The section id on `/settings`.
    pub settings: Option<&'static str>,
    pub has_test: bool,
    /// An absolute URL.
    pub docs: &'static str,
    pub recipes: &'static [Recipe],
}

pub static CATALOGUE: [Feature; 10] = [
    Feature {
        id: FeatureId::Cache,
        group: Group::Audio,
        label: "Episode cache",
        summary: "Stores each episode once and plays it from this server.",
        settings: Some("cache"),
        has_test: true,
        docs: docs!("admin-guide/episode-cache/"),
        recipes: recipes::CACHE,
    },
    Feature {
        id: FeatureId::Analysis,
        group: Group::Audio,
        label: "Audio analysis",
        summary: "Finds intros, outros and ads so players can skip them.",
        settings: Some("analysis"),
        has_test: false,
        docs: docs!("admin-guide/audio-analysis/"),
        recipes: recipes::ANALYSIS,
    },
    Feature {
        id: FeatureId::Sso,
        group: Group::Access,
        label: "Single sign-on",
        summary: "Signs people in with your identity provider.",
        settings: None,
        has_test: true,
        docs: docs!("admin-guide/sso/"),
        recipes: recipes::SSO,
    },
    Feature {
        id: FeatureId::Email,
        group: Group::Access,
        label: "Email (SMTP)",
        summary: "Sends sign-up confirmations and password resets.",
        settings: None,
        has_test: true,
        docs: docs!("admin-guide/user-management/"),
        recipes: recipes::EMAIL,
    },
    Feature {
        id: FeatureId::Registration,
        group: Group::Access,
        label: "Registration",
        summary: "Decides who can create an account.",
        settings: None,
        has_test: false,
        docs: docs!("admin-guide/user-management/"),
        recipes: recipes::REGISTRATION,
    },
    Feature {
        id: FeatureId::Directory,
        group: Group::Access,
        label: "Public directory",
        summary: "Lets visitors browse and search without signing in.",
        settings: None,
        has_test: false,
        docs: docs!("user-guide/discovery/"),
        recipes: recipes::DIRECTORY,
    },
    Feature {
        id: FeatureId::PodcastIndex,
        group: Group::Integrations,
        label: "Podcast Index search",
        summary: "Adds Podcast Index results to search and trending.",
        settings: None,
        has_test: true,
        docs: docs!("admin-guide/external-search/"),
        recipes: recipes::PODCAST_INDEX,
    },
    Feature {
        id: FeatureId::Plugins,
        group: Group::Integrations,
        label: "Provider plugins",
        summary: "Adds podcasts from services that have no public feed.",
        settings: Some("providers"),
        has_test: false,
        docs: docs!("admin-guide/providers/"),
        recipes: recipes::PLUGINS,
    },
    Feature {
        id: FeatureId::Metrics,
        group: Group::Operations,
        label: "Metrics",
        summary: "Serves Prometheus metrics on a separate port.",
        settings: None,
        has_test: false,
        docs: docs!("getting-started/configuration/"),
        recipes: recipes::METRICS,
    },
    Feature {
        id: FeatureId::WebUi,
        group: Group::Operations,
        label: "Web UI",
        summary: "This web interface, built into the server.",
        settings: None,
        has_test: false,
        docs: docs!("getting-started/installation/"),
        recipes: &[],
    },
];

/// The catalogue entry of `id`.
pub fn find(id: FeatureId) -> &'static Feature {
    CATALOGUE
        .iter()
        .find(|f| f.id == id)
        .expect("every FeatureId is in the catalogue")
}

// --- The response (GET /api/admin/features) ---

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementKind {
    Needs,
    BetterWith,
}

#[derive(Debug, Serialize)]
pub struct Requirement {
    pub kind: RequirementKind,
    pub label: String,
    pub met: Option<bool>,
}

#[derive(Serialize)]
pub struct LastTest {
    pub outcome: TestOutcome,
    /// RFC 3339, seconds, `Z`.
    pub at: String,
}

#[derive(Serialize)]
pub struct TestView {
    pub available: bool,
    pub last: Option<LastTest>,
}

#[derive(Serialize)]
pub struct FeatureView {
    pub id: FeatureId,
    pub group: Group,
    pub label: &'static str,
    pub summary: &'static str,
    pub in_build: bool,
    pub configured: bool,
    pub state: State,
    pub reason: String,
    /// RFC 3339, seconds, `Z`.
    pub since: Option<String>,
    pub requirements: Vec<Requirement>,
    pub settings: Option<&'static str>,
    /// `None` when the feature has no Test.
    pub test: Option<TestView>,
    pub docs: &'static str,
    pub recipes: &'static [Recipe],
    /// The recipe id that matches the configuration, so "How to fix it" opens on it; `None` when
    /// the feature has one recipe or none matches.
    pub current_recipe: Option<&'static str>,
}

#[derive(Serialize)]
pub struct CoreView {
    /// SQLite only: the database file as configured.
    pub database_path: Option<String>,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub core: CoreView,
    /// Features in attention or failing.
    pub attention: usize,
    pub features: Vec<FeatureView>,
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

// --- Evidence ---

/// The last Test outcome of each feature, since start-up. `could_not_check`
/// is never recorded.
#[derive(Default)]
pub struct FeatureTests {
    last: Mutex<HashMap<FeatureId, TestRecord>>,
}

#[derive(Clone, Copy, Debug)]
pub struct TestRecord {
    pub outcome: TestOutcome,
    pub at: DateTime<Utc>,
}

impl FeatureTests {
    pub fn last(&self, id: FeatureId) -> Option<TestRecord> {
        self.lock().get(&id).copied()
    }

    /// Ignores `CouldNotCheck`: an inconclusive Test leaves the lamp alone.
    pub fn record(&self, id: FeatureId, outcome: TestOutcome, at: DateTime<Utc>) {
        if outcome == TestOutcome::CouldNotCheck {
            return;
        }
        self.lock().insert(id, TestRecord { outcome, at });
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<FeatureId, TestRecord>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A failure reason and its `since`.
type Failure = (String, Option<DateTime<Utc>>);

const STORE_FAILED: &str =
    "Storing an episode failed; the next stored episode or a passing Test clears this";

/// The cache's newest evidence, when it is a failure. A store event older
/// than 24 h is ignored; a Test record has no window. On equal times the
/// Test wins.
pub(crate) fn cache_evidence(
    store: Option<StoreEvent>,
    test: Option<TestRecord>,
    now: DateTime<Utc>,
) -> Option<Failure> {
    let window = Duration::hours(EVIDENCE_WINDOW_HOURS);
    let store = store.filter(|s| now - s.at <= window);
    match (store, test) {
        (Some(s), Some(t)) if s.at > t.at => store_failure(s),
        (_, Some(t)) => test_failure(Some(t)),
        (Some(s), None) => store_failure(s),
        (None, None) => None,
    }
}

fn store_failure(event: StoreEvent) -> Option<Failure> {
    (!event.ok).then(|| (STORE_FAILED.to_string(), Some(event.at)))
}

/// "Test: <outcome>" for a recorded outcome other than `ok`.
fn test_failure(record: Option<TestRecord>) -> Option<Failure> {
    let record = record.filter(|r| r.outcome != TestOutcome::Ok)?;
    Some((format!("Test: {}", record.outcome.text()), Some(record.at)))
}

/// `b` in GB with one decimal from 1 GiB, else in whole MB.
pub(crate) fn fmt_bytes(b: u64) -> String {
    if b >= GIB {
        format!("{:.1} GB", b as f64 / GIB as f64)
    } else {
        format!("{} MB", b / MIB)
    }
}

/// SQLite: the file of the configured URL, without the scheme or a query.
/// PostgreSQL: `None`, since its URL carries credentials.
pub(crate) fn database_path(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("sqlite://")
        .or_else(|| url.strip_prefix("sqlite:"))?;
    let path = rest.split_once('?').map_or(rest, |(path, _)| path);
    Some(path.to_string())
}

/// The cache's recipe for `RPODDER_CACHE_BACKEND` (trimmed, any case, as the cache reads it).
pub(crate) fn current_recipe(id: FeatureId, cache_backend: &str) -> Option<&'static str> {
    if id != FeatureId::Cache {
        return None;
    }
    match cache_backend.trim().to_ascii_lowercase().as_str() {
        "disk" => Some("cache-disk"),
        "s3" => Some("cache-s3"),
        _ => None,
    }
}

/// One feature's card.
pub async fn feature_view(
    state: &AppState,
    feature: &'static Feature,
    now: DateTime<Utc>,
) -> FeatureView {
    let eval = rules::evaluate(state, feature.id, now).await;
    let test = feature.has_test.then(|| TestView {
        available: eval.configured,
        last: state.feature_tests.last(feature.id).map(|r| LastTest {
            outcome: r.outcome,
            at: rfc3339(r.at),
        }),
    });
    FeatureView {
        id: feature.id,
        group: feature.group,
        label: feature.label,
        summary: feature.summary,
        in_build: eval.in_build,
        configured: eval.configured,
        state: eval.state,
        reason: eval.reason,
        since: eval.since.map(rfc3339),
        requirements: eval.requirements,
        settings: feature.settings,
        test,
        docs: feature.docs,
        recipes: feature.recipes,
        current_recipe: current_recipe(feature.id, &state.config.cache_backend),
    }
}

/// Every feature, in catalogue order. Infallible: a database error inside
/// is logged and that source raises nothing.
pub async fn snapshot(state: &AppState, now: DateTime<Utc>) -> Snapshot {
    let mut features = Vec::with_capacity(CATALOGUE.len());
    for feature in &CATALOGUE {
        features.push(feature_view(state, feature, now).await);
    }
    let attention = features
        .iter()
        .filter(|f| matches!(f.state, State::Attention | State::Failing))
        .count();
    Snapshot {
        core: CoreView {
            database_path: database_path(&state.config.database_url),
        },
        attention,
        features,
    }
}

/// The features in attention or failing, for the Status badge.
pub async fn attention_count(state: &AppState) -> usize {
    snapshot(state, Utc::now()).await.attention
}

/// `rpodder_feature_state`: one line per feature and state, exactly one 1
/// per feature.
pub fn render_metric(snapshot: &Snapshot) -> String {
    let mut out = String::from(
        "# HELP rpodder_feature_state State of each feature; exactly one state per feature is 1\n\
         # TYPE rpodder_feature_state gauge\n",
    );
    for feature in &snapshot.features {
        for state in State::ALL {
            let _ = writeln!(
                out,
                "rpodder_feature_state{{feature=\"{}\",state=\"{}\"}} {}",
                feature.id.as_str(),
                state.as_str(),
                u8::from(feature.state == state)
            );
        }
    }
    out
}
