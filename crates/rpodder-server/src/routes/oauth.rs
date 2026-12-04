//! OAuth2/OIDC authentication routes.

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{AppendHeaders, IntoResponse, Redirect, Response},
};
use chrono::{Duration, Utc};
use serde::Deserialize;
use uuid::Uuid;

use rpodder_core::repo::{SessionRepo, UserRepo};
use rpodder_core::types::{Session, User};

use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

macro_rules! with_repo {
    ($state:expr, |$repo:ident| $body:expr) => {
        match &*$state.db {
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

/// Cookie binding an SSO login to the browser that started it, as
/// `{state}.{PKCE verifier}`: `sso_login` sends the state (also the nonce) to
/// the provider, `sso_callback` requires the provider to echo the same state
/// back and sends the verifier with the code.
const SSO_STATE_COOKIE: &str = "rpodder_sso_state";

/// The PKCE S256 challenge of `verifier` (RFC 7636 4.2).
fn pkce_challenge(verifier: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier))
}

fn sso_state_cookie(value: &str, max_age: u32) -> String {
    format!("{SSO_STATE_COOKIE}={value}; Path=/auth/sso; HttpOnly; SameSite=Lax; Max-Age={max_age}")
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('='))
        .map(str::to_string)
}

/// Whether the request reached the host of `base_url`. Unknown (no Host
/// header, unparsable URL) counts as yes.
fn on_base_url_host(headers: &HeaderMap, base_url: &str) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return true;
    };
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return true;
    };
    let Some(base_host) = url.host_str() else {
        return true;
    };
    let base = match url.port() {
        Some(port) => format!("{base_host}:{port}"),
        None => base_host.to_string(),
    };
    host.eq_ignore_ascii_case(&base)
}

#[derive(Deserialize)]
pub struct LoginParams {
    pub canonical: Option<String>,
}

