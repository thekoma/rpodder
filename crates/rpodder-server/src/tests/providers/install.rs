//! The GitHub installer (docs/specs/provider-plugins.md, server test 11),
//! against an axum mock on 127.0.0.1 that is also
//! `RPODDER_PROVIDERS_GITHUB_API`. The asset is a copy of
//! `tests/docker/fake-provider.sh`, with a digest the test computes.

use std::collections::HashMap;

use axum::extract::{Path as UrlPath, State};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

use super::admin::{admin, admin_card, admin_list, api};
use super::*;
use crate::providers::install;

const REPO: &str = "mock/fake-sh";

#[derive(Default)]
struct MockState {
    /// Empty: the repo has no release (404).
    tag: String,
    assets: Vec<Value>,
    files: HashMap<String, Vec<u8>>,
    /// The `Authorization` header of the last release request.
    auth: Option<String>,
    /// The `Authorization` header of the last asset download.
    asset_auth: Option<String>,
    /// When set, the release request answers this status (it wins over an
    /// empty `tag`); `release` resets it.
    release_status: Option<u16>,
    /// The release request of this `owner/name` answers 503.
    failing_repo: Option<String>,
}

type Shared = Arc<Mutex<MockState>>;

struct Mock {
    base: String,
    state: Shared,
}

async fn latest_release(
    State(state): State<Shared>,
    UrlPath((owner, name)): UrlPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let mut s = state.lock().unwrap();
    s.auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if s.failing_repo.as_deref() == Some(format!("{owner}/{name}").as_str()) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if let Some(status) = s.release_status {
        return StatusCode::from_u16(status).unwrap().into_response();
    }
    if s.tag.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    axum::Json(json!({"tag_name": s.tag, "assets": s.assets})).into_response()
}

async fn asset_file(
    State(state): State<Shared>,
    UrlPath(file): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let mut s = state.lock().unwrap();
    s.asset_auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    match s.files.get(&file) {
        Some(body) => body.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

impl Mock {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let state = Shared::default();
        let router = axum::Router::new()
            .route(
                "/repos/{owner}/{name}/releases/latest",
                axum::routing::get(latest_release),
            )
            .route("/files/{file}", axum::routing::get(asset_file))
            .with_state(state.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { base, state }
    }

    /// The latest release is `tag` with `assets`.
    fn release(&self, tag: &str, assets: Vec<Value>) {
        let mut s = self.state.lock().unwrap();
        s.tag = tag.to_owned();
        s.assets = assets;
        s.release_status = None;
    }

    /// The release request of `repo` answers 503 from now on.
    fn fail_repo(&self, repo: &str) {
        self.state.lock().unwrap().failing_repo = Some(repo.to_owned());
    }

    /// The release request answers `status` until the next `release`.
    fn release_status(&self, status: u16) {
        self.state.lock().unwrap().release_status = Some(status);
    }

    /// Serves `body` under the mock; returns its URL.
    fn file(&self, tag: &str, body: &str) -> String {
        let file = format!("asset-{tag}");
        self.state
            .lock()
            .unwrap()
            .files
            .insert(file.clone(), body.as_bytes().to_vec());
        format!("{}/files/{file}", self.base)
    }

    /// The release `tag` of repo `name` with one asset for this OS and ARCH,
    /// serving `body` with its digest.
    fn publish(&self, name: &str, tag: &str, body: &str) {
        let url = self.file(tag, body);
        self.release(
            tag,
            vec![asset(
                &asset_name(name),
                &url,
                body.len(),
                Some(sha256(body)),
            )],
        );
    }

    fn auth(&self) -> Option<String> {
        self.state.lock().unwrap().auth.clone()
    }

    fn asset_auth(&self) -> Option<String> {
        self.state.lock().unwrap().asset_auth.clone()
    }
}

fn asset_name(name: &str) -> String {
    format!("{name}-{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn asset(name: &str, url: &str, size: usize, digest: Option<String>) -> Value {
    json!({"name": name, "browser_download_url": url, "size": size, "digest": digest})
}

fn sha256(body: &str) -> String {
    let hex: String = Sha256::digest(body.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("sha256:{hex}")
}

/// `tests/docker/fake-provider.sh` with `edits` applied.
fn script(edits: &[(&str, &str)]) -> String {
    let mut text = std::fs::read_to_string(FAKE_SH).unwrap();
    for (from, to) in edits {
        assert!(text.contains(from), "{from} not in the script");
        text = text.replace(from, to);
    }
    text
}

const NO_START: &str = "#!/bin/sh\nexit 1\n";

/// An app whose providers directory is under `tmp` and whose GitHub API is
/// `mock`, with an admin.
async fn app(
    tmp: &TempDir,
    mock: &Mock,
    builtins: Vec<Arc<dyn Provider>>,
) -> (TestApp, std::path::PathBuf, TestUser) {
    app_with(tmp, mock, builtins, json!({})).await
}

/// `app`, with the keys of `extra` added to the config.
async fn app_with(
    tmp: &TempDir,
    mock: &Mock,
    builtins: Vec<Arc<dyn Provider>>,
    extra: Value,
) -> (TestApp, std::path::PathBuf, TestUser) {
    let dir = tmp.0.join("providers");
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = json!({
        "providers_dir": dir.display().to_string(),
        "providers_github_api": mock.base,
    });
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            config[key] = value;
        }
    }
    let app = TestApp::with_builtins(config, builtins).await;
    let a = admin(&app, "a").await;
    (app, dir, a)
}

async fn install_repo(app: &TestApp, a: &TestUser, body: Value) -> (StatusCode, Value) {
    api(app, a, "POST", "/api/admin/providers/install", Some(body)).await
}

fn assert_error(status: StatusCode, body: &Value, want: StatusCode, code: &str) {
    assert_eq!(status, want, "{body}");
    assert_eq!(body["error"], json!(code), "{body}");
}

/// The names in the providers directory, without the `.state` directory.
fn plugin_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name != ".state")
        .collect();
    names.sort();
    names
}

