//! A URL a user pastes in Add feed, turned into a provider podcast by the
//! plugin that claims its host (docs/specs/provider-media.md, "Resolve").
//! The podcast is shared like every provider podcast; the web client then
//! subscribes to its own feed URL with the existing call.
//!
//! Logs carry provider ids, external ids and error kinds, never the pasted
//! URL (it may hold a token) or the plugin's error text.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tracing::{info, warn};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{PodcastRepo, ProviderRepo};
use rpodder_core::types::ProviderPodcastRow;
use rpodder_provider_sdk::{ProviderError, ProviderPodcast};

use super::Entry;
use super::plugin_call::call_provider;
use super::sync::{
    MAX_PODCASTS_PER_PROVIDER, Run, load_config, record_health, store_podcast,
    store_podcast_episodes, valid_plugin_id, wake_prefetch,
};
use crate::analysis::limiter::RollingLimit;
use crate::state::AppState;

/// Longest URL accepted.
pub const URL_MAX: usize = 2048;
/// shortcut: one resolve call gets 30 s, the spawn and describe included.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(30);
/// shortcut: the first episode read waits this long for the sync lock.
const LOCK_WAIT: Duration = Duration::from_secs(600);
/// How long the request waits for the first episode read.
#[cfg(not(test))]
pub const FIRST_READ_WAIT: Duration = Duration::from_secs(20);
#[cfg(test)]
pub const FIRST_READ_WAIT: Duration = Duration::from_secs(1);

/// shortcut: 20 resolves per user per rolling hour.
static RESOLVES: RollingLimit = RollingLimit::new(20, Duration::from_secs(3600));

/// A resolved and stored podcast, and the route's 200 body.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Resolved {
    /// The canonical own feed URL; the web client subscribes to it.
    pub feed_url: String,
    pub title: String,
    /// The plugin's display name.
    pub provider: String,
    /// The podcast's episodes are already stored.
    pub episodes_ready: bool,
}

/// Why a resolve failed, one per error code of the route.
#[derive(Debug, PartialEq, Eq)]
pub enum ResolveFailure {
    /// Not a URL, or no plugin the user can read claims its host.
    NoProvider,
    /// No feed base, or every plugin that could answer failed.
    Unavailable,
    /// Every candidate fetches its audio itself and the cache is off.
    CacheOff,
    RateLimited,
    /// A plugin said the URL is not one it can add.
    NotResolvable,
    /// The plugin already holds the maximum number of podcasts.
    Full,
    Internal,
}

/// What `store_resolved` stored.
#[derive(Debug)]
pub(crate) struct StoredResolved {
    pub row: ProviderPodcastRow,
    pub feed_url: String,
    pub title: String,
}

#[derive(Debug)]
pub(crate) enum ResolveError {
    Full,
    Db(AppError),
}

impl From<AppError> for ResolveError {
    fn from(e: AppError) -> Self {
        Self::Db(e)
    }
}

/// The URL as a plugin gets it, and its host: http(s) with a host, at most
/// `URL_MAX` chars; userinfo and fragment stripped, a trailing dot removed
/// from the host (the url crate lowercases it).
pub fn normalise(raw: &str) -> Option<(String, String)> {
    let raw = raw.trim();
    if raw.chars().count() > URL_MAX {
        return None;
    }
    let mut url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.').to_string();
    if host.is_empty() {
        return None;
    }
    url.set_host(Some(&host)).ok()?;
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_fragment(None);
    Some((url.to_string(), host))
}

/// The steps of docs/specs/provider-media.md, "Resolve".
pub async fn resolve(
    state: &AppState,
    user_id: Uuid,
    raw_url: &str,
) -> Result<Resolved, ResolveFailure> {
    // 1-3.
    let (url, host) = normalise(raw_url).ok_or(ResolveFailure::NoProvider)?;
    if state.feed_base.is_none() {
        return Err(ResolveFailure::Unavailable);
    }

    // 4. Candidates: plugins the user can read that claim the host, in id
    // order (the registry is sorted by id).
    let db = &*state.db;
    let mut candidates = Vec::new();
    let mut unavailable = false;
    for entry in state.providers.entries().await {
        if !entry.describe.sources.contains(&host) {
            continue;
        }
        let id = entry.describe.id.as_str();
        let allowed = with_repo!(db, |repo| ProviderRepo::user_can_access(&repo, id, user_id)
            .await)
        .map_err(internal)?;
        if !allowed {
            continue;
        }
        let row =
            with_repo!(db, |repo| ProviderRepo::get_provider(&repo, id).await).map_err(internal)?;
        // Waiting for new credentials: "unavailable", not the RSS fallback.
        if row.is_some_and(|r| r.health.as_deref() == Some("auth")) {
            unavailable = true;
            continue;
        }
        candidates.push(entry);
    }
    if candidates.is_empty() {
        return Err(if unavailable {
            ResolveFailure::Unavailable
        } else {
            ResolveFailure::NoProvider
        });
    }
    let cache_on = state.cache_on().is_some();
    if !cache_on && candidates.iter().all(|e| e.describe.media) {
        return Err(ResolveFailure::CacheOff);
    }

    // 5.
    if !RESOLVES.try_take(user_id, std::time::Instant::now()) {
        return Err(ResolveFailure::RateLimited);
    }

    // 6.
    let mut not_resolvable = false;
    for entry in candidates {
        if entry.describe.media && !cache_on {
            continue;
        }
        match ask(state, &entry, &url).await {
            Asked::Podcast(podcast) => return finish(state, entry, podcast).await,
            Asked::NotMine => {}
            Asked::NotResolvable => not_resolvable = true,
            Asked::Unavailable => {}
        }
    }
    // 10.
    Err(if not_resolvable {
        ResolveFailure::NotResolvable
    } else {
        ResolveFailure::Unavailable
    })
}

