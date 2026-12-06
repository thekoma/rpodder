use std::sync::Arc;

use crate::analysis::copy_queue::CopyQueue;
use crate::cache::{CacheStatus, EpisodeCache};
use crate::config::AppConfig;
use crate::features::FeatureTests;
use crate::images::ImageCache;
use crate::providers::Providers;
use crate::settings::LiveSettings;
use rpodder_core::own_feeds::FeedBase;
use rpodder_db::Db;

/// Shared application state, available in all route handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Db>,
    pub config: Arc<AppConfig>,
    /// Copy requests waiting for an analysis worker.
    pub copies: Arc<CopyQueue>,
    /// Admin-editable settings over the configuration defaults.
    pub settings: Arc<LiveSettings>,
    /// The shared episode cache; `None` when it is off or misconfigured.
    pub cache: Option<Arc<EpisodeCache>>,
    /// The configured backend and its problem, for the admin card.
    pub cache_status: CacheStatus,
    /// The last Server status Test of each feature, since start-up.
    pub feature_tests: Arc<FeatureTests>,
    /// The loaded provider plugins.
    pub providers: Arc<Providers>,
    /// `RPODDER_BASE_URL` as the base of provider feeds; None turns provider
    /// feeds off. The feed route, the admin API and the sync read this one;
    /// core code without a state reads the process-wide copy
    /// (`own_feeds::feed_base`), which `main` sets from the same value.
    pub feed_base: Option<FeedBase>,
    /// The image cache (docs/specs/image-cache.md); `None` when it could not
    /// start, with the reason in `images_problem`.
    pub images: Option<Arc<ImageCache>>,
    pub images_problem: Option<String>,
}

impl AppState {
    /// The episode cache when it exists and its switch is on.
    pub fn cache_on(&self) -> Option<Arc<EpisodeCache>> {
        self.cache.clone().filter(|c| c.enabled())
    }
}
