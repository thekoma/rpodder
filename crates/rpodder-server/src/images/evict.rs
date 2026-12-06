//! Hourly eviction of the image cache (docs/specs/image-cache.md,
//! "Eviction"): expiry by `retention_days`, then the size cap, least
//! recently used first. Every replica may run it; deleting a missing object
//! or row is not an error.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rpodder_core::repo::ImageRepo;
use rpodder_core::types::ImageSource;
use tracing::{info, warn};

use super::{ImageCache, LARGE, SMALL, with_repo};
use crate::cache::store::image_key;

const FIRST_PASS: Duration = Duration::from_secs(10 * 60);
const EVERY: Duration = Duration::from_secs(60 * 60);
const BATCH: i64 = 100;

impl ImageCache {
    /// One pass, with the limits of `LiveSettings::images()`. It stops at the
    /// first failed deletion (logged); the next pass retries.
    pub(crate) async fn run_eviction(&self, now: DateTime<Utc>) {
        let limits = self.settings.images();
        let before = now - chrono::Duration::days(i64::from(limits.retention_days));
        let mut expired = 0usize;
        loop {
            let rows = match with_repo!(&*self.db, |repo| ImageRepo::images_to_expire(
                &repo, before, BATCH
            )
            .await)
            {
                Ok(rows) => rows,
                Err(e) => {
                    warn!(error = %e, "image eviction: expiry query failed");
                    return;
                }
            };
            let full = rows.len() as i64 == BATCH;
            for row in &rows {
                if !self.remove(row).await {
                    return;
                }
                expired += 1;
            }
            if !full {
                break;
            }
        }

        let mut bytes = match super::usage(&self.db).await {
            Ok(usage) => usage.bytes,
            Err(e) => {
                warn!(error = %e, "image eviction: usage query failed");
                return;
            }
        };
        let cap = i64::try_from(limits.max_bytes).unwrap_or(i64::MAX);
        let mut evicted = 0usize;
        while bytes > cap {
            let rows = match with_repo!(&*self.db, |repo| ImageRepo::evictable_images(&repo, BATCH)
                .await)
            {
                Ok(rows) => rows,
                Err(e) => {
                    warn!(error = %e, "image eviction: size query failed");
                    return;
                }
            };
            if rows.is_empty() {
                break;
            }
            for row in &rows {
                if bytes <= cap {
                    break;
                }
                if !self.remove(row).await {
                    return;
                }
                bytes -= row.bytes;
                evicted += 1;
            }
        }
        if expired + evicted > 0 {
            info!(expired, evicted, "image eviction pass");
        }
    }

    /// Both objects (when the row has files), then the row. False when a
    /// deletion failed.
    async fn remove(&self, row: &ImageSource) -> bool {
        let hash = &row.source_hash;
        if let Some(ext) = &row.ext {
            for width in [SMALL, LARGE] {
                if let Err(e) = self.store.delete(&image_key(hash, width, ext)).await {
                    warn!(%hash, error = format!("{e:#}"), "image eviction: object not deleted");
                    return false;
                }
            }
        }
        if let Err(e) = with_repo!(&*self.db, |repo| ImageRepo::delete_image(&repo, hash).await) {
            warn!(%hash, error = %e, "image eviction: row not deleted");
            return false;
        }
        true
    }

    /// Every hour, the first pass 10 minutes after start.
    pub fn spawn_eviction(self: &Arc<Self>) {
        let cache = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FIRST_PASS).await;
            loop {
                cache.run_eviction(Utc::now()).await;
                tokio::time::sleep(EVERY).await;
            }
        });
    }
}