/// Test 11: a release that cannot be installed leaves nothing behind.
#[tokio::test]
async fn install_checks_the_release() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, dir, a) = app(&tmp, &mock, Vec::new()).await;
    let ok = json!({"repo": REPO, "accept": true});
    let body = script(&[]);

    let u = app.create_user("u").await;
    let (status, _) = install_repo(&app, &u, ok.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, err) = install_repo(&app, &a, json!({"repo": REPO})).await;
    assert_error(status, &err, StatusCode::BAD_REQUEST, "accept_required");
    let (status, err) = install_repo(&app, &a, json!({"repo": "a/b/c", "accept": true})).await;
    assert_error(status, &err, StatusCode::BAD_REQUEST, "invalid_repo");
    let (status, err) = install_repo(&app, &a, ok.clone()).await;
    assert_error(status, &err, StatusCode::NOT_FOUND, "release_not_found");

    // An asset URL on another host.
    mock.release(
        "v1.0.0",
        vec![asset(
            &asset_name("fake-sh"),
            "https://elsewhere.test/fake-sh",
            body.len(),
            Some(sha256(&body)),
        )],
    );
    let (status, err) = install_repo(&app, &a, ok.clone()).await;
    assert_error(status, &err, StatusCode::BAD_GATEWAY, "download_failed");
    assert_eq!(plugin_files(&dir), Vec::<String>::new());

    let url = mock.file("v1.0.0", &body);
    mock.release(
        "v1.0.0",
        vec![asset(
            &asset_name("fake-sh"),
            &url,
            body.len(),
            Some(sha256("other")),
        )],
    );
    let (status, err) = install_repo(&app, &a, ok.clone()).await;
    assert_error(
        status,
        &err,
        StatusCode::UNPROCESSABLE_ENTITY,
        "checksum_mismatch",
    );
    assert_eq!(plugin_files(&dir), Vec::<String>::new());

    mock.release(
        "v1.0.0",
        vec![asset(
            "fake-sh-plan9-mips",
            &url,
            body.len(),
            Some(sha256(&body)),
        )],
    );
    let (status, err) = install_repo(&app, &a, ok.clone()).await;
    assert_error(status, &err, StatusCode::UNPROCESSABLE_ENTITY, "no_asset");
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .contains(&asset_name("fake-sh")),
        "{err}"
    );

    mock.release(
        "v1.0.0",
        vec![asset(&asset_name("fake-sh"), &url, body.len(), None)],
    );
    let (status, err) = install_repo(&app, &a, ok.clone()).await;
    assert_error(status, &err, StatusCode::UNPROCESSABLE_ENTITY, "no_digest");

    mock.publish("fake-sh", "v1.0.0", NO_START);
    let (status, err) = install_repo(&app, &a, ok).await;
    assert_error(
        status,
        &err,
        StatusCode::UNPROCESSABLE_ENTITY,
        "incompatible",
    );
    assert_eq!(plugin_files(&dir), Vec::<String>::new());
    assert!(app.state.providers.entry("fake-sh").await.is_none());
}

