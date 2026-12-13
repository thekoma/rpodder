//! The admin API (docs/specs/provider-plugins.md, "HTTP API → Admin"):
//! server tests 1, 2 and 3 through the routes, the Remove part of 8, 10 and
//! 14.

use super::*;

/// A user with the admin flag.
pub(super) async fn admin(app: &TestApp, name: &str) -> TestUser {
    let user = app.create_user(name).await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

/// A JSON request with the user's session; the body parsed as JSON (Null
/// when empty).
pub(super) async fn api(
    app: &TestApp,
    user: &TestUser,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, &user.cookie);
    let body = match body {
        Some(json) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let (status, _, json) = app.send_full(req.body(body).unwrap()).await;
    (status, json)
}

/// `GET /api/admin/providers`.
pub(super) async fn admin_list(app: &TestApp, user: &TestUser) -> Value {
    let (status, body) = api(app, user, "GET", "/api/admin/providers", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// The card of `id` in `GET /api/admin/providers`.
pub(super) async fn admin_card(app: &TestApp, user: &TestUser, id: &str) -> Value {
    admin_list(app, user).await["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("no card for {id}"))
}

async fn put(app: &TestApp, user: &TestUser, id: &str, body: Value) -> (StatusCode, Value) {
    api(
        app,
        user,
        "PUT",
        &format!("/api/admin/providers/{id}"),
        Some(body),
    )
    .await
}

/// Polls the card of `id` until `syncing` is false (10 s at most).
pub(super) async fn wait_idle(app: &TestApp, user: &TestUser, id: &str) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let card = admin_card(app, user, id).await;
        if card["syncing"] == json!(false) {
            return card;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "still syncing: {card}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

fn assert_error(status: StatusCode, body: &Value, want: StatusCode, code: &str) {
    assert_eq!(status, want, "{body}");
    assert_eq!(body["error"], json!(code), "{body}");
    assert!(
        body["message"].as_str().is_some_and(|m| !m.is_empty()),
        "{body}"
    );
}

/// Tests 1 and 10: the card after a sync; a secret is never returned.
#[tokio::test]
async fn the_admin_card_shows_the_provider() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let a = admin(&app, "a").await;
    let u = app.create_user("u").await;

    let (status, _) = api(&app, &u, "GET", "/api/admin/providers", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let list = admin_list(&app, &a).await;
    assert_eq!(list["feeds_enabled"], json!(true));
    assert_eq!(list["github_token_source"], json!(null));
    assert_eq!(list["github_token_env"], json!(false));
    assert!(list["dir"].as_str().is_some());
    let card = admin_card(&app, &a, "fake").await;
    assert_eq!(card["name"], json!("Fake"));
    assert_eq!(card["version"], json!("1.0.0"));
    assert_eq!(card["origin"], json!("builtin"));
    assert_eq!(card["process"], Value::Null);
    assert_eq!(card["config_version"], json!(1));
    assert_eq!(card["enabled"], json!(true));
    assert_eq!(card["access"], json!("all"));
    assert_eq!(card["health"]["status"], json!("ok"));
    assert_eq!(card["syncing"], json!(false));
    assert_eq!(card["podcasts"], json!(2));
    assert_eq!(card["attention"], Value::Null);
    assert_eq!(card["update_available"], json!(false));
    assert_eq!(card["config_fields"].as_array().unwrap().len(), 4);
    assert_eq!(
        card["config"],
        json!({"token": null, "fail": "none", "fail_podcast": null, "title_suffix": null})
    );
    assert_eq!(card["secrets_set"], json!(["token"]));
    let report = &card["last_sync_report"];
    assert_eq!(report["podcasts"], json!(2));
    assert_eq!(report["episodes_new"], json!(5));
    assert_eq!(report["episodes_skipped_no_media"], json!(1));
    assert!(
        !card.to_string().contains("\"t\""),
        "the secret leaked: {card}"
    );
}

/// Test 3: without a base URL the card says feeds are off and Sync now is
/// 503.
#[tokio::test]
async fn without_a_base_url_the_admin_api_says_so() {
    let app = TestApp::with_config(json!({"base_url": ""})).await;
    app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;
    let a = admin(&app, "a").await;
    assert_eq!(admin_list(&app, &a).await["feeds_enabled"], json!(false));
    let (status, body) = api(&app, &a, "POST", "/api/admin/providers/fake/sync", None).await;
    assert_error(
        status,
        &body,
        StatusCode::SERVICE_UNAVAILABLE,
        "no_base_url",
    );
}

/// Test 10: the PUT rules for secrets, unknown keys and users, and the
/// required fields.
#[tokio::test]
async fn put_follows_the_rules() {
    let app = TestApp::new().await;
    app.register(Arc::new(FakeProvider::default())).await;
    let a = admin(&app, "a").await;
    app.create_user("b").await;
    let stored = |app: &TestApp| {
        let repo = app.repo();
        async move {
            let row = repo.get_provider("fake").await.unwrap().unwrap();
            serde_json::from_str::<Value>(&row.config).unwrap()
        }
    };

    // Enabling with the required token empty.
    let (status, body) = put(&app, &a, "fake", json!({"enabled": true})).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "missing_config",
    );
    assert_eq!(body["fields"], json!(["token"]));
    let (status, body) = put(
        &app,
        &a,
        "fake",
        json!({"enabled": true, "config": {"token": ""}}),
    )
    .await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "missing_config",
    );

    let (status, body) = put(&app, &a, "fake", json!({"users": ["b", "nobody"]})).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "unknown_user",
    );
    let (status, body) = put(&app, &a, "fake", json!({"config": {"colour": "red"}})).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "unknown_field",
    );
    assert_eq!(body["fields"], json!(["colour"]));
    let (status, body) = put(&app, &a, "fake", json!({"config": {"fail": "sometimes"}})).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_value",
    );
    assert_eq!(body["fields"], json!(["fail"]));

    // A secret: set, kept by a PUT without it or with null, cleared by "".
    let (status, card) = put(&app, &a, "fake", json!({"config": {"token": "s3"}})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["config"]["token"], Value::Null);
    assert_eq!(card["secrets_set"], json!(["token"]));
    put(&app, &a, "fake", json!({"config": {"title_suffix": "x"}})).await;
    put(&app, &a, "fake", json!({"config": {"token": null}})).await;
    assert_eq!(stored(&app).await["token"], json!("s3"));
    assert_eq!(stored(&app).await["title_suffix"], json!("x"));
    // null unsets another kind.
    put(&app, &a, "fake", json!({"config": {"title_suffix": null}})).await;
    assert_eq!(stored(&app).await.get("title_suffix"), None);
    let (_, card) = put(&app, &a, "fake", json!({"config": {"token": ""}})).await;
    assert_eq!(card["secrets_set"], json!([]));
    assert_eq!(stored(&app).await.get("token"), None);

    // Users are kept while access is "all" and apply again under "users";
    // names compare case-insensitively.
    let (status, card) = put(&app, &a, "fake", json!({"access": "users", "users": ["B"]})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["users"], json!(["b"]));
    put(&app, &a, "fake", json!({"access": "all"})).await;
    put(&app, &a, "fake", json!({"access": "users"})).await;
    assert_eq!(admin_card(&app, &a, "fake").await["users"], json!(["b"]));
}

