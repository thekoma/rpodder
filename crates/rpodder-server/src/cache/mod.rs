//! Shared episode cache (docs/specs/episode-cache.md): one stored copy per
//! episode, on disk or in S3, that the web player plays and the analysis
//! reads and fills. Built with or without `audio-analysis`; without it files
//! are stored and played but never matched (they stay `pending`).
//!
//! Logs from this module carry entry and episode ids only, never feed,
//! enclosure or S3 URLs, and never the S3 keys.
//!
//! One process per database (as the analysis worker assumes): the queues,
//! their progress, the matcher and the eviction loop live here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use chrono::{DateTime, Utc};
use tokio::sync::{Notify, mpsc};
use tracing::{error, info, warn};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{EpisodeCacheRepo, InstanceSettingsRepo};
use rpodder_core::types::{
    CacheEntry, CacheMatch, CacheState, CacheUsage, ClaimOutcome, ReadyFile,
};
use rpodder_db::Db;
use rpodder_feed::MediaFetcher;

use crate::analysis;
use crate::config::AppConfig;
use crate::providers::media::{PluginEpisode, PluginMediaHandle};
use crate::settings::LiveSettings;

/// `with_repo!(db, |repo| body)`: run `body` with the repo of `db` (a `&Db`).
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

mod download;
mod evict;
mod matcher;
pub mod mime;
mod prefetch;
pub mod s3;
pub mod store;

use matcher::MatchJob;
use s3::{S3Config, S3Store};
use store::{DiskStore, Presence, Store};

/// shortcut: a cache download gets 2 hours in all, a plugin's included
/// (providers/media.rs).
pub(crate) const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(2 * 3600);
/// shortcut: cache downloads run 2 at a time.
const DOWNLOAD_WORKERS: usize = 2;
/// shortcut: the download queue holds at most 50 jobs.
const DOWNLOAD_QUEUE: usize = 50;
/// shortcut: one user can have at most 2 entries `preparing` that their own
/// requests started.
pub const MAX_PREPARING_PER_USER: i64 = 2;
/// shortcut: the matcher queue holds at most 4 jobs.
const MATCH_QUEUE: usize = 4;
/// The audio route touches an entry at most this often.
const TOUCH_EVERY: Duration = Duration::from_secs(60);
/// Above this many remembered touches, the stale ones are dropped.
const TOUCHED_MAX: usize = 4096;
/// Downloads in progress and S3 files waiting for the matcher, under the
/// cache dir.
pub(crate) const TMP_DIR: &str = "tmp";

/// The admin warning left by an eviction pass that deleted entries for space.
pub const WARNING_KEY: &str = "state.cache_warning";

pub const PROBLEM_S3: &str =
    "S3 settings incomplete: endpoint, bucket, access key and secret key are required";
pub const PROBLEM_DIR: &str = "The cache directory cannot be created or written";
pub const PROBLEM_BACKEND: &str = "Unknown cache backend";

/// The configured backend and why it is off, for the admin card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheStatus {
    /// `off`, `disk` or `s3`.
    pub backend: &'static str,
    pub problem: Option<String>,
    /// Disk: the cache dir; S3: `<endpoint>/<bucket>`. Never carries keys.
    pub location: Option<String>,
}

impl CacheStatus {
    pub fn off() -> Self {
        Self {
            backend: "off",
            problem: None,
            location: None,
        }
    }

    fn broken(backend: &'static str, problem: impl Into<String>) -> Self {
        Self {
            backend,
            problem: Some(problem.into()),
            location: None,
        }
    }
}

/// How far a download got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
}

