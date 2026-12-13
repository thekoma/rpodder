//! `media()` and `resolve()` run outside the plugin's long-lived process
//! (docs/specs/provider-media.md, "Plugin calls outside the main process").
//! That process runs one call at a time and a sync holds it for minutes, and
//! Update, Remove and shutdown wait for its call in flight, so a two-hour
//! download there would block them. An external plugin gets a fresh process
//! per call instead; a built-in runs in-process.

use std::sync::Arc;
use std::time::Duration;

use rpodder_provider_sdk::{ProcessProvider, Provider, ProviderError, SpawnOptions};

use super::{Entry, Origin, Providers, file_name};

/// The provider one call runs on.
pub(crate) enum CallProvider {
    /// A fresh process of an external plugin, for this call only. Dropping
    /// it kills the process group (SDK 0.2.0).
    Fresh(Box<ProcessProvider>),
    /// A built-in, in-process.
    BuiltIn(Arc<dyn Provider>),
}

impl CallProvider {
    pub(crate) fn get(&self) -> &dyn Provider {
        match self {
            Self::Fresh(process) => process.as_ref(),
            Self::BuiltIn(provider) => provider.as_ref(),
        }
    }
}

/// Spawns (external) or borrows (built-in) the provider for one call. The
/// caller wraps this and the call in one `tokio::time::timeout`, so the
/// spawn and the `describe` count against the call's time too.
pub(crate) async fn call_provider(
    providers: &Providers,
    entry: &Entry,
    call_timeout: Duration,
) -> Result<CallProvider, ProviderError> {
    let Origin::External { path, .. } = &entry.origin else {
        return Ok(CallProvider::BuiltIn(entry.provider.clone()));
    };
    let name = file_name(path);
    let mut opts = SpawnOptions::new(providers.state_dir(&name), format!("{name}:call"));
    opts.call_timeout = call_timeout;
    let process = ProcessProvider::spawn(path, opts).await?;
    let describe = process.describe();
    if describe.id != entry.describe.id || describe.version != entry.describe.version {
        // Dropping `process` kills it.
        return Err(ProviderError::Incompatible(
            "the plugin file changed since it was loaded".into(),
        ));
    }
    Ok(CallProvider::Fresh(Box::new(process)))
}
