//! Episode audio a plugin writes to a file (docs/specs/provider-media.md,
//! "Plugin media"). The episode cache calls [`fetch`] for an entry whose
//! primary URL is an own media URL; the file it writes is the cache's own
//! temporary download file.
//!
//! Logs carry provider ids and error kinds, never URLs, settings or the
//! plugin's error text.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tracing::debug;

use rpodder_core::own_feeds::parse_own_media;
use rpodder_core::repo::ProviderRepo;
use rpodder_db::Db;
use rpodder_provider_sdk::{Media, MediaRequest, ProviderError};

use super::Providers;
use super::plugin_call::call_provider;
use super::sync::{load_config, record_health};
use crate::cache::{DOWNLOAD_TIMEOUT, mime};

/// How often the size of the file being written is checked.
const SIZE_POLL: Duration = Duration::from_secs(2);

/// What the cache holds to reach the plugins without `AppState`.
#[derive(Clone)]
pub struct PluginMediaHandle {
    pub(crate) providers: Arc<Providers>,
    pub(crate) db: Arc<Db>,
}

impl PluginMediaHandle {
    pub fn new(providers: Arc<Providers>, db: Arc<Db>) -> Self {
        Self { providers, db }
    }
}

/// Parsed from an own media URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginEpisode {
    pub provider: String,
    pub podcast: String,
    pub episode: String,
}

impl PluginEpisode {
    /// None unless `url` is an own media URL under the instance's base.
    pub fn parse(url: &str) -> Option<Self> {
        let (provider, podcast, episode) = parse_own_media(url)?;
        Some(Self {
            provider,
            podcast,
            episode,
        })
    }
}

/// A file the plugin wrote.
#[derive(Debug, PartialEq, Eq)]
pub struct FetchedFile {
    /// One of the audio types of `cache::mime`.
    pub mime: &'static str,
    pub bytes: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MediaFailure {
    /// No such plugin, disabled, cookies refused, no media support, or
    /// required settings missing.
    Unavailable,
    TooLarge,
    /// The plugin's file is not audio.
    NotAudio,
    Failed,
}

/// Asks the plugin to write `target`'s audio to `dest`, at most `max_bytes`.
/// `dest` is removed on every failure.
pub async fn fetch(
    handle: &PluginMediaHandle,
    target: &PluginEpisode,
    dest: &Path,
    max_bytes: u64,
    max_rate: Option<u64>,
    progress: &(dyn Fn(u64) + Sync),
) -> Result<FetchedFile, MediaFailure> {
    let fetched = fetch_inner(handle, target, dest, max_bytes, max_rate, progress).await;
    if fetched.is_err() {
        let _ = tokio::fs::remove_file(dest).await;
    }
    fetched
}

async fn fetch_inner(
    handle: &PluginMediaHandle,
    target: &PluginEpisode,
    dest: &Path,
    max_bytes: u64,
    max_rate: Option<u64>,
    progress: &(dyn Fn(u64) + Sync),
) -> Result<FetchedFile, MediaFailure> {
    let id = target.provider.as_str();
    // 1. The plugin can answer.
    let entry = handle
        .providers
        .entry(id)
        .await
        .ok_or(MediaFailure::Unavailable)?;
    if !entry.describe.media {
        return Err(MediaFailure::Unavailable);
    }
    let row = with_repo!(&*handle.db, |repo| ProviderRepo::get_provider(&repo, id)
        .await)
    .map_err(|e| {
        debug!(provider = %id, error = %e, "plugin media: cannot read the provider");
        MediaFailure::Failed
    })?
    .ok_or(MediaFailure::Unavailable)?;
    if !row.enabled || row.health.as_deref() == Some("auth") {
        return Err(MediaFailure::Unavailable);
    }
    let (rev, config) = load_config(&handle.db, &entry)
        .await
        .map_err(|_| MediaFailure::Failed)?;
    let config = config.map_err(|_| MediaFailure::Unavailable)?;

    // 2. The call, on its own process. Dropping the future kills it.
    let request = MediaRequest {
        podcast: target.podcast.clone(),
        episode: target.episode.clone(),
        dest: dest.to_path_buf(),
        max_bytes: Some(max_bytes),
        max_rate,
    };
    let call = async {
        let p = call_provider(&handle.providers, &entry, DOWNLOAD_TIMEOUT).await?;
        p.get().media(&config, &request).await
    };
    let call = tokio::time::timeout(DOWNLOAD_TIMEOUT, call);
    tokio::pin!(call);

    // 3. Progress, and a stop when the file outgrows `max_bytes`.
    let mut poll = tokio::time::interval(SIZE_POLL);
    poll.tick().await;
    let answer = loop {
        tokio::select! {
            answer = &mut call => break answer.unwrap_or(Err(ProviderError::Timeout)),
            _ = poll.tick() => {
                if let Ok(meta) = tokio::fs::metadata(dest).await {
                    progress(meta.len());
                    if meta.len() > max_bytes {
                        debug!(provider = %id, "plugin media: the file outgrew the limit");
                        return Err(MediaFailure::TooLarge);
                    }
                }
            }
        }
    };

    // 4. The answer.
    match answer {
        Ok(Media::File { mime: given, size }) => {
            let mime = mime::safe_mime(Some(&given), "");
            if !mime.starts_with("audio/") {
                return Err(MediaFailure::NotAudio);
            }
            if size > max_bytes {
                return Err(MediaFailure::TooLarge);
            }
            match tokio::fs::metadata(dest).await {
                Ok(meta) if meta.len() == size => {
                    progress(size);
                    Ok(FetchedFile { mime, bytes: size })
                }
                _ => {
                    debug!(provider = %id, "plugin media: the file does not match its size");
                    Err(MediaFailure::Failed)
                }
            }
        }
        Ok(Media::Url { .. }) => {
            debug!(provider = %id, "plugin media: url_answer");
            Err(MediaFailure::Failed)
        }
        Err(ProviderError::Unsupported) => Err(MediaFailure::Unavailable),
        Err(
            e @ (ProviderError::Auth(_) | ProviderError::Blocked(_) | ProviderError::Limited(_)),
        ) => {
            record_health(&handle.db, id, Some(rev), &e).await;
            Err(MediaFailure::Unavailable)
        }
        // shortcut: matches the ytdlp plugin's text; a ProviderError kind in
        // the SDK when a second media plugin appears.
        Err(ProviderError::BadRequest(text)) if text.contains("too large") => {
            Err(MediaFailure::TooLarge)
        }
        Err(e) => {
            debug!(provider = %id, kind = e.kind(), "plugin media: the call failed");
            Err(MediaFailure::Failed)
        }
    }
}
