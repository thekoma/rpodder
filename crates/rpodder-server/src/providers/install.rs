//! Installing plugins from GitHub releases (docs/specs/provider-plugins.md,
//! "GitHub installer"), updating them, and the loop that checks for updates.
//!
//! Logs carry provider ids, repos, tags and error codes; never the GitHub
//! token, which is a secret, nor a plugin's error text.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use reqwest::{Client, StatusCode, Url, redirect};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::ProviderRepo;
use rpodder_provider_sdk::{ProcessProvider, Provider, SpawnOptions};

use super::{DOWNLOAD_PREFIX, Entry, Origin, RegisterError};
use crate::state::AppState;

/// The largest asset rpodder downloads.
const MAX_ASSET_BYTES: u64 = 100 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const API_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REDIRECTS: usize = 5;
/// The update loop's first check, after startup.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);
/// `instance_settings` key of the GitHub token, a JSON string.
pub const GITHUB_TOKEN_KEY: &str = "state.github_token";

#[derive(Debug)]
pub enum InstallError {
    InvalidRepo,
    ReleaseNotFound,
    Busy,
    /// The built-in's name.
    ReplacesBuiltin(String),
    NotInstalled,
    /// The expected asset name.
    NoAsset(String),
    NoDigest,
    ChecksumMismatch,
    Incompatible(String),
    IdConflict(String),
    GithubRateLimited,
    GithubError(String),
    DownloadFailed(String),
    Internal(AppError),
}

impl InstallError {
    pub fn status(&self) -> axum::http::StatusCode {
        use axum::http::StatusCode as S;
        match self {
            Self::InvalidRepo => S::BAD_REQUEST,
            Self::ReleaseNotFound => S::NOT_FOUND,
            Self::Busy | Self::ReplacesBuiltin(_) | Self::NotInstalled => S::CONFLICT,
            Self::NoAsset(_)
            | Self::NoDigest
            | Self::ChecksumMismatch
            | Self::Incompatible(_)
            | Self::IdConflict(_) => S::UNPROCESSABLE_ENTITY,
            Self::GithubRateLimited => S::TOO_MANY_REQUESTS,
            Self::GithubError(_) | Self::DownloadFailed(_) => S::BAD_GATEWAY,
            Self::Internal(_) => S::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRepo => "invalid_repo",
            Self::ReleaseNotFound => "release_not_found",
            Self::Busy => "busy",
            Self::ReplacesBuiltin(_) => "replaces_builtin",
            Self::NotInstalled => "not_installed",
            Self::NoAsset(_) => "no_asset",
            Self::NoDigest => "no_digest",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::Incompatible(_) => "incompatible",
            Self::IdConflict(_) => "id_conflict",
            Self::GithubRateLimited => "github_rate_limited",
            Self::GithubError(_) => "github_error",
            Self::DownloadFailed(_) => "download_failed",
            Self::Internal(_) => "internal",
        }
    }
}

