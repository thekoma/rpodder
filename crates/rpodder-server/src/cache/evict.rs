//! Eviction (docs/specs/episode-cache.md, "Eviction"): expiry, the size cap,
//! low disk space with an admin warning, and old failed rows.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use tokio::time::sleep;
use tracing::{debug, warn};

use rpodder_core::repo::{EpisodeCacheRepo, InstanceSettingsRepo};
use rpodder_core::types::CacheEntry;

use super::{EpisodeCache, WARNING_KEY};
use crate::settings::CacheLimits;

/// A pass runs this often, and when woken after a ready entry.
const EVICT_EVERY: Duration = Duration::from_secs(15 * 60);
/// An entry used this recently is never deleted for space (the player
/// touches its entry every 5 minutes).
const RECENT_USE_MINUTES: i64 = 10;
/// Entries considered for space per pass.
const SPACE_BATCH: i64 = 100;
/// shortcut: low-space eviction deletes at most 20 entries per pass.
const LOW_SPACE_MAX_DELETIONS: u32 = 20;
/// Failed rows (they have no object) are removed after a day.
const FAILED_ROWS_DAYS: i64 = 1;

pub(super) async fn run_loop(cache: Arc<EpisodeCache>) {
    loop {
        tokio::select! {
            _ = sleep(EVICT_EVERY) => {}
            _ = cache.evict_wake.notified() => {}
        }
        cache.run_eviction(Utc::now()).await;
    }
}

/// What the space step deleted.
#[derive(Default)]
struct SpacePass {
    deleted: u64,
    freed_bytes: i64,
    /// The condition behind the first deletion.
    reason: Option<&'static str>,
}

impl EpisodeCache {
    /// One pass (one at a time): expire, free space, warn, clean failed rows.
    pub(crate) async fn run_eviction(&self, now: DateTime<Utc>) {
        let _pass = self.evict_lock.lock().await;
        let limits = self.settings.cache();
        self.expire(now - chrono::Duration::days(limits.retention_days))
            .await;
        let space = self.free_space(now, limits).await;
        if space.deleted > 0 {
            self.leave_warning(now, &space, limits).await;
        }
        let before = now - chrono::Duration::days(FAILED_ROWS_DAYS);
        let cleaned = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::delete_failed_entries(&repo, before).await
        });
        if let Err(e) = cleaned {
            warn!(error = %e, "cache: cannot delete failed entries");
        }
    }

    /// Entries unused past retention, and rows whose episode was deleted.
    async fn expire(&self, before: DateTime<Utc>) {
        let rows = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entries_to_expire(&repo, before).await
        });
        match rows {
            Ok(rows) => {
                for entry in rows {
                    self.delete_entry(&entry).await;
                }
            }
            Err(e) => warn!(error = %e, "cache: cannot list expired entries"),
        }
    }

    /// Delete least recently used entries while the total is above
    /// `max_bytes`, or (disk) free space is below `low_space_bytes`, at most
    /// 20 for low space. Entries used in the last 10 minutes stay.
    async fn free_space(&self, now: DateTime<Utc>, limits: CacheLimits) -> SpacePass {
        let mut pass = SpacePass::default();
        let usage = with_repo!(&*self.db, |repo| EpisodeCacheRepo::cache_usage(&repo).await);
        let mut total = match usage {
            Ok(usage) => usage.bytes,
            Err(e) => {
                warn!(error = %e, "cache: cannot read the cache size");
                return pass;
            }
        };
        let used_before = now - chrono::Duration::minutes(RECENT_USE_MINUTES);
        let candidates = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::evictable_entries(&repo, used_before, SPACE_BATCH).await
        });
        let candidates = match candidates {
            Ok(rows) => rows,
            Err(e) => {
                warn!(error = %e, "cache: cannot list evictable entries");
                return pass;
            }
        };
        let mut low_deleted = 0u32;
        for entry in candidates {
            let over = total > limits.max_bytes;
            let low = low_deleted < LOW_SPACE_MAX_DELETIONS && self.space_is_low(limits);
            if !over && !low {
                break;
            }
            if !self.delete_entry(&entry).await {
                continue;
            }
            total = total.saturating_sub(entry.bytes);
            pass.deleted += 1;
            pass.freed_bytes = pass.freed_bytes.saturating_add(entry.bytes);
            pass.reason
                .get_or_insert(if over { "max_gb" } else { "low_space" });
            if !over {
                low_deleted += 1;
            }
        }
        pass
    }

    /// Disk only: free space below the threshold (0 = off).
    fn space_is_low(&self, limits: CacheLimits) -> bool {
        let threshold = u64::try_from(limits.low_space_bytes).unwrap_or(0);
        threshold > 0 && self.store.free_bytes().is_some_and(|free| free < threshold)
    }

    async fn leave_warning(&self, now: DateTime<Utc>, pass: &SpacePass, limits: CacheLimits) {
        let still_low = self.space_is_low(limits);
        let reason = pass.reason.unwrap_or("max_gb");
        let warning = serde_json::json!({
            "at": now.to_rfc3339_opts(SecondsFormat::Secs, true),
            "deleted": pass.deleted,
            "freed_bytes": pass.freed_bytes,
            "reason": reason,
            "still_low": still_low,
        });
        warn!(
            deleted = pass.deleted,
            freed_bytes = pass.freed_bytes,
            reason,
            still_low,
            "cache: entries deleted for space"
        );
        let sets = [(WARNING_KEY.to_string(), warning.to_string())];
        let written = with_repo!(&*self.db, |repo| {
            InstanceSettingsRepo::apply_settings(&repo, &sets, &[], None, now).await
        });
        if let Err(e) = written {
            warn!(error = %e, "cache: cannot record the eviction warning");
        }
    }

    /// The object first, then the row. A failed object delete keeps the row
    /// for the next pass. True when both went.
    async fn delete_entry(&self, entry: &CacheEntry) -> bool {
        let entry_id = entry.id;
        if let Err(e) = self.store.delete(&entry.storage_key).await {
            warn!(%entry_id, error = format!("{e:#}"), "cache: cannot delete the object");
            return false;
        }
        let deleted = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::delete_entry(&repo, entry_id, &entry.storage_key).await
        });
        match deleted {
            Ok(()) => {
                debug!(%entry_id, bytes = entry.bytes, "cache: entry deleted");
                true
            }
            Err(e) => {
                warn!(%entry_id, error = %e, "cache: cannot delete the entry");
                false
            }
        }
    }
}