enum Asked {
    Podcast(ProviderPodcast),
    /// `Unsupported`: the plugin does not resolve.
    NotMine,
    NotResolvable,
    Unavailable,
}

/// One candidate's answer, within one 30 s timeout.
async fn ask(state: &AppState, entry: &Arc<Entry>, url: &str) -> Asked {
    let id = entry.describe.id.as_str();
    let (rev, config) = match load_config(&state.db, entry).await {
        Ok((rev, Ok(config))) => (rev, config),
        Ok((_, Err(_))) => return Asked::Unavailable,
        Err(e) => {
            warn!(provider = %id, error = ?e, "resolve: provider settings not read");
            return Asked::Unavailable;
        }
    };
    let call = async {
        let p = call_provider(&state.providers, entry, RESOLVE_TIMEOUT).await?;
        p.get().resolve(&config, url).await
    };
    let answer = tokio::time::timeout(RESOLVE_TIMEOUT, call)
        .await
        .unwrap_or(Err(ProviderError::Timeout));
    match answer {
        Ok(podcast) if valid_plugin_id(&podcast.id) => Asked::Podcast(podcast),
        Ok(podcast) => {
            warn!(provider = %id, id_len = podcast.id.chars().count(), "resolve: the plugin answered an invalid id");
            Asked::Unavailable
        }
        Err(ProviderError::Unsupported) => Asked::NotMine,
        Err(ProviderError::BadRequest(_)) => Asked::NotResolvable,
        Err(
            e @ (ProviderError::Auth(_) | ProviderError::Blocked(_) | ProviderError::Limited(_)),
        ) => {
            record_health(&state.db, id, Some(rev), &e).await;
            info!(provider = %id, kind = e.kind(), "resolve: the plugin was refused");
            Asked::Unavailable
        }
        Err(e) => {
            info!(provider = %id, kind = e.kind(), "resolve: the plugin call failed");
            Asked::Unavailable
        }
    }
}

/// Steps 7-9: store the winner, then wait briefly for its first read.
async fn finish(
    state: &AppState,
    entry: Arc<Entry>,
    podcast: ProviderPodcast,
) -> Result<Resolved, ResolveFailure> {
    let stored = match store_resolved(state, &entry, podcast, MAX_PODCASTS_PER_PROVIDER).await {
        Ok(stored) => stored,
        Err(ResolveError::Full) => return Err(ResolveFailure::Full),
        Err(ResolveError::Db(e)) => return Err(internal(e)),
    };
    let episodes_ready = if stored.row.last_synced_at.is_some() {
        true
    } else {
        let mut handle = tokio::spawn(first_read(
            state.clone(),
            entry.clone(),
            stored.row.external_id.clone(),
        ));
        // On a timeout the task keeps running; the handle is dropped.
        matches!(
            tokio::time::timeout(FIRST_READ_WAIT, &mut handle).await,
            Ok(Ok(true))
        )
    };
    Ok(Resolved {
        feed_url: stored.feed_url,
        title: stored.title,
        provider: entry.describe.name.clone(),
        episodes_ready,
    })
}

fn internal(e: AppError) -> ResolveFailure {
    tracing::error!(error = %e, "resolve: database error");
    ResolveFailure::Internal
}