/// Test 10: a PUT that changes the config or enables the provider starts a
/// sync, and the card shows it.
#[tokio::test]
async fn a_config_put_starts_a_sync() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    app.register(probe.clone()).await;
    let a = admin(&app, "a").await;

    let (status, card) = put(
        &app,
        &a,
        "fake",
        json!({"enabled": true, "config": {"token": "t"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["syncing"], json!(true));
    let card = wait_idle(&app, &a, "fake").await;
    assert!(card["last_sync_at"].is_string(), "{card}");
    assert_eq!(card["podcasts"], json!(2));
    assert_eq!(probe.checks(), 1);

    let (_, card) = put(
        &app,
        &a,
        "fake",
        json!({"config": {"title_suffix": " (x)"}}),
    )
    .await;
    assert_eq!(card["syncing"], json!(true));
    wait_idle(&app, &a, "fake").await;
    assert_eq!(probe.checks(), 2);

    // Nothing to retry: access alone, or a Save with nothing changed.
    let (_, card) = put(&app, &a, "fake", json!({"access": "all"})).await;
    assert_eq!(card["syncing"], json!(false));
    let (_, card) = put(&app, &a, "fake", json!({"config": {}})).await;
    assert_eq!(card["syncing"], json!(false));
    assert_eq!(probe.checks(), 2);
}

/// Test 10: the sync lock held: the card shows `syncing`, and Sync now is
/// 409 `busy`. Free, Sync now is 202 with `syncing`.
#[tokio::test]
async fn sync_now_needs_the_lock() {
    let app = TestApp::new().await;
    let entry = synced_fake(&app, json!({"token": "t"})).await;
    let a = admin(&app, "a").await;
    let uri = "/api/admin/providers/fake/sync";

    let held = entry.sync_lock.clone().try_lock_owned().unwrap();
    assert_eq!(admin_card(&app, &a, "fake").await["syncing"], json!(true));
    let (status, body) = api(&app, &a, "POST", uri, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "busy");
    drop(held);

    let (status, card) = api(&app, &a, "POST", uri, None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{card}");
    assert_eq!(card["syncing"], json!(true));
    wait_idle(&app, &a, "fake").await;

    put(&app, &a, "fake", json!({"enabled": false})).await;
    let (status, body) = api(&app, &a, "POST", uri, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "disabled");
    let (status, body) = api(&app, &a, "POST", "/api/admin/providers/nope/sync", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// Tests 2 and 10: refused credentials pause the provider until a PUT that
/// changes the config; an access edit does not lift the pause.
#[tokio::test]
async fn an_auth_health_is_cleared_by_a_config_put_only() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    app.register(probe.clone()).await;
    let a = admin(&app, "a").await;
    put(
        &app,
        &a,
        "fake",
        json!({"enabled": true, "config": {"token": "t", "fail": "auth"}}),
    )
    .await;
    let card = wait_idle(&app, &a, "fake").await;
    assert_eq!(card["health"]["status"], json!("auth"));
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 1, "the cycle skips an auth health");

    let (status, card) = put(&app, &a, "fake", json!({"access": "users", "users": ["a"]})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["health"]["status"], json!("auth"));
    assert_eq!(card["syncing"], json!(false));
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 1);

    let (_, card) = put(&app, &a, "fake", json!({"config": {"fail": "none"}})).await;
    assert_eq!(card["health"], Value::Null, "cleared before the sync");
    assert_eq!(card["syncing"], json!(true));
    let card = wait_idle(&app, &a, "fake").await;
    assert_eq!(card["health"]["status"], json!("ok"));
    assert_eq!(probe.checks(), 2);
}

/// Test 10: a PUT during a sync clears the health; the running sync's late
/// write, made with the settings revision it read, does not bring it back.
#[tokio::test]
async fn a_put_during_a_sync_wins_over_its_health() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(&app, json!({"token": "t"})).await;
    let a = admin(&app, "a").await;
    let repo = app.repo();
    repo.set_health("fake", "auth", Some("x"), Utc::now(), None)
        .await
        .unwrap();
    let rev = provider_row(&app, "fake").await.settings_rev;

    let held = entry.sync_lock.clone().try_lock_owned().unwrap();
    let (status, card) = put(&app, &a, "fake", json!({"config": {"fail": "none"}})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["health"], Value::Null);
    // `syncing` is the lock, which the test holds: no sync was started.
    assert_eq!(card["syncing"], json!(true));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(probe.checks(), 0);

    repo.set_health("fake", "auth", Some("x"), Utc::now(), Some(rev))
        .await
        .unwrap();
    assert_eq!(provider_row(&app, "fake").await.health, None);
    drop(held);
    sync::run_cycle(&app.state).await;
    assert_eq!(
        provider_row(&app, "fake").await.health.as_deref(),
        Some("ok")
    );
}

/// Test 2, the daily full read through the admin PUT.
#[tokio::test]
async fn a_config_put_reads_no_podcast_that_is_not_due() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let a = admin(&app, "a").await;

    let (_, card) = put(
        &app,
        &a,
        "fake",
        json!({"config": {"title_suffix": " (new)"}}),
    )
    .await;
    assert_eq!(card["syncing"], json!(true));
    wait_idle(&app, &a, "fake").await;
    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    assert!(
        titles(&app, &p1)
            .await
            .iter()
            .all(|t| !t.ends_with(" (new)"))
    );

    let repo = app.repo();
    repo.set_podcast_synced(p1.id, Utc::now() - Duration::hours(25))
        .await
        .unwrap();
    repo.set_podcast_synced(p2.id, Utc::now() - Duration::minutes(30))
        .await
        .unwrap();
    sync::run_cycle(&app.state).await;
    assert!(
        titles(&app, &p1)
            .await
            .iter()
            .all(|t| t.ends_with(" (new)"))
    );
    assert!(
        titles(&app, &p2)
            .await
            .iter()
            .all(|t| !t.ends_with(" (new)"))
    );
}

