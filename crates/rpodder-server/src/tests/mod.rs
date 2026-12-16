//! Tests that drive the real `api_router` (handlers + middleware as wired in
//! `main.rs`) over in-memory SQLite.

mod account_settings;
mod admin_settings;
mod analysis;
mod auth_hardening;
mod directory_access;
mod episode_cache;
mod episode_sync;
mod features;
mod feed_refresh;
mod holdings;
mod listening;
mod nextcloud_login;
mod opml_export;
mod settings_scope;
mod skips;
mod subscription_sync;
mod web_player;

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Request, StatusCode, header},
};
use chrono::{Duration, Utc};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

use rpodder_core::repo::{SessionRepo, UserRepo};
use rpodder_core::types::{Session, User};
use rpodder_db::{Db, sqlite::SqliteRepo};

use crate::analysis::copy_queue::CopyQueue;
use crate::cache::EpisodeCache;
use crate::config::AppConfig;
use crate::settings::LiveSettings;
use crate::state::AppState;

#[derive(Clone)]
pub struct TestApp {
    pub db: Arc<Db>,
    pub router: Router,
    /// The copy queue the router's state holds (one per app).
    pub copies: Arc<CopyQueue>,
    /// The state the router holds, for tests that call handlers or build
    /// workers directly.
    pub state: AppState,
}

pub struct TestUser {
    pub user: User,
    pub cookie: String,
}

impl TestApp {
    pub async fn new() -> Self {
        Self::with_config(serde_json::json!({})).await
    }

    /// `config` holds `AppConfig` fields; the rest keep their defaults.
    /// The episode cache is built only when `config` turns it on.
    pub async fn with_config(config: Value) -> Self {
        // Test feeds are served on loopback.
        rpodder_feed::allow_private_addresses(true);
        let db = Db::connect("sqlite::memory:").await.unwrap();
        db.migrate().await.unwrap();
        let db = Arc::new(db);
        let config: AppConfig = serde_json::from_value(config).unwrap();
        let copies = Arc::new(CopyQueue::default());
        let settings = LiveSettings::load(&config, &db).await.unwrap();
        let (cache, cache_status) =
            EpisodeCache::from_config(&config, db.clone(), settings.clone()).await;
        let state = AppState {
            db: db.clone(),
            config: Arc::new(config),
            copies: copies.clone(),
            settings,
            cache,
            cache_status,
            feature_tests: Arc::default(),
        };
        let router = crate::api_router(state.clone());
        Self {
            db,
            router,
            copies,
            state,
        }
    }

    /// The disk backend under `dir`.
    pub async fn with_cache(dir: &std::path::Path) -> Self {
        Self::with_cache_config(dir, serde_json::json!({})).await
    }

    /// The disk backend under `dir`, with more `AppConfig` fields.
    pub async fn with_cache_config(dir: &std::path::Path, mut config: Value) -> Self {
        config["cache_backend"] = "disk".into();
        config["cache_dir"] = dir.display().to_string().into();
        Self::with_config(config).await
    }

    /// The episode cache (the test built the app with one).
    pub fn cache(&self) -> &Arc<EpisodeCache> {
        self.state.cache.as_ref().expect("built with a cache")
    }

    pub fn repo(&self) -> SqliteRepo {
        match &*self.db {
            Db::Sqlite(pool) => SqliteRepo::new(pool.clone()),
            _ => panic!("expected sqlite"),
        }
    }

    pub async fn create_user(&self, username: &str) -> TestUser {
        let repo = self.repo();
        let hash = crate::middleware::auth::hash_password("pass").unwrap();
        let user = UserRepo::create(&repo, username, &hash, None)
            .await
            .unwrap();
        let token = format!("session-{}", Uuid::now_v7());
        SessionRepo::create(
            &repo,
            &Session {
                id: Uuid::now_v7(),
                user_id: user.id,
                token: token.clone(),
                expires_at: Utc::now() + Duration::hours(1),
                created_at: Utc::now(),
            },
        )
        .await
        .unwrap();
        TestUser {
            user,
            cookie: format!("sessionid={token}"),
        }
    }

    pub async fn get(&self, cookie: &str, uri: &str) -> (StatusCode, Value) {
        let req = Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        self.send(req).await
    }

    pub async fn post_json(&self, cookie: &str, uri: &str, body: Value) -> (StatusCode, Value) {
        let req = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(req).await
    }

    async fn send(&self, req: Request<Body>) -> (StatusCode, Value) {
        let (status, _, json) = self.send_full(req).await;
        (status, json)
    }

    /// GET returning the raw body text (for non-JSON formats).
    pub async fn get_text(&self, cookie: &str, uri: &str) -> (StatusCode, HeaderMap, String) {
        let req = Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    /// Like `send`, but also returns the response headers.
    pub async fn send_full(&self, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, headers, json)
    }
}