/// The text for people: the admin card shows it under the install form.
impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRepo => f.write_str("the repository must be written owner/name"),
            Self::ReleaseNotFound => f.write_str("the repository has no published release"),
            Self::Busy => f.write_str(
                "another install, update or removal is running, or the provider is syncing; try again shortly",
            ),
            Self::ReplacesBuiltin(name) => write!(
                f,
                "this plugin replaces the built-in {name}; settings the new plugin does not declare are deleted"
            ),
            Self::NotInstalled => f.write_str("this provider was not installed from GitHub"),
            Self::NoAsset(name) => write!(
                f,
                "the latest release has no asset named {name} of at most 100 MiB"
            ),
            Self::NoDigest => f.write_str("the release asset has no sha256 digest"),
            Self::ChecksumMismatch => {
                f.write_str("the downloaded file does not match the release's sha256 digest")
            }
            Self::Incompatible(text) | Self::IdConflict(text) => f.write_str(text),
            Self::GithubRateLimited => f.write_str(
                "the GitHub API rate limit is reached; set a GitHub token or try again later",
            ),
            Self::GithubError(text) | Self::DownloadFailed(text) => f.write_str(text),
            Self::Internal(_) => f.write_str("internal error"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// Downloads the latest release of `repo`, checks it and swaps it in
/// (docs/specs/provider-plugins.md, "GitHub installer", steps 1-10).
/// `expect_id` is set by Update: the new binary must report that id.
/// `replace_builtin` is the admin's consent to replace a built-in.
pub async fn install(
    state: &AppState,
    repo: &str,
    expect_id: Option<&str>,
    replace_builtin: bool,
) -> Result<Arc<Entry>, InstallError> {
    let _install = state
        .providers
        .install_lock()
        .try_lock()
        .map_err(|_| InstallError::Busy)?;
    // 1.
    if !valid_repo(repo) {
        return Err(InstallError::InvalidRepo);
    }
    let api = api_url(state.providers.github_api())?;
    let client = client(&api)?;
    // 2.
    let token = github_token(state)
        .await
        .map_err(InstallError::Internal)?
        .map(|(token, _)| token);
    let release = latest_release(&client, &api, repo, token.as_deref()).await?;
    // 3.
    let name = repo.split_once('/').map_or(repo, |(_, name)| name);
    let asset_name = format!("{name}-{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let Some(asset) = release
        .assets
        .iter()
        .find(|a| a.name == asset_name && a.size <= MAX_ASSET_BYTES)
    else {
        return Err(InstallError::NoAsset(asset_name));
    };
    let digest = asset
        .digest
        .as_deref()
        .and_then(sha256_digest)
        .ok_or(InstallError::NoDigest)?;

    let dir = state.providers.dir().to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| {
        InstallError::DownloadFailed(format!("cannot create the providers directory: {e}"))
    })?;
    let tmp_name = format!("{DOWNLOAD_PREFIX}{}", Uuid::now_v7());
    let tmp = dir.join(&tmp_name);
    let job = Job {
        state,
        repo,
        tag: &release.tag_name,
        tmp: &tmp,
        tmp_name: &tmp_name,
        expect_id,
        replace_builtin,
    };
    let result = job.run(&client, &api, asset, &digest).await;
    if result.is_err() {
        remove_file_quietly(&tmp);
    }
    result
}

/// Update: [`install`] from the repo stored in the row, which must keep its
/// id. A row that names a repo also stands for the admin's earlier consent to
/// replace a built-in with the same id.
pub async fn update(state: &AppState, id: &str) -> Result<Arc<Entry>, InstallError> {
    let row = with_repo!(&*state.db, |repo| ProviderRepo::get_provider(&repo, id)
        .await)
    .map_err(InstallError::Internal)?;
    let Some(repo) = row.and_then(|row| row.install_repo) else {
        return Err(InstallError::NotInstalled);
    };
    install(state, &repo, Some(id), true).await
}

/// The outcome of one update check (`POST /api/admin/providers/check-updates`).
#[derive(Debug, Default, Serialize)]
pub struct UpdateCheck {
    /// Rows with `install_repo` whose latest release was read and stored.
    pub checked: usize,
    /// Of those, rows whose `install_tag` is set and differs from the stored
    /// tag: the card's `update_available` rule, read after the writes.
    pub updates: usize,
    /// One entry per row whose read or store failed, in row order.
    pub failed: Vec<CheckFailure>,
    /// Set when nothing could run: the rows could not be listed, the API URL
    /// is invalid, or the token could not be read.
    pub error: Option<CheckFailure>,
}

#[derive(Debug, Serialize)]
pub struct CheckFailure {
    /// The row id; empty in [`UpdateCheck::error`].
    pub id: String,
    /// [`InstallError::code`]; `internal` for a database error.
    pub code: &'static str,
    /// [`InstallError`]'s text, or "internal error". Never holds the token.
    pub message: String,
}

impl CheckFailure {
    fn new(id: &str, e: &InstallError) -> Self {
        Self {
            id: id.to_owned(),
            code: e.code(),
            message: e.to_string(),
        }
    }

    fn internal(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            code: "internal",
            message: "internal error".to_owned(),
        }
    }
}

/// How many release reads one update check runs at a time.
const CHECK_READS: usize = 4;

