//! Session hardening: one-time tokens are not login sessions, credential and
//! account changes revoke sessions, and the SSO callback is bound to the
//! browser that started the login (`state`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::{
    Form, Json, Router,
    body::Body,
    http::{Request, StatusCode, header},
    routing::{get, post},
};
use chrono::{Duration, Utc};
use serde_json::json;
use tower::ServiceExt;
use uuid::Uuid;

use rpodder_core::repo::{SessionRepo, UserRepo};
use rpodder_core::types::Session;

use super::{TestApp, TestUser};

async fn add_token(app: &TestApp, user: &TestUser, token: &str) {
    SessionRepo::create(
        &app.repo(),
        &Session {
            id: Uuid::now_v7(),
            user_id: user.user.id,
            token: token.to_string(),
            expires_at: Utc::now() + Duration::hours(1),
            created_at: Utc::now(),
        },
    )
    .await
    .unwrap();
}

/// Sets the user's SSO grace (`users.sso_grace_until`, written only by
/// migration 017) to `hours` from now.
async fn set_sso_grace(app: &TestApp, user: &TestUser, hours: i64) {
    sqlx::query("UPDATE users SET sso_grace_until = ? WHERE id = ?")
        .bind((Utc::now() + Duration::hours(hours)).to_rfc3339())
        .bind(user.user.id.to_string())
        .execute(&app.repo().pool)
        .await
        .unwrap();
}

async fn admin(app: &TestApp) -> TestUser {
    let admin = app.create_user("admin").await;
    UserRepo::set_admin(&app.repo(), admin.user.id, true)
        .await
        .unwrap();
    admin
}

fn devices_uri(user: &TestUser) -> String {
    format!("/api/2/devices/{}.json", user.user.username)
}

#[tokio::test]
async fn reset_and_activation_tokens_are_not_sessions() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    add_token(&app, &alice, "reset-abc").await;
    add_token(&app, &alice, "activate-def").await;

    let (status, _) = app.get(&alice.cookie, &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::OK, "a login session still works");
    for token in ["reset-abc", "activate-def"] {
        let (status, _) = app
            .get(&format!("sessionid={token}"), &devices_uri(&alice))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{token} used as a cookie");
    }
}

