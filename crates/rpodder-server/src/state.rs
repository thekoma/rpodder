use std::sync::Arc;

use crate::analysis::copy_queue::CopyQueue;
use crate::cache::{CacheStatus, EpisodeCache};
use crate::config::AppConfig;
use crate::settings::LiveSettings;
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
}
