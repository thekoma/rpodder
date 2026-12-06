//! Server status by feature (docs/specs/server-status-settings.md,
//! "Verification criteria → Rust"): `GET /api/admin/features`, the Test
//! endpoint, `attention` in `/api/2/me` and the `rpodder_feature_state`
//! metric, through the real router.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{Method, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use chrono::{Duration, SecondsFormat, TimeZone, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, InstanceSettingsRepo, UserRepo};

use super::{TestApp, TestUser};
use crate::cache::s3::tests::{
    AK as S3_AK, BUCKET as S3_BUCKET, REGION as S3_REGION, SK as S3_SK, start_fake,
};
use crate::cache::store::Store;
use crate::cache::{PROBLEM_BACKEND, PROBLEM_DIR, PROBLEM_S3, StoreEvent, WARNING_KEY};
use crate::features::probe::http_outcome;
use crate::features::{
    CATALOGUE, FeatureId, TestOutcome, TestRecord, cache_evidence, current_recipe, database_path,
    fmt_bytes,
};

mod plugins;

const URI: &str = "/api/admin/features";
const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const IDS: [&str; 10] = [
    "cache",
    "analysis",
    "sso",
    "email",
    "registration",
    "directory",
    "podcast_index",
    "plugins",
    "metrics",
    "web_ui",
];