#[tokio::test]
async fn password_reset_confirm_revokes_sessions() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    add_token(&app, &alice, "reset-abc").await;

    let (status, _) = app
        .post_json(
            "",
            "/api/2/password-reset/confirm",
            json!({"token": "abc", "new_password": "newpass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app.get(&alice.cookie, &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "old session survived");
}

#[tokio::test]
async fn admin_set_password_revokes_sessions() {
    let app = TestApp::new().await;
    let admin = admin(&app).await;
    let alice = app.create_user("alice").await;

    let (status, _) = app
        .post_json(
            &admin.cookie,
            "/api/admin/users/alice/password",
            json!({"password": "newpass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app.get(&alice.cookie, &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "old session survived");
    let (status, _) = app.get(&admin.cookie, &devices_uri(&admin)).await;
    assert_eq!(status, StatusCode::OK, "the admin's own session is kept");
}

#[tokio::test]
async fn admin_setting_own_password_stays_logged_in() {
    let app = TestApp::new().await;
    let admin = admin(&app).await;
    add_token(&app, &admin, "admin-phone").await;

    let (status, _) = app
        .post_json(
            &admin.cookie,
            "/api/admin/users/admin/password",
            json!({"password": "newpass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app.get(&admin.cookie, &devices_uri(&admin)).await;
    assert_eq!(status, StatusCode::OK, "the admin's own session is kept");
    let (status, _) = app.get("sessionid=admin-phone", &devices_uri(&admin)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "other session survived");
}

#[tokio::test]
async fn deactivate_revokes_sessions() {
    let app = TestApp::new().await;
    let admin = admin(&app).await;
    let alice = app.create_user("alice").await;

    for action in ["deactivate", "activate"] {
        let (status, _) = app
            .post_json(
                &admin.cookie,
                &format!("/api/admin/users/alice/{action}"),
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{action}");
    }

    let (status, _) = app.get(&alice.cookie, &devices_uri(&alice)).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "session came back after re-activation"
    );
}

#[tokio::test]
async fn own_password_change_revokes_other_sessions() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    add_token(&app, &alice, "alice-phone").await;

    let (status, _) = app
        .post_json(
            &alice.cookie,
            "/api/2/me/password",
            json!({"old_password": "pass", "new_password": "newpass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app.get(&alice.cookie, &devices_uri(&alice)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the session making the change stays"
    );
    let (status, _) = app.get("sessionid=alice-phone", &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "other session survived");
}

#[tokio::test]
async fn password_change_without_current_password_needs_sso_session() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    add_token(&app, &alice, "alice-phone").await;

    let (status, body) = app
        .post_json(
            &alice.cookie,
            "/api/2/me/password",
            json!({"new_password": "takeover"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = app.get("sessionid=alice-phone", &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::OK, "a refused change revokes nothing");

    add_token(&app, &alice, "sso-alice").await;
    let (status, _) = app
        .post_json(
            "sessionid=sso-alice",
            "/api/2/me/password",
            json!({"new_password": "newpass"}),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "SSO accounts have no known password"
    );
}

#[tokio::test]
async fn password_reset_keeps_pending_activation_link() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    UserRepo::set_active(&app.repo(), alice.user.id, false)
        .await
        .unwrap();
    add_token(&app, &alice, "activate-xyz").await;
    add_token(&app, &alice, "reset-abc").await;

    let (status, _) = app
        .post_json(
            "",
            "/api/2/password-reset/confirm",
            json!({"token": "abc", "new_password": "newpass"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app.get("", "/api/2/activate?token=xyz").await;
    assert!(status.is_redirection(), "activation link lost: {status}");
    let user = UserRepo::find_by_id(&app.repo(), alice.user.id)
        .await
        .unwrap()
        .unwrap();
    assert!(user.is_active);
}

// --- SSO ---

const SSO_USER: &str = "sso-alice";

/// What the fake OIDC provider answers.
#[derive(Default)]
struct IdpState {
    /// The userinfo claims; also the id_token's when there is no userinfo
    /// endpoint.
    claims: serde_json::Value,
    /// Merged over the id_token claims (`null` removes one).
    id_token_patch: serde_json::Value,
    /// The PKCE challenge and the nonce of each code, registered by
    /// `sso_round_trip` from the authorization URL.
    codes: HashMap<String, (String, String)>,
}

struct FakeIdp {
    state: Arc<Mutex<IdpState>>,
}

impl FakeIdp {
    fn claims(&self, claims: serde_json::Value) {
        self.state.lock().unwrap().claims = claims;
    }
    fn patch_id_token(&self, patch: serde_json::Value) {
        self.state.lock().unwrap().id_token_patch = patch;
    }
}

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn s256(verifier: &str) -> String {
    use sha2::Digest;
    b64url(&sha2::Sha256::digest(verifier.as_bytes()))
}

/// Minimal OIDC provider: discovery, a token endpoint that enforces PKCE and
/// returns an unsigned id_token carrying the login's nonce, and (with
/// `userinfo`) a userinfo endpoint.
async fn fake_idp(userinfo: bool) -> (String, FakeIdp) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(IdpState {
        claims: json!({"sub": "idp-sso-alice", "preferred_username": SSO_USER}),
        ..Default::default()
    }));
    let mut discovery = json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
    });
    if userinfo {
        discovery["userinfo_endpoint"] = format!("{base}/userinfo").into();
    }
    let issuer = base.clone();
    let token_state = state.clone();
    let token = move |Form(form): Form<HashMap<String, String>>| {
        let state = token_state.clone();
        let issuer = issuer.clone();
        async move {
            let idp = state.lock().unwrap();
            let code = form.get("code").cloned().unwrap_or_default();
            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
            let Some((challenge, nonce)) = idp.codes.get(&code) else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "invalid_grant"})),
                );
            };
            if s256(&verifier) != *challenge {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "invalid_grant"})),
                );
            }
            let mut claims = json!({
                "iss": issuer,
                "aud": "rpodder",
                "exp": Utc::now().timestamp() + 300,
                "iat": Utc::now().timestamp(),
                "nonce": nonce,
                "sub": idp.claims["sub"],
            });
            if !userinfo {
                for (k, v) in idp.claims.as_object().unwrap() {
                    claims[k] = v.clone();
                }
            }
            if let Some(patch) = idp.id_token_patch.as_object() {
                for (k, v) in patch {
                    if v.is_null() {
                        claims.as_object_mut().unwrap().remove(k);
                    } else {
                        claims[k] = v.clone();
                    }
                }
            }
            let id_token = format!(
                "{}.{}.",
                b64url(br#"{"alg":"none"}"#),
                b64url(claims.to_string().as_bytes())
            );
            (
                StatusCode::OK,
                Json(json!({
                    "access_token": "idp-token",
                    "token_type": "Bearer",
                    "id_token": id_token,
                })),
            )
        }
    };
    let userinfo_state = state.clone();
    let idp = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || async move { Json(discovery) }),
        )
        .route("/token", post(token))
        .route(
            "/userinfo",
            get(move || async move { Json(userinfo_state.lock().unwrap().claims.clone()) }),
        );
    tokio::spawn(async move { axum::serve(listener, idp).await.unwrap() });
    (base, FakeIdp { state })
}

