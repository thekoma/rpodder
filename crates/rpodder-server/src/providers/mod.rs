//! Provider plugins (docs/specs/provider-plugins.md): the registry of loaded
//! plugins, their settings, the sync that stores their podcasts, the RSS feed
//! of each provider podcast, and the base-URL commands.
//!
//! Logs from this module carry provider ids, file names and counts, never
//! enclosure or tokened URLs, tokens or settings values. A database error
//! from an existing repo call may still quote a canonical feed URL, which
//! holds no token.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::Utc;
use tokio::sync::{Mutex, OwnedMutexGuard, RwLock};
use tracing::{error, info, warn};

use rpodder_core::error::AppError;
use rpodder_core::own_feeds::{FeedBase, check_feed_base};
use rpodder_core::repo::ProviderRepo;
use rpodder_db::Db;
use rpodder_provider_sdk::{Describe, ProcessProvider, Provider, SpawnOptions, validate_describe};

use crate::config::AppConfig;
use icon::ProviderIcon;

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

pub mod config;
pub mod feed;
pub mod icon;
pub mod install;
pub mod media;
pub(crate) mod plugin_call;
pub mod rebase;
pub mod resolve;
pub mod sync;

/// The per-plugin working directories live under `{dir}/.state/`.
const STATE_DIR: &str = ".state";
/// Prefix of an installer's temporary file (and of its state directory).
const DOWNLOAD_PREFIX: &str = ".download-";
/// The start-up write check. Under [`DOWNLOAD_PREFIX`], so a probe left by a
/// crash goes with the other leftovers at the next start.
const WRITE_PROBE: &str = ".download-write-probe";

/// The loaded plugins, by id.
pub struct Providers {
    /// `RPODDER_PROVIDERS_DIR`.
    dir: PathBuf,
    /// `RPODDER_PROVIDERS_GITHUB_API`.
    github_api: String,
    /// By `describe().id`; kept to register a built-in again after Remove.
    builtins: BTreeMap<String, Arc<dyn Provider>>,
    entries: RwLock<BTreeMap<String, Arc<Entry>>>,
    /// One install, update or remove at a time.
    install_lock: Mutex<()>,
    /// One update check at a time (the loop or `POST check-updates`).
    update_check_lock: Mutex<()>,
    /// False when the start-up check found the directory missing or not
    /// writable (Status, "A writable directory").
    dir_usable: AtomicBool,
}

/// One registered plugin.
pub struct Entry {
    pub provider: Arc<dyn Provider>,
    /// As registered: a respawned process must report the same version.
    pub describe: Describe,
    pub origin: Origin,
    /// The parsed `describe.icon`, None without one or when it is invalid.
    pub icon: Option<ProviderIcon>,
    /// Held by a sync (and by Update and Remove), taken with `try_lock_owned`:
    /// one sync of a provider at a time.
    pub sync_lock: Arc<Mutex<()>>,
}

pub enum Origin {
    /// Compiled into rpodder.
    BuiltIn,
    /// An executable in the providers directory; `process` is `provider`.
    External {
        path: PathBuf,
        process: Arc<ProcessProvider>,
    },
}

/// Ids the admin routes use as path segments (`/api/admin/providers/{id}`),
/// beyond those the SDK already reserves: a plugin with one of these ids
/// could not be configured or removed.
const HOST_RESERVED_IDS: [&str; 1] = ["check-updates"];

/// The SDK's schema rules, plus the ids reserved by this host's routes.
fn check_describe(describe: &Describe) -> Result<(), String> {
    validate_describe(describe)?;
    if HOST_RESERVED_IDS.contains(&describe.id.as_str()) {
        return Err(format!("id {} is reserved", describe.id));
    }
    Ok(())
}

#[derive(Debug)]
pub enum RegisterError {
    /// The plugin's `describe` breaks the schema rules.
    Invalid(String),
    /// A built-in under an external file with the same id: the file wins.
    Shadowed,
    /// The provider row could not be written; the entry was not inserted.
    Db(AppError),
}

impl std::fmt::Display for RegisterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(problem) => write!(f, "invalid plugin: {problem}"),
            Self::Shadowed => f.write_str("a plugin file with the same id is loaded"),
            Self::Db(e) => write!(f, "database error: {e}"),
        }
    }
}

impl std::error::Error for RegisterError {}

