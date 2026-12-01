use std::sync::Arc;

use crate::analysis::copy_queue::CopyQueue;
use crate::config::AppConfig;
use rpodder_db::Db;

/// Shared application state, available in all route handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Db>,
    pub config: Arc<AppConfig>,
    /// Copy requests waiting for an analysis worker.
    pub copies: Arc<CopyQueue>,
}
