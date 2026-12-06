//! Image cache (docs/specs/image-cache.md): rpodder fetches each podcast or
//! episode cover once, re-encodes it at 160 and 600 px and serves it from
//! `GET /api/2/images/{mac}?u=<source>&w=<size>`, so browsers stop loading
//! covers from third-party CDNs.
//!
//! The source URL travels in the signed `u` parameter; the database keeps
//! only its sha256. Logs carry that hash and an error code, never a URL.

mod evict;
mod fetch;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::Context;
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tracing::{error, info};

use rpodder_core::error::AppError;
use rpodder_core::own_feeds::FeedBase;
use rpodder_core::repo::{ImageRepo, InstanceSettingsRepo};
use rpodder_core::types::{ImageSource, ImageUsage};
use rpodder_db::Db;
use rpodder_feed::MediaFetcher;

use crate::cache::store::{DiskStore, Store};
use crate::cache::{TMP_DIR, prepare_tmp, s3_store_from_config};
use crate::config::AppConfig;
use crate::settings::LiveSettings;

pub(crate) use fetch::mime_of;

/// The route's path prefix; Cover tests a `src` for it.
pub const ROUTE_PREFIX: &str = "/api/2/images/";
/// Longer sources are passed through unsigned (the URL stays well inside
/// the request-line limit of common reverse proxies).
pub const MAX_SOURCE_LEN: usize = 1024;
/// The two stored widths.
pub const SMALL: u32 = 160;
pub const LARGE: u32 = 600;
/// Hex characters of the HMAC kept in the URL: 128 bits.
const MAC_HEX: usize = 32;
/// Cover requests served at once; the next one gets 503 at once.
const SERVING_PERMITS: usize = 32;
/// Fetches in the single-flight map (running or waiting for a permit).
const MAX_QUEUED: usize = 64;
/// The signing key's row; `state.*` rows are never shown or edited.
const KEY_SETTING: &str = "state.image_key";

const PROBLEM_DIRS: &str =
    "RPODDER_IMAGES_DIR must not equal RPODDER_CACHE_DIR or sit inside either one's tmp folder";
const PROBLEM_KEY: &str = "The image signing key could not be read or stored in the database";
const PROBLEM_DIR: &str = "RPODDER_IMAGES_DIR is not writable";

macro_rules! with_repo {
    ($db:expr, |$repo:ident| $body:expr) => {
        match $db {
            rpodder_db::Db::Postgres(pool) => {
                let $repo = rpodder_db::postgres::PgRepo::new(pool.clone());
                $body
            }
            rpodder_db::Db::Sqlite(pool) => {
                let $repo = rpodder_db::sqlite::SqliteRepo::new(pool.clone());
                $body
            }
        }
    };
}
pub(crate) use with_repo;

/// What [`ImageCache::new`] is built from.
pub struct ImageCacheParts {
    pub db: Arc<Db>,
    pub settings: Arc<LiveSettings>,
    pub store: Store,
    /// `RPODDER_IMAGES_DIR`; `tmp/` lives here on both backends.
    pub dir: PathBuf,
    pub fetcher: MediaFetcher,
    pub key: [u8; 32],
    /// `AppState.feed_base`: one normalisation of `RPODDER_BASE_URL`.
    pub base: Option<FeedBase>,
}

pub struct ImageCache {
    db: Arc<Db>,
    settings: Arc<LiveSettings>,
    store: Store,
    dir: PathBuf,
    tmp: PathBuf,
    fetcher: MediaFetcher,
    key: [u8; 32],
    base: Option<FeedBase>,
    serving: Arc<Semaphore>,
    fetching: Arc<Semaphore>,
    decoding: Arc<Semaphore>,
    inflight: Mutex<HashMap<String, watch::Receiver<bool>>>,
    /// Test hook: the next decodes panic.
    #[cfg(test)]
    pub(crate) panic_on_decode: std::sync::atomic::AtomicBool,
}