/// The outcome of the cache's last attempt to store a download, for the
/// Server status lamp (docs/specs/server-status-settings.md, "Evidence").
#[derive(Clone, Copy, Debug)]
pub struct StoreEvent {
    pub ok: bool,
    pub at: DateTime<Utc>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EnqueueError {
    /// The download queue is full.
    Busy,
}

/// What [`EpisodeCache::claim`] found or started.
#[derive(Debug)]
pub enum Claim {
    /// Ready (and touched).
    Ready(CacheEntry),
    /// Downloading, or queued.
    Preparing(CacheEntry),
    /// Only in a race: another writer failed the row as it was claimed.
    Failed(CacheEntry),
    /// The requester already has `max_preparing` downloads in progress.
    LimitReached,
    /// The download queue is full; the entry is now `failed: busy`.
    QueueFull,
}

pub struct EpisodeCache {
    db: Arc<Db>,
    settings: Arc<LiveSettings>,
    store: Store,
    /// `<cache dir>/tmp`.
    tmp: PathBuf,
    /// Listener User-Agent, the global private-address policy.
    fetcher: MediaFetcher,
    /// Without analysis no fingerprint can exist: entries become `unmatched`
    /// without a decode.
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    analysis_enabled: bool,
    downloads: mpsc::Sender<Uuid>,
    matches: mpsc::Sender<MatchJob>,
    /// Reaches the plugins for episodes only a plugin can fetch; None in
    /// tests that build the cache alone (a plugin source then fails).
    plugins: Option<PluginMediaHandle>,
    /// Wakes the prefetch (cache/prefetch.rs).
    prefetch_wake: Notify,
    /// Download jobs queued or running, per entry.
    active: Mutex<HashMap<Uuid, u32>>,
    /// (entry, storage key) of each running download: one job per download.
    running: Mutex<HashSet<(Uuid, String)>>,
    progress: Mutex<HashMap<Uuid, Progress>>,
    /// When the audio route last touched each entry.
    touched: Mutex<HashMap<Uuid, Instant>>,
    evict_wake: Notify,
    /// One eviction pass at a time.
    evict_lock: tokio::sync::Mutex<()>,
    /// The last store outcome since start-up.
    store_health: Mutex<Option<StoreEvent>>,
    #[cfg(feature = "audio-analysis")]
    thread: analysis::thread::AnalysisThread,
    /// Matcher decodes, for tests.
    #[cfg(test)]
    match_decodes: std::sync::atomic::AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The extension of a storage key (`episodes/<uuid>.<ext>`), or "".
fn key_ext(key: &str) -> &str {
    key.rsplit_once('.').map_or("", |(_, ext)| ext)
}

/// Clear `tmp` (leftovers of a previous run), creating it if needed, and
/// check that a file can be written there.
pub(crate) async fn prepare_tmp(tmp: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(tmp).await?;
    let mut entries = tokio::fs::read_dir(tmp).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let removed = if entry.file_type().await?.is_dir() {
            tokio::fs::remove_dir_all(&path).await
        } else {
            tokio::fs::remove_file(&path).await
        };
        if let Err(e) = removed {
            warn!(error = %e, "cache: cannot remove a leftover temp file");
        }
    }
    let probe = tmp.join(".probe");
    tokio::fs::write(&probe, b"ok").await?;
    tokio::fs::remove_file(&probe).await
}

/// The S3 store of the episode cache's bucket, shared by the image cache
/// (docs/specs/image-cache.md). `Ok(None)` when the backend is not `s3`;
/// `Err` with the problem when the S3 settings are missing or invalid. The
/// problem names the faulty setting, never its value.
pub(crate) fn s3_store_from_config(cfg: &AppConfig) -> Result<Option<S3Store>, String> {
    if !cfg.cache_backend.trim().eq_ignore_ascii_case("s3") {
        return Ok(None);
    }
    let required = [
        &cfg.cache_s3_endpoint,
        &cfg.cache_s3_bucket,
        &cfg.cache_s3_access_key,
        &cfg.cache_s3_secret_key,
    ];
    if required.iter().any(|v| v.trim().is_empty()) {
        return Err(PROBLEM_S3.to_string());
    }
    S3Store::new(S3Config {
        endpoint: cfg.cache_s3_endpoint.clone(),
        bucket: cfg.cache_s3_bucket.clone(),
        region: cfg.cache_s3_region.clone(),
        access_key: cfg.cache_s3_access_key.clone(),
        secret_key: cfg.cache_s3_secret_key.clone(),
    })
    .map(Some)
    .map_err(|e| format!("S3 settings invalid: {e}"))
}

impl EpisodeCache {
    /// The cache the configuration asks for, with its status. `None` when the
    /// backend is `off` or misconfigured (logged; the status says why).
    pub async fn from_config(
        cfg: &AppConfig,
        db: Arc<Db>,
        settings: Arc<LiveSettings>,
        plugins: Option<PluginMediaHandle>,
    ) -> (Option<Arc<Self>>, CacheStatus) {
        let backend = cfg.cache_backend.trim().to_ascii_lowercase();
        let dir = PathBuf::from(&cfg.cache_dir);
        let (name, store) = match backend.as_str() {
            "" | "off" => return (None, CacheStatus::off()),
            "disk" => ("disk", Store::Disk(DiskStore::new(&dir))),
            "s3" => match s3_store_from_config(cfg) {
                Ok(Some(s3)) => ("s3", Store::S3(s3)),
                Ok(None) => unreachable!("the backend is s3"),
                Err(problem) => {
                    error!("episode cache off: {problem}");
                    return (None, CacheStatus::broken("s3", problem));
                }
            },
            _ => {
                error!("episode cache off: {PROBLEM_BACKEND}");
                return (None, CacheStatus::broken("off", PROBLEM_BACKEND));
            }
        };
        let location = store.location();
        match Self::new(db, settings, store, &dir, analysis::enabled(cfg), plugins).await {
            Ok(cache) => {
                info!(backend = name, "episode cache on");
                let status = CacheStatus {
                    backend: name,
                    problem: None,
                    location: Some(location),
                };
                (Some(cache), status)
            }
            Err(e) => {
                error!(error = format!("{e:#}"), "episode cache off: {PROBLEM_DIR}");
                (None, CacheStatus::broken(name, PROBLEM_DIR))
            }
        }
    }