/// A fresh directory under the system temp dir, removed on drop.
struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("rpodder-features-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn admin(app: &TestApp, name: &str) -> TestUser {
    let user = app.create_user(name).await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

async fn features(app: &TestApp, cookie: &str) -> Value {
    let (status, body) = app.get(cookie, URI).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn feature<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {body}"))
}

async fn feature_of(app: &TestApp, cookie: &str, id: &str) -> Value {
    feature(&features(app, cookie).await, id).clone()
}

async fn run_test(app: &TestApp, cookie: &str, id: &str) -> (StatusCode, Value) {
    let uri = format!("{URI}/{id}/test");
    app.post_json(cookie, &uri, Value::Null).await
}

async fn put_settings(app: &TestApp, cookie: &str, patch: Value) {
    let req = Request::builder()
        .method("PUT")
        .uri("/api/admin/settings")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(patch.to_string()))
        .unwrap();
    let (status, _, body) = app.send_full(req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn disk(app: &TestApp) -> &crate::cache::store::DiskStore {
    match app.cache().store() {
        Store::Disk(d) => d,
        Store::S3(_) => unreachable!(),
    }
}

fn reason(f: &Value) -> &str {
    f["reason"].as_str().unwrap()
}

// 1.
#[tokio::test]
async fn features_need_an_admin() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let user = app.create_user("alice").await;

    assert_eq!(app.get("", URI).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get(&user.cookie, URI).await.0, StatusCode::FORBIDDEN);
    let test_uri = format!("{URI}/cache/test");
    let (status, _) = app.post_json("", &test_uri, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = app.post_json(&user.cookie, &test_uri, Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let body = features(&app, &root.cookie).await;
    let ids: Vec<&str> = body["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, IDS);
}

// 2.
#[tokio::test]
async fn default_config_states() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let body = features(&app, &root.cookie).await;

    let cache = feature(&body, "cache");
    assert_eq!(cache["state"], "off");
    assert_eq!(cache["configured"], false);
    assert_eq!(
        reason(cache),
        "No cache backend: episodes play from the publisher"
    );
    assert_eq!(
        cache["requirements"],
        json!([{"kind": "needs", "label": "A disk volume or an S3 bucket", "met": false}])
    );
    let registration = feature(&body, "registration");
    assert_eq!(registration["state"], "on");
    assert!(reason(registration).starts_with("Open"), "{registration}");
    assert_eq!(feature(&body, "directory")["state"], "on");
    for id in ["sso", "email", "podcast_index", "metrics"] {
        assert_eq!(feature(&body, id)["state"], "off", "{id}");
    }
    let web_ui = feature(&body, "web_ui");
    assert_eq!(web_ui["in_build"], cfg!(feature = "web-ui"));
    let analysis = feature(&body, "analysis");
    assert_eq!(analysis["in_build"], cfg!(feature = "audio-analysis"));
    if cfg!(feature = "audio-analysis") {
        assert_eq!(analysis["state"], "on");
        assert_eq!(reason(analysis), "1 worker");
    } else {
        assert_eq!(reason(analysis), "Not in this build");
    }
    assert_eq!(body["core"]["database_path"], "rpodder.db");
    for id in ["analysis", "registration", "directory", "metrics", "web_ui"] {
        assert!(feature(&body, id)["test"].is_null(), "{id}");
    }
    for id in ["cache", "sso", "email", "podcast_index"] {
        let test = &feature(&body, id)["test"];
        assert_eq!(test["available"], false, "{id}");
        assert!(test["last"].is_null(), "{id}");
    }
    assert_eq!(body["attention"], 0);
    assert_eq!(
        cache["docs"],
        "https://thekoma.github.io/rpodder/admin-guide/episode-cache/"
    );
    assert_eq!(cache["recipes"][0]["id"], "cache-disk");
    assert_eq!(cache["recipes"][0]["label"], "Disk volume");
    assert!(cache["current_recipe"].is_null(), "{cache}");
    assert!(web_ui["current_recipe"].is_null());
    assert!(feature(&body, "analysis")["recipes"][0]["helm"].is_null());
    assert_eq!(web_ui["recipes"], json!([]));
}

// 3.
#[tokio::test]
async fn disk_cache_is_on() {
    let dir = TestDir::new();
    let app = TestApp::with_cache(&dir.0).await;
    // A full runner disk must not turn this into attention.
    disk(&app).set_free_bytes(Some(10 * GIB));
    let root = admin(&app, "root").await;

    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "on", "{cache}");
    assert_eq!(cache["configured"], true);
    assert!(reason(&cache).starts_with("Disk"), "{cache}");
    assert_eq!(reason(&cache), format!("Disk · {}", dir.0.display()));
    assert_eq!(cache["test"]["available"], true);
    assert_eq!(cache["settings"], "cache");
    assert_eq!(
        cache["requirements"],
        json!([{
            "kind": "needs",
            "label": format!("A writable volume at {}", dir.0.display()),
            "met": true
        }])
    );
}

// 4.
#[tokio::test]
async fn broken_s3_is_failing_and_never_shows_keys() {
    let app = TestApp::with_config(json!({
        "cache_backend": "s3",
        "cache_s3_endpoint": "https://s3.example.com",
        "cache_s3_bucket": "",
        "cache_s3_access_key": "AKIA-NEVER-SHOWN",
        "cache_s3_secret_key": "s3cr3t-never-shown",
    }))
    .await;
    let root = admin(&app, "root").await;

    let body = features(&app, &root.cookie).await;
    let cache = feature(&body, "cache");
    assert_eq!(cache["state"], "failing");
    assert_eq!(cache["configured"], true);
    assert_eq!(cache["test"]["available"], true);
    assert!(reason(cache).starts_with(PROBLEM_S3), "{cache}");
    assert_eq!(reason(cache), format!("{PROBLEM_S3}. Fix it and restart."));
    assert_eq!(cache["current_recipe"], "cache-s3");
    assert!(cache["since"].is_null());
    assert_eq!(cache["requirements"][0]["met"], false);
    assert_eq!(body["attention"], 1);

    let (status, tested) = run_test(&app, &root.cookie, "cache").await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(tested["outcome"], "misconfigured");
    assert_eq!(
        tested["feature"]["test"]["last"]["outcome"],
        "misconfigured"
    );
    assert_eq!(
        reason(&tested["feature"]),
        format!("{PROBLEM_S3}. Fix it and restart.")
    );
    for text in [body.to_string(), tested.to_string()] {
        assert!(!text.contains("AKIA-NEVER-SHOWN"), "{text}");
        assert!(!text.contains("s3cr3t-never-shown"), "{text}");
    }
}

// 5.
#[tokio::test]
async fn switched_off_cache_ignores_evidence() {
    let dir = TestDir::new();
    let app = TestApp::with_cache(&dir.0).await;
    disk(&app).set_free_bytes(Some(10 * GIB));
    let root = admin(&app, "root").await;

    app.cache().note_store(false);
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "failing");
    assert_eq!(
        reason(&cache),
        "Storing an episode failed; the next stored episode or a passing Test clears this"
    );
    assert!(cache["since"].is_string());

    // The switch the UI saves (0 or 1: the settings take whole numbers).
    put_settings(&app, &root.cookie, json!({"cache": {"enabled": 0}})).await;
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "off");
    assert_eq!(cache["configured"], true);
    assert_eq!(reason(&cache), "Switched off in Server settings");
    assert!(cache["since"].is_null());
}