impl ImageCache {
    /// Empties `<dir>/tmp` (creating it) and checks it is writable.
    pub async fn new(parts: ImageCacheParts) -> anyhow::Result<Arc<Self>> {
        let tmp = parts.dir.join(TMP_DIR);
        prepare_tmp(&tmp).await.context("image cache directory")?;
        Ok(Arc::new(Self {
            db: parts.db,
            settings: parts.settings,
            store: parts.store,
            dir: parts.dir,
            tmp,
            fetcher: parts.fetcher,
            key: parts.key,
            base: parts.base,
            serving: Arc::new(Semaphore::new(SERVING_PERMITS)),
            fetching: Arc::new(Semaphore::new(fetch::FETCH_PERMITS)),
            decoding: Arc::new(Semaphore::new(1)),
            inflight: Mutex::default(),
            #[cfg(test)]
            panic_on_decode: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// The cache, or None plus the reason (also logged at error) when the S3
    /// settings are broken, the dir clashes with the episode cache's, the key
    /// cannot be read or written, or `new` fails. The reason names the
    /// setting, never a value.
    pub async fn from_config(
        cfg: &AppConfig,
        db: Arc<Db>,
        settings: Arc<LiveSettings>,
        base: Option<FeedBase>,
    ) -> (Option<Arc<Self>>, Option<String>) {
        let off = |problem: String| {
            error!("image cache off: {problem}");
            (None, Some(problem))
        };
        let store = match s3_store_from_config(cfg) {
            Ok(Some(s3)) => Store::S3(s3),
            Ok(None) => Store::Disk(DiskStore::new(&cfg.images_dir)),
            Err(problem) => return off(problem),
        };
        if dirs_clash(cfg) {
            return off(PROBLEM_DIRS.to_string());
        }
        let key = match signing_key(&db).await {
            Ok(key) => key,
            Err(e) => {
                error!(error = %e, "image cache: signing key");
                return off(PROBLEM_KEY.to_string());
            }
        };
        let parts = ImageCacheParts {
            db,
            settings,
            store,
            dir: PathBuf::from(&cfg.images_dir),
            fetcher: MediaFetcher::new(&rpodder_feed::listener_user_agent()),
            key,
            base,
        };
        match Self::new(parts).await {
            Ok(cache) => {
                info!(backend = cache.backend(), "image cache on");
                (Some(cache), None)
            }
            Err(e) => {
                error!(error = format!("{e:#}"), "image cache: {PROBLEM_DIR}");
                off(PROBLEM_DIR.to_string())
            }
        }
    }

    /// `disk` or `s3`.
    pub fn backend(&self) -> &'static str {
        if self.store.is_disk() { "disk" } else { "s3" }
    }

    /// The images dir, or `<endpoint>/<bucket>/images/`; never a key.
    pub fn location(&self) -> String {
        match &self.store {
            Store::Disk(_) => self.dir.display().to_string(),
            Store::S3(_) => format!("{}/images/", self.store.location()),
        }
    }

    /// `/api/2/images/{mac}?u=<source>` (600 px), or the source unchanged
    /// when it is not signable: not http(s), longer than 1024 characters,
    /// holding a control character, or served by rpodder itself.
    pub fn cover_url(&self, source: &str) -> String {
        if !self.signable(source) {
            return source.to_string();
        }
        format!(
            "{ROUTE_PREFIX}{}?u={}",
            self.mac(source),
            urlencoding::encode(source)
        )
    }

    fn signable(&self, source: &str) -> bool {
        source.len() <= MAX_SOURCE_LEN
            && !source.chars().any(char::is_control)
            && reqwest::Url::parse(source).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
            && !self.base.as_ref().is_some_and(|b| b.serves(source))
    }

    fn hmac(&self, source: &str) -> Hmac<Sha256> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key)
            .expect("HMAC takes a key of any size");
        mac.update(source.as_bytes());
        mac
    }

    fn mac(&self, source: &str) -> String {
        let mut hex = to_hex(&self.hmac(source).finalize().into_bytes());
        hex.truncate(MAC_HEX);
        hex
    }

    /// Constant-time check of the URL's `mac` against `source`.
    pub(crate) fn verify(&self, source: &str, mac: &str) -> bool {
        let Some(tag) = from_hex(mac).filter(|t| t.len() * 2 == MAC_HEX) else {
            return false;
        };
        self.hmac(source).verify_truncated_left(&tag).is_ok()
    }

    /// A serving permit, or None when 32 cover requests are in flight.
    pub(crate) fn try_serve(&self) -> Option<OwnedSemaphorePermit> {
        self.serving.clone().try_acquire_owned().ok()
    }

    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    pub(crate) async fn row(&self, hash: &str) -> Result<Option<ImageSource>, AppError> {
        with_repo!(&*self.db, |repo| ImageRepo::image(&repo, hash).await)
    }

    /// Updates `last_used_at` when it is older than an hour; a failure is
    /// logged and ignored.
    pub(crate) async fn touch(&self, row: &ImageSource) {
        let now = Utc::now();
        if now - row.last_used_at < chrono::Duration::hours(1) {
            return;
        }
        let hash = &row.source_hash;
        if let Err(e) = with_repo!(&*self.db, |repo| ImageRepo::touch_image(&repo, hash, now)
            .await)
        {
            tracing::warn!(%hash, error = %e, "image cache: touch failed");
        }
    }

    /// Joins the running fetch of `hash`, or starts one; None when 64
    /// fetches are already queued. The fetch belongs to the cache: a request
    /// that goes away does not cancel it. The receiver turns `true` when the
    /// fetch is over, however it ended.
    pub(crate) fn start_fetch(
        self: &Arc<Self>,
        hash: &str,
        source: &str,
        prev_attempts: i32,
    ) -> Option<watch::Receiver<bool>> {
        let mut inflight = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(rx) = inflight.get(hash) {
            return Some(rx.clone());
        }
        if inflight.len() >= MAX_QUEUED {
            return None;
        }
        let (tx, rx) = watch::channel(false);
        inflight.insert(hash.to_string(), rx.clone());
        drop(inflight);
        let guard = Inflight {
            cache: self.clone(),
            hash: hash.to_string(),
            tx,
        };
        let source = source.to_string();
        tokio::spawn(async move {
            let cache = guard.cache.clone();
            cache
                .fetch_and_store(&guard.hash, &source, prev_attempts)
                .await;
            drop(guard);
        });
        Some(rx)
    }

    #[cfg(test)]
    pub(crate) fn inflight_len(&self) -> usize {
        self.inflight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn tmp_dir(&self) -> &Path {
        &self.tmp
    }
}

/// Removes the single-flight entry and wakes the waiters when the fetch
/// task ends, also on a panic or when the runtime drops the task.
struct Inflight {
    cache: Arc<ImageCache>,
    hash: String,
    tx: watch::Sender<bool>,
}

impl Drop for Inflight {
    fn drop(&mut self) {
        self.cache
            .inflight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.hash);
        self.tx.send_replace(true);
    }
}

/// A failed row whose next attempt is still ahead.
pub(crate) fn backing_off(row: &ImageSource, now: chrono::DateTime<Utc>) -> bool {
    row.state == "failed" && row.next_attempt_at.is_some_and(|t| t > now)
}

/// `cover_url` through an optional cache: None for a missing or empty
/// source, the source unchanged when the cache is off.
pub fn cover_for(images: Option<&ImageCache>, source: Option<&str>) -> Option<String> {
    let source = source.filter(|s| !s.is_empty())?;
    Some(match images {
        Some(cache) => cache.cover_url(source),
        None => source.to_string(),
    })
}

/// mygpo's `scaled_logo_url`: `RPODDER_BASE_URL` + the 160 px cover URL.
/// Some only when the cache runs, has a base and signs the source.
pub fn scaled_logo_for(images: Option<&ImageCache>, source: Option<&str>) -> Option<String> {
    let cache = images?;
    let base = cache.base.as_ref()?;
    let source = source.filter(|s| !s.is_empty())?;
    cache
        .signable(source)
        .then(|| format!("{}{}&w={SMALL}", base.as_str(), cache.cover_url(source)))
}

/// sha256 hex of the source URL: the row key and the file name.
pub fn source_hash(source: &str) -> String {
    to_hex(&Sha256::digest(source.as_bytes()))
}

/// The totals for `GET /api/admin/images`, whether the cache runs or not.
pub async fn usage(db: &Db) -> Result<ImageUsage, AppError> {
    with_repo!(db, |repo| ImageRepo::image_usage(&repo).await)
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// The key shared by every replica: the first one written wins and survives
/// restarts. Never logged or returned.
async fn signing_key(db: &Db) -> anyhow::Result<[u8; 32]> {
    let fresh: [u8; 32] = rand::random();
    let value = serde_json::Value::String(to_hex(&fresh)).to_string();
    with_repo!(db, |repo| {
        InstanceSettingsRepo::insert_setting_if_absent(&repo, KEY_SETTING, &value, Utc::now()).await
    })
    .context("store the key")?;
    let rows = crate::settings::all_settings(db)
        .await
        .context("read the key")?;
    let stored = rows
        .into_iter()
        .find_map(|(k, v)| (k == KEY_SETTING).then_some(v))
        .context("the key row is missing")?;
    let hex: String = serde_json::from_str(&stored).context("the key row is not a string")?;
    from_hex(&hex)
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .context("the key row is not 32 hex bytes")
}

/// Whether the two start-up sweeps would empty each other's files: the dirs
/// are equal, or one sits inside the other's `tmp`. Lexical, after
/// `std::path::absolute`; symlinks are not resolved. Checked only when the
/// episode cache runs (disk or s3), since only then does it sweep its tmp.
fn dirs_clash(cfg: &AppConfig) -> bool {
    let backend = cfg.cache_backend.trim().to_ascii_lowercase();
    if !matches!(backend.as_str(), "disk" | "s3") {
        return false;
    }
    let norm = |p: &str| -> PathBuf {
        let abs = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
        abs.components().collect()
    };
    let (images, cache) = (norm(&cfg.images_dir), norm(&cfg.cache_dir));
    images == cache
        || images.starts_with(cache.join(TMP_DIR))
        || cache.starts_with(images.join(TMP_DIR))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: serde_json::Value) -> AppConfig {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn dirs_clash_rules() {
        let clash = |images: &str, cache: &str, backend: &str| {
            dirs_clash(&config(serde_json::json!({
                "images_dir": images, "cache_dir": cache, "cache_backend": backend,
            })))
        };
        assert!(clash("./data/cache", "data/cache/", "disk"));
        assert!(clash("/a/cache/tmp/img", "/a/cache", "s3"));
        assert!(clash("/a/img", "/a/img/tmp/x", "disk"));
        assert!(
            !clash("/a/cache/images", "/a/cache", "disk"),
            "a subdirectory is fine"
        );
        assert!(!clash("/a/cache/tmpx", "/a/cache", "disk"));
        assert!(
            !clash("/a/cache", "/a/cache", "off"),
            "no episode cache, no sweep"
        );
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(to_hex(&[0, 15, 255]), "000fff");
        assert_eq!(from_hex("000fff"), Some(vec![0, 15, 255]));
        assert_eq!(from_hex("0g"), None);
        assert_eq!(from_hex("abc"), None);
        assert_eq!(source_hash("").len(), 64);
    }
}