    /// Prepares `<dir>/tmp` (the startup sweep clears it), builds the listener
    /// fetcher and, behind `audio-analysis`, the cache's one analysis thread
    /// ("rpodder-cache"). Starts the download workers, the matcher, the
    /// eviction loop and the prefetch, then re-enqueues `preparing` rows and
    /// re-matches ready `pending` ones.
    pub async fn new(
        db: Arc<Db>,
        settings: Arc<LiveSettings>,
        store: Store,
        dir: &Path,
        analysis_enabled: bool,
        plugins: Option<PluginMediaHandle>,
    ) -> anyhow::Result<Arc<Self>> {
        let tmp = dir.join(TMP_DIR);
        prepare_tmp(&tmp).await.context("cache directory")?;
        let (downloads, download_rx) = mpsc::channel(DOWNLOAD_QUEUE);
        let (matches, match_rx) = mpsc::channel(MATCH_QUEUE);
        let cache = Arc::new(Self {
            db,
            settings,
            store,
            tmp,
            fetcher: MediaFetcher::new(&rpodder_feed::listener_user_agent()),
            analysis_enabled,
            downloads,
            matches,
            plugins,
            prefetch_wake: Notify::new(),
            active: Mutex::default(),
            running: Mutex::default(),
            progress: Mutex::default(),
            touched: Mutex::default(),
            evict_wake: Notify::new(),
            evict_lock: tokio::sync::Mutex::new(()),
            store_health: Mutex::new(None),
            #[cfg(feature = "audio-analysis")]
            thread: analysis::thread::AnalysisThread::spawn("rpodder-cache")
                .context("cache analysis thread")?,
            #[cfg(test)]
            match_decodes: std::sync::atomic::AtomicUsize::new(0),
        });
        let download_rx = Arc::new(tokio::sync::Mutex::new(download_rx));
        for _ in 0..DOWNLOAD_WORKERS {
            tokio::spawn(download::worker(cache.clone(), download_rx.clone()));
        }
        tokio::spawn(matcher::run(cache.clone(), match_rx));
        tokio::spawn(evict::run_loop(cache.clone()));
        tokio::spawn(prefetch::run_loop(cache.clone()));
        cache.sweep().await;
        Ok(cache)
    }

