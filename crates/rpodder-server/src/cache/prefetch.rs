//! Prefetch (docs/specs/provider-media.md, "Prefetch"): episodes only a
//! plugin can fetch take minutes to download, so the newest few of every
//! followed plugin podcast are downloaded ahead, one at a time, while the
//! cache is otherwise idle.
//!
//! A pass claims at most one episode, with no requester and at most one
//! such download in progress, and the normal download queue does the rest.
//! It is woken after a plugin download that ended ready, after a provider
//! sync that stored episodes of a followed media podcast, and every 30 min.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tracing::warn;
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{AnalysisRepo, EpisodeCacheRepo, EpisodeRepo, ProviderRepo};

use super::{Claim, EpisodeCache, lock};
use crate::providers::media::{PluginEpisode, PluginMediaHandle};

/// shortcut: a pass runs at least every 30 minutes.
const PREFETCH_EVERY: Duration = Duration::from_secs(30 * 60);
/// A prefetch has at most this many downloads `preparing`.
const PREFETCH_PREPARING: i64 = 1;
/// Health values that pause the prefetch of a provider.
const PAUSED: [&str; 3] = ["auth", "blocked", "limited"];

pub(super) async fn run_loop(cache: Arc<EpisodeCache>) {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(PREFETCH_EVERY) => {}
            _ = cache.prefetch_wake.notified() => {}
        }
        cache.prefetch_one().await;
    }
}

impl EpisodeCache {
    /// Wakes the prefetch: a provider sync stored episodes of a followed
    /// media podcast.
    pub fn wake_prefetch(&self) {
        self.prefetch_wake.notify_one();
    }

    /// One pass. Returns the episode it claimed, if any.
    pub(crate) async fn prefetch_one(self: &Arc<Self>) -> Option<Uuid> {
        match self.try_prefetch().await {
            Ok(claimed) => claimed,
            Err(e) => {
                warn!(error = %e, "cache: prefetch pass skipped");
                None
            }
        }
    }

    async fn try_prefetch(self: &Arc<Self>) -> Result<Option<Uuid>, AppError> {
        let Some(plugins) = &self.plugins else {
            return Ok(None);
        };
        if !self.prefetch_allowed().await? {
            return Ok(None);
        }
        let n = self.settings.cache().prefetch_episodes;
        for (episode_id, primary) in self.prefetch_candidates(plugins, n).await? {
            let entry = with_repo!(&*self.db, |repo| {
                EpisodeCacheRepo::entry_for_episode(&repo, episode_id).await
            })?;
            if entry.is_some() {
                continue;
            }
            let claim = self
                .claim(None, episode_id, &primary, PREFETCH_PREPARING)
                .await?;
            // The prefetch's one slot taken, or a full queue: the next
            // pass tries again.
            return Ok(match claim {
                Claim::LimitReached | Claim::QueueFull => None,
                _ => Some(episode_id),
            });
        }
        Ok(None)
    }

    /// Step 1: the cache switch, the setting, an idle download queue, the
    /// daily cap, and room for one more full-size episode.
    async fn prefetch_allowed(&self) -> Result<bool, AppError> {
        let limits = self.settings.cache();
        let analysis = self.settings.analysis();
        // Switched off: no claim, so no `failed: off` row that would hold
        // the episode back for a day once the switch is on again. A prefetch
        // never queues ahead of a listener: it starts only when no download
        // is queued or running.
        if !limits.enabled || limits.prefetch_episodes == 0 || !lock(&self.active).is_empty() {
            return Ok(false);
        }
        if let Some(cap) = analysis.daily_cap_bytes {
            let today = Utc::now().date_naive();
            let used = with_repo!(&*self.db, |repo| AnalysisRepo::usage_for(&repo, today)
                .await)?;
            if used >= cap {
                return Ok(false);
            }
        }
        let episode = i64::try_from(analysis.max_episode_bytes).unwrap_or(i64::MAX);
        if self.usage().await?.bytes.saturating_add(episode) > limits.max_bytes {
            return Ok(false);
        }
        if let Some(free) = self.store.free_bytes()
            && limits.low_space_bytes > 0
            && i64::try_from(free).unwrap_or(i64::MAX)
                < limits.low_space_bytes.saturating_add(episode)
        {
            return Ok(false);
        }
        Ok(true)
    }

    /// Step 2: (episode, primary URL) of the newest `n` episodes of every
    /// followed podcast of a media plugin that is enabled and not paused,
    /// own media URLs only. By rank: every podcast's newest episode first,
    /// then every podcast's second newest, and so on; podcasts with more
    /// subscribers first.
    async fn prefetch_candidates(
        &self,
        plugins: &PluginMediaHandle,
        n: u32,
    ) -> Result<Vec<(Uuid, String)>, AppError> {
        let db = &*self.db;
        let mut podcasts = Vec::new();
        for entry in plugins.providers.entries().await {
            if !entry.describe.media {
                continue;
            }
            let id = entry.describe.id.as_str();
            let Some(row) = with_repo!(db, |repo| ProviderRepo::get_provider(&repo, id).await)?
            else {
                continue;
            };
            if !row.enabled || row.health.as_deref().is_some_and(|h| PAUSED.contains(&h)) {
                continue;
            }
            let rows = with_repo!(db, |repo| ProviderRepo::provider_podcasts(&repo, id).await)?;
            podcasts.extend(
                rows.into_iter()
                    .filter(|r| r.subscribers > 0)
                    .map(|r| (r.subscribers, r.podcast_id)),
            );
        }
        podcasts.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));

        let mut lists = Vec::with_capacity(podcasts.len());
        for (_, podcast_id) in &podcasts {
            let episodes = with_repo!(db, |repo| EpisodeRepo::list_for_podcast(
                &repo,
                *podcast_id,
                i64::from(n),
                0
            )
            .await)?;
            lists.push(episodes.into_iter().map(|e| e.id).collect::<Vec<_>>());
        }
        let ids: Vec<Uuid> = lists.iter().flatten().copied().collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut primary = with_repo!(db, |repo| EpisodeRepo::primary_urls(&repo, &ids).await)?;
        let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
        let mut ranked = Vec::new();
        for rank in 0..longest {
            for list in &lists {
                let Some(id) = list.get(rank) else {
                    continue;
                };
                if let Some(url) = primary.remove(id)
                    && PluginEpisode::parse(&url).is_some()
                {
                    ranked.push((*id, url));
                }
            }
        }
        Ok(ranked)
    }
}