impl Providers {
    /// No I/O. TestApp uses it directly.
    pub fn new(cfg: &AppConfig, builtins: Vec<Arc<dyn Provider>>) -> Arc<Self> {
        let builtins = builtins
            .into_iter()
            .map(|provider| (provider.describe().id, provider))
            .collect();
        Arc::new(Self {
            dir: PathBuf::from(&cfg.providers_dir),
            github_api: cfg.providers_github_api.clone(),
            builtins,
            entries: RwLock::new(BTreeMap::new()),
            install_lock: Mutex::new(()),
            update_check_lock: Mutex::new(()),
            dir_usable: AtomicBool::new(true),
        })
    }

    /// `new`, every built-in registered, then [`Providers::load_dir`].
    /// `cmd_serve` awaits it before it listens and before it starts the sync,
    /// so no request and no sync ever sees a half-loaded registry. Plugin
    /// files start concurrently, so this takes about one describe timeout
    /// (10 s) at most. Never fails: problems are logged.
    pub async fn start(
        cfg: &AppConfig,
        db: Arc<Db>,
        builtins: Vec<Arc<dyn Provider>>,
    ) -> Arc<Self> {
        let providers = Self::new(cfg, builtins);
        for provider in providers.builtins.values() {
            // register logs its own errors.
            let _ = providers
                .register(&db, provider.clone(), Origin::BuiltIn)
                .await;
        }
        providers.load_dir(&db).await;
        let ids: Vec<String> = providers.entries.read().await.keys().cloned().collect();
        info!("providers: {} loaded ({})", ids.len(), ids.join(", "));
        providers
    }

    /// The plugins compiled into this build: Il Post with the
    /// `provider-ilpost` feature (on by default).
    #[cfg(feature = "provider-ilpost")]
    pub fn builtins() -> Vec<Arc<dyn Provider>> {
        vec![Arc::new(rpodder_provider_ilpost::IlPost::new())]
    }

    /// The plugins compiled into this build: none without the
    /// `provider-ilpost` feature.
    #[cfg(not(feature = "provider-ilpost"))]
    pub fn builtins() -> Vec<Arc<dyn Provider>> {
        Vec::new()
    }