    /// The instance switch (`cache.enabled`), read live.
    pub fn enabled(&self) -> bool {
        self.settings.cache().enabled
    }

    /// Startup: re-enqueue `preparing` rows, then, when the switch is on,
    /// send ready `pending` rows to the matcher.
    async fn sweep(self: &Arc<Self>) {
        self.requeue_preparing().await;
        if self.enabled() {
            self.send_pending_matches();
        }
    }

    /// Re-enqueue `preparing` rows: one that does not fit is `failed: busy`,
    /// and with the switch off each one is `failed: off`.
    async fn requeue_preparing(&self) {
        match with_repo!(&*self.db, |repo| EpisodeCacheRepo::preparing_entries(&repo)
            .await)
        {
            Ok(rows) => {
                for entry in rows {
                    if !self.enabled() {
                        self.fail(entry.id, &entry.storage_key, "off").await;
                        continue;
                    }
                    if self.enqueue(entry.id).is_err() {
                        self.fail(entry.id, &entry.storage_key, "busy").await;
                    }
                }
            }
            Err(e) => warn!(error = %e, "cache: cannot list preparing entries"),
        }
    }

    /// Send ready `pending` rows to the matcher, behind its bound, from a
    /// spawned task, so the caller never waits.
    fn send_pending_matches(self: &Arc<Self>) {
        let cache = self.clone();
        tokio::spawn(async move {
            match with_repo!(&*cache.db, |repo| EpisodeCacheRepo::pending_matches(&repo)
                .await)
            {
                Ok(rows) => {
                    for entry in rows {
                        cache.send_match(entry.id, entry.storage_key, None).await;
                    }
                }
                Err(e) => warn!(error = %e, "cache: cannot list pending matches"),
            }
        });
    }

    /// After the switch went from off to on: re-send ready `pending` matches.
    /// It skips `preparing` rows, because the downloads left while off already
    /// ended `failed: off` and a live one must not be enqueued twice.
    pub fn resume(self: &Arc<Self>) {
        self.send_pending_matches();
    }