/// GET /auth/sso/login — redirect to OIDC provider
pub async fn sso_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<LoginParams>,
) -> Result<Response, StatusCode> {
    let config = &state.config;
    if !config.oauth_configured() {
        return Err(StatusCode::NOT_FOUND);
    }

    // The state cookie lands on the host serving this request, but the
    // provider sends the browser back to `{base_url}/auth/sso/callback`.
    // Start over on that host, or the callback arrives without the cookie.
    // `canonical` stops a redirect loop behind a proxy that rewrites Host.
    if !config.base_url.is_empty()
        && params.canonical.is_none()
        && !on_base_url_host(&headers, &config.base_url)
    {
        let login = format!(
            "{}/auth/sso/login?canonical=1",
            config.base_url.trim_end_matches('/')
        );
        return Ok(Redirect::temporary(&login).into_response());
    }

    let base_url = if config.base_url.is_empty() {
        format!("http://{}:{}", config.host, config.port)
    } else {
        config.base_url.clone()
    };

    let redirect_uri = format!("{base_url}/auth/sso/callback");

    // Build authorization URL manually (simpler than full OIDC discovery for now)
    // For generic OIDC, discover the authorization endpoint
    let http_client = reqwest::Client::new();
    let discovery_url = format!(
        "{}/.well-known/openid-configuration",
        config.oauth_issuer_url.trim_end_matches('/')
    );

    let discovery: serde_json::Value = http_client
        .get(&discovery_url)
        .send()
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "OIDC discovery failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .json()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let auth_endpoint = discovery["authorization_endpoint"]
        .as_str()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;

    // The state doubles as the OIDC nonce: random, single-use, and bound to
    // this browser by the state cookie. The PKCE verifier stays in the cookie,
    // never in a URL.
    let state_param = crate::routes::auth::generate_token();
    let verifier = crate::routes::auth::generate_token();

    // Request groups scope if admin group mapping is configured
    let scope = if config.oauth_admin_group.is_empty() {
        "openid+profile+email".to_string()
    } else {
        "openid+profile+email+groups".to_string()
    };

    let auth_url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={scope}&state={state_param}\
         &nonce={state_param}&code_challenge={}&code_challenge_method=S256",
        auth_endpoint,
        urlencoding::encode(&config.oauth_client_id),
        urlencoding::encode(&redirect_uri),
        pkce_challenge(&verifier),
    );

    let cookie = sso_state_cookie(&format!("{state_param}.{verifier}"), 600);
    Ok((
        [(header::SET_COOKIE, cookie)],
        Redirect::temporary(&auth_url),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct CallbackParams {
    /// Absent when the provider reports an `error` (e.g. the user denied access).
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

/// GET /auth/sso/callback — handle OIDC callback, create/login user
pub async fn sso_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<CallbackParams>,
) -> Response {
    if !state.config.oauth_configured() {
        return StatusCode::NOT_FOUND.into_response();
    }

    // A callback this browser did not start (no or another state cookie) is
    // refused: otherwise a crafted link logs the victim into the attacker's
    // account (login CSRF). The state is single-use, so it is cleared on
    // every outcome.
    let clear_state = AppendHeaders([(header::SET_COOKIE, sso_state_cookie("", 0))]);
    let cookie = cookie_value(&headers, SSO_STATE_COOKIE);
    let login = cookie
        .as_deref()
        .and_then(|v| v.split_once('.'))
        .filter(|(expected, verifier)| !expected.is_empty() && !verifier.is_empty());
    let Some((nonce, verifier)) =
        login.filter(|(expected, _)| params.state.as_deref() == Some(*expected))
    else {
        tracing::warn!("SSO callback with missing or mismatched state");
        return (StatusCode::BAD_REQUEST, clear_state).into_response();
    };

    let Some(code) = params.code.as_deref() else {
        tracing::warn!(error = ?params.error, "SSO provider returned no code");
        return (StatusCode::UNAUTHORIZED, clear_state).into_response();
    };

    let login = SsoLogin {
        code,
        nonce,
        verifier,
    };
    match complete_sso_login(&state, &headers, login).await {
        Ok(resp) => (clear_state, resp).into_response(),
        Err(status) => (status, clear_state).into_response(),
    }
}

/// What the callback hands on: the provider's code, and the nonce and PKCE
/// verifier of the login this browser started.
struct SsoLogin<'a> {
    code: &'a str,
    nonce: &'a str,
    verifier: &'a str,
}

/// Leeway for the IdP's clock when checking an ID token's `exp`.
const ID_TOKEN_CLOCK_SKEW_SECS: i64 = 60;

/// Exchange the authorization code, find, link or create the account of the
/// IdP identity (`sub`) and open a session.
async fn complete_sso_login(
    state: &AppState,
    headers: &HeaderMap,
    login: SsoLogin<'_>,
) -> Result<Response, StatusCode> {
    let config = &state.config;

    let base_url = if config.base_url.is_empty() {
        format!("http://{}:{}", config.host, config.port)
    } else {
        config.base_url.clone()
    };
    let redirect_uri = format!("{base_url}/auth/sso/callback");

    let http_client = reqwest::Client::new();

    // Discover token endpoint
    let discovery_url = format!(
        "{}/.well-known/openid-configuration",
        config.oauth_issuer_url.trim_end_matches('/')
    );
    let discovery: serde_json::Value = http_client
        .get(&discovery_url)
        .send()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .json()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let token_endpoint = discovery["token_endpoint"]
        .as_str()
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    let userinfo_endpoint = discovery["userinfo_endpoint"].as_str();
    let issuer = discovery["issuer"]
        .as_str()
        .unwrap_or(&config.oauth_issuer_url);

    // Exchange code for token
    let token_resp: serde_json::Value = http_client
        .post(token_endpoint)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", login.code),
            ("redirect_uri", &redirect_uri),
            ("client_id", &config.oauth_client_id),
            ("client_secret", &config.oauth_client_secret),
            ("code_verifier", login.verifier),
        ])
        .send()
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "token exchange failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .json()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // The token response is never logged: it carries the tokens.
    let Some(access_token) = token_resp["access_token"].as_str() else {
        tracing::warn!(error = ?token_resp["error"].as_str(), "SSO token exchange refused");
        return Err(StatusCode::UNAUTHORIZED);
    };
    let id_claims = token_resp["id_token"]
        .as_str()
        .ok_or("missing")
        .and_then(|t| {
            checked_id_token(
                t,
                issuer,
                &config.oauth_client_id,
                login.nonce,
                Utc::now().timestamp(),
            )
        })
        .map_err(|reason| {
            tracing::warn!(reason, "SSO id_token refused");
            StatusCode::UNAUTHORIZED
        })?;

    // The claims: userinfo's when the provider has the endpoint (groups may
    // live only there), for the same `sub` as the ID token (OIDC Core 5.3.2).
    let claims = if let Some(userinfo_url) = userinfo_endpoint {
        let userinfo: serde_json::Value = http_client
            .get(userinfo_url)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .json()
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if userinfo["sub"] != id_claims["sub"] {
            tracing::warn!("SSO userinfo sub differs from the id_token's");
            return Err(StatusCode::UNAUTHORIZED);
        }
        userinfo
    } else {
        id_claims
    };

    let Some(subject) = claims["sub"].as_str().filter(|s| !s.is_empty()) else {
        tracing::warn!("SSO claims without sub");
        return Err(StatusCode::UNAUTHORIZED);
    };
    let username = claims["preferred_username"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(subject);
    let email = claims["email"].as_str();
    let groups = extract_groups(&claims);

    // Determine if user should be admin based on group membership
    let should_be_admin = !config.oauth_admin_group.is_empty()
        && groups.iter().any(|g| g == &config.oauth_admin_group);

    let account = SsoIdentity {
        subject,
        username,
        email,
    };
    let user = match sso_account(state, headers, &account).await? {
        Ok(user) => user,
        Err(refusal) => {
            let reason = match refusal {
                SsoRefusal::Unproven => "an unlinked account has this name and no proof",
                SsoRefusal::LinkedElsewhere => {
                    "the account with this name is linked to another identity"
                }
            };
            tracing::warn!(username = %username, reason, "SSO login refused");
            return Ok((
                StatusCode::FORBIDDEN,
                axum::response::Html(sso_refused_html(username, refusal)),
            )
                .into_response());
        }
    };

    if !user.is_active {
        return Err(StatusCode::FORBIDDEN);
    }

    // Update admin status based on SSO group membership (on every login)
    if !config.oauth_admin_group.is_empty() && user.is_admin != should_be_admin {
        let _ = with_repo!(state, |repo| {
            UserRepo::set_admin(&repo, user.id, should_be_admin).await
        });
    }

    // Create session
    let token = format!(
        "{}{}",
        crate::middleware::auth::SSO_SESSION_PREFIX,
        crate::routes::auth::generate_token()
    );
    let duration_days = config.session_duration_days;
    let session = Session {
        id: Uuid::now_v7(),
        user_id: user.id,
        token: token.clone(),
        expires_at: Utc::now() + Duration::days(i64::from(duration_days)),
        created_at: Utc::now(),
    };

    // Refused if the account was deactivated since it was looked up.
    let created = with_repo!(state, |repo| {
        SessionRepo::create_login(&repo, &session, None).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !created {
        return Err(StatusCode::FORBIDDEN);
    }

    // Set session cookie and also store username in localStorage via a redirect page
    let max_age = u64::from(duration_days) * 24 * 3600;
    let cookie = format!("sessionid={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}");

    // Determine actual admin status (may have been updated above)
    let is_admin_now = if !config.oauth_admin_group.is_empty() {
        should_be_admin
    } else {
        user.is_admin
    };

    tracing::info!(user_id = %user.id, is_admin = is_admin_now, "SSO login");

    Ok((
        [(header::SET_COOKIE, cookie)],
        axum::response::Html(sso_redirect_html(&user.username, is_admin_now)),
    )
        .into_response())
}

/// The payload of an ID token received straight from the token endpoint,
/// once its `iss`, `aud`, `exp` and `nonce` hold; otherwise what failed. The
/// signature is not checked: in the code flow OIDC Core 3.1.3.7 lets the TLS
/// connection to the token endpoint stand in for it.
fn checked_id_token(
    id_token: &str,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: i64,
) -> Result<serde_json::Value, &'static str> {
    use base64::Engine;
    let payload = id_token.split('.').nth(1).ok_or("malformed")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|_| "malformed")?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| "malformed")?;
    if claims["iss"].as_str() != Some(issuer) {
        return Err("iss");
    }
    let audience = match &claims["aud"] {
        serde_json::Value::String(aud) => aud == client_id,
        serde_json::Value::Array(auds) => auds.iter().any(|a| a.as_str() == Some(client_id)),
        _ => false,
    };
    if !audience {
        return Err("aud");
    }
    if claims["exp"]
        .as_i64()
        .is_none_or(|exp| exp + ID_TOKEN_CLOCK_SKEW_SECS <= now)
    {
        return Err("exp");
    }
    if claims["nonce"].as_str() != Some(nonce) {
        return Err("nonce");
    }
    Ok(claims)
}