// 6.
#[test]
fn cache_evidence_newest_wins_within_the_window() {
    let now = Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap();
    let t1 = now - Duration::minutes(30);
    let t2 = now - Duration::minutes(20);
    let t3 = now - Duration::minutes(10);
    let store = |ok, at| Some(StoreEvent { ok, at });
    let test = |outcome, at| Some(TestRecord { outcome, at });

    let (text, since) = cache_evidence(store(false, t1), None, now).unwrap();
    assert!(text.starts_with("Storing an episode failed"), "{text}");
    assert_eq!(since, Some(t1));

    assert_eq!(cache_evidence(store(true, t2), None, now), None);
    assert_eq!(
        cache_evidence(store(true, t2), test(TestOutcome::Rejected, t1), now),
        None,
        "a later store success clears an older Test failure"
    );

    let failed = cache_evidence(store(true, t2), test(TestOutcome::Rejected, t3), now);
    assert_eq!(failed, Some(("Test: Rejected".to_string(), Some(t3))));

    let old = now - Duration::hours(25);
    assert_eq!(cache_evidence(store(false, old), None, now), None);
    assert_eq!(
        cache_evidence(store(false, old), test(TestOutcome::Unreachable, old), now),
        Some(("Test: Unreachable".to_string(), Some(old))),
        "a Test record has no window"
    );

    assert_eq!(
        cache_evidence(store(false, t2), test(TestOutcome::Ok, t2), now),
        None,
        "on a tie the Test wins"
    );
    assert_eq!(
        cache_evidence(store(true, t2), test(TestOutcome::Misconfigured, t2), now),
        Some(("Test: Misconfigured".to_string(), Some(t2)))
    );
    assert_eq!(cache_evidence(None, test(TestOutcome::Ok, t1), now), None);
    assert_eq!(cache_evidence(None, None, now), None);
}

// 6b.
#[tokio::test]
async fn unknown_backend_is_failing() {
    let app = TestApp::with_config(json!({"cache_backend": "tape"})).await;
    let root = admin(&app, "root").await;

    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "failing");
    assert_eq!(cache["configured"], true);
    assert!(reason(&cache).starts_with(PROBLEM_BACKEND), "{cache}");
    assert_eq!(reason(&cache), "Unknown cache backend. Fix it and restart.");
    assert_eq!(
        cache["requirements"],
        json!([{"kind": "needs", "label": "A known backend: disk or s3", "met": false}])
    );

    let (status, tested) = run_test(&app, &root.cookie, "cache").await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(tested["outcome"], "misconfigured");
}