    /// A ready entry whose match can't be (re)done while the switch is off:
    /// marked `pending` (DB only, no file read) so that `resume()` re-matches
    /// it. Same SQL as the matcher's own writes.
    pub(crate) async fn mark_pending(&self, entry: &CacheEntry) {
        let written = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_matched(
                &repo,
                entry.id,
                &entry.storage_key,
                CacheMatch::Pending,
                entry.duration_ms,
                None,
            )
            .await
        });
        if let Err(e) = written {
            warn!(entry_id = %entry.id, error = %e, "cache: cannot mark the entry for a new match");
        }
    }

    /// While off, a download-sourced analysis of `episode_id` ended: its ready
    /// entry, if any, is marked `pending`, so `resume()` re-matches it against
    /// the new analysis.
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    pub async fn mark_episode_pending(&self, episode_id: Uuid) {
        match with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_for_episode(&repo, episode_id).await
        }) {
            Ok(Some(entry)) if entry.state == CacheState::Ready => self.mark_pending(&entry).await,
            Ok(_) => {}
            Err(e) => warn!(%episode_id, error = %e, "cache: entry lookup failed"),
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The last store outcome since start-up, if any.
    pub fn last_store(&self) -> Option<StoreEvent> {
        *lock(&self.store_health)
    }

    /// Record a store outcome, now.
    pub(crate) fn note_store(&self, ok: bool) {
        *lock(&self.store_health) = Some(StoreEvent { ok, at: Utc::now() });
    }

    /// Queue a download of the entry (try_send: a full queue is `Busy`).
    pub fn enqueue(&self, entry_id: Uuid) -> Result<(), EnqueueError> {
        // Held across the send, so the job cannot end before it is counted.
        let mut active = lock(&self.active);
        self.downloads
            .try_send(entry_id)
            .map_err(|_| EnqueueError::Busy)?;
        *active.entry(entry_id).or_insert(0) += 1;
        Ok(())
    }

    /// A download of the entry is queued or running.
    pub fn is_active(&self, entry_id: Uuid) -> bool {
        lock(&self.active).get(&entry_id).is_some_and(|n| *n > 0)
    }

    /// Queue the entry's download. A full queue marks it `failed: busy` and
    /// returns false.
    pub async fn enqueue_or_busy(&self, entry: &CacheEntry) -> bool {
        if self.enqueue(entry.id).is_ok() {
            return true;
        }
        let (id, key, now) = (entry.id, entry.storage_key.as_str(), Utc::now());
        let failed = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_failed(&repo, id, key, "busy", now).await
        });
        if let Err(e) = failed {
            warn!(entry_id = %id, error = %e, "cache: cannot mark the entry busy");
        }
        false
    }

    /// Records a use of the entry (eviction is least recently used).
    pub async fn touch(&self, entry_id: Uuid) {
        let now = Utc::now();
        let touched = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::touch_entry(&repo, entry_id, now).await
        });
        if let Err(e) = touched {
            warn!(%entry_id, error = %e, "cache: cannot touch the entry");
        }
    }

    /// The episode's entry, starting its download when there is none, it
    /// failed, or its ready file is gone. `requested_by` None is the
    /// prefetch. `primary` is the episode's primary URL: the stored file
    /// keeps its extension. The web player's `prepare`, the plugin media
    /// route and the prefetch all claim through here.
    pub async fn claim(
        self: &Arc<Self>,
        requested_by: Option<Uuid>,
        episode_id: Uuid,
        primary: &str,
        max_preparing: i64,
    ) -> Result<Claim, AppError> {
        // A ready entry whose file is definitely gone is downloaded again.
        let existing = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_for_episode(&repo, episode_id).await
        })?;
        let reset_ready = match &existing {
            Some(e) if e.state == CacheState::Ready => {
                self.store.presence(&e.storage_key).await == Presence::Absent
            }
            _ => false,
        };
        // An own media URL has no extension: the key gets the default one,
        // and the served file is named from its mime.
        let ext = if PluginEpisode::parse(primary).is_some() {
            None
        } else {
            analysis::pipeline::url_extension(primary)
        };
        let key = store::new_key(ext.as_deref());
        let now = Utc::now();
        let claimed = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::claim_entry(
                &repo,
                requested_by,
                episode_id,
                Uuid::now_v7(),
                &key,
                reset_ready,
                max_preparing,
                now,
            )
            .await
        })?;
        let (entry, started) = match claimed {
            ClaimOutcome::Claimed { entry, started } => (entry, started),
            ClaimOutcome::LimitReached => return Ok(Claim::LimitReached),
        };
        let preparing = entry.state == CacheState::Preparing;
        if (started || (preparing && !self.is_active(entry.id)))
            && !self.enqueue_or_busy(&entry).await
        {
            return Ok(Claim::QueueFull);
        }
        Ok(match entry.state {
            CacheState::Ready => {
                self.touch(entry.id).await;
                Claim::Ready(entry)
            }
            CacheState::Preparing => Claim::Preparing(entry),
            CacheState::Failed => Claim::Failed(entry),
        })
    }

    pub fn progress(&self, entry_id: Uuid) -> Option<Progress> {
        lock(&self.progress).get(&entry_id).copied()
    }

    /// True at most once a minute per entry: whether the audio route should
    /// touch it now.
    pub fn throttle(&self, entry_id: Uuid, now: Instant) -> bool {
        let fresh = |last: &Instant| now.saturating_duration_since(*last) < TOUCH_EVERY;
        let mut touched = lock(&self.touched);
        if touched.get(&entry_id).is_some_and(fresh) {
            return false;
        }
        if touched.len() >= TOUCHED_MAX {
            touched.retain(|_, last| fresh(last));
        }
        touched.insert(entry_id, now);
        true
    }

    /// A download job ended.
    fn job_done(&self, entry_id: Uuid) {
        let mut active = lock(&self.active);
        let left = active.get_mut(&entry_id).map(|n| {
            *n = n.saturating_sub(1);
            *n
        });
        if left == Some(0) {
            active.remove(&entry_id);
            lock(&self.progress).remove(&entry_id);
        }
    }

    /// Mark a download failed with `code` (guarded by `key`).
    async fn fail(&self, entry_id: Uuid, key: &str, code: &str) {
        let now = Utc::now();
        let failed = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_failed(&repo, entry_id, key, code, now).await
        });
        match failed {
            Ok(()) => info!(%entry_id, error = code, "cache: download failed"),
            Err(e) => warn!(%entry_id, error = %e, "cache: cannot mark the entry failed"),
        }
    }

    /// Hand a ready entry to the matcher; waits while its queue is full.
    async fn send_match(&self, entry_id: Uuid, key: String, local: Option<PathBuf>) {
        let job = MatchJob {
            entry_id,
            key,
            local,
        };
        if let Err(mpsc::error::SendError(job)) = self.matches.send(job).await {
            // Only when the matcher stopped: drop its temp file.
            self.discard_local(job.local.as_deref()).await;
        }
    }

    /// Remove a file the matcher was handed, unless it is the stored file.
    async fn discard_local(&self, local: Option<&Path>) {
        if let Some(path) = local
            && !self.store.is_disk()
        {
            let _ = tokio::fs::remove_file(path).await;
        }
    }

    /// The episode's ready entry and a local path to read it: disk, the
    /// stored file; S3, `read_to_temp` into `tmp`. `None` when there is no
    /// ready entry, the stored file is gone, or the read fails (logged): the
    /// caller then downloads.
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    pub async fn analysis_input(
        &self,
        episode_id: Uuid,
        tmp: &Path,
    ) -> Option<(CacheEntry, PathBuf)> {
        let found = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_for_episode(&repo, episode_id).await
        });
        let entry = match found {
            Ok(Some(entry)) if entry.state == CacheState::Ready => entry,
            Ok(_) => return None,
            Err(e) => {
                warn!(%episode_id, error = %e, "cache: entry lookup failed");
                return None;
            }
        };
        let key = &entry.storage_key;
        if let Some(path) = self.store.local_path(key) {
            if self.store.presence(key).await == Presence::Absent {
                return None;
            }
            return Some((entry, path));
        }
        match self.store.read_to_temp(key, tmp).await {
            Ok(()) => Some((entry, tmp.to_path_buf())),
            Err(e) => {
                let entry_id = entry.id;
                warn!(%entry_id, error = format!("{e:#}"), "cache: cannot read the entry for analysis");
                None
            }
        }
    }

    /// Where the analysis keeps its download: `<cache dir>/tmp/analysis-<job_id>`.
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    pub fn analysis_tmp(&self, job_id: Uuid) -> PathBuf {
        // Created at startup; recreated if something removed it since.
        let _ = std::fs::create_dir_all(&self.tmp);
        self.tmp.join(format!("analysis-{job_id}"))
    }

    /// The analysis used this entry as its input: it is the analysed copy.
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    pub async fn analysed_from(&self, entry_id: Uuid, storage_key: &str, duration_ms: i64) {
        let written = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_matched(
                &repo,
                entry_id,
                storage_key,
                CacheMatch::Identical,
                Some(duration_ms),
                None,
            )
            .await
        });
        if let Err(e) = written {
            warn!(%entry_id, error = %e, "cache: cannot record the analysed entry");
        }
    }

    /// The analysis ended `done` from its own download, kept at `file`: store
    /// it under a fresh key, then `adopt_entry`. When a `preparing` or
    /// `ready` entry exists, the stored object is deleted and the existing
    /// entry re-matched. Always consumes `file` (renamed on disk, removed
    /// after the PUT on S3, removed on error).
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
    pub async fn adopt(
        self: &Arc<Self>,
        episode_id: Uuid,
        file: &Path,
        url: &str,
        content_type: Option<&str>,
        etag: Option<&str>,
        content_length: Option<i64>,
        bytes: i64,
        duration_ms: i64,
    ) {
        let ext = analysis::pipeline::url_extension(url);
        let key = store::new_key(ext.as_deref());
        let mime = mime::safe_mime(content_type, ext.as_deref().unwrap_or(""));
        let stored = self.store.put_file(&key, file, mime).await;
        let _ = tokio::fs::remove_file(file).await;
        if let Err(e) = stored {
            warn!(%episode_id, error = format!("{e:#}"), "cache: cannot keep the analysed file");
            return;
        }
        let ready = ReadyFile {
            bytes,
            mime: Some(mime.to_string()),
            etag: etag.map(str::to_string),
            content_length,
        };
        let now = Utc::now();
        let adopted = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::adopt_entry(
                &repo,
                Uuid::now_v7(),
                episode_id,
                &key,
                &ready,
                duration_ms,
                now,
            )
            .await
        });
        match adopted {
            Ok(true) => {
                info!(%episode_id, bytes, "cache: analysed file kept");
                self.evict_wake.notify_one();
            }
            Ok(false) => {
                self.delete_object(&key, episode_id).await;
                self.match_episode(episode_id);
            }
            Err(e) => {
                warn!(%episode_id, error = %e, "cache: cannot add the analysed file");
                self.delete_object(&key, episode_id).await;
            }
        }
    }

    /// Delete an object no row refers to.
    async fn delete_object(&self, key: &str, episode_id: Uuid) {
        if let Err(e) = self.store.delete(key).await {
            warn!(%episode_id, error = format!("{e:#}"), "cache: cannot delete an unused object");
        }
    }

    /// Send the episode's ready entry, if any, to the matcher, from a task:
    /// never blocks the caller.
    pub fn match_episode(self: &Arc<Self>, episode_id: Uuid) {
        let cache = self.clone();
        tokio::spawn(async move {
            let found = with_repo!(&*cache.db, |repo| {
                EpisodeCacheRepo::entry_for_episode(&repo, episode_id).await
            });
            match found {
                Ok(Some(entry)) if entry.state == CacheState::Ready => {
                    cache.send_match(entry.id, entry.storage_key, None).await;
                }
                Ok(_) => {}
                Err(e) => warn!(%episode_id, error = %e, "cache: entry lookup failed"),
            }
        });
    }

    /// Totals for the admin card.
    pub async fn usage(&self) -> Result<CacheUsage, AppError> {
        with_repo!(&*self.db, |repo| EpisodeCacheRepo::cache_usage(&repo).await)
    }

    /// Matcher decodes so far.
    #[cfg(test)]
    pub fn match_decodes(&self) -> usize {
        self.match_decodes.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Run one matcher job now, as the matcher task would.
    #[cfg(test)]
    pub async fn match_now(&self, entry_id: Uuid, key: &str) {
        self.run_match(MatchJob {
            entry_id,
            key: key.to_string(),
            local: None,
        })
        .await;
    }
}

/// The eviction warning, if a pass left one: `{"at", "deleted",
/// "freed_bytes", "reason", "still_low"}`.
pub async fn read_warning(db: &Db) -> Result<Option<serde_json::Value>, AppError> {
    let rows = with_repo!(db, |repo| InstanceSettingsRepo::all_settings(&repo).await)?;
    Ok(rows
        .into_iter()
        .find(|(key, _)| key == WARNING_KEY)
        .and_then(|(_, json)| serde_json::from_str(&json).ok()))
}
