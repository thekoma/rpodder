//! The provider plugins entry (docs/specs/status-plugins.md, "Verification
//! criteria"): P1-P10, P6b and P14 through `GET /api/admin/features` or the
//! snapshot, plus the directory probe.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use serde_json::{Value, json};

use rpodder_core::repo::ProviderRepo;
use rpodder_core::types::{ProviderAccess, ProviderSettings};
use rpodder_db::Db;
use rpodder_provider_sdk::{FakeProvider, Provider};

use super::{TestDir, admin, feature_of, reason};
use crate::features::{FeatureId, State, snapshot};
use crate::providers::dir_is_usable;
use crate::tests::TestApp;

const ID: &str = "plugins";

/// A test app with the SDK's fake built-in (id `fake`, name "Fake") known to
/// the registry and registered.
async fn app_with_fake(config: Value) -> TestApp {
    let fake: Arc<dyn Provider> = Arc::new(FakeProvider::default());
    let app = TestApp::with_builtins(config, vec![fake.clone()]).await;
    app.register(fake).await;
    app
}

async fn save(app: &TestApp, id: &str, enabled: bool) {
    let s = ProviderSettings {
        enabled,
        access: ProviderAccess::All,
        config: "{}".into(),
        users: vec![],
    };
    app.repo()
        .update_provider_settings(id, &s, false, Utc::now())
        .await
        .unwrap();
}

async fn plugins(app: &TestApp) -> Value {
    let root = admin(app, "root").await;
    feature_of(app, &root.cookie, ID).await
}

fn state_reason(f: &Value) -> (&str, &str) {
    (f["state"].as_str().unwrap(), reason(f))
}

// P1
#[tokio::test]
async fn nothing_installed_is_off() {
    let app = TestApp::new().await;
    let f = plugins(&app).await;
    assert_eq!(state_reason(&f), ("off", "No plugins installed"));
    assert_eq!(f["configured"], true);
    assert_eq!(f["settings"], "providers");
    assert!(f["test"].is_null(), "no Test button");
    assert_eq!(f["group"], "integrations");
    let reqs = f["requirements"].as_array().unwrap();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0]["kind"], "needs");
    assert_eq!(reqs[0]["met"], true);
    assert_eq!(reqs[1]["kind"], "better_with");
    assert_eq!(reqs[1]["met"], true);
    let r2 = reqs[1]["label"].as_str().unwrap();
    assert!(r2.starts_with("A writable directory at /"), "{r2}");
    assert!(r2.ends_with("data/providers, to install plugins"), "{r2}");
    assert_eq!(reqs[2]["kind"], "better_with");
    assert!(reqs[2]["met"].is_null(), "not checked");
    let r3 = reqs[2]["label"].as_str().unwrap();
    assert!(
        r3.ends_with("so installed plugins survive a restart"),
        "{r3}"
    );
}

/// P1 without a base URL: still off, with R1 unmet.
#[tokio::test]
async fn nothing_installed_without_base_url_is_off() {
    let app = TestApp::with_config(json!({"base_url": ""})).await;
    let f = plugins(&app).await;
    assert_eq!(state_reason(&f), ("off", "No plugins installed"));
    assert_eq!(f["requirements"][0]["met"], false);
}

// P2
#[tokio::test]
async fn installed_not_enabled_is_off() {
    let app = app_with_fake(json!({})).await;
    let f = plugins(&app).await;
    assert_eq!(state_reason(&f), ("off", "Installed, none enabled: Fake"));
}

// P3
#[tokio::test]
async fn enabled_is_on() {
    let app = app_with_fake(json!({})).await;
    save(&app, "fake", true).await;
    let f = plugins(&app).await;
    assert_eq!(state_reason(&f), ("on", "Enabled: Fake"));
    assert!(f["since"].is_null());
}

// P4
#[tokio::test]
async fn enabled_without_base_url_is_attention() {
    let app = app_with_fake(json!({"base_url": ""})).await;
    save(&app, "fake", true).await;
    let f = plugins(&app).await;
    assert_eq!(
        state_reason(&f),
        (
            "attention",
            "Needs a public base URL for feed links (RPODDER_BASE_URL)"
        )
    );
    assert_eq!(f["requirements"][0]["met"], false);
}