async fn sso_setup(userinfo: bool, extra: serde_json::Value) -> (TestApp, FakeIdp) {
    let (issuer, idp) = fake_idp(userinfo).await;
    let mut config = json!({
        "oauth_issuer_url": issuer,
        "oauth_client_id": "rpodder",
        "oauth_client_secret": "secret",
        "base_url": "http://rpodder.test",
    });
    for (k, v) in extra.as_object().unwrap() {
        config[k] = v.clone();
    }
    (TestApp::with_config(config).await, idp)
}

async fn sso_app() -> TestApp {
    sso_setup(true, json!({})).await.0
}

async fn get_full(app: &TestApp, uri: &str, cookie: Option<&str>) -> (StatusCode, Vec<String>) {
    get_with_host(app, uri, cookie, None).await
}

/// Set-Cookie values plus a `Location: …` entry for redirects.
async fn get_with_host(
    app: &TestApp,
    uri: &str,
    cookie: Option<&str>,
    host: Option<&str>,
) -> (StatusCode, Vec<String>) {
    let mut req = Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    if let Some(host) = host {
        req = req.header(header::HOST, host);
    }
    let (status, headers, _) = app.send_full(req.body(Body::empty()).unwrap()).await;
    let cookies = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let location = headers
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string());
    let mut out: Vec<String> = cookies;
    out.extend(location.map(|l| format!("Location: {l}")));
    (status, out)
}

fn query_param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    url.split(['?', '&'])
        .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
}

/// The outcome of one SSO login: status, Set-Cookie values, and the body.
struct SsoOutcome {
    status: StatusCode,
    cookies: Vec<String>,
    body: String,
}

impl SsoOutcome {
    /// The `sessionid=…` pair of the session the login opened, if any.
    fn session(&self) -> Option<String> {
        self.cookies
            .iter()
            .find(|c| c.starts_with("sessionid="))
            .map(|c| c.split(';').next().unwrap().to_string())
    }
}

