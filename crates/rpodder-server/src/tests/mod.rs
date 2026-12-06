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
mod history;
mod holdings;
mod images;
mod listening;
mod opml_export;
mod providers;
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

use rpodder_core::own_feeds::{self, FeedBase};
use rpodder_provider_sdk::Provider;

use crate::analysis::copy_queue::CopyQueue;
use crate::cache::EpisodeCache;
use crate::config::AppConfig;
use crate::providers::media::PluginMediaHandle;
use crate::providers::{Entry, Origin, Providers};
use crate::settings::LiveSettings;
use crate::state::AppState;

/// The base of rpodder's own feed URLs in every test.
pub const TEST_BASE_URL: &str = "http://rpodder.test";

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
    ///
    /// `base_url` is `http://rpodder.test` unless `config` sets it; with
    /// `{"base_url": ""}` provider feeds are off (`state.feed_base` is None),
    /// while the process-wide feed base stays `http://rpodder.test`. The
    /// provider registry starts empty: `register` adds a built-in, and a test
    /// of external plugins calls `load_dir` itself.
    pub async fn with_config(config: Value) -> Self {
        Self::with_builtins(config, Vec::new()).await
    }

    /// `with_config`, with `builtins` known to the registry as its built-ins
    /// (not registered: `register` does that), so a Remove can register one
    /// again.
    pub async fn with_builtins(config: Value, builtins: Vec<Arc<dyn Provider>>) -> Self {
        Self::build(config, builtins, None).await
    }

    /// `with_config`, with an image cache on a disk store under `dir`, a
    /// fixed key and a fetcher that may (or may not) reach loopback.
    pub async fn with_images(dir: &std::path::Path, allow_private: bool, config: Value) -> Self {
        Self::build(config, Vec::new(), Some((dir.to_path_buf(), allow_private))).await
    }

    async fn build(
        mut config: Value,
        builtins: Vec<Arc<dyn Provider>>,
        images: Option<(std::path::PathBuf, bool)>,
    ) -> Self {
        // Test feeds are served on loopback.
        rpodder_feed::allow_private_addresses(true);
        // The process-wide base of rpodder's own feed URLs; every test sets
        // the same value (docs/specs/provider-plugins.md, "TestApp").
        own_feeds::set_feed_base(FeedBase::new(TEST_BASE_URL));
        if config.get("base_url").is_none() {
            config["base_url"] = TEST_BASE_URL.into();
        }
        let db = Db::connect("sqlite::memory:").await.unwrap();
        db.migrate().await.unwrap();
        let db = Arc::new(db);
        let config: AppConfig = serde_json::from_value(config).unwrap();
        let copies = Arc::new(CopyQueue::default());
        let settings = LiveSettings::load(&config, &db).await.unwrap();
        let providers = Providers::new(&config, builtins);
        let plugins = PluginMediaHandle::new(providers.clone(), db.clone());
        let (cache, cache_status) =
            EpisodeCache::from_config(&config, db.clone(), settings.clone(), Some(plugins)).await;
        let feed_base = FeedBase::new(&config.base_url);
        let images = match images {
            Some((dir, allow_private)) => Some(
                crate::images::ImageCache::new(crate::images::ImageCacheParts {
                    db: db.clone(),
                    settings: settings.clone(),
                    store: crate::cache::store::Store::Disk(crate::cache::store::DiskStore::new(
                        &dir,
                    )),
                    dir,
                    fetcher: rpodder_feed::MediaFetcher::with_private(
                        "rpodder-test",
                        allow_private,
                    ),
                    key: [7; 32],
                    base: feed_base.clone(),
                })
                .await
                .expect("image cache"),
            ),
            None => None,
        };
        let state = AppState {
            db: db.clone(),
            config: Arc::new(config),
            copies: copies.clone(),
            settings,
            cache,
            cache_status,
            feature_tests: Arc::default(),
            providers,
            feed_base,
            images,
            images_problem: None,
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

    /// Registers `provider` as a built-in.
    pub async fn register(&self, provider: Arc<dyn Provider>) -> Arc<Entry> {
        self.state
            .providers
            .register(&self.state.db, provider, Origin::BuiltIn)
            .await
            .expect("provider registered")
    }

    /// The image cache (the test built the app with one).
    pub fn images(&self) -> &Arc<crate::images::ImageCache> {
        self.state
            .images
            .as_ref()
            .expect("built with an image cache")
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

/// A fresh directory under the system temp dir, removed on drop.
pub struct TempDir(pub std::path::PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("rpodder-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// File names directly under `sub`.
    pub fn files(&self, sub: &str) -> Vec<String> {
        match std::fs::read_dir(self.0.join(sub)) {
            Ok(entries) => entries
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