/// Who the IdP says signed in.
struct SsoIdentity<'a> {
    subject: &'a str,
    username: &'a str,
    email: Option<&'a str>,
}

/// Why an SSO login found no account.
#[derive(Clone, Copy)]
enum SsoRefusal {
    /// An unlinked account has the IdP's name, and the login did not prove it
    /// owns it.
    Unproven,
    /// The account with the IdP's name is linked to another identity.
    LinkedElsewhere,
}

/// The account of the IdP identity: the one linked to its `sub`; else a new
/// account named after it, linked; else the existing account of that name,
/// linked now if this browser holds a session of it, or if the account is
/// active and its SSO grace has not passed. A refusal when that account
/// cannot be linked (no such proof, or it is linked to another identity).
///
/// The grace is for accounts that signed in through SSO before identities
/// were linked: migration 017 set it, once, to the expiry of the account's
/// latest SSO session, so it lasts one session lifetime whether or not the
/// user logs out. An email address is no proof: an account's address is not
/// verified, so anyone could register a colleague's name and address ahead
/// of them.
async fn sso_account(
    state: &AppState,
    headers: &HeaderMap,
    id: &SsoIdentity<'_>,
) -> Result<Result<User, SsoRefusal>, StatusCode> {
    let internal = |_| StatusCode::INTERNAL_SERVER_ERROR;
    let linked = with_repo!(state, |repo| {
        UserRepo::find_by_sso_subject(&repo, id.subject).await
    })
    .map_err(internal)?;
    if let Some(user) = linked {
        return Ok(Ok(user));
    }

    let existing = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, id.username).await
    })
    .map_err(internal)?;
    let user = match existing {
        None => {
            let hash =
                crate::middleware::auth::hash_password(&crate::routes::auth::generate_token())
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            with_repo!(state, |repo| {
                UserRepo::create(&repo, id.username, &hash, id.email).await
            })
            .map_err(internal)?
        }
        Some(user) => {
            let browser_session = crate::middleware::auth::session_user(state, headers)
                .await
                .is_some_and(|u| u.id == user.id);
            let grace = user.is_active
                && with_repo!(state, |repo| {
                    UserRepo::sso_grace_open(&repo, user.id).await
                })
                .map_err(internal)?;
            if !browser_session && !grace {
                return Ok(Err(SsoRefusal::Unproven));
            }
            user
        }
    };

    let linked = with_repo!(state, |repo| {
        UserRepo::link_sso_subject(&repo, user.id, id.subject).await
    })
    .map_err(internal)?;
    if linked {
        return Ok(Ok(user));
    }
    // Already linked: by a concurrent login of this identity, or to another.
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_sso_subject(&repo, id.subject).await
    })
    .map_err(internal)?;
    Ok(user.ok_or(SsoRefusal::LinkedElsewhere))
}