/// Test 11: install, the update check, Update, a failed Update, the locks and
/// Remove.
#[tokio::test]
async fn install_update_and_remove() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, dir, a) = app(&tmp, &mock, Vec::new()).await;
    let providers = &app.state.providers;

    // The GitHub token is sent to the API and never returned.
    let token_uri = "/api/admin/providers/github-token";
    let secret = format!("gh-{}", Uuid::now_v7().simple());
    let (status, _) = api(&app, &a, "PUT", token_uri, Some(json!({"token": secret}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, card) = install_repo(&app, &a, json!({"repo": REPO, "accept": true})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["id"], json!("fake-sh"));
    assert_eq!(card["origin"], json!("github"));
    assert_eq!(card["repo"], json!(REPO));
    assert_eq!(card["installed_tag"], json!("v1.0.0"));
    assert_eq!(card["process"], json!("running"));
    assert_eq!(mock.auth(), Some(format!("Bearer {secret}")));
    // The asset is on the API's own origin, and still gets no token.
    assert_eq!(mock.asset_auth(), None);
    let list = admin_list(&app, &a).await;
    assert_eq!(list["github_token_source"], json!("saved"));
    assert!(!list.to_string().contains(&secret));
    assert_eq!(plugin_files(&dir), vec!["fake-sh".to_string()]);
    assert!(dir.join(".state/fake-sh").is_dir());
    let (status, _) = api(&app, &a, "PUT", token_uri, Some(json!({"token": null}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        admin_list(&app, &a).await["github_token_source"],
        json!(null)
    );

    // The update check.
    let v11 = script(&[("\"version\":\"1.0.0\"", "\"version\":\"1.1.0\"")]);
    mock.publish("fake-sh", "v1.1.0", &v11);
    install::check_updates(&app.state).await;
    assert_eq!(mock.auth(), None);
    let card = admin_card(&app, &a, "fake-sh").await;
    assert_eq!(card["update_available"], json!(true));
    assert_eq!(card["latest_tag"], json!("v1.1.0"));

    // Update; the entry taken before it is not synced afterwards.
    app.repo()
        .set_health("fake-sh", "ok", None, Utc::now(), None)
        .await
        .unwrap();
    let old = providers
        .entries()
        .await
        .into_iter()
        .find(|e| e.describe.id == "fake-sh")
        .unwrap();
    let uri = "/api/admin/providers/fake-sh/update";
    let (status, card) = api(&app, &a, "POST", uri, None).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["version"], json!("1.1.0"));
    assert_eq!(card["installed_tag"], json!("v1.1.0"));
    assert_eq!(card["update_available"], json!(false));
    assert_eq!(std::fs::read_to_string(dir.join("fake-sh")).unwrap(), v11);
    assert_eq!(plugin_files(&dir), vec!["fake-sh".to_string()]);
    assert!(providers.lock_current(&old).await.is_none());
    assert_eq!(
        provider_row(&app, "fake-sh").await.health.as_deref(),
        Some("ok")
    );
    let current = providers.entry("fake-sh").await.unwrap();
    assert!(providers.lock_current(&current).await.is_some());

    // An update that cannot start keeps the old file, registered.
    mock.publish("fake-sh", "v1.2.0", NO_START);
    let (status, err) = api(&app, &a, "POST", uri, None).await;
    assert_error(
        status,
        &err,
        StatusCode::UNPROCESSABLE_ENTITY,
        "incompatible",
    );
    assert_eq!(std::fs::read_to_string(dir.join("fake-sh")).unwrap(), v11);
    assert_eq!(plugin_files(&dir), vec!["fake-sh".to_string()]);
    let still = providers.entry("fake-sh").await.unwrap();
    assert!(Arc::ptr_eq(&still, &current));
    assert_eq!(
        admin_card(&app, &a, "fake-sh").await["process"],
        json!("running")
    );

    // A sync holds the lock: Update and Remove wait.
    mock.publish("fake-sh", "v1.2.0", &script(&[]));
    let held = current.sync_lock.clone().try_lock_owned().unwrap();
    let (status, err) = api(&app, &a, "POST", uri, None).await;
    assert_error(status, &err, StatusCode::CONFLICT, "busy");
    let (status, err) = api(&app, &a, "DELETE", "/api/admin/providers/fake-sh", None).await;
    assert_error(status, &err, StatusCode::CONFLICT, "busy");
    assert_eq!(std::fs::read_to_string(dir.join("fake-sh")).unwrap(), v11);
    assert_eq!(plugin_files(&dir), vec!["fake-sh".to_string()]);
    drop(held);

    // A file that can't be deleted: the install metadata goes first, so the
    // plugin keeps running as a file and DELETE can be sent again.
    let aside = tmp.0.join("fake-sh-aside");
    std::fs::rename(dir.join("fake-sh"), &aside).unwrap();
    std::fs::create_dir(dir.join("fake-sh")).unwrap();
    std::fs::write(dir.join("fake-sh/keep"), "x").unwrap();
    let (status, err) = api(&app, &a, "DELETE", "/api/admin/providers/fake-sh", None).await;
    assert_error(status, &err, StatusCode::BAD_GATEWAY, "download_failed");
    let still = providers.entry("fake-sh").await.unwrap();
    assert!(Arc::ptr_eq(&still, &current));
    assert!(dir.join(".state/fake-sh").is_dir());
    let card = admin_card(&app, &a, "fake-sh").await;
    assert_eq!(card["origin"], json!("file"));
    assert_eq!(card["repo"], Value::Null);
    assert_eq!(card["process"], json!("running"));
    let (status, err) = api(&app, &a, "POST", uri, None).await;
    assert_error(status, &err, StatusCode::CONFLICT, "not_installed");
    std::fs::remove_dir_all(dir.join("fake-sh")).unwrap();
    std::fs::rename(&aside, dir.join("fake-sh")).unwrap();

    // Remove (the retry): the file and its state go, the row stays.
    let (status, _) = api(&app, &a, "DELETE", "/api/admin/providers/fake-sh", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!dir.join("fake-sh").exists());
    assert!(!dir.join(".state/fake-sh").exists());
    assert!(providers.lock_current(&current).await.is_none());
    let card = admin_card(&app, &a, "fake-sh").await;
    assert_eq!(card["origin"], json!("missing"));
    assert_eq!(card["repo"], Value::Null);

    // A leftover download is deleted at the next load.
    std::fs::write(dir.join(".download-x"), "partial").unwrap();
    providers.load_dir(&app.state.db).await;
    assert!(!dir.join(".download-x").exists());
}

/// Test 11: a hand-placed file that provides the id.
#[tokio::test]
async fn install_refuses_an_id_a_file_provides() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, dir, a) = app(&tmp, &mock, Vec::new()).await;
    plugin_copy(&dir, "hand-placed", 0o755, &[]);
    app.state.providers.load_dir(&app.state.db).await;
    assert!(app.state.providers.entry("fake-sh").await.is_some());

    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, err) = install_repo(&app, &a, json!({"repo": REPO, "accept": true})).await;
    assert_error(
        status,
        &err,
        StatusCode::UNPROCESSABLE_ENTITY,
        "id_conflict",
    );
    assert_eq!(plugin_files(&dir), vec!["hand-placed".to_string()]);
    let entry = app.state.providers.entry("fake-sh").await.unwrap();
    assert_eq!(external_file(&entry), "hand-placed");
    app.state.providers.unregister("fake-sh").await;
}