// 7.
#[tokio::test]
async fn cache_attention_low_space_and_warning() {
    let dir = TestDir::new();
    let app = TestApp::with_cache(&dir.0).await;
    let root = admin(&app, "root").await;

    disk(&app).set_free_bytes(Some(1));
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "attention");
    assert!(
        reason(&cache).starts_with("Low disk space: 0 MB free, margin 2.0 GB"),
        "{cache}"
    );
    assert!(cache["since"].is_null());

    disk(&app).set_free_bytes(Some(10 * GIB));
    let write_warning = |at: chrono::DateTime<Utc>, why: &str| {
        let warning = json!({
            "at": at.to_rfc3339_opts(SecondsFormat::Secs, true),
            "deleted": 3,
            "freed_bytes": 1000,
            "reason": why,
            "still_low": false,
        });
        let repo = app.repo();
        async move {
            InstanceSettingsRepo::apply_settings(
                &repo,
                &[(WARNING_KEY.to_string(), warning.to_string())],
                &[],
                None,
                Utc::now(),
            )
            .await
            .unwrap();
        }
    };

    let now = Utc::now();
    write_warning(now, "max_gb").await;
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "attention");
    assert!(
        reason(&cache).starts_with("Copies deleted for space"),
        "{cache}"
    );
    assert_eq!(reason(&cache), "Copies deleted for space (cap reached)");
    assert_eq!(
        cache["since"],
        now.to_rfc3339_opts(SecondsFormat::Secs, true)
    );

    write_warning(now, "low_space").await;
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(
        reason(&cache),
        "Copies deleted for space (disk below the margin)"
    );

    write_warning(now - Duration::hours(25), "max_gb").await;
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["state"], "on", "{cache}");
}

// 8.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn analysis_daily_cap() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    put_settings(&app, &root.cookie, json!({"analysis": {"daily_mb": 1}})).await;

    let analysis = feature_of(&app, &root.cookie, "analysis").await;
    assert_eq!(analysis["state"], "on", "{analysis}");
    assert!(
        reason(&analysis).ends_with("0 MB of 1 MB today"),
        "{analysis}"
    );
    assert_eq!(reason(&analysis), "1 worker · 0 MB of 1 MB today");
    assert_eq!(
        analysis["requirements"],
        json!([{
            "kind": "better_with",
            "label": "Episode cache: a re-analysis reads the stored copy",
            "met": false
        }])
    );

    let today = Utc::now().date_naive();
    AnalysisRepo::add_usage(&app.repo(), today, 2 * 1024 * 1024)
        .await
        .unwrap();
    let analysis = feature_of(&app, &root.cookie, "analysis").await;
    assert_eq!(analysis["state"], "attention", "{analysis}");
    assert!(
        reason(&analysis).starts_with("Daily download cap reached (2 MB of 1 MB today)"),
        "{analysis}"
    );
    assert_eq!(
        reason(&analysis),
        "Daily download cap reached (2 MB of 1 MB today); resumes at 00:00 UTC"
    );
}

// 9.
#[tokio::test]
async fn registration_modes() {
    let cases = [
        (
            "invite",
            "attention",
            "Needs email (SMTP) for confirmation links",
        ),
        (
            "Open",
            "attention",
            "RPODDER_REGISTRATION is not open, closed or invite, so sign-up is open",
        ),
        ("closed", "off", "Closed: admins create accounts"),
        ("open", "on", "Open: anyone can sign up"),
    ];
    for (mode, state, text) in cases {
        let app = TestApp::with_config(json!({"registration": mode})).await;
        let root = admin(&app, "root").await;
        let registration = feature_of(&app, &root.cookie, "registration").await;
        assert_eq!(registration["state"], state, "{mode}: {registration}");
        assert_eq!(reason(&registration), text, "{mode}");
        assert_eq!(registration["configured"], true);
    }

    let app =
        TestApp::with_config(json!({"registration": "invite", "smtp_host": "smtp.test"})).await;
    let root = admin(&app, "root").await;
    let registration = feature_of(&app, &root.cookie, "registration").await;
    assert_eq!(registration["state"], "on");
    assert_eq!(reason(&registration), "Invite: sign-up confirms by email");
}