// P5
#[tokio::test]
async fn rejected_credentials_are_attention_since_the_check() {
    let app = app_with_fake(json!({})).await;
    save(&app, "fake", true).await;
    let t = Utc.with_ymd_and_hms(2026, 12, 4, 9, 30, 0).unwrap();
    app.repo()
        .set_health("fake", "auth", Some("x"), t, None)
        .await
        .unwrap();
    let f = plugins(&app).await;
    assert_eq!(
        state_reason(&f),
        ("attention", "Fake: Credentials rejected")
    );
    assert_eq!(f["since"], "2026-12-04T09:30:00Z");
}

async fn disable_by_update(app: &TestApp, id: &str) {
    app.repo()
        .reconcile_provider(id, "{}", "1.0.0", 1, Some("detail"), Utc::now())
        .await
        .unwrap();
}

// P6 and P6b
#[tokio::test]
async fn update_notice_is_attention_until_saved() {
    let app = app_with_fake(json!({})).await;
    let root = admin(&app, "root").await;
    disable_by_update(&app, "fake").await;
    let f = feature_of(&app, &root.cookie, ID).await;
    assert_eq!(
        state_reason(&f),
        (
            "attention",
            "Fake: disabled by an update; fill in its settings"
        )
    );

    // Saving it, even left off, clears the notice.
    save(&app, "fake", false).await;
    let row = app.repo().get_provider("fake").await.unwrap().unwrap();
    assert_eq!(row.disabled_reason, None);
    assert_eq!(row.disabled_detail, None);
    let f = feature_of(&app, &root.cookie, ID).await;
    assert_eq!(state_reason(&f), ("off", "Installed, none enabled: Fake"));
}

async fn installed_from_github(app: &TestApp, id: &str, enabled: bool) {
    let now = Utc::now();
    app.repo().ensure_provider(id, now).await.unwrap();
    app.repo()
        .set_install(id, Some("owner/ghost"), Some("v1.0.0"), now)
        .await
        .unwrap();
    save(app, id, enabled).await;
}

// P7 and P8
#[tokio::test]
async fn enabled_github_plugin_without_entry_is_failing() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    installed_from_github(&app, "ghost", true).await;
    let f = feature_of(&app, &root.cookie, ID).await;
    assert_eq!(state_reason(&f), ("failing", "Not loaded: ghost"));

    // Remove clears the install: the row is a leftover.
    app.repo()
        .set_install("ghost", None, None, Utc::now())
        .await
        .unwrap();
    let f = feature_of(&app, &root.cookie, ID).await;
    assert_eq!(state_reason(&f), ("off", "No plugins installed"));
}

// P9
#[tokio::test]
async fn more_troubles_add_a_count() {
    let app = app_with_fake(json!({})).await;
    save(&app, "fake", true).await;
    app.repo()
        .set_health("fake", "limited", None, Utc::now(), None)
        .await
        .unwrap();
    installed_from_github(&app, "ghost2", false).await;
    disable_by_update(&app, "ghost2").await;
    let f = plugins(&app).await;
    assert_eq!(
        state_reason(&f),
        ("attention", "Fake: Rate limited (+1 more)")
    );
}

// P10
#[tokio::test]
async fn unusable_directory_is_an_unmet_better_with() {
    let app = TestApp::new().await;
    app.state.providers.set_dir_usable(false);
    let f = plugins(&app).await;
    assert_eq!(state_reason(&f), ("off", "No plugins installed"));
    assert_eq!(f["requirements"][1]["met"], false);
}

// P14
#[tokio::test]
async fn unreadable_plugin_list_is_off() {
    let app = TestApp::new().await;
    if let Db::Sqlite(pool) = &*app.state.db {
        pool.close().await;
    }
    let snap = snapshot(&app.state, Utc::now()).await;
    let f = snap
        .features
        .iter()
        .find(|f| f.id == FeatureId::Plugins)
        .unwrap();
    assert_eq!(f.state, State::Off);
    assert_eq!(f.reason, "Couldn't read the plugin list");
}

#[test]
fn dir_is_usable_probes_and_cleans_up() {
    let dir = TestDir::new();
    assert!(dir_is_usable(&dir.0));
    let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().collect();
    assert!(left.is_empty(), "the probe file is removed");

    let file = dir.0.join("not-a-dir");
    std::fs::write(&file, "x").unwrap();
    assert!(!dir_is_usable(&file));
}
