//! The Test runners behind `POST /api/admin/features/{id}/test`.
//!
//! Each probe is built from `AppConfig`, not from the live cache, so a cache
//! that failed at start-up, or whose switch is off, can still be tested.
//! Every host comes from the environment, never from the request. Probes
//! return an outcome only: no error value, URL or host leaves this module,
//! and nothing here logs.

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use reqwest::StatusCode;
use uuid::Uuid;

use super::{FeatureId, TestOutcome, cache_backend};
use crate::cache::TMP_DIR;
use crate::cache::s3::{S3Config, S3Store};
use crate::config::AppConfig;
use crate::email::{self, ProbeError};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

/// The client the SSO and Podcast Index probes share: short timeouts, no
/// redirects (a 3xx counts as non-2xx) and an honest User-Agent. It keeps no
/// idle connection, so it holds nothing between the rare Test clicks.
pub(crate) fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("rpodder/", env!("CARGO_PKG_VERSION")))
            .pool_max_idle_per_host(0)
            .build()
            .unwrap_or_default()
    })
}

/// The outcome an HTTP status gives, shared by the SSO, Podcast Index and S3
/// probes. `None` for a 2xx: the caller then checks the body. A 5xx is the
/// server's fault (unreachable). A 401 or 403 is a refused credential
/// (rejected) when the request carries one (`auth_rejects`), a configuration
/// problem otherwise. Any other 3xx or 4xx is a configuration problem. A send
/// error never reaches here: the caller maps it to unreachable.
pub(crate) fn http_outcome(status: StatusCode, auth_rejects: bool) -> Option<TestOutcome> {
    if status.is_success() {
        return None;
    }
    let refused = matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
    Some(if status.is_server_error() {
        TestOutcome::Unreachable
    } else if refused && auth_rejects {
        TestOutcome::Rejected
    } else {
        TestOutcome::Misconfigured
    })
}

/// Run the Test of `id`. Features without a Test give `could_not_check`
/// (the handler never asks for one).
pub async fn run(id: FeatureId, cfg: Arc<AppConfig>) -> TestOutcome {
    match id {
        FeatureId::Cache => cache(&cfg).await,
        FeatureId::Sso => sso(&cfg).await,
        FeatureId::Email => smtp(cfg).await,
        FeatureId::PodcastIndex => crate::podcast_index::probe(&cfg).await,
        _ => TestOutcome::CouldNotCheck,
    }
}

async fn cache(cfg: &AppConfig) -> TestOutcome {
    let tmp = Path::new(&cfg.cache_dir).join(TMP_DIR);
    match cache_backend(cfg).as_str() {
        "disk" => disk(&tmp).await,
        "s3" => s3(cfg, &tmp).await,
        _ => TestOutcome::Misconfigured,
    }
}

/// The temp file a cache probe writes under `<cache_dir>/tmp`.
pub(crate) fn temp_file(tmp: &Path) -> std::path::PathBuf {
    tmp.join(format!(".feature-test-{}", Uuid::now_v7()))
}

/// Create `<cache_dir>/tmp`, write one byte there and delete it.
async fn disk(tmp: &Path) -> TestOutcome {
    let file = temp_file(tmp);
    let written = async {
        tokio::fs::create_dir_all(tmp).await?;
        tokio::fs::write(&file, b"x").await?;
        tokio::fs::remove_file(&file).await
    }
    .await;
    match written {
        Ok(()) => TestOutcome::Ok,
        Err(_) => {
            let _ = tokio::fs::remove_file(&file).await;
            TestOutcome::Rejected
        }
    }
}

async fn s3(cfg: &AppConfig, tmp: &Path) -> TestOutcome {
    let required = [
        &cfg.cache_s3_endpoint,
        &cfg.cache_s3_bucket,
        &cfg.cache_s3_access_key,
        &cfg.cache_s3_secret_key,
    ];
    if required.iter().any(|v| v.trim().is_empty()) {
        return TestOutcome::Misconfigured;
    }
    let built = S3Store::new(S3Config {
        endpoint: cfg.cache_s3_endpoint.clone(),
        bucket: cfg.cache_s3_bucket.clone(),
        region: cfg.cache_s3_region.clone(),
        access_key: cfg.cache_s3_access_key.clone(),
        secret_key: cfg.cache_s3_secret_key.clone(),
    });
    match built {
        Ok(store) => store.probe(tmp).await,
        Err(_) => TestOutcome::Misconfigured,
    }
}

/// GET the issuer's discovery document; it must name the authorization and
/// token endpoints (the sign-in reads `issuer` from it, so that is not
/// compared).
async fn sso(cfg: &AppConfig) -> TestOutcome {
    if cfg.oauth_client_secret.is_empty() {
        return TestOutcome::Misconfigured;
    }
    let url = format!(
        "{}/.well-known/openid-configuration",
        cfg.oauth_issuer_url.trim_end_matches('/')
    );
    let Ok(response) = client().get(url).send().await else {
        return TestOutcome::Unreachable;
    };
    if let Some(refused) = http_outcome(response.status(), false) {
        return refused;
    }
    match response.json::<serde_json::Value>().await {
        Ok(doc)
            if doc["authorization_endpoint"].is_string() && doc["token_endpoint"].is_string() =>
        {
            TestOutcome::Ok
        }
        _ => TestOutcome::Misconfigured,
    }
}

/// Connect, negotiate TLS, log in when a user is set, NOOP and QUIT, on a
/// blocking thread (lettre's blocking transport).
async fn smtp(cfg: Arc<AppConfig>) -> TestOutcome {
    let joined = tokio::task::spawn_blocking(move || email::test_connection(&cfg)).await;
    match joined {
        Ok(Ok(true)) => TestOutcome::Ok,
        Ok(Ok(false) | Err(ProbeError::Permanent)) => TestOutcome::Rejected,
        Ok(Err(ProbeError::Build | ProbeError::Tls)) => TestOutcome::Misconfigured,
        Ok(Err(ProbeError::Transient | ProbeError::Other)) => TestOutcome::Unreachable,
        Err(_) => TestOutcome::CouldNotCheck,
    }
}