/// Test 11: a hand-placed file named like the id, providing another id.
#[tokio::test]
async fn install_refuses_a_file_name_in_use() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, dir, a) = app(&tmp, &mock, Vec::new()).await;
    plugin_copy(
        &dir,
        "fake-sh",
        0o755,
        &[("\"id\":\"fake-sh\"", "\"id\":\"other-sh\"")],
    );
    let before = std::fs::read_to_string(dir.join("fake-sh")).unwrap();
    app.state.providers.load_dir(&app.state.db).await;
    assert!(app.state.providers.entry("other-sh").await.is_some());

    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, err) = install_repo(&app, &a, json!({"repo": REPO, "accept": true})).await;
    assert_error(
        status,
        &err,
        StatusCode::UNPROCESSABLE_ENTITY,
        "id_conflict",
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("fake-sh")).unwrap(),
        before
    );
    assert_eq!(plugin_files(&dir), vec!["fake-sh".to_string()]);
    assert!(app.state.providers.entry("fake-sh").await.is_none());
    app.state.providers.unregister("other-sh").await;
}

/// Test 11: after a swap whose start failed, the row still names the repo
/// and Update installs the release again.
#[tokio::test]
async fn update_repairs_a_failed_swap() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, dir, a) = app(&tmp, &mock, Vec::new()).await;
    let repo = app.repo();
    repo.ensure_provider("fake-sh", Utc::now()).await.unwrap();
    repo.set_install("fake-sh", Some(REPO), Some("v1.0.0"), Utc::now())
        .await
        .unwrap();
    let path = dir.join("fake-sh");
    std::fs::write(&path, NO_START).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    app.state.providers.load_dir(&app.state.db).await;
    assert!(app.state.providers.entry("fake-sh").await.is_none());

    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, card) = api(
        &app,
        &a,
        "POST",
        "/api/admin/providers/fake-sh/update",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["origin"], json!("github"));
    assert_eq!(card["process"], json!("running"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), script(&[]));
    assert!(app.state.providers.entry("fake-sh").await.is_some());
    app.state.providers.unregister("fake-sh").await;
}

