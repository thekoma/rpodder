use axum::{
    extract::Request,
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use rpodder_core::repo::{SessionRepo, UserRepo};
use rpodder_core::types::User;

use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

/// Prefixes of the one-time tokens (account activation, password reset) that
/// share the `sessions` table with login sessions. They never authenticate a
/// request: the activation and reset endpoints look them up themselves.
pub const ACTIVATE_TOKEN_PREFIX: &str = "activate-";
pub const RESET_TOKEN_PREFIX: &str = "reset-";
/// Prefix of login sessions created by the SSO callback.
pub const SSO_SESSION_PREFIX: &str = "sso-";

fn is_one_time_token(token: &str) -> bool {
    token.starts_with(ACTIVATE_TOKEN_PREFIX) || token.starts_with(RESET_TOKEN_PREFIX)
}

/// Key used to store the authenticated user in request extensions.
#[derive(Clone)]
pub struct AuthUser(pub User);

/// Creates an auth middleware closure that captures the AppState.
pub fn require_auth_layer(
    state: AppState,
) -> impl Fn(Request, Next) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>>
+ Clone
+ Send {
    move |req, next| {
        let state = state.clone();
        Box::pin(require_auth(state, req, next))
    }
}

async fn require_auth(state: AppState, mut req: Request, next: Next) -> Response {
    // Extract header values upfront (before any async work) since Request is not Sync
    let headers = req.headers().clone();
    match authenticate(&state, &headers).await {
        Some(user) => {
            req.extensions_mut().insert(AuthUser(user));
            next.run(req).await
        }
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// The user a request authenticates as, if any: HTTP Basic credentials when
/// the request carries them (a wrong password is no user, whatever cookie
/// comes along), otherwise the session cookie. Explicit credentials win, so
/// logging in as someone else from a browser or client that still holds a
/// session works. Also for public routes that do more for a logged-in caller.
pub async fn authenticate(state: &AppState, headers: &axum::http::HeaderMap) -> Option<User> {
    if let Some((username, password)) = extract_basic_auth(headers) {
        return resolve_basic_auth(state, &username, &password).await;
    }
    session_user(state, headers).await
}

/// The user of the request's session cookie, if any, without looking at HTTP
/// Basic (see [`authenticate`]). For fields only the web UI needs, so a
/// gpodder client's Basic Auth on a public route costs no password check.
pub async fn session_user(state: &AppState, headers: &axum::http::HeaderMap) -> Option<User> {
    let token = session_token(headers)?;
    resolve_session(state, &token).await
}

/// The `sessionid` cookie of the request, if any.
pub fn session_token(headers: &axum::http::HeaderMap) -> Option<String> {
    let cookie_header = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie_header
        .split(';')
        .filter_map(|c| c.trim().strip_prefix("sessionid="))
        .next()
        .map(|s| s.to_string())
}

fn extract_basic_auth(headers: &axum::http::HeaderMap) -> Option<(String, String)> {
    let auth_header = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let encoded = auth_header.strip_prefix("Basic ")?;
    let decoded = String::from_utf8(base64_decode(encoded)?).ok()?;
    let (username, password) = decoded.split_once(':')?;
    Some((username.to_string(), password.to_string()))
}

async fn resolve_session(state: &AppState, token: &str) -> Option<User> {
    if is_one_time_token(token) {
        return None;
    }

    let session = match &*state.db {
        Db::Postgres(pool) => {
            let repo = PgRepo::new(pool.clone());
            SessionRepo::find_by_token(&repo, token).await.ok()?
        }
        Db::Sqlite(pool) => {
            let repo = SqliteRepo::new(pool.clone());
            SessionRepo::find_by_token(&repo, token).await.ok()?
        }
    }?;

    let user = match &*state.db {
        Db::Postgres(pool) => {
            let repo = PgRepo::new(pool.clone());
            UserRepo::find_by_id(&repo, session.user_id).await.ok()?
        }
        Db::Sqlite(pool) => {
            let repo = SqliteRepo::new(pool.clone());
            UserRepo::find_by_id(&repo, session.user_id).await.ok()?
        }
    }?;

    user.is_active.then_some(user)
}

async fn resolve_basic_auth(state: &AppState, username: &str, password: &str) -> Option<User> {
    let user = match &*state.db {
        Db::Postgres(pool) => {
            let repo = PgRepo::new(pool.clone());
            UserRepo::find_by_username(&repo, username).await.ok()?
        }
        Db::Sqlite(pool) => {
            let repo = SqliteRepo::new(pool.clone());
            UserRepo::find_by_username(&repo, username).await.ok()?
        }
    }?;

    if !user.is_active {
        return None;
    }

    if verify_password(password, &user.password_hash) {
        Some(user)
    } else {
        None
    }
}

pub fn verify_password_pub(password: &str, hash: &str) -> bool {
    verify_password(password, hash)
}

fn verify_password(password: &str, hash: &str) -> bool {
    use argon2::{Argon2, PasswordHash, PasswordVerifier};
    let parsed = match PasswordHash::new(hash) {
        Ok(h) => h,
        Err(_) => return false,
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn hash_password(password: &str) -> std::result::Result<String, argon2::password_hash::Error> {
    use argon2::{Argon2, PasswordHash, PasswordHasher};
    // Generates a random 16-byte salt.
    let hash: PasswordHash = Argon2::default().hash_password(password.as_bytes())?;
    Ok(hash.to_string())
}

/// Middleware that requires the authenticated user to be an admin.
/// Must be applied after require_auth_layer.
pub fn require_admin_layer()
-> impl Fn(Request, Next) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>>
+ Clone
+ Send {
    move |req, next| Box::pin(require_admin(req, next))
}

async fn require_admin(req: Request, next: Next) -> Response {
    if let Some(auth_user) = req.extensions().get::<AuthUser>()
        && auth_user.0.is_admin
    {
        return next.run(req).await;
    }
    StatusCode::FORBIDDEN.into_response()
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(input).ok()
}