/// The page of a refused SSO login: an account has the IdP's name, and this
/// sign-in could not prove it owns it, or it is linked to another identity.
fn sso_refused_html(username: &str, refusal: SsoRefusal) -> String {
    let name = username
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let body = match refusal {
        SsoRefusal::Unproven => format!(
            r#"<p>An rpodder account named <b>{name}</b> already exists and is not linked to this sign-in.</p><ol><li><a href="/login" target="_blank" rel="noopener">Open the sign-in page in a new tab</a> and sign in to <b>{name}</b> with its password. No password? Ask an administrator to set one.</li><li>Come back to this tab and <a href="/auth/sso/login">sign in with SSO again</a>: that links the two.</li></ol>"#
        ),
        SsoRefusal::LinkedElsewhere => format!(
            r#"<p>The rpodder account named <b>{name}</b> is linked to another account at your sign-in provider, so this sign-in cannot open it. Sign in with the provider account it is linked to.</p>"#
        ),
    };
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Sign-in not linked</title></head><body><h1>This sign-in is not linked to an account</h1>{body}</body></html>"#
    )
}

/// Small HTML page that stores the username in localStorage before going to /.
/// The username comes from the IdP, so it is embedded as a JSON string literal
/// with `<`, `>` and `&` escaped: it can neither close the string nor the
/// `<script>` element.
fn sso_redirect_html(username: &str, is_admin: bool) -> String {
    let username = serde_json::to_string(username)
        .unwrap_or_else(|_| "\"\"".to_string())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    format!(
        r#"<html><script>localStorage.setItem('rpodder_user',{username});localStorage.setItem('rpodder_admin','{is_admin}');window.location='/';</script></html>"#
    )
}

/// GET /auth/sso/info — check if SSO is configured (public, for UI)
pub async fn sso_info(State(state): State<AppState>) -> impl IntoResponse {
    let config = &state.config;
    axum::Json(serde_json::json!({
        "enabled": config.oauth_configured(),
        "provider_name": config.oauth_provider_name,
        "registration": config.registration,
        "podcastindex": config.podcastindex_configured(),
        "public_directory": config.public_directory,
    }))
}

/// Extract groups from OIDC claims (supports "groups" as array of strings)
fn extract_groups(claims: &serde_json::Value) -> Vec<String> {
    claims["groups"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::sso_redirect_html;

    #[test]
    fn sso_redirect_html_escapes_username() {
        let html = sso_redirect_html("x');alert(1);//</script><script>alert(2)", false);
        assert!(
            html.contains(r#"setItem('rpodder_user',"x');alert(1);//\u003c/script\u003e\u003cscript\u003ealert(2)")"#),
            "{html}"
        );
        assert_eq!(html.matches("<script>").count(), 1, "{html}");
        assert_eq!(html.matches("</script>").count(), 1, "{html}");
    }

    #[test]
    fn sso_redirect_html_plain_username() {
        let html = sso_redirect_html("alice", true);
        assert!(
            html.contains(r#"setItem('rpodder_user',"alice")"#),
            "{html}"
        );
        assert!(html.contains("setItem('rpodder_admin','true')"), "{html}");
    }
}