/// For each row installed from GitHub: reads the latest release and stores
/// its tag. The reads run [`CHECK_READS`] at a time (each has
/// [`API_TIMEOUT`]); one repo's failure is logged and reported, and the
/// others go on. The caller holds [`super::Providers::update_check_lock`].
pub async fn check_updates(state: &AppState) -> UpdateCheck {
    let mut outcome = UpdateCheck::default();
    let rows = match with_repo!(&*state.db, |repo| ProviderRepo::list_providers(&repo).await) {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "providers: update check skipped: database error");
            outcome.error = Some(CheckFailure::internal(""));
            return outcome;
        }
    };
    let installed: Vec<_> = rows
        .into_iter()
        .filter_map(|row| Some((row.id, row.install_repo?, row.install_tag)))
        .collect();
    if installed.is_empty() {
        return outcome;
    }
    let ready = async {
        let api = api_url(state.providers.github_api())?;
        let client = client(&api)?;
        let token = github_token(state)
            .await
            .map_err(InstallError::Internal)?
            .map(|(token, _)| token);
        Ok::<_, InstallError>((api, client, token))
    };
    let (api, client, token) = match ready.await {
        Ok(ready) => ready,
        Err(e) => {
            warn!(code = e.code(), "providers: update check skipped");
            outcome.error = Some(CheckFailure::new("", &e));
            return outcome;
        }
    };
    // The reads run at most CHECK_READS at a time, so many plugins don't trip
    // GitHub's secondary rate limit; the handles are awaited in row order, so
    // the failures come out in that order. A dropped handle detaches its task,
    // which ends within API_TIMEOUT.
    let permits = Arc::new(tokio::sync::Semaphore::new(CHECK_READS));
    let reads: Vec<_> = installed
        .iter()
        .map(|(_, repo, _)| {
            let (client, api, token, repo, permits) = (
                client.clone(),
                api.clone(),
                token.clone(),
                repo.clone(),
                permits.clone(),
            );
            tokio::spawn(async move {
                // The semaphore is never closed, so acquiring cannot fail.
                let _permit = permits.acquire_owned().await;
                latest_release(&client, &api, &repo, token.as_deref()).await
            })
        })
        .collect();
    let mut checked = Vec::new();
    for ((id, repo, installed_tag), read) in installed.into_iter().zip(reads) {
        let release = match read.await {
            Ok(Ok(release)) => release,
            Ok(Err(e)) => {
                warn!(provider = %id, %repo, code = e.code(), "provider update check failed");
                outcome.failed.push(CheckFailure::new(&id, &e));
                continue;
            }
            Err(e) => {
                warn!(provider = %id, error = %e, "provider update check failed: task error");
                outcome.failed.push(CheckFailure::internal(&id));
                continue;
            }
        };
        let tag = release.tag_name;
        if let Err(e) = with_repo!(&*state.db, |r| ProviderRepo::set_latest(
            &r,
            &id,
            &tag,
            Utc::now()
        )
        .await)
        {
            warn!(provider = %id, error = %e, "provider update check not stored: database error");
            outcome.failed.push(CheckFailure::internal(&id));
            continue;
        }
        if installed_tag.as_deref() != Some(tag.as_str()) {
            info!("provider {id}: update available {tag}");
        }
        checked.push(id);
    }
    outcome.checked = checked.len();
    // Counted from a fresh read, so an install that ended meanwhile agrees
    // with the cards.
    match with_repo!(&*state.db, |repo| ProviderRepo::list_providers(&repo).await) {
        Ok(rows) => {
            outcome.updates = rows
                .iter()
                .filter(|row| checked.contains(&row.id))
                .filter(|row| {
                    matches!(
                        (&row.latest_tag, &row.install_tag),
                        (Some(latest), Some(installed)) if latest != installed
                    )
                })
                .count();
        }
        Err(e) => {
            // Without the count the result can't say "all up to date".
            warn!(error = %e, "providers: update count not read: database error");
            outcome.error = Some(CheckFailure::internal(""));
        }
    }
    outcome
}

/// Started from `cmd_serve`: waits 60 s, then checks for updates every
/// `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS`, holding the update-check lock.
pub fn spawn_update_loop(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            {
                let _check = state.providers.update_check_lock().lock().await;
                check_updates(&state).await;
            }
            tokio::time::sleep(state.config.providers_update_check_interval()).await;
        }
    });
}

/// Where the active GitHub token comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    Saved,
    Environment,
}

/// The active GitHub token and its source: the one saved in Server settings
/// (`state.github_token`, a JSON string), else `RPODDER_GITHUB_TOKEN`, else
/// none. Read at each use: there is no cache.
pub async fn github_token(state: &AppState) -> Result<Option<(String, TokenSource)>, AppError> {
    let rows = crate::settings::all_settings(&state.db).await?;
    let saved = rows
        .into_iter()
        .find(|(key, _)| key == GITHUB_TOKEN_KEY)
        .and_then(|(_, json)| serde_json::from_str::<String>(&json).ok());
    Ok(pick_token(saved.as_deref(), &state.config.github_token))
}