/// Test 11: a release that provides a built-in's id needs the admin's
/// consent; Remove registers the built-in again.
#[tokio::test]
async fn replacing_a_built_in_needs_consent() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let builtin: Arc<dyn Provider> = Arc::new(FakeProvider::default());
    let (app, dir, a) = app(&tmp, &mock, vec![builtin.clone()]).await;
    app.register(builtin).await;

    let as_fake = script(&[("\"id\":\"fake-sh\"", "\"id\":\"fake\"")]);
    mock.publish("rpodder-fake", "v1.0.0", &as_fake);
    let repo = "mock/rpodder-fake";
    let (status, err) = install_repo(&app, &a, json!({"repo": repo, "accept": true})).await;
    assert_error(status, &err, StatusCode::CONFLICT, "replaces_builtin");
    assert!(err["message"].as_str().unwrap().contains("Fake"), "{err}");
    assert_eq!(plugin_files(&dir), Vec::<String>::new());
    let entry = app.state.providers.entry("fake").await.unwrap();
    assert!(matches!(entry.origin, Origin::BuiltIn));

    let (status, card) = install_repo(
        &app,
        &a,
        json!({"repo": repo, "accept": true, "replace_builtin": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(card["id"], json!("fake"));
    assert_eq!(card["origin"], json!("github"));
    assert_eq!(card["name"], json!("Fake (sh)"));
    assert_eq!(plugin_files(&dir), vec!["fake".to_string()]);

    let (status, _) = api(&app, &a, "DELETE", "/api/admin/providers/fake", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(plugin_files(&dir), Vec::<String>::new());
    let entry = app.state.providers.entry("fake").await.unwrap();
    assert!(matches!(entry.origin, Origin::BuiltIn));
}

const CHECK_URI: &str = "/api/admin/providers/check-updates";
const TOKEN_URI: &str = "/api/admin/providers/github-token";

/// `RPODDER_GITHUB_TOKEN` is the default; a saved token takes its place, and
/// clearing it goes back to the environment's. Neither is ever returned.
#[tokio::test]
async fn environment_token_is_the_default() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let env = format!("env-{}", Uuid::now_v7().simple());
    let saved = format!("saved-{}", Uuid::now_v7().simple());
    let (app, _dir, a) = app_with(&tmp, &mock, Vec::new(), json!({"github_token": env})).await;

    let list = admin_list(&app, &a).await;
    assert_eq!(list["github_token_source"], json!("environment"));
    assert_eq!(list["github_token_env"], json!(true));
    assert!(!list.to_string().contains(&env));

    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, card) = install_repo(&app, &a, json!({"repo": REPO, "accept": true})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    assert_eq!(mock.auth(), Some(format!("Bearer {env}")));

    let (status, _) = api(&app, &a, "PUT", TOKEN_URI, Some(json!({"token": saved}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.auth(), Some(format!("Bearer {saved}")));
    assert_eq!(body["list"]["github_token_source"], json!("saved"));
    assert!(!body.to_string().contains(&saved) && !body.to_string().contains(&env));

    // A value that cannot go in a header is refused and changes nothing.
    let (status, err) = api(&app, &a, "PUT", TOKEN_URI, Some(json!({"token": "ghp x"}))).await;
    assert_error(status, &err, StatusCode::BAD_REQUEST, "invalid_token");
    assert_eq!(
        admin_list(&app, &a).await["github_token_source"],
        json!("saved")
    );

    let (status, _) = api(&app, &a, "PUT", TOKEN_URI, Some(json!({"token": null}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(mock.auth(), Some(format!("Bearer {env}")));
    assert_eq!(body["list"]["github_token_source"], json!("environment"));
    assert!(!body.to_string().contains(&env));
}

/// Check for updates: the summary, the fresh list, the failures and who may
/// call it.
#[tokio::test]
async fn check_updates_endpoint() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, _dir, a) = app(&tmp, &mock, Vec::new()).await;

    // Nothing installed from GitHub.
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["checked"], json!(0));
    assert_eq!(body["check"]["failed"], json!([]));

    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, card) = install_repo(&app, &a, json!({"repo": REPO, "accept": true})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    let v11 = script(&[("\"version\":\"1.0.0\"", "\"version\":\"1.1.0\"")]);
    mock.publish("fake-sh", "v1.1.0", &v11);
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["checked"], json!(1));
    assert_eq!(body["check"]["updates"], json!(1));
    assert_eq!(body["check"]["failed"], json!([]));
    assert_eq!(body["check"]["error"], json!(null));
    let card = &body["list"]["providers"][0];
    assert_eq!(card["update_available"], json!(true));
    assert!(card["latest_checked_at"].is_string(), "{card}");

    // No release.
    mock.release("", vec![]);
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["checked"], json!(0));
    assert_eq!(body["check"]["failed"][0]["id"], json!("fake-sh"));
    assert_eq!(
        body["check"]["failed"][0]["code"],
        json!("release_not_found")
    );

    // A token GitHub refuses: the message says where to look, not what it is.
    let secret = format!("gh-{}", Uuid::now_v7().simple());
    let (status, _) = api(&app, &a, "PUT", TOKEN_URI, Some(json!({"token": secret}))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    mock.release_status(401);
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let failure = &body["check"]["failed"][0];
    assert_eq!(failure["code"], json!("github_error"));
    assert!(
        failure["message"]
            .as_str()
            .unwrap()
            .contains("check the GitHub token"),
        "{failure}"
    );
    assert!(!body.to_string().contains(&secret));

    let u = app.create_user("u").await;
    let (status, _) = api(&app, &u, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// Two plugins, one read failing: the other is still checked and counted,
/// and the failure names its plugin.
#[tokio::test]
async fn check_updates_one_of_two_fails() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, _dir, a) = app(&tmp, &mock, Vec::new()).await;
    mock.publish("fake-sh", "v1.0.0", &script(&[]));
    let (status, card) = install_repo(&app, &a, json!({"repo": REPO, "accept": true})).await;
    assert_eq!(status, StatusCode::OK, "{card}");
    let other = script(&[(
        "\"id\":\"fake-sh\",\"name\":\"Fake (sh)\"",
        "\"id\":\"other-sh\",\"name\":\"Other (sh)\"",
    )]);
    mock.publish("other-sh", "v1.0.0", &other);
    let (status, card) =
        install_repo(&app, &a, json!({"repo": "mock/other-sh", "accept": true})).await;
    assert_eq!(status, StatusCode::OK, "{card}");

    let (_, before) = api(&app, &a, "GET", "/api/admin/providers", None).await;
    let checked_at = |list: &Value, id: &str| {
        list["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == json!(id))
            .unwrap()["latest_checked_at"]
            .clone()
    };
    mock.publish("other-sh", "v1.1.0", &other);
    mock.fail_repo(REPO);
    let (status, body) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check"]["checked"], json!(1), "{body}");
    assert_eq!(body["check"]["updates"], json!(1), "{body}");
    assert_eq!(
        body["check"]["failed"].as_array().unwrap().len(),
        1,
        "{body}"
    );
    assert_eq!(body["check"]["failed"][0]["id"], json!("fake-sh"), "{body}");
    let providers = body["list"]["providers"].as_array().unwrap();
    let card = |id: &str| {
        providers
            .iter()
            .find(|p| p["id"] == json!(id))
            .unwrap()
            .clone()
    };
    assert_eq!(card("other-sh")["update_available"], json!(true));
    assert!(card("other-sh")["latest_checked_at"].is_string());
    // The failed read leaves the last successful one as it was.
    assert_eq!(
        checked_at(&body["list"], "fake-sh"),
        checked_at(&before, "fake-sh")
    );
}

/// One check at a time: a click during another check gets 409 `busy`.
#[tokio::test]
async fn check_updates_busy() {
    let tmp = TempDir::new();
    let mock = Mock::start().await;
    let (app, _dir, a) = app(&tmp, &mock, Vec::new()).await;
    let _held = app.state.providers.update_check_lock().lock().await;
    let (status, err) = api(&app, &a, "POST", CHECK_URI, None).await;
    assert_error(status, &err, StatusCode::CONFLICT, "busy");
}