/// Test 10: a row whose plugin is missing.
#[tokio::test]
async fn a_missing_plugin_cannot_be_configured() {
    let app = TestApp::new().await;
    let a = admin(&app, "a").await;
    app.repo()
        .ensure_provider("gone", Utc::now())
        .await
        .unwrap();

    let card = admin_card(&app, &a, "gone").await;
    assert_eq!(card["origin"], json!("missing"));
    assert_eq!(card["name"], json!("gone"));
    assert_eq!(card["version"], Value::Null);
    assert_eq!(card["config"], json!({}));
    assert_eq!(card["config_fields"], json!([]));
    let (status, body) = put(&app, &a, "gone", json!({"config": {"token": "t"}})).await;
    assert_error(status, &body, StatusCode::CONFLICT, "not_loaded");
    let (status, body) = put(&app, &a, "gone", json!({"enabled": true})).await;
    assert_error(status, &body, StatusCode::CONFLICT, "not_loaded");
    let (status, _) = put(&app, &a, "gone", json!({"enabled": false})).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = put(&app, &a, "nope", json!({})).await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "not_found");
    let (status, body) = api(&app, &a, "DELETE", "/api/admin/providers/gone", None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "not_loaded");
}

/// Test 14: a breaking update shows `attention` until a PUT supplies the new
/// field and enables the provider.
#[tokio::test]
async fn attention_after_a_breaking_update() {
    let app = TestApp::new().await;
    app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;
    let channels = field("channels", FieldKind::TextList, true, None);
    let v2 = FakeProvider::default()
        .with_schema(2, [FakeProvider::default_fields(), vec![channels]].concat());
    app.register(Arc::new(v2)).await;
    let a = admin(&app, "a").await;

    let card = admin_card(&app, &a, "fake").await;
    assert_eq!(
        card["attention"],
        json!({"reason": "config_changed", "detail": "channels: needs a value"})
    );
    assert_eq!(card["enabled"], json!(false));
    let (status, body) = put(&app, &a, "fake", json!({"enabled": true})).await;
    assert_error(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "missing_config",
    );
    assert_eq!(body["fields"], json!(["channels"]));
    let (status, card) = put(
        &app,
        &a,
        "fake",
        json!({"config": {"channels": ["a"]}, "enabled": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["attention"], Value::Null);
    assert_eq!(card["enabled"], json!(true));
    assert_eq!(card["config"]["channels"], json!(["a"]));
    wait_idle(&app, &a, "fake").await;
}

/// Test 8: Remove deletes the file and its state, keeps the row, and
/// registers the built-in again; a built-in cannot be removed.
#[tokio::test]
async fn remove_registers_the_built_in_again() {
    let tmp = TempDir::new();
    let dir = tmp.0.join("providers");
    std::fs::create_dir_all(&dir).unwrap();
    let builtin: Arc<dyn Provider> = Arc::new(FakeProvider::default());
    let app = TestApp::with_builtins(
        json!({"providers_dir": dir.display().to_string()}),
        vec![builtin.clone()],
    )
    .await;
    app.register(builtin).await;
    let a = admin(&app, "a").await;
    let uri = "/api/admin/providers/fake";

    let (status, body) = api(&app, &a, "DELETE", uri, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "builtin");

    plugin_copy(
        &dir,
        "fake-override",
        0o755,
        &[("\"id\":\"fake-sh\"", "\"id\":\"fake\"")],
    );
    app.state.providers.load_dir(&app.state.db).await;
    let external = app.state.providers.entry("fake").await.unwrap();
    assert_eq!(external_file(&external), "fake-override");
    let card = admin_card(&app, &a, "fake").await;
    assert_eq!(card["origin"], json!("file"));
    assert_eq!(card["process"], json!("running"));
    assert!(dir.join(".state/fake-override").exists());

    let held = external.sync_lock.clone().try_lock_owned().unwrap();
    let (status, body) = api(&app, &a, "DELETE", uri, None).await;
    assert_error(status, &body, StatusCode::CONFLICT, "busy");
    drop(held);

    let (status, body) = api(&app, &a, "DELETE", uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(!dir.join("fake-override").exists());
    assert!(!dir.join(".state/fake-override").exists());
    let entry = app.state.providers.entry("fake").await.unwrap();
    assert!(matches!(entry.origin, Origin::BuiltIn));
    assert!(app.state.providers.lock_current(&external).await.is_none());
    assert_eq!(
        admin_card(&app, &a, "fake").await["origin"],
        json!("builtin")
    );
    assert!(app.repo().get_provider("fake").await.unwrap().is_some());
    let (status, _) = api(&app, &a, "DELETE", "/api/admin/providers/nope", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