/// Saved beats environment, each cleaned first: a value that cannot go in an
/// HTTP header (a token saved before cleaning existed) counts as none.
fn pick_token(saved: Option<&str>, env: &str) -> Option<(String, TokenSource)> {
    let clean = |raw: &str| Some(crate::config::clean_token(raw).0).filter(|t| !t.is_empty());
    saved
        .and_then(clean)
        .map(|token| (token, TokenSource::Saved))
        .or_else(|| clean(env).map(|token| (token, TokenSource::Environment)))
}

/// Steps 4-10 for one download; the caller deletes the temporary file when
/// this fails.
struct Job<'a> {
    state: &'a AppState,
    repo: &'a str,
    tag: &'a str,
    tmp: &'a Path,
    tmp_name: &'a str,
    expect_id: Option<&'a str>,
    replace_builtin: bool,
}

impl Job<'_> {
    async fn run(
        &self,
        client: &Client,
        api: &Url,
        asset: &Asset,
        digest: &str,
    ) -> Result<Arc<Entry>, InstallError> {
        let providers = &self.state.providers;
        // 4, 5.
        let hash = download(client, api, &asset.browser_download_url, self.tmp).await?;
        if hash != digest {
            return Err(InstallError::ChecksumMismatch);
        }
        // 6.
        set_executable(self.tmp)?;
        let id = self.probe().await?;
        // 7.
        let entry = providers.entry(&id).await;
        self.check_conflicts(&id, entry.as_deref()).await?;
        // 8.
        let _guard = match &entry {
            Some(entry) => Some(
                entry
                    .sync_lock
                    .clone()
                    .try_lock_owned()
                    .map_err(|_| InstallError::Busy)?,
            ),
            None => None,
        };
        // 9.
        self.persist(&id).await?;
        // 10.
        if let Some(Origin::External { process, .. }) = entry.as_deref().map(|e| &e.origin) {
            process.shutdown().await;
        }
        let target = providers.dir().join(&id);
        if let Err(e) = std::fs::rename(self.tmp, &target) {
            if entry.is_some() {
                providers.unregister(&id).await;
            }
            return Err(InstallError::DownloadFailed(format!(
                "cannot move the download into place: {e}"
            )));
        }
        match self.start(&id, target).await {
            Ok(entry) => {
                info!(provider = %id, repo = %self.repo, tag = %self.tag, "provider installed");
                Ok(entry)
            }
            Err(e) => {
                providers.unregister(&id).await;
                warn!(provider = %id, code = e.code(), "provider installed but not started");
                Err(e)
            }
        }
    }

    /// Starts the download once in its own state directory and returns the
    /// id it reports.
    async fn probe(&self) -> Result<String, InstallError> {
        let state_dir = self.state.providers.state_dir(self.tmp_name);
        let spawned = ProcessProvider::spawn(
            self.tmp,
            SpawnOptions::new(state_dir.clone(), self.tmp_name),
        )
        .await;
        let id = match spawned {
            Ok(process) => {
                let id = process.describe().id;
                process.shutdown().await;
                Ok(id)
            }
            Err(e) => Err(InstallError::Incompatible(e.to_string())),
        };
        if let Err(e) = std::fs::remove_dir_all(&state_dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            warn!(error = %e, "providers: cannot remove an install's temporary state directory");
        }
        id
    }

    /// Step 7.
    async fn check_conflicts(&self, id: &str, entry: Option<&Entry>) -> Result<(), InstallError> {
        if let Some(expected) = self.expect_id
            && expected != id
        {
            return Err(InstallError::IdConflict(format!(
                "the release provides {id}, not {expected}"
            )));
        }
        let row = with_repo!(&*self.state.db, |repo| ProviderRepo::get_provider(
            &repo, id
        )
        .await)
        .map_err(InstallError::Internal)?;
        let installed_from = row.and_then(|row| row.install_repo);
        let ours = installed_from.as_deref() == Some(self.repo);
        let target = self.state.providers.dir().join(id);
        match entry.map(|e| &e.origin) {
            Some(Origin::External { path, .. }) => {
                match installed_from.as_deref() {
                    Some(other) if other != self.repo => {
                        return Err(InstallError::IdConflict(format!(
                            "id {id} is installed from {other}"
                        )));
                    }
                    Some(_) => {}
                    None => {
                        return Err(InstallError::IdConflict(format!(
                            "a file in the providers directory already provides {id}; remove it first"
                        )));
                    }
                }
                if target.exists() && *path != target && !ours {
                    return Err(name_taken(id));
                }
            }
            Some(Origin::BuiltIn) => {
                if target.exists() && !ours {
                    return Err(name_taken(id));
                }
                if !self.replace_builtin {
                    let name = entry.map(|e| e.describe.name.clone()).unwrap_or_default();
                    return Err(InstallError::ReplacesBuiltin(name));
                }
                warn!(
                    "provider {id}: the plugin from {} replaces the built-in",
                    self.repo
                );
            }
            None => {
                if target.exists() && !ours {
                    return Err(name_taken(id));
                }
            }
        }
        Ok(())
    }

    /// Step 9: the row names this repo before the swap.
    async fn persist(&self, id: &str) -> Result<(), InstallError> {
        let now = Utc::now();
        with_repo!(&*self.state.db, |repo| async {
            ProviderRepo::ensure_provider(&repo, id, now).await?;
            ProviderRepo::set_install(&repo, id, Some(self.repo), Some(self.tag), now).await?;
            ProviderRepo::set_latest(&repo, id, self.tag, now).await
        }
        .await)
        .map_err(InstallError::Internal)
    }

    /// Step 10, after the rename: start the file in place and register it.
    async fn start(&self, id: &str, target: PathBuf) -> Result<Arc<Entry>, InstallError> {
        let providers = &self.state.providers;
        let opts = SpawnOptions::new(providers.state_dir(id), id);
        let process = ProcessProvider::spawn(&target, opts)
            .await
            .map_err(|e| InstallError::Incompatible(e.to_string()))?;
        let process = Arc::new(process);
        let origin = Origin::External {
            path: target,
            process: process.clone(),
        };
        let provider: Arc<dyn Provider> = process.clone();
        match providers.register(&self.state.db, provider, origin).await {
            Ok(entry) => Ok(entry),
            Err(e) => {
                process.shutdown().await;
                Err(match e {
                    RegisterError::Invalid(problem) => InstallError::Incompatible(problem),
                    RegisterError::Db(e) => InstallError::Internal(e),
                    RegisterError::Shadowed => {
                        InstallError::Internal(AppError::Internal("provider shadowed".into()))
                    }
                })
            }
        }
    }
}