    /// `RPODDER_PROVIDERS_DIR`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// False when the start-up check found the directory missing or not
    /// writable.
    pub fn dir_usable(&self) -> bool {
        self.dir_usable.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn set_dir_usable(&self, usable: bool) {
        self.dir_usable.store(usable, Ordering::Relaxed);
    }

    /// The working directory of the plugin file named `file_name`.
    pub fn state_dir(&self, file_name: &str) -> PathBuf {
        self.dir.join(STATE_DIR).join(file_name)
    }

    /// `RPODDER_PROVIDERS_GITHUB_API`.
    pub fn github_api(&self) -> &str {
        &self.github_api
    }

    /// Taken (`try_lock`) by Install, Update and Remove.
    pub fn install_lock(&self) -> &Mutex<()> {
        &self.install_lock
    }

    /// Held by the update loop around each check; taken with `try_lock` by
    /// `POST /api/admin/providers/check-updates`.
    pub fn update_check_lock(&self) -> &Mutex<()> {
        &self.update_check_lock
    }

    /// The built-in with this id, registered or not.
    pub fn builtin(&self, id: &str) -> Option<Arc<dyn Provider>> {
        self.builtins.get(id).cloned()
    }

    pub async fn entry(&self, id: &str) -> Option<Arc<Entry>> {
        self.entries.read().await.get(id).cloned()
    }

    /// Every entry, by id.
    pub async fn entries(&self) -> Vec<Arc<Entry>> {
        self.entries.read().await.values().cloned().collect()
    }

    /// The entry's sync lock, but only while `entry` is still the registered
    /// one: None when the lock is busy, or when an Update or Remove replaced
    /// or removed the entry meanwhile (the guard is then dropped).
    pub async fn lock_current(&self, entry: &Arc<Entry>) -> Option<OwnedMutexGuard<()>> {
        let guard = entry.sync_lock.clone().try_lock_owned().ok()?;
        let current = self.entry(&entry.describe.id).await?;
        Arc::ptr_eq(&current, entry).then_some(guard)
    }

    /// Validates the plugin, writes its row (ensure, then the settings
    /// reconciled with its schema) and inserts the entry, replacing the old
    /// one. An old external entry with another process is shut down.
    pub async fn register(
        &self,
        db: &Db,
        provider: Arc<dyn Provider>,
        origin: Origin,
    ) -> Result<Arc<Entry>, RegisterError> {
        let describe = provider.describe();
        if let Err(problem) = check_describe(&describe) {
            match &origin {
                Origin::BuiltIn => error!("built-in provider is invalid: {problem}"),
                Origin::External { path, .. } => {
                    error!("provider file {} is invalid: {problem}", file_name(path))
                }
            }
            return Err(RegisterError::Invalid(problem));
        }
        let id = describe.id.clone();
        if matches!(origin, Origin::BuiltIn)
            && let Some(current) = self.entry(&id).await
            && let Origin::External { path, .. } = &current.origin
        {
            warn!(
                "provider {id}: the file {} overrides the built-in",
                file_name(path)
            );
            return Err(RegisterError::Shadowed);
        }
        if let Err(e) = reconcile_row(db, &describe).await {
            error!(provider = %id, error = %e, "provider not registered: database error");
            return Err(RegisterError::Db(e));
        }
        let entry = Arc::new(Entry {
            provider,
            icon: ProviderIcon::from_describe(&describe),
            describe,
            origin,
            sync_lock: Arc::new(Mutex::new(())),
        });
        let old = self.entries.write().await.insert(id, entry.clone());
        if let Some(old) = old {
            shut_down_if_replaced(&old, &entry).await;
        }
        Ok(entry)
    }

    /// Removes the entry, and shuts its process down if it is external.
    pub async fn unregister(&self, id: &str) -> Option<Arc<Entry>> {
        let old = self.entries.write().await.remove(id)?;
        if let Origin::External { process, .. } = &old.origin {
            process.shutdown().await;
        }
        Some(old)
    }

    /// Creates the directory if missing, removes what an interrupted install
    /// left, then starts every candidate file concurrently and registers them
    /// in file-name order.
    ///
    /// Candidates are the regular files (or links to one) whose names do not
    /// start with `.` and that have an execute bit. A file that fails to
    /// start is skipped with a warning; a later file with an id an earlier
    /// one registered is skipped and shut down; a file with a built-in's id
    /// replaces the built-in.
    pub async fn load_dir(&self, db: &Db) {
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            self.dir_usable.store(false, Ordering::Relaxed);
            error!(dir = %self.dir.display(), error = %e, "providers: cannot create the providers directory");
            return;
        }
        remove_leftovers(&self.dir);
        let usable = dir_is_usable(&self.dir);
        self.dir_usable.store(usable, Ordering::Relaxed);
        if !usable {
            // Plugin files can still load from a read-only directory.
            error!(dir = %self.dir.display(), "providers: the providers directory is not writable");
        }
        let candidates = match candidate_files(&self.dir) {
            Ok(files) => files,
            Err(e) => {
                self.dir_usable.store(false, Ordering::Relaxed);
                error!(dir = %self.dir.display(), error = %e, "providers: cannot read the providers directory");
                return;
            }
        };

        let mut spawns = tokio::task::JoinSet::new();
        for (name, path) in candidates {
            let opts = SpawnOptions::new(self.dir.join(STATE_DIR).join(&name), name.clone());
            spawns.spawn(async move {
                let spawned = ProcessProvider::spawn(&path, opts).await;
                (name, path, spawned)
            });
        }
        let mut started = BTreeMap::new();
        while let Some(joined) = spawns.join_next().await {
            match joined {
                Ok((name, path, Ok(process))) => {
                    started.insert(name, (path, Arc::new(process)));
                }
                Ok((name, _, Err(e))) => warn!("provider file skipped: {name}: {e}"),
                Err(e) => error!(error = %e, "providers: a plugin start panicked"),
            }
        }

        let mut from_files = HashSet::new();
        for (name, (path, process)) in started {
            let id = process.describe().id;
            if from_files.contains(&id) {
                warn!("provider file skipped: {name}: another file already provides {id}");
                process.shutdown().await;
                continue;
            }
            if let Some(current) = self.entry(&id).await
                && matches!(current.origin, Origin::BuiltIn)
            {
                warn!("provider {id}: the file {name} overrides the built-in");
            }
            let origin = Origin::External {
                path,
                process: process.clone(),
            };
            match self.register(db, process.clone(), origin).await {
                Ok(_) => {
                    from_files.insert(id);
                }
                // register logged why.
                Err(_) => process.shutdown().await,
            }
        }
    }
}

/// Shuts the old entry's process down when the new entry does not use it.
async fn shut_down_if_replaced(old: &Entry, new: &Entry) {
    let Origin::External { process: old, .. } = &old.origin else {
        return;
    };
    let same = matches!(&new.origin, Origin::External { process, .. } if Arc::ptr_eq(process, old));
    if !same {
        old.shutdown().await;
    }
}

