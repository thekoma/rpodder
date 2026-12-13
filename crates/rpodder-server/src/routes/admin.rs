use axum::{
    Extension,
    extract::{Json, Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};

use rpodder_core::repo::{DeviceRepo, PodcastRepo, SubscriptionRepo, UserRepo};

use crate::middleware::auth::{
    ACTIVATE_TOKEN_PREFIX, AuthUser, RESET_TOKEN_PREFIX, SSO_SESSION_PREFIX,
};
use crate::routes::helpers::canonical_link_own;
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

// ---------------------------------------------------------------------------
// Admin JSON API
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct StatsResponse {
    pub users: i64,
    pub devices: i64,
    pub subscriptions: i64,
    pub podcasts: i64,
    pub episode_actions: i64,
}

/// GET /api/admin/stats — server statistics (admin only)
pub async fn stats(State(state): State<AppState>) -> Result<impl IntoResponse, StatusCode> {
    let stats = match &*state.db {
        Db::Postgres(pool) => {
            let (users,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (devices,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM devices")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (subscriptions,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM subscriptions")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (podcasts,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM podcasts")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (episode_actions,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM episode_actions")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            StatsResponse {
                users,
                devices,
                subscriptions,
                podcasts,
                episode_actions,
            }
        }
        Db::Sqlite(pool) => {
            let (users,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (devices,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM devices")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (subscriptions,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM subscriptions")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (podcasts,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM podcasts")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let (episode_actions,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM episode_actions")
                .fetch_one(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            StatsResponse {
                users,
                devices,
                subscriptions,
                podcasts,
                episode_actions,
            }
        }
    };
    Ok(Json(stats))
}

#[derive(Serialize)]
pub struct AdminUserResponse {
    pub username: String,
    pub email: Option<String>,
    pub active: bool,
    pub is_admin: bool,
    pub devices: usize,
    pub subscriptions: usize,
}

/// GET /api/admin/users — list all users (admin only)
pub async fn list_users(State(state): State<AppState>) -> Result<impl IntoResponse, StatusCode> {
    let all_users = with_repo!(state, |repo| UserRepo::list_all(&repo).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut users = Vec::new();
    for u in all_users {
        let devices = with_repo!(state, |repo| {
            DeviceRepo::list_for_user(&repo, u.id).await
        })
        .unwrap_or_default()
        .len();
        let subscriptions = with_repo!(state, |repo| {
            SubscriptionRepo::list_for_user(&repo, u.id).await
        })
        .unwrap_or_default()
        .len();

        users.push(AdminUserResponse {
            username: u.username,
            email: u.email,
            active: u.is_active,
            is_admin: u.is_admin,
            devices,
            subscriptions,
        });
    }

    Ok(Json(users))
}

#[derive(Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    pub email: Option<String>,
}

/// POST /api/admin/users or /api/2/register — create a new user
/// If no active users exist, the first user is automatically made admin.
pub async fn create_user(
    State(state): State<AppState>,
    Json(body): Json<CreateUserRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), StatusCode> {
    let hash = crate::middleware::auth::hash_password(&body.password)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Check if this is the first user (no active users exist)
    let active_count = with_repo!(state, |repo| UserRepo::count_active(&repo).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let is_first_user = active_count == 0;

    let user = with_repo!(state, |repo| {
        UserRepo::create(&repo, &body.username, &hash, body.email.as_deref()).await
    })
    .map_err(|e| match e {
        rpodder_core::error::AppError::Conflict(_) => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    })?;

    // First user becomes admin automatically
    if is_first_user {
        let _ = with_repo!(state, |repo| {
            UserRepo::set_admin(&repo, user.id, true).await
        });
        tracing::info!(username = %user.username, "first user created as admin");
    }

    // If invite mode with SMTP, deactivate and send activation email (but not for first user)
    if !is_first_user && state.config.registration_invite() && state.config.smtp_configured() {
        let _ = with_repo!(state, |repo| {
            UserRepo::set_active(&repo, user.id, false).await
        });

        // Generate activation token and store it
        let token = crate::routes::auth::generate_token();
        match &*state.db {
            rpodder_db::Db::Postgres(pool) => {
                let _ = sqlx::query(
                    "INSERT INTO sessions (id, user_id, token, expires_at, created_at)
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(uuid::Uuid::now_v7())
                .bind(user.id)
                .bind(format!("{ACTIVATE_TOKEN_PREFIX}{token}"))
                .bind(chrono::Utc::now() + chrono::Duration::hours(48))
                .bind(chrono::Utc::now())
                .execute(pool)
                .await;
            }
            rpodder_db::Db::Sqlite(pool) => {
                let _ = sqlx::query(
                    "INSERT INTO sessions (id, user_id, token, expires_at, created_at)
                     VALUES (?, ?, ?, ?, ?)",
                )
                .bind(uuid::Uuid::now_v7().to_string())
                .bind(user.id.to_string())
                .bind(format!("{ACTIVATE_TOKEN_PREFIX}{token}"))
                .bind((chrono::Utc::now() + chrono::Duration::hours(48)).to_rfc3339())
                .bind(chrono::Utc::now().to_rfc3339())
                .execute(pool)
                .await;
            }
        }

        // Send activation email
        if let Some(email) = &body.email {
            let _ =
                crate::email::send_activation_email(&state.config, email, &body.username, &token);
        }

        return Ok((
            StatusCode::CREATED,
            axum::Json(serde_json::json!({
                "status": "pending_activation",
                "message": "Check your email to activate your account"
            })),
        ));
    }

    Ok((
        StatusCode::CREATED,
        axum::Json(serde_json::json!({
            "status": "active",
            "is_admin": is_first_user,
        })),
    ))
}

/// GET /api/2/activate?token=X — activate account via email link
pub async fn activate_account(
    State(state): State<AppState>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<impl IntoResponse, StatusCode> {
    let token = params.get("token").ok_or(StatusCode::BAD_REQUEST)?;
    let activate_token = format!("{ACTIVATE_TOKEN_PREFIX}{token}");

    use rpodder_core::repo::SessionRepo;
    let session = with_repo!(state, |repo| {
        SessionRepo::find_by_token(&repo, &activate_token).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    // Activate the user
    with_repo!(state, |repo| {
        UserRepo::set_active(&repo, session.user_id, true).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Delete the activation token
    with_repo!(state, |repo| {
        SessionRepo::delete(&repo, &activate_token).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    tracing::info!(user_id = %session.user_id, "account activated");
    Ok(axum::response::Redirect::temporary("/login"))
}

/// POST /api/admin/users/{username}/activate — activate a user (admin)
pub async fn activate_user(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, &username).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    with_repo!(state, |repo| {
        UserRepo::set_active(&repo, user.id, true).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(StatusCode::OK)
}

/// POST /api/admin/users/{username}/deactivate — deactivate a user (admin)
pub async fn deactivate_user(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, &username).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    // Revoke first, so a failed deactivation leaves no sessions to bring back
    // on reactivation, and again after, for a login that landed in between.
    revoke_sessions(&state, user.id, Revoke::Everything).await?;
    with_repo!(state, |repo| {
        UserRepo::set_active(&repo, user.id, false).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    revoke_sessions(&state, user.id, Revoke::Everything).await?;

    Ok(StatusCode::OK)
}

#[derive(Deserialize)]
pub struct SetRoleRequest {
    pub is_admin: bool,
}

/// POST /api/admin/users/{username}/role — set admin role (admin)
pub async fn set_user_role(
    State(state): State<AppState>,
    Path(username): Path<String>,
    Json(body): Json<SetRoleRequest>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, &username).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    with_repo!(state, |repo| {
        UserRepo::set_admin(&repo, user.id, body.is_admin).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    tracing::info!(username = %username, is_admin = body.is_admin, "user role updated");
    Ok(StatusCode::OK)
}

/// DELETE /api/admin/users/{username} — delete a user (admin)
pub async fn delete_user(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, &username).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    with_repo!(state, |repo| UserRepo::delete(&repo, user.id).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    tracing::info!(username = %username, "user deleted");
    Ok(StatusCode::OK)
}

/// POST /api/admin/users/{username}/reset-password — send password reset email (admin)
pub async fn admin_reset_password(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, &username).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    let email = user.email.as_deref().ok_or(StatusCode::BAD_REQUEST)?;

    if !state.config.smtp_configured() {
        return Ok(Json(serde_json::json!({ "error": "SMTP not configured" })).into_response());
    }

    let token = crate::routes::auth::generate_token();
    store_reset_token(&state, user.id, &token).await?;
    let _ = crate::email::send_password_reset_email(&state.config, email, &username, &token);

    tracing::info!(username = %username, "admin triggered password reset");
    Ok(Json(serde_json::json!({ "status": "reset email sent" })).into_response())
}

#[derive(Deserialize)]
pub struct SetPasswordRequest {
    pub password: String,
}

/// POST /api/admin/users/{username}/password — set password directly (admin)
pub async fn admin_set_password(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    headers: axum::http::HeaderMap,
    Path(username): Path<String>,
    Json(body): Json<SetPasswordRequest>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = with_repo!(state, |repo| {
        UserRepo::find_by_username(&repo, &username).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    let hash = crate::middleware::auth::hash_password(&body.password)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // An admin setting their own password stays logged in, like
    // `change_password`.
    let current = crate::middleware::auth::session_token(&headers);
    let keep = current.as_deref().filter(|_| user.id == auth_user.0.id);
    revoke_sessions(&state, user.id, Revoke::Logins { keep }).await?;
    with_repo!(state, |repo| {
        UserRepo::update_password(&repo, user.id, &hash).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    revoke_sessions(&state, user.id, Revoke::Logins { keep }).await?;

    tracing::info!(username = %username, "admin set password");
    Ok(StatusCode::OK)
}

// ---------------------------------------------------------------------------
// User self-service password
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct ChangePasswordRequest {
    pub old_password: Option<String>,
    pub new_password: String,
}

/// POST /api/2/me/password — change own password (authenticated)
/// Only a session opened through SSO (`sso-` cookie) may omit old_password.
pub async fn change_password(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    headers: axum::http::HeaderMap,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = &auth_user.0;
    let current = crate::middleware::auth::session_token(&headers);

    // If old_password provided, verify it
    if let Some(old_pw) = &body.old_password {
        if !crate::middleware::auth::verify_password_pub(old_pw, &user.password_hash) {
            return Ok((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "incorrect old password" })),
            )
                .into_response());
        }
    } else if !current
        .as_deref()
        .is_some_and(|t| t.starts_with(SSO_SESSION_PREFIX))
    {
        // Only an SSO login may skip it: SSO-created accounts have a random
        // password nobody knows. Anyone else must prove they know the current
        // one, or a stolen session cookie could take over the account (the
        // change below logs out every other session).
        return Ok((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "current password required" })),
        )
            .into_response());
    }

    if body.new_password.len() < 4 {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "password must be at least 4 characters" })),
        )
            .into_response());
    }

    let hash = crate::middleware::auth::hash_password(&body.new_password)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Log out every other client; the session making the change stays.
    revoke_sessions(
        &state,
        user.id,
        Revoke::Logins {
            keep: current.as_deref(),
        },
    )
    .await?;
    with_repo!(state, |repo| {
        UserRepo::update_password(&repo, user.id, &hash).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    revoke_sessions(
        &state,
        user.id,
        Revoke::Logins {
            keep: current.as_deref(),
        },
    )
    .await?;

    tracing::info!(username = %user.username, "password changed");
    Ok(Json(serde_json::json!({ "status": "password changed" })).into_response())
}

// ---------------------------------------------------------------------------
// Public password reset (self-service)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct RequestResetRequest {
    pub email: String,
}

/// POST /api/2/password-reset — request a password reset email (public)
pub async fn request_password_reset(
    State(state): State<AppState>,
    Json(body): Json<RequestResetRequest>,
) -> impl IntoResponse {
    // Always return success to avoid email enumeration
    if !state.config.smtp_configured() {
        return Json(serde_json::json!({ "status": "if the email exists, a reset link was sent" }));
    }

    let user = with_repo!(state, |repo| {
        UserRepo::find_by_email(&repo, &body.email).await
    });

    if let Ok(Some(user)) = user {
        let token = crate::routes::auth::generate_token();
        let _ = store_reset_token(&state, user.id, &token).await;
        let _ = crate::email::send_password_reset_email(
            &state.config,
            &body.email,
            &user.username,
            &token,
        );
    }

    Json(serde_json::json!({ "status": "if the email exists, a reset link was sent" }))
}

#[derive(Deserialize)]
pub struct ConfirmResetRequest {
    pub token: String,
    pub new_password: String,
}

/// POST /api/2/password-reset/confirm — confirm password reset with token (public)
pub async fn confirm_password_reset(
    State(state): State<AppState>,
    Json(body): Json<ConfirmResetRequest>,
) -> Result<impl IntoResponse, StatusCode> {
    use rpodder_core::repo::SessionRepo;

    let reset_token = format!("{RESET_TOKEN_PREFIX}{}", body.token);

    let session = with_repo!(state, |repo| {
        SessionRepo::find_by_token(&repo, &reset_token).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;

    if body.new_password.len() < 4 {
        return Err(StatusCode::BAD_REQUEST);
    }

    let hash = crate::middleware::auth::hash_password(&body.new_password)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Consumes this reset token too
    revoke_sessions(&state, session.user_id, Revoke::Logins { keep: None }).await?;
    with_repo!(state, |repo| {
        UserRepo::update_password(&repo, session.user_id, &hash).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    revoke_sessions(&state, session.user_id, Revoke::Logins { keep: None }).await?;

    tracing::info!(user_id = %session.user_id, "password reset confirmed");
    Ok(Json(serde_json::json!({ "status": "password reset" })))
}

/// What `revoke_sessions` deletes.
enum Revoke<'a> {
    /// Deactivation: every session and pending link, activation included.
    Everything,
    /// Password change: sessions (except `keep`, the caller's own) and
    /// pending reset links. A pending activation link stays valid.
    Logins { keep: Option<&'a str> },
}

/// Delete the user's sessions and pending one-time tokens, so a password
/// change or deactivation logs out the other clients. Callers run it before
/// the change, so a failure leaves clients logged out rather than the new
/// credentials stored with the old sessions still valid, and again after it,
/// for a login verified against the old credentials that inserted its session
/// in between (`SessionRepo::create_login` refuses any later one).
async fn revoke_sessions(
    state: &AppState,
    user_id: uuid::Uuid,
    scope: Revoke<'_>,
) -> Result<(), StatusCode> {
    use rpodder_core::repo::SessionRepo;
    let (keep, keep_prefix) = match scope {
        Revoke::Everything => (None, None),
        Revoke::Logins { keep } => (keep, Some(ACTIVATE_TOKEN_PREFIX)),
    };
    let revoked = with_repo!(state, |repo| {
        SessionRepo::delete_for_user(&repo, user_id, keep, keep_prefix).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tracing::info!(user_id = %user_id, revoked, "sessions revoked");
    Ok(())
}

/// Store a password reset token in the sessions table.
async fn store_reset_token(
    state: &AppState,
    user_id: uuid::Uuid,
    token: &str,
) -> Result<(), StatusCode> {
    let reset_token = format!("{RESET_TOKEN_PREFIX}{token}");
    match &*state.db {
        rpodder_db::Db::Postgres(pool) => {
            sqlx::query(
                "INSERT INTO sessions (id, user_id, token, expires_at, created_at)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(uuid::Uuid::now_v7())
            .bind(user_id)
            .bind(&reset_token)
            .bind(chrono::Utc::now() + chrono::Duration::hours(24))
            .bind(chrono::Utc::now())
            .execute(pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
        rpodder_db::Db::Sqlite(pool) => {
            sqlx::query(
                "INSERT INTO sessions (id, user_id, token, expires_at, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(uuid::Uuid::now_v7().to_string())
            .bind(user_id.to_string())
            .bind(&reset_token)
            .bind((chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339())
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }
    Ok(())
}

/// POST /api/admin/feeds/update — force update all feeds now (admin)
pub async fn force_feed_update(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let db = state.db.clone();
    tokio::spawn(async move {
        let fetcher = rpodder_feed::FeedFetcher::new();
        crate::feed_updater::run_one_cycle(&db, &fetcher).await;
    });
    Ok(Json(serde_json::json!({ "status": "feed update started" })))
}

#[derive(Deserialize)]
pub struct FeedUpdateQuery {
    pub url: String,
}

/// POST /api/admin/feeds/update/single?url=X — re-read one feed now (admin).
///
/// Waits for the update (up to 25 s, under common proxy timeouts) and reports
/// what it did:
/// `{"status": "updated", "new_episodes": N}`, `"skipped"`, `"merged"`,
/// `"failed"` (502, with `error`), or
/// `"running"` (202) when it takes longer and finishes in the background.
pub async fn force_single_feed_update(
    State(state): State<AppState>,
    Query(params): Query<FeedUpdateQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    use crate::feed_updater::FeedOutcome;

    let db = state.db.clone();
    // The key: an own feed URL with a token finds its canonical podcast.
    let url = rpodder_core::url::podcast_key(&params.url);
    // Page opens during the re-read report it as running (no second fetch).
    let done = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &url).await)
        .ok()
        .flatten()
        .map(|p| crate::feed_updater::track_refresh(p.id));
    let mut task = tokio::spawn(async move {
        let fetcher = rpodder_feed::FeedFetcher::with_limits(std::time::Duration::from_secs(20), 1);
        let result = crate::feed_updater::reread_podcast_feed(&db, &fetcher, &url)
            .await
            .map_err(|e| e.to_string());
        if let Some(done) = done {
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        result
    });
    let (code, body) =
        match tokio::time::timeout(std::time::Duration::from_secs(25), &mut task).await {
            Err(_) => (
                StatusCode::ACCEPTED,
                serde_json::json!({ "status": "running" }),
            ),
            Ok(Err(join)) => (
                StatusCode::BAD_GATEWAY,
                serde_json::json!({ "status": "failed", "error": join.to_string() }),
            ),
            Ok(Ok(Err(e))) => (
                StatusCode::BAD_GATEWAY,
                serde_json::json!({ "status": "failed", "error": e }),
            ),
            Ok(Ok(Ok(outcome))) => (
                StatusCode::OK,
                match outcome {
                    FeedOutcome::Updated { new_episodes } => {
                        serde_json::json!({ "status": "updated", "new_episodes": new_episodes })
                    }
                    // Not expected: a re-read doesn't send ETag / Last-Modified.
                    FeedOutcome::NotModified => serde_json::json!({ "status": "not_modified" }),
                    FeedOutcome::Skipped => serde_json::json!({ "status": "skipped" }),
                    FeedOutcome::Merged => serde_json::json!({ "status": "merged" }),
                },
            ),
        };
    Ok((code, Json(body)))
}

/// GET /api/2/me — current user info (authenticated), plus `episode_cache`:
/// whether the web player goes through the instance's episode cache. For
/// admins only, `attention`: the features in attention or failing (the
/// Status badge); a non-admin's body has no such key.
pub async fn me(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> impl IntoResponse {
    let u = &auth_user.0;
    let providers = crate::routes::providers::has_providers(&state, u.id).await;
    let mut body = serde_json::json!({
        "username": u.username,
        "email": u.email,
        "is_admin": u.is_admin,
        "is_active": u.is_active,
        "episode_cache": state.cache_on().is_some(),
        "providers": providers,
    });
    if u.is_admin {
        body["attention"] = serde_json::json!(crate::features::attention_count(&state).await);
    }
    Json(body)
}

// ---------------------------------------------------------------------------
// Subscription HTTPS upgrades (user-facing)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct UpgradeableSubscription {
    pub http_url: String,
    pub https_url: String,
    pub title: String,
}

/// GET /api/2/me/upgrades — list subscriptions that can be upgraded to HTTPS
pub async fn subscription_upgrades(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> Result<impl IntoResponse, StatusCode> {
    use rpodder_core::repo::SubscriptionRepo;

    let subs = with_repo!(state, |repo| {
        SubscriptionRepo::list_for_user(&repo, auth_user.0.id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut upgradeable = Vec::new();

    for sub in &subs {
        if !sub.ref_url.starts_with("http://") {
            continue;
        }
        // Check if the HTTPS variant exists in podcast_urls
        let https_url = sub.ref_url.replacen("http://", "https://", 1);
        let exists: bool = match &*state.db {
            Db::Postgres(pool) => {
                sqlx::query_scalar("SELECT COUNT(*) > 0 FROM podcast_urls WHERE url = $1")
                    .bind(&https_url)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(false)
            }
            Db::Sqlite(pool) => {
                sqlx::query_scalar("SELECT COUNT(*) > 0 FROM podcast_urls WHERE url = ?")
                    .bind(&https_url)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(false)
            }
        };

        if exists {
            // Look up podcast title
            let title: String = match &*state.db {
                Db::Postgres(pool) => {
                    sqlx::query_scalar(
                        "SELECT p.title FROM podcasts p JOIN podcast_urls pu ON pu.podcast_id = p.id WHERE pu.url = $1",
                    )
                    .bind(&sub.ref_url)
                    .fetch_optional(pool)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default()
                }
                Db::Sqlite(pool) => {
                    sqlx::query_scalar(
                        "SELECT p.title FROM podcasts p JOIN podcast_urls pu ON pu.podcast_id = p.id WHERE pu.url = ?",
                    )
                    .bind(&sub.ref_url)
                    .fetch_optional(pool)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default()
                }
            };

            upgradeable.push(UpgradeableSubscription {
                http_url: sub.ref_url.clone(),
                https_url,
                title,
            });
        }
    }

    Ok(Json(upgradeable))
}

// ---------------------------------------------------------------------------
// Episode Actions History (user-facing, not admin)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct EpisodeHistoryItem {
    pub podcast_title: String,
    pub podcast_url: String,
    pub episode_title: String,
    /// The episode's primary URL in the catalog, canonical (no feed token);
    /// "" when it has none, when the podcast URL looks tokenized, or when the
    /// episode URL has a token-like query parameter.
    pub episode_url: String,
    pub action: String,
    pub timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i32>,
}

/// Podcast title, podcast URL, episode title, episode URL, action, timestamp,
/// position and total, as `episode_history` selects them.
pub(crate) type HistRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<i32>,
    Option<i32>,
);

/// One history row as the API returns it: both URLs canonical (an own feed
/// or media URL loses its token), and no episode URL when the podcast URL
/// looks tokenized or the episode URL has a token-like query parameter, so a
/// third-party paid feed's token never lands in an *episode page* link. The
/// row's fallback link to the podcast page still carries the feed URL, token
/// included, as it always has. Own URLs are token-free once canonical and
/// skip both checks; the episode URL gets only the query check, because media
/// URLs routinely carry long ids in their path (docs/specs/episode-details.md,
/// "Privacy").
pub(crate) fn history_item(
    (podcast_title, podcast_url, episode_title, episode_url, action, timestamp, position, total): HistRow,
) -> EpisodeHistoryItem {
    use rpodder_core::privacy::{has_token_query, is_likely_private_url_with};

    let (podcast_url, own_podcast) = canonical_link_own(&podcast_url);
    let (mut episode_url, own_episode) = canonical_link_own(&episode_url);
    // No feed base: only the token heuristics, since every own URL counts as
    // private and its canonical form carries no token.
    let private_podcast = !own_podcast && is_likely_private_url_with(None, &podcast_url);
    let tokened_episode = !own_episode && has_token_query(&episode_url);
    if private_podcast || tokened_episode {
        episode_url.clear();
    }
    EpisodeHistoryItem {
        podcast_title,
        podcast_url,
        episode_title,
        episode_url,
        action,
        timestamp,
        position,
        total,
    }
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    pub page: Option<i64>,
}

/// GET /api/2/history/{username}.json — episode action history with enriched data
pub async fn episode_history(
    State(state): State<AppState>,
    Path(username_json): Path<String>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<HistoryQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let username = username_json
        .strip_suffix(".json")
        .unwrap_or(&username_json);
    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let page = params.page.unwrap_or(0);
    let per_page = 50i64;

    let items: Vec<EpisodeHistoryItem> = match &*state.db {
        Db::Postgres(pool) => {
            let rows: Vec<HistRow> = sqlx::query_as(
                "SELECT
                        COALESCE(p.title, ea.podcast_ref_url, '') as podcast_title,
                        COALESCE(ea.podcast_ref_url, '') as podcast_url,
                        COALESCE(e.title, ea.episode_ref_url, '') as episode_title,
                        COALESCE((SELECT eu.url FROM episode_urls eu WHERE eu.episode_id = e.id
                                  ORDER BY eu.\"order\" LIMIT 1), '') as episode_url,
                        ea.action,
                        to_char(ea.timestamp AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'),
                        ea.position,
                        ea.total
                     FROM episode_actions ea
                     LEFT JOIN episodes e ON e.id = ea.episode_id
                     LEFT JOIN podcasts p ON p.id = e.podcast_id
                     WHERE ea.user_id = $1
                     ORDER BY ea.timestamp DESC
                     LIMIT $2 OFFSET $3",
            )
            .bind(auth_user.0.id)
            .bind(per_page)
            .bind(page * per_page)
            .fetch_all(pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            rows.into_iter().map(history_item).collect()
        }
        Db::Sqlite(pool) => {
            let rows: Vec<HistRow> = sqlx::query_as(
                "SELECT
                        COALESCE(p.title, ea.podcast_ref_url, '') as podcast_title,
                        COALESCE(ea.podcast_ref_url, '') as podcast_url,
                        COALESCE(e.title, ea.episode_ref_url, '') as episode_title,
                        COALESCE((SELECT eu.url FROM episode_urls eu WHERE eu.episode_id = e.id
                                  ORDER BY eu.\"order\" LIMIT 1), '') as episode_url,
                        ea.action,
                        ea.timestamp,
                        ea.position,
                        ea.total
                     FROM episode_actions ea
                     LEFT JOIN episodes e ON e.id = ea.episode_id
                     LEFT JOIN podcasts p ON p.id = e.podcast_id
                     WHERE ea.user_id = ?
                     ORDER BY ea.timestamp DESC
                     LIMIT ? OFFSET ?",
            )
            .bind(auth_user.0.id.to_string())
            .bind(per_page)
            .bind(page * per_page)
            .fetch_all(pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            rows.into_iter().map(history_item).collect()
        }
    };

    Ok(Json(items))
}