// 10.
#[tokio::test]
async fn test_routing() {
    let dir = TestDir::new();
    let app = TestApp::with_cache(&dir.0).await;
    let root = admin(&app, "root").await;

    for id in ["nope", "registration", "web_ui"] {
        let (status, body) = run_test(&app, &root.cookie, id).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{id}");
        assert_eq!(body, json!({"error": "unknown feature"}));
    }
    let (status, body) = run_test(&app, &root.cookie, "email").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body, json!({"error": "not configured"}));

    let (status, body) = run_test(&app, &root.cookie, "cache").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "ok");
    assert!(body["at"].as_str().unwrap().ends_with('Z'), "{body}");
    assert_eq!(body["feature"]["id"], "cache");
    let cache = feature_of(&app, &root.cookie, "cache").await;
    assert_eq!(cache["test"]["last"]["outcome"], "ok");
    assert_eq!(cache["test"]["last"]["at"], body["at"]);
    let left = std::fs::read_dir(dir.0.join("tmp")).unwrap().count();
    assert_eq!(left, 0, "the probe file is removed");
}

/// A cache broken at start-up stays Failing after a passing Test, with the
/// restart hint, and a failed Test shows as such.
#[tokio::test]
async fn broken_disk_cache_test_needs_a_restart() {
    let dir = TestDir::new();
    let cache_dir = dir.0.join("cache");
    std::fs::write(&cache_dir, b"a file where the directory goes").unwrap();
    let app = TestApp::with_cache(&cache_dir).await;
    let root = admin(&app, "root").await;

    let (_, tested) = run_test(&app, &root.cookie, "cache").await;
    assert_eq!(tested["outcome"], "rejected");
    assert_eq!(
        reason(&tested["feature"]),
        format!("{PROBLEM_DIR}. Fix it and restart.")
    );

    std::fs::remove_file(&cache_dir).unwrap();
    let (_, tested) = run_test(&app, &root.cookie, "cache").await;
    assert_eq!(tested["outcome"], "ok");
    assert_eq!(tested["feature"]["state"], "failing");
    assert_eq!(
        reason(&tested["feature"]),
        format!("{PROBLEM_DIR}. The Test passes now: restart to apply.")
    );
}

// 11.
#[tokio::test]
async fn email_unreachable_fails_and_counts() {
    let app = TestApp::with_config(json!({"smtp_host": "127.0.0.1", "smtp_port": 1})).await;
    let root = admin(&app, "root").await;
    let user = app.create_user("alice").await;

    let (status, tested) = run_test(&app, &root.cookie, "email").await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(tested["outcome"], "unreachable");
    let email = &tested["feature"];
    assert_eq!(email["state"], "failing");
    assert_eq!(reason(email), "Test: Unreachable");
    assert_eq!(email["since"], tested["at"]);
    assert!(!tested.to_string().contains("127.0.0.1"), "{tested}");

    let (_, me) = app.get(&root.cookie, "/api/2/me").await;
    assert_eq!(me["attention"], 1, "{me}");
    let (_, me) = app.get(&user.cookie, "/api/2/me").await;
    assert!(me.get("attention").is_none(), "{me}");
    assert_eq!(me["username"], "alice");
}