fn name_taken(id: &str) -> InstallError {
    InstallError::IdConflict(format!(
        "a file named {id} is already in the providers directory; rename or remove it first"
    ))
}

/// `^[A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100}$`.
fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    (1..=39).contains(&owner.len())
        && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && (1..=100).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `sha256:<64 hex>` as lowercase hex.
fn sha256_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| hex.to_ascii_lowercase())
}

fn api_url(api: &str) -> Result<Url, InstallError> {
    Url::parse(api.trim_end_matches('/')).map_err(|_| {
        InstallError::GithubError("RPODDER_PROVIDERS_GITHUB_API is not a valid URL".to_owned())
    })
}

/// Every URL the installer requests or follows: https, or the API's own
/// scheme, host and port.
fn allowed(url: &Url, api: &Url) -> bool {
    url.scheme() == "https"
        || (url.scheme() == api.scheme()
            && url.host_str() == api.host_str()
            && url.port_or_known_default() == api.port_or_known_default())
}

/// The first download URL must also be on github.com or the API's host.
fn first_url_allowed(url: &Url, api: &Url) -> bool {
    allowed(url, api) && (url.host_str() == Some("github.com") || url.host_str() == api.host_str())
}

/// A plain client (it honours the proxy variables), with a redirect policy
/// that follows at most 5 hops, each passing [`allowed`].
fn client(api: &Url) -> Result<Client, InstallError> {
    let api_for_policy = api.clone();
    let policy = redirect::Policy::custom(move |attempt| {
        // `previous()` includes the first URL, as in reqwest's `Policy::limited`.
        if attempt.previous().len() > MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if !allowed(attempt.url(), &api_for_policy) {
            attempt.error("redirect to a URL that is not allowed")
        } else {
            attempt.follow()
        }
    });
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(policy)
        .user_agent(concat!("rpodder/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| InstallError::Internal(AppError::Internal(e.to_string())))
}

/// Step 2.
async fn latest_release(
    client: &Client,
    api: &Url,
    repo: &str,
    token: Option<&str>,
) -> Result<Release, InstallError> {
    let url = format!(
        "{}/repos/{repo}/releases/latest",
        api.as_str().trim_end_matches('/')
    );
    let mut request = client
        .get(url)
        .timeout(API_TIMEOUT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.map_err(|e| {
        InstallError::GithubError(format!("cannot reach the GitHub API: {}", e.without_url()))
    })?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Err(InstallError::ReleaseNotFound);
    }
    let limited = response
        .headers()
        .get("x-ratelimit-remaining")
        .is_some_and(|v| v.as_bytes() == b"0");
    if (status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS) && limited {
        return Err(InstallError::GithubRateLimited);
    }
    if status == StatusCode::UNAUTHORIZED && token.is_some() {
        return Err(InstallError::GithubError(
            "GitHub refused the token (401 Unauthorized): check the GitHub token in Server \
             settings or RPODDER_GITHUB_TOKEN"
                .to_owned(),
        ));
    }
    if !status.is_success() {
        return Err(InstallError::GithubError(format!(
            "the GitHub API answered {status}"
        )));
    }
    response.json::<Release>().await.map_err(|_| {
        InstallError::GithubError("the GitHub API sent a release that cannot be read".to_owned())
    })
}

/// Step 4: streams `url` into `tmp` and returns its SHA-256 as lowercase hex.
async fn download(
    client: &Client,
    api: &Url,
    url: &str,
    tmp: &Path,
) -> Result<String, InstallError> {
    let failed = InstallError::DownloadFailed;
    let url = Url::parse(url).map_err(|_| failed("the asset URL is not valid".to_owned()))?;
    if !first_url_allowed(&url, api) {
        return Err(failed(
            "the asset URL is not on github.com or the GitHub API's host".to_owned(),
        ));
    }
    let mut response = client
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| failed(format!("download failed: {}", e.without_url())))?;
    if !response.status().is_success() {
        return Err(failed(format!(
            "the download answered {}",
            response.status()
        )));
    }
    let too_large = || failed("the asset is larger than 100 MiB".to_owned());
    if response
        .content_length()
        .is_some_and(|n| n > MAX_ASSET_BYTES)
    {
        return Err(too_large());
    }
    let mut file = tokio::fs::File::create(tmp)
        .await
        .map_err(|e| failed(format!("cannot write the download: {e}")))?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| failed(format!("download failed: {}", e.without_url())))?
    {
        total += chunk.len() as u64;
        if total > MAX_ASSET_BYTES {
            return Err(too_large());
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| failed(format!("cannot write the download: {e}")))?;
    }
    file.flush()
        .await
        .map_err(|e| failed(format!("cannot write the download: {e}")))?;
    drop(file);
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn set_executable(path: &Path) -> Result<(), InstallError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| {
        InstallError::DownloadFailed(format!("cannot make the download executable: {e}"))
    })
}