/// Starts a login, lets the fake IdP accept it (registering the login's
/// PKCE challenge and nonce under a fresh code) and calls the callback from
/// the same browser, which also sends `cookie` when given.
async fn sso_round_trip(app: &TestApp, idp: &FakeIdp, cookie: Option<&str>) -> SsoOutcome {
    let (status, headers) = get_full(app, "/auth/sso/login", None).await;
    assert!(status.is_redirection(), "{status} {headers:?}");
    let location = headers
        .iter()
        .find_map(|h| h.strip_prefix("Location: "))
        .expect("redirect to the IdP");
    assert_eq!(query_param(location, "code_challenge_method"), Some("S256"));
    let state = query_param(location, "state").expect("state").to_string();
    let nonce = query_param(location, "nonce").expect("nonce").to_string();
    let challenge = query_param(location, "code_challenge")
        .expect("code_challenge")
        .to_string();
    let state_cookie = headers
        .iter()
        .find_map(|h| h.strip_prefix("rpodder_sso_state="))
        .expect("state cookie set");
    assert!(state_cookie.contains("HttpOnly"), "{state_cookie}");
    let state_cookie = state_cookie.split(';').next().unwrap().to_string();

    let code = format!("code-{}", Uuid::now_v7());
    idp.state
        .lock()
        .unwrap()
        .codes
        .insert(code.clone(), (challenge, nonce));

    let mut cookies = format!("rpodder_sso_state={state_cookie}");
    if let Some(cookie) = cookie {
        cookies = format!("{cookies}; {cookie}");
    }
    let req = Request::builder()
        .uri(format!("/auth/sso/callback?code={code}&state={state}"))
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let cookies = resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    SsoOutcome {
        status,
        cookies,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

async fn sso_user_exists(app: &TestApp) -> bool {
    user_exists(app, SSO_USER).await
}

async fn user_exists(app: &TestApp, username: &str) -> bool {
    UserRepo::find_by_username(&app.repo(), username)
        .await
        .unwrap()
        .is_some()
}

#[tokio::test]
async fn sso_callback_without_state_cookie_is_rejected() {
    let app = sso_app().await;

    let (status, headers) = get_full(&app, "/auth/sso/callback?code=c&state=s", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{headers:?}");
    assert!(
        !headers.iter().any(|h| h.starts_with("sessionid=")),
        "{headers:?}"
    );
    assert!(!sso_user_exists(&app).await, "callback logged a user in");

    let (status, _) = get_full(&app, "/auth/sso/callback?code=c", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no state at all");
}

#[tokio::test]
async fn sso_callback_with_mismatched_state_is_rejected() {
    let app = sso_app().await;

    let (status, headers) = get_full(
        &app,
        "/auth/sso/callback?code=c&state=attacker",
        Some("rpodder_sso_state=victim"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{headers:?}");
    assert!(!sso_user_exists(&app).await, "callback logged a user in");
}

#[tokio::test]
async fn sso_login_round_trip_binds_state_to_browser() {
    let (app, idp) = sso_setup(true, json!({})).await;

    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::OK, "{:?}", outcome.cookies);
    assert!(
        outcome
            .session()
            .is_some_and(|s| s.starts_with("sessionid=sso-")),
        "{:?}",
        outcome.cookies
    );
    assert!(
        outcome
            .cookies
            .iter()
            .any(|h| h.starts_with("rpodder_sso_state=;") && h.contains("Max-Age=0")),
        "state cookie cleared: {:?}",
        outcome.cookies
    );
    assert!(sso_user_exists(&app).await);
}

#[tokio::test]
async fn sso_login_moves_to_the_base_url_host_first() {
    let app = sso_app().await;

    let (status, headers) =
        get_with_host(&app, "/auth/sso/login", None, Some("192.168.1.10:3005")).await;
    assert!(status.is_redirection(), "{status} {headers:?}");
    assert!(
        headers.contains(&"Location: http://rpodder.test/auth/sso/login?canonical=1".to_string()),
        "{headers:?}"
    );
    assert!(
        !headers.iter().any(|h| h.starts_with("rpodder_sso_state=")),
        "no state cookie on the wrong host: {headers:?}"
    );

    for (uri, host) in [
        ("/auth/sso/login", "rpodder.test"),
        ("/auth/sso/login", "RPODDER.TEST"),
        // A proxy that rewrites Host must not loop.
        ("/auth/sso/login?canonical=1", "127.0.0.1:3005"),
    ] {
        let (status, headers) = get_with_host(&app, uri, None, Some(host)).await;
        assert!(status.is_redirection(), "{host}: {status} {headers:?}");
        assert!(
            headers.iter().any(|h| h.starts_with("rpodder_sso_state=")),
            "{host}: {headers:?}"
        );
        assert!(
            headers.iter().any(|h| h.contains("/authorize?")),
            "{host}: goes to the IdP: {headers:?}"
        );
    }
}

#[tokio::test]
async fn sso_callback_provider_error_clears_state() {
    let app = sso_app().await;

    let (status, headers) = get_full(
        &app,
        "/auth/sso/callback?error=access_denied&state=s1",
        Some("rpodder_sso_state=s1.verifier"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{headers:?}");
    assert!(
        headers
            .iter()
            .any(|h| h.starts_with("rpodder_sso_state=;") && h.contains("Max-Age=0")),
        "state cookie cleared: {headers:?}"
    );
    assert!(!sso_user_exists(&app).await);
}

#[tokio::test]
async fn basic_login_opens_a_session_while_the_credentials_hold() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let login = || {
        Request::builder()
            .method("POST")
            .uri("/api/2/auth/alice/login.json")
            // alice:pass
            .header(header::AUTHORIZATION, "Basic YWxpY2U6cGFzcw==")
            .body(Body::empty())
            .unwrap()
    };

    let (status, headers, _) = app.send_full(login()).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (status, _) = app.get(&cookie, &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::OK, "the new session works");

    // The middleware verified the old password, then the password changed
    // before the handler stored the session: the login is refused.
    let verified = crate::middleware::auth::AuthUser(alice.user.clone());
    UserRepo::update_password(&app.repo(), alice.user.id, "other-hash")
        .await
        .unwrap();
    let state = app.state.clone();
    let refused = crate::routes::auth::login(
        axum::extract::State(state),
        axum::extract::Path("alice".to_string()),
        axum::Extension(verified),
        axum::Extension(crate::middleware::auth::AuthVia(
            crate::middleware::auth::AuthMethod::Password,
        )),
    )
    .await;
    assert_eq!(refused.unwrap_err(), StatusCode::UNAUTHORIZED);
}

// --- Session cookie and HTTP Basic together ---

fn post_with(uri: &str, cookie: &str, basic: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::AUTHORIZATION, format!("Basic {basic}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn basic_credentials_win_over_a_session_cookie() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;

    // A browser still logged in as alice logs in as bob (bob:pass).
    let (status, headers, _) = app
        .send_full(post_with(
            "/api/2/auth/bob/login.json",
            &alice.cookie,
            "Ym9iOnBhc3M=",
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    let cookie = headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (status, _) = app.get(&cookie, &devices_uri(&bob)).await;
    assert_eq!(status, StatusCode::OK, "the new session is bob's");
    let (status, _) = app.get(&cookie, &devices_uri(&alice)).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the new session is not alice's"
    );
}

#[tokio::test]
async fn wrong_basic_password_is_refused_despite_a_session_cookie() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;

    // alice:wrong, with alice's own valid cookie.
    let (status, headers, _) = app
        .send_full(post_with(
            "/api/2/auth/alice/login.json",
            &alice.cookie,
            "YWxpY2U6d3Jvbmc=",
        ))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        headers.get(header::SET_COOKIE).is_none(),
        "no session opened"
    );
}

// --- SSO identity: the account follows the IdP `sub` ---

#[tokio::test]
async fn sso_does_not_take_over_an_account_with_the_same_name() {
    let (app, idp) = sso_setup(true, json!({"oauth_admin_group": "admins"})).await;
    let local = admin(&app).await;
    idp.claims(json!({"sub": "idp-someone", "preferred_username": "admin"}));

    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::FORBIDDEN, "{}", outcome.body);
    assert!(outcome.session().is_none(), "{:?}", outcome.cookies);
    assert!(
        outcome.body.contains(r#"<a href="/auth/sso/login">"#),
        "the page explains how to link: {}",
        outcome.body
    );
    let after = UserRepo::find_by_id(&app.repo(), local.user.id)
        .await
        .unwrap()
        .unwrap();
    assert!(after.is_admin, "the local admin keeps its role");
}

#[tokio::test]
async fn sso_links_an_account_from_its_open_session() {
    let (app, idp) = sso_setup(true, json!({})).await;
    let alice = app.create_user("alice").await;
    idp.claims(json!({"sub": "idp-alice", "preferred_username": "alice"}));

    let outcome = sso_round_trip(&app, &idp, Some(&alice.cookie)).await;
    assert_eq!(outcome.status, StatusCode::OK, "{}", outcome.body);
    let session = outcome.session().expect("session opened");
    let (status, _) = app.get(&session, &devices_uri(&alice)).await;
    assert_eq!(status, StatusCode::OK, "the session is alice's");

    // Linked: the next login needs no open session.
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::OK, "{}", outcome.body);

    // Another IdP identity with the same name gets nothing, and the page says
    // why instead of asking for a password login that cannot help.
    idp.claims(json!({"sub": "idp-mallory", "preferred_username": "alice"}));
    let outcome = sso_round_trip(&app, &idp, Some(&alice.cookie)).await;
    assert_eq!(outcome.status, StatusCode::FORBIDDEN, "{}", outcome.body);
    assert!(outcome.session().is_none());
    assert!(
        outcome.body.contains("is linked to another account"),
        "{}",
        outcome.body
    );
    assert!(!outcome.body.contains("/login"), "{}", outcome.body);
}

#[tokio::test]
async fn sso_does_not_link_an_account_by_email() {
    // Registration does not verify addresses, so a matching email proves
    // nothing: anyone could have registered "dave" with dave's address.
    let (app, idp) = sso_setup(true, json!({})).await;
    let hash = crate::middleware::auth::hash_password("pass").unwrap();
    UserRepo::create(&app.repo(), "dave", &hash, Some("dave@example.com"))
        .await
        .unwrap();
    idp.claims(json!({
        "sub": "idp-dave",
        "preferred_username": "dave",
        "email": "dave@example.com",
        "email_verified": true,
    }));

    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::FORBIDDEN, "{}", outcome.body);
    assert!(outcome.session().is_none());
    assert!(
        outcome.body.contains("Ask an administrator"),
        "{}",
        outcome.body
    );
}

#[tokio::test]
async fn sso_links_an_account_in_its_sso_grace() {
    let (app, idp) = sso_setup(true, json!({})).await;
    // SSO accounts from before identities were linked, with no session left
    // (they logged out): migration 017 gave each a grace.
    let erin = app.create_user("erin").await;
    set_sso_grace(&app, &erin, 1).await;
    let frank = app.create_user("frank").await;
    set_sso_grace(&app, &frank, -1).await;
    let gina = app.create_user("gina").await;
    set_sso_grace(&app, &gina, 1).await;
    UserRepo::set_active(&app.repo(), gina.user.id, false)
        .await
        .unwrap();
    for user in [&erin, &frank, &gina] {
        SessionRepo::delete_for_user(&app.repo(), user.user.id, None, None)
            .await
            .unwrap();
    }

    idp.claims(json!({"sub": "idp-erin", "preferred_username": "erin"}));
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::OK, "{}", outcome.body);
    let session = outcome.session().expect("session opened");
    let (status, _) = app.get(&session, &devices_uri(&erin)).await;
    assert_eq!(status, StatusCode::OK, "the session is erin's");

    for (sub, name, why) in [
        ("idp-frank", "frank", "the grace has passed"),
        ("idp-gina", "gina", "the account is deactivated"),
    ] {
        idp.claims(json!({"sub": sub, "preferred_username": name}));
        let outcome = sso_round_trip(&app, &idp, None).await;
        assert_eq!(
            outcome.status,
            StatusCode::FORBIDDEN,
            "{why}: {}",
            outcome.body
        );
        let linked = UserRepo::find_by_sso_subject(&app.repo(), sub)
            .await
            .unwrap();
        assert!(linked.is_none(), "{why}: not linked");
    }
}

#[tokio::test]
async fn sso_follows_the_subject_when_the_name_changes() {
    let (app, idp) = sso_setup(true, json!({})).await;
    idp.claims(json!({"sub": "idp-carol", "preferred_username": "carol"}));
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::OK, "{}", outcome.body);

    idp.claims(json!({"sub": "idp-carol", "preferred_username": "caroline"}));
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::OK, "{}", outcome.body);
    assert!(
        outcome.body.contains(r#"setItem('rpodder_user',"carol")"#),
        "{}",
        outcome.body
    );
    assert!(!user_exists(&app, "caroline").await, "no second account");
}

#[tokio::test]
async fn sso_rejects_a_bad_id_token() {
    let past = Utc::now().timestamp() - 300;
    for patch in [
        json!({"nonce": "another-login"}),
        json!({"aud": "another-client"}),
        json!({"iss": "http://evil.test"}),
        json!({"exp": past}),
        json!({"sub": "not-the-userinfo-sub"}),
    ] {
        let (app, idp) = sso_setup(true, json!({})).await;
        idp.patch_id_token(patch.clone());
        let outcome = sso_round_trip(&app, &idp, None).await;
        assert_eq!(outcome.status, StatusCode::UNAUTHORIZED, "{patch}");
        assert!(outcome.session().is_none(), "{patch}");
        assert!(!sso_user_exists(&app).await, "{patch}");
    }

    // No `sub` at all.
    let (app, idp) = sso_setup(true, json!({})).await;
    idp.claims(json!({"preferred_username": SSO_USER}));
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::UNAUTHORIZED);
    assert!(!sso_user_exists(&app).await);
}

#[tokio::test]
async fn sso_without_userinfo_reads_the_checked_id_token() {
    let (app, idp) = sso_setup(false, json!({})).await;
    idp.patch_id_token(json!({"aud": ["other", "rpodder"]}));
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::OK, "{}", outcome.body);
    assert!(sso_user_exists(&app).await);

    let (app, idp) = sso_setup(false, json!({})).await;
    idp.patch_id_token(json!({"aud": "another-client"}));
    let outcome = sso_round_trip(&app, &idp, None).await;
    assert_eq!(outcome.status, StatusCode::UNAUTHORIZED);
    assert!(!sso_user_exists(&app).await);
}

#[tokio::test]
async fn sso_refuses_a_code_without_its_verifier() {
    let (app, idp) = sso_setup(true, json!({})).await;
    // The IdP holds the challenge of another verifier for every code.
    let (status, headers) = get_full(&app, "/auth/sso/login", None).await;
    assert!(status.is_redirection());
    let location = headers
        .iter()
        .find_map(|h| h.strip_prefix("Location: "))
        .unwrap();
    let state = query_param(location, "state").unwrap().to_string();
    let nonce = query_param(location, "nonce").unwrap().to_string();
    let state_cookie = headers
        .iter()
        .find_map(|h| h.strip_prefix("rpodder_sso_state="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    idp.state
        .lock()
        .unwrap()
        .codes
        .insert("c1".into(), (s256("another-verifier"), nonce));

    let (status, headers) = get_full(
        &app,
        &format!("/auth/sso/callback?code=c1&state={state}"),
        Some(&format!("rpodder_sso_state={state_cookie}")),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    assert!(!headers.iter().any(|h| h.starts_with("sessionid=")));
    assert!(!sso_user_exists(&app).await);
}