/// Stores a resolved podcast and maps it as resolved. Idempotent for an
/// external id already mapped; refused at `cap` rows otherwise. Two
/// resolves at the same moment near the cap can both pass the count, so a
/// provider can end one row over it.
pub(crate) async fn store_resolved(
    state: &AppState,
    entry: &Entry,
    podcast: ProviderPodcast,
    cap: usize,
) -> Result<StoredResolved, ResolveError> {
    let db = &*state.db;
    let provider = entry.describe.id.as_str();
    let feed_base = state
        .feed_base
        .as_ref()
        .ok_or_else(|| AppError::Internal("no feed base".into()))?;
    let rows = with_repo!(db, |repo| ProviderRepo::provider_podcasts(&repo, provider)
        .await)?;
    let mapped = rows.iter().any(|r| r.external_id == podcast.id);
    if !mapped && rows.len() >= cap {
        warn!(provider = %provider, "resolve refused: the provider holds the maximum number of podcasts");
        return Err(ResolveError::Full);
    }
    let stored = store_podcast(state, feed_base, provider, &podcast, Utc::now()).await?;
    with_repo!(db, |repo| ProviderRepo::map_podcast(
        &repo,
        provider,
        &podcast.id,
        stored.id,
        true
    )
    .await)?;
    let row = with_repo!(db, |repo| ProviderRepo::provider_podcasts(&repo, provider)
        .await)?
    .into_iter()
    .find(|r| r.external_id == podcast.id)
    .ok_or_else(|| AppError::Internal("the resolved podcast is not mapped".into()))?;
    Ok(StoredResolved {
        row,
        feed_url: feed_base.feed_url(provider, &podcast.id),
        title: stored.title,
    })
}

/// The first episode read of a resolved podcast, on the plugin's main
/// process under its sync lock. True when the episodes were stored (by this
/// read, or by a sync meanwhile). A failure leaves the row unsynced, so it is
/// due at the first sync cycle after someone subscribes.
pub(crate) async fn first_read(state: AppState, entry: Arc<Entry>, external_id: String) -> bool {
    let id = entry.describe.id.clone();
    // 1. No sync runs while this read does.
    let Ok(_guard) = tokio::time::timeout(LOCK_WAIT, entry.sync_lock.clone().lock_owned()).await
    else {
        info!(provider = %id, %external_id, "resolve: first read gave up waiting for the sync");
        return false;
    };
    let db = &*state.db;
    // 2. A sync may have read it meanwhile.
    let row = match with_repo!(db, |repo| ProviderRepo::provider_podcasts(&repo, &id).await) {
        Ok(rows) => rows.into_iter().find(|r| r.external_id == external_id),
        Err(e) => {
            warn!(provider = %id, error = %e, "resolve: first read: database error");
            return false;
        }
    };
    let Some(row) = row else {
        return false;
    };
    if row.last_synced_at.is_some() {
        return true;
    }
    // 3.
    let (rev, config) = match load_config(db, &entry).await {
        Ok((rev, Ok(config))) => (rev, config),
        _ => {
            info!(provider = %id, "resolve: first read skipped: settings missing or unreadable");
            return false;
        }
    };
    let episodes = match entry.provider.episodes(&config, &external_id, None).await {
        Ok(episodes) => episodes,
        Err(e) => {
            if matches!(
                e,
                ProviderError::Auth(_) | ProviderError::Blocked(_) | ProviderError::Limited(_)
            ) {
                record_health(db, &id, Some(rev), &e).await;
            }
            info!(provider = %id, %external_id, kind = e.kind(), "resolve: first read failed");
            return false;
        }
    };
    // 4.
    let podcast = match with_repo!(db, |repo| PodcastRepo::find_by_id(&repo, row.podcast_id)
        .await)
    {
        Ok(Some(podcast)) => podcast,
        Ok(None) => return false,
        Err(e) => {
            warn!(provider = %id, error = %e, "resolve: first read: database error");
            return false;
        }
    };
    let media = entry.describe.media && state.cache_on().is_some();
    let mut run = Run::default();
    let now = Utc::now();
    store_podcast_episodes(&state, &id, &row, podcast, episodes, media, now, &mut run).await;
    if let Some(error) = &run.first_error {
        info!(provider = %id, %external_id, error = %error, "resolve: first read incomplete");
        return false;
    }
    wake_prefetch(&state, media);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise_strips_userinfo_fragment_and_trailing_dot() {
        assert_eq!(
            normalise(" https://user:pw@WWW.YouTube.com./@chan?x=1#frag "),
            Some((
                "https://www.youtube.com/@chan?x=1".to_string(),
                "www.youtube.com".to_string()
            ))
        );
        assert_eq!(normalise("ftp://example.com/x"), None);
        assert_eq!(normalise("not a url"), None);
        assert_eq!(normalise("mailto:a@b.c"), None);
        assert_eq!(
            normalise(&format!("https://a.b/{}", "x".repeat(URL_MAX))),
            None
        );
    }
}