fn remove_file_quietly(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        warn!(error = %e, "providers: cannot remove an install's temporary file");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_token_prefers_saved_then_environment() {
        let saved = |t: &str| Some((t.to_owned(), TokenSource::Saved));
        let env = |t: &str| Some((t.to_owned(), TokenSource::Environment));
        assert_eq!(pick_token(Some("s"), "e"), saved("s"));
        assert_eq!(pick_token(None, "e"), env("e"));
        assert_eq!(pick_token(Some("  "), " e "), env("e"));
        assert_eq!(pick_token(None, "  "), None);
        assert_eq!(pick_token(Some(" s "), ""), saved("s"));
        // A saved value that cannot go in a header counts as none.
        assert_eq!(pick_token(Some("a b"), "e"), env("e"));
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn allowed_takes_https_and_the_api_origin_only() {
        let api = url("http://127.0.0.1:4321");
        assert!(allowed(
            &url("https://objects.githubusercontent.com/x"),
            &api
        ));
        assert!(allowed(&url("http://127.0.0.1:4321/x"), &api));
        assert!(!allowed(&url("http://other.test/x"), &api));
        assert!(!allowed(&url("http://127.0.0.1:4322/x"), &api));
        assert!(first_url_allowed(&url("http://127.0.0.1:4321/x"), &api));
        assert!(first_url_allowed(&url("https://github.com/o/r/x"), &api));
        assert!(!first_url_allowed(&url("https://other.test/x"), &api));
    }

    #[test]
    fn repo_and_digest_formats() {
        assert!(valid_repo("thekoma/rpodder-provider-ilpost"));
        assert!(valid_repo("a/b.c_d-e"));
        assert!(!valid_repo("no-slash"));
        assert!(!valid_repo("a/b/c"));
        assert!(!valid_repo("a_b/c"));
        assert!(!valid_repo(&format!("{}/x", "a".repeat(40))));
        let hex = "A".repeat(64);
        assert_eq!(
            sha256_digest(&format!("sha256:{hex}")),
            Some("a".repeat(64))
        );
        assert_eq!(sha256_digest("sha256:abc"), None);
        assert_eq!(sha256_digest(&format!("sha512:{hex}")), None);
    }
}