/// Ensures the plugin's row, reconciles its stored settings with the schema
/// and writes the result (docs/specs/provider-plugins.md, "At every
/// registration").
async fn reconcile_row(db: &Db, describe: &Describe) -> Result<(), AppError> {
    let now = Utc::now();
    let id = describe.id.as_str();
    let row = with_repo!(db, |repo| ProviderRepo::ensure_provider(&repo, id, now)
        .await)?;
    let config_version = i64::from(describe.config_version);
    if row.plugin_version.as_deref() != Some(describe.version.as_str())
        || row.config_version != Some(config_version)
    {
        info!(
            "provider {id}: version {} → {}, config {} → {}",
            row.plugin_version.as_deref().unwrap_or("none"),
            describe.version,
            row.config_version
                .map_or_else(|| "none".to_string(), |v| v.to_string()),
            config_version
        );
    }
    let stored = config::parse_stored(&row.config).unwrap_or_else(|| {
        warn!("provider {id}: the stored settings are not a JSON object; they are reset");
        Default::default()
    });
    let reconciled = config::reconcile(&stored, &describe.config);
    if !reconciled.removed.is_empty() {
        info!(
            "provider {id}: settings the schema no longer has were removed: {}",
            reconciled.removed.join(", ")
        );
    }
    if !reconciled.invalid.is_empty() {
        info!(
            "provider {id}: stored settings that no longer fit their field were dropped: {}",
            reconciled.invalid.join(", ")
        );
    }
    let disable =
        (row.enabled && !reconciled.breaking.is_empty()).then(|| reconciled.breaking.join("; "));
    if let Some(detail) = &disable {
        warn!("provider {id} disabled after an update: {detail}");
    }
    let config = serde_json::Value::Object(reconciled.config).to_string();
    with_repo!(db, |repo| {
        ProviderRepo::reconcile_provider(
            &repo,
            id,
            &config,
            &describe.version,
            config_version,
            disable.as_deref(),
            now,
        )
        .await
    })
}

/// True when `dir` is a directory this process can create a file in: writes
/// `{dir}/.download-write-probe` and removes it again.
pub(crate) fn dir_is_usable(dir: &Path) -> bool {
    let probe = dir.join(WRITE_PROBE);
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
        .and_then(|_| std::fs::remove_file(&probe))
        .is_ok()
}

/// Deletes the leftovers of an install that was interrupted: files
/// `{dir}/.download-*` and directories `{dir}/.state/.download-*`.
fn remove_leftovers(dir: &Path) {
    for (parent, is_dir) in [(dir.to_path_buf(), false), (dir.join(STATE_DIR), true)] {
        let Ok(listing) = std::fs::read_dir(&parent) else {
            continue;
        };
        for item in listing.flatten() {
            let name = item.file_name();
            if !name.to_string_lossy().starts_with(DOWNLOAD_PREFIX) {
                continue;
            }
            let path = item.path();
            let removed = if is_dir {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            match removed {
                Ok(()) => info!(
                    "providers: removed {} left by an interrupted install",
                    name.to_string_lossy()
                ),
                Err(e) => warn!(
                    error = %e,
                    "providers: cannot remove {} left by an interrupted install",
                    name.to_string_lossy()
                ),
            }
        }
    }
}

/// `(file name, path)` of every plugin candidate in `dir`, by file name.
fn candidate_files(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    use std::os::unix::fs::PermissionsExt;

    let mut files = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else {
            warn!("providers: a file whose name is not UTF-8 is ignored");
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = item.path();
        // Follows a symbolic link, so a link to a plugin binary works.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
            files.push((name, path));
        }
    }
    files.sort();
    Ok(files)
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The startup guard (docs/specs/provider-plugins.md, "Startup guard"):
/// provider podcasts are private only because their URL parses against the
/// feed base, so rpodder refuses to start when the base no longer matches the
/// one they were created with. `cmd_serve` calls it after the migrations and
/// before the registry and the listener.
pub async fn startup_guard(db: &Db, base: Option<&FeedBase>) -> anyhow::Result<()> {
    let urls = with_repo!(db, |repo| ProviderRepo::provider_podcast_urls(&repo).await)?;
    let first = urls.first().map(|(_, _, _, url)| url.as_str());
    check_feed_base(base, first).map_err(anyhow::Error::msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rpodder_provider_sdk::FakeProvider;

    #[test]
    fn check_describe_rejects_ids_the_routes_use() {
        let mut describe = FakeProvider::default().describe();
        assert_eq!(check_describe(&describe), Ok(()));
        describe.id = "check-updates".to_owned();
        assert_eq!(
            check_describe(&describe),
            Err("id check-updates is reserved".to_owned())
        );
    }
}