/// An OIDC issuer on loopback: `/good` serves a valid discovery document,
/// `/partial` one without `token_endpoint`, anything else 404.
async fn start_issuer(hits: Arc<AtomicUsize>) -> String {
    async fn discovery(State(hits): State<Arc<AtomicUsize>>, uri: Uri) -> Response {
        hits.fetch_add(1, Ordering::SeqCst);
        match uri.path() {
            "/good/.well-known/openid-configuration" => Json(json!({
                "issuer": "http://issuer.test/good",
                "authorization_endpoint": "http://issuer.test/auth",
                "token_endpoint": "http://issuer.test/token",
            }))
            .into_response(),
            "/partial/.well-known/openid-configuration" => {
                Json(json!({"authorization_endpoint": "http://issuer.test/auth"})).into_response()
            }
            "/down/.well-known/openid-configuration" => {
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }
    let app = Router::new().fallback(discovery).with_state(hits);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

// 12.
#[tokio::test]
async fn sso_discovery() {
    let hits = Arc::new(AtomicUsize::new(0));
    let base = start_issuer(hits.clone()).await;
    // (issuer path, client secret, outcome, lamp reason, discovery requests)
    let cases = [
        ("good/", "oidc-secret-never-shown", "ok", "Provider: SSO", 1),
        (
            "missing",
            "oidc-secret-never-shown",
            "misconfigured",
            "Test: Misconfigured",
            1,
        ),
        (
            "partial",
            "oidc-secret-never-shown",
            "misconfigured",
            "Test: Misconfigured",
            1,
        ),
        (
            "down",
            "oidc-secret-never-shown",
            "unreachable",
            "Test: Unreachable",
            1,
        ),
        ("good", "", "misconfigured", "Test: Misconfigured", 0),
    ];
    for (path, secret, outcome, lamp, requests) in cases {
        let issuer = format!("{base}/{path}");
        let app = TestApp::with_config(json!({
            "oauth_issuer_url": issuer,
            "oauth_client_id": "rpodder",
            "oauth_client_secret": secret,
            "base_url": "https://pod.example.com",
        }))
        .await;
        let root = admin(&app, "root").await;
        let before = hits.load(Ordering::SeqCst);

        let (status, tested) = run_test(&app, &root.cookie, "sso").await;
        assert_eq!(status, StatusCode::OK, "{path}: {tested}");
        assert_eq!(tested["outcome"], outcome, "{path}");
        assert_eq!(hits.load(Ordering::SeqCst) - before, requests, "{path}");

        let sso = &tested["feature"];
        let state = if outcome == "ok" { "on" } else { "failing" };
        assert_eq!(sso["state"], state, "{sso}");
        assert_eq!(reason(sso), lamp, "{path}");
        let body = features(&app, &root.cookie).await.to_string();
        for text in [body, tested.to_string()] {
            assert!(!text.contains(&base), "{text}");
            assert!(!text.contains("oidc-secret-never-shown"), "{text}");
        }
    }
}

// 12b.
#[test]
fn http_outcome_maps_statuses() {
    // (status, outcome when a 401/403 is a refused credential, when it is not)
    let cases = [
        (200, None, None),
        (302, Some("misconfigured"), Some("misconfigured")),
        (401, Some("rejected"), Some("misconfigured")),
        (403, Some("rejected"), Some("misconfigured")),
        (404, Some("misconfigured"), Some("misconfigured")),
        (503, Some("unreachable"), Some("unreachable")),
    ];
    let wire = |o: Option<TestOutcome>| o.map(|o| serde_json::to_value(o).unwrap());
    for (code, auth, other) in cases {
        let status = StatusCode::from_u16(code).unwrap();
        assert_eq!(
            wire(http_outcome(status, true)),
            auth.map(Value::from),
            "{code}"
        );
        assert_eq!(
            wire(http_outcome(status, false)),
            other.map(Value::from),
            "{code}"
        );
    }
}

// 12c.
/// The S3 probe through the Test endpoint, against the signing S3 stub of
/// `cache/s3.rs`: one PUT and one DELETE of
/// `episodes/.rpodder-probe-<uuidv7>`, no retry.
#[tokio::test]
async fn s3_probe_branches() {
    let (base, fake) = start_fake().await;
    let dir = TestDir::new();
    let app = TestApp::with_config(json!({
        "cache_backend": "s3",
        "cache_dir": dir.0.display().to_string(),
        "cache_s3_endpoint": base,
        "cache_s3_bucket": S3_BUCKET,
        "cache_s3_region": S3_REGION,
        "cache_s3_access_key": S3_AK,
        "cache_s3_secret_key": S3_SK,
    }))
    .await;
    let root = admin(&app, "root").await;

    // (statuses answered to the PUT and then the DELETE, outcome, failing
    // reason; `None` when the lamp is on)
    let cases: [(&[u16], &str, Option<&str>); 6] = [
        (&[], "ok", None),
        (&[200, 404], "ok", None),
        (&[403], "rejected", Some("Test: Rejected")),
        (&[200, 403], "rejected", Some("Test: Rejected")),
        (&[503], "unreachable", Some("Test: Unreachable")),
        (&[400], "misconfigured", Some("Test: Misconfigured")),
    ];
    for (codes, outcome, failing) in cases {
        let puts = fake.count(Method::PUT);
        fake.fail_next(codes);
        let (status, tested) = run_test(&app, &root.cookie, "cache").await;
        assert_eq!(status, StatusCode::OK, "{codes:?}: {tested}");
        assert_eq!(tested["outcome"], outcome, "{codes:?}");
        assert_eq!(fake.count(Method::PUT), puts + 1, "{codes:?}: one PUT");
        let cache = &tested["feature"];
        let state = if failing.is_some() { "failing" } else { "on" };
        assert_eq!(cache["state"], state, "{codes:?}: {cache}");
        if let Some(text) = failing {
            assert_eq!(reason(cache), text, "{codes:?}");
        }
        assert!(fake.state().fail.is_empty(), "{codes:?}: every status used");
        let shown = tested.to_string();
        assert!(!shown.contains(S3_SK) && !shown.contains(S3_AK), "{shown}");
    }

    let st = fake.state();
    assert!(st.objects.is_empty(), "no probe object is left");
    assert_eq!(st.bad_auth, 0);
    let prefix = format!("/{S3_BUCKET}/episodes/.rpodder-probe-");
    for (method, path) in &st.seen {
        assert!(path.starts_with(&prefix), "{method} {path}");
    }
    let tmp = dir.0.join(crate::cache::TMP_DIR);
    assert_eq!(
        std::fs::read_dir(&tmp).unwrap().count(),
        0,
        "temp file removed"
    );
}

/// SSO configured without a base URL or a secret: attention on the first
/// unmet need until a Test fails.
#[tokio::test]
async fn sso_unmet_need_is_attention() {
    let app = TestApp::with_config(json!({
        "oauth_issuer_url": "https://auth.example.com/",
        "oauth_client_id": "rpodder",
        "base_url": "",
    }))
    .await;
    let root = admin(&app, "root").await;
    let sso = feature_of(&app, &root.cookie, "sso").await;
    assert_eq!(sso["state"], "attention");
    assert_eq!(
        reason(&sso),
        "Needs issuer URL, client id and client secret"
    );
    assert_eq!(sso["requirements"][0]["met"], false);
    assert_eq!(sso["requirements"][1]["met"], false);
    assert!(sso["since"].is_null());
}

// 13.
#[tokio::test]
async fn metric_one_state_per_feature() {
    let app = TestApp::with_config(json!({"registration": "Open"})).await;
    let text = crate::routes::health::metrics(State(app.state.clone()))
        .await
        .unwrap();
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("rpodder_feature_state{"))
        .collect();
    assert_eq!(lines.len(), 40, "{text}");
    for id in IDS {
        let prefix = format!("rpodder_feature_state{{feature=\"{id}\",");
        let ones = lines
            .iter()
            .filter(|l| l.starts_with(&prefix) && l.ends_with(" 1"))
            .count();
        assert_eq!(ones, 1, "{id}");
    }
    assert!(
        lines.contains(&"rpodder_feature_state{feature=\"registration\",state=\"attention\"} 1"),
        "{text}"
    );
    assert!(text.contains("# TYPE rpodder_feature_state gauge"));
}

// 14.
#[test]
fn catalogue_recipes() {
    let secret_suffixes = [
        "_SECRET",
        "_SECRET_KEY",
        "_ACCESS_KEY",
        "_PASSWORD",
        "_PODCASTINDEX_KEY",
    ];
    let mut ids = std::collections::HashSet::new();
    for feature in &CATALOGUE {
        if feature.id == FeatureId::WebUi {
            assert!(feature.recipes.is_empty());
            continue;
        }
        assert!(
            feature.recipes.iter().any(|r| !r.env.is_empty()),
            "{:?} has no Env recipe",
            feature.id
        );
        let needs_helm = matches!(
            feature.id,
            FeatureId::Cache
                | FeatureId::Sso
                | FeatureId::Email
                | FeatureId::PodcastIndex
                | FeatureId::Plugins
                | FeatureId::Metrics
        );
        for recipe in feature.recipes {
            assert!(ids.insert(recipe.id), "duplicate recipe id {}", recipe.id);
            assert_eq!(recipe.helm.is_some(), needs_helm, "{}", recipe.id);
            if feature.recipes.len() == 1 {
                assert_eq!(recipe.label, "", "{}", recipe.id);
            }
            for line in recipe.env.lines() {
                let (key, value) = line.split_once('=').expect("KEY=value");
                assert!(key.starts_with("RPODDER_"), "{line}");
                if secret_suffixes.iter().any(|s| key.ends_with(s)) {
                    assert_eq!(value, "change-me", "{line}");
                }
                if let Some(helm) = recipe.helm {
                    assert!(
                        helm.contains(key),
                        "{key} missing from {}'s Helm",
                        recipe.id
                    );
                }
            }
            for text in [recipe.helm, recipe.compose].into_iter().flatten() {
                assert!(text.starts_with('#'), "{} starts with a comment", recipe.id);
                assert!(
                    !text.contains("change-me"),
                    "{}: secrets come from a Secret",
                    recipe.id
                );
            }
        }
    }
    let compose: Vec<&str> = CATALOGUE
        .iter()
        .flat_map(|f| f.recipes)
        .filter(|r| r.compose.is_some())
        .map(|r| r.id)
        .collect();
    assert_eq!(compose, ["cache-disk"]);
}

#[test]
fn fmt_bytes_units() {
    assert_eq!(fmt_bytes(1_503_238_553), "1.4 GB");
    assert_eq!(fmt_bytes(2 * GIB), "2.0 GB");
    assert_eq!(fmt_bytes(5 * MIB + 1), "5 MB");
    assert_eq!(fmt_bytes(0), "0 MB");
    assert_eq!(fmt_bytes(GIB - 1), "1023 MB");
}

#[test]
fn database_path_hides_postgres() {
    assert_eq!(
        database_path("sqlite://rpodder.db").as_deref(),
        Some("rpodder.db")
    );
    assert_eq!(
        database_path("sqlite:///app/data/rpodder.db?mode=rwc").as_deref(),
        Some("/app/data/rpodder.db")
    );
    assert_eq!(
        database_path("sqlite:/data/rpodder.db").as_deref(),
        Some("/data/rpodder.db")
    );
    assert_eq!(database_path("postgres://u:p@db/rpodder"), None);
    assert_eq!(database_path("postgresql://u:p@db/rpodder"), None);
}

#[test]
fn feature_ids_round_trip() {
    for (feature, id) in CATALOGUE.iter().zip(IDS) {
        assert_eq!(feature.id.as_str(), id);
        assert_eq!(FeatureId::parse(id), Some(feature.id));
        assert_eq!(serde_json::to_value(feature.id).unwrap(), id);
    }
    assert_eq!(FeatureId::parse("Cache"), None);
}

/// "How to fix it" opens on the recipe of the configured backend.
#[test]
fn current_recipe_follows_the_cache_backend() {
    assert_eq!(current_recipe(FeatureId::Cache, "disk"), Some("cache-disk"));
    assert_eq!(current_recipe(FeatureId::Cache, " S3 "), Some("cache-s3"));
    assert_eq!(current_recipe(FeatureId::Cache, "off"), None);
    assert_eq!(current_recipe(FeatureId::Cache, "tape"), None);
    assert_eq!(current_recipe(FeatureId::Email, "s3"), None);
    let ids: Vec<&str> = CATALOGUE[0].recipes.iter().map(|r| r.id).collect();
    assert!(
        ids.contains(&"cache-disk") && ids.contains(&"cache-s3"),
        "{ids:?}"
    );
}
