use serde::Deserialize;

/// Application configuration, loaded from env vars and optional config file.
#[derive(Debug, Deserialize, Clone)]
pub struct AppConfig {
    #[serde(default = "default_database_url")]
    pub database_url: String,

    #[serde(default = "default_host")]
    pub host: String,

    #[serde(default = "default_port")]
    pub port: u16,

    #[serde(default = "default_true")]
    pub run_migrations: bool,

    /// Registration mode: "open" (anyone), "closed" (admin only), "invite" (email confirmation)
    #[serde(default = "default_registration")]
    pub registration: String,

    /// Directory and search routes answer anonymous callers, as on gpodder.net.
    /// `false` keeps them behind login: they show what this server's users
    /// subscribe to.
    #[serde(default = "default_true")]
    pub public_directory: bool,

    /// Base URL for links in emails and OAuth callbacks (e.g. "https://pod.example.com")
    #[serde(default)]
    pub base_url: String,

    // --- SMTP ---
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    #[serde(default)]
    pub smtp_user: String,
    #[serde(default)]
    pub smtp_password: String,
    #[serde(default)]
    pub smtp_from: String,
    /// "none", "starttls", "tls"
    #[serde(default = "default_smtp_security")]
    pub smtp_security: String,

    // --- OAuth2/OIDC ---
    #[serde(default)]
    pub oauth_issuer_url: String,
    #[serde(default)]
    pub oauth_client_id: String,
    #[serde(default)]
    pub oauth_client_secret: String,
    /// Display name for the SSO button (e.g. "Authentik", "Google")
    #[serde(default = "default_oauth_provider_name")]
    pub oauth_provider_name: String,
    /// OIDC group name that grants admin role (e.g. "admins")
    #[serde(default)]
    pub oauth_admin_group: String,

    // --- Sessions ---
    /// Session duration in days (default: 90)
    #[serde(default = "default_session_duration_days")]
    pub session_duration_days: u32,

    // --- Podcast Index API ---
    #[serde(default)]
    pub podcastindex_key: String,
    #[serde(default)]
    pub podcastindex_secret: String,

    // --- Feed fetching ---
    /// Let feed and site fetches reach loopback, private and link-local
    /// addresses (feeds on your LAN). Off by default: feed URLs come from
    /// users, so the server must not be pointed at its own network. While off,
    /// fetches don't use a proxy set in the environment either.
    #[serde(default)]
    pub allow_private_feeds: bool,

    // --- Metrics server ---
    /// Enable the dedicated metrics server (default: false)
    #[serde(default)]
    pub metrics_enabled: bool,

    /// Metrics server bind address (default: 0.0.0.0)
    #[serde(default = "default_host")]
    pub metrics_host: String,

    /// Metrics server bind port (default: 9091)
    #[serde(default = "default_metrics_port")]
    pub metrics_port: u16,

    // --- Audio analysis (recurring jingles and ads) ---
    /// Instance switch for audio analysis (default: true). Without the
    /// `audio-analysis` Cargo feature it is always off.
    #[serde(default = "default_true")]
    pub audio_analysis_enabled: bool,
    /// Concurrent downloads and decodes, 1..=8 (default: 1).
    #[serde(default = "default_analysis_workers")]
    pub analysis_workers: usize,
    /// Newest analysable episodes queued when a podcast enters analysis (default: 10).
    #[serde(default = "default_analysis_backfill_episodes")]
    pub analysis_backfill_episodes: u32,
    /// Fingerprints kept per podcast, at least 3 (default: 20).
    #[serde(default = "default_analysis_episodes_per_podcast")]
    pub analysis_episodes_per_podcast: u32,
    /// Daily download cap in MB, per UTC day; 0 or -1 = no cap (default: -1).
    #[serde(default = "default_analysis_daily_mb")]
    pub analysis_daily_mb: i64,
    /// Per-transfer rate limit in KB/s; 0 = no limit (default: 2048).
    #[serde(default = "default_analysis_max_rate_kb")]
    pub analysis_max_rate_kb: u64,
    /// Downloads larger than this many MB are aborted (default: 512).
    #[serde(default = "default_analysis_max_episode_mb")]
    pub analysis_max_episode_mb: u64,
    /// Background analysis starts 10 s plus a random 0..=N minutes after
    /// startup (default: 60). The episode being played is analysed at once.
    #[serde(default = "default_analysis_start_delay_max_minutes")]
    pub analysis_start_delay_max_minutes: u64,
    /// Daily download cap per user in MB, for analyses that user requested
    /// (UTC day, counted in memory); 0 or -1 = no cap (default: -1).
    #[serde(default = "default_analysis_user_daily_mb")]
    pub analysis_user_daily_mb: i64,

    // --- Episode cache (docs/specs/episode-cache.md) ---
    /// `off`, `disk` or `s3` (default: off).
    #[serde(default = "default_cache_backend")]
    pub cache_backend: String,
    /// Disk files under `episodes/`; downloads in progress under `tmp/`.
    #[serde(default = "default_cache_dir")]
    pub cache_dir: String,
    /// Path-style S3 endpoint, e.g. `https://s3.example.com`.
    #[serde(default)]
    pub cache_s3_endpoint: String,
    #[serde(default)]
    pub cache_s3_bucket: String,
    /// SigV4 region (default: us-east-1).
    #[serde(default = "default_cache_s3_region")]
    pub cache_s3_region: String,
    /// Never logged, never returned by any API.
    #[serde(default)]
    pub cache_s3_access_key: String,
    /// Never logged, never returned by any API.
    #[serde(default)]
    pub cache_s3_secret_key: String,
    /// Delete an entry unused for this many days, 1..=365 (default: 30).
    /// Overridable from the admin page.
    #[serde(default = "default_cache_retention_days")]
    pub cache_retention_days: u64,
    /// Total size cap in GiB, 1..=100000 (default: 20). Overridable from
    /// the admin page.
    #[serde(default = "default_cache_max_gb")]
    pub cache_max_gb: u64,
    /// Disk backend: keep at least this many GiB free; 0 = off (default: 2).
    /// Overridable from the admin page.
    #[serde(default = "default_cache_low_space_gb")]
    pub cache_low_space_gb: u64,
    /// Instance switch for the episode cache (default: true). Off: nothing is
    /// read from or stored in the cache, and eviction drains it. Overridable
    /// from Settings → Server.
    #[serde(default = "default_true")]
    pub cache_enabled: bool,
    /// Newest episodes of followed plugin podcasts without a public audio
    /// link downloaded ahead into the cache, 0..=50; 0 = only on play
    /// (default: 3). Overridable from Settings → Server.
    #[serde(default = "default_cache_prefetch_episodes")]
    pub cache_prefetch_episodes: u32,

    // --- Image cache (docs/specs/image-cache.md) ---
    /// Disk backend: variants under `images/`, temp files under `tmp/`
    /// (default `./data/image-cache`). Must not equal `cache_dir`. On the S3
    /// backend the episode cache's bucket holds the images.
    #[serde(default = "default_images_dir")]
    pub images_dir: String,
    /// Size cap in MiB, 16..=100000 (default: 512). Overridable from Server
    /// settings.
    #[serde(default = "default_images_max_mb")]
    pub images_max_mb: u64,
    /// Delete an image unused for this many days, 1..=365 (default: 90).
    /// Overridable from Server settings.
    #[serde(default = "default_images_retention_days")]
    pub images_retention_days: u32,

    // --- Provider plugins (docs/specs/provider-plugins.md) ---
    /// External plugin files, created at startup when missing (default
    /// `./data/providers`).
    #[serde(default = "default_providers_dir")]
    pub providers_dir: String,
    /// The GitHub API the installer asks for releases (default
    /// `https://api.github.com`); tests point it at a mock.
    #[serde(default = "default_providers_github_api")]
    pub providers_github_api: String,
    /// Hours between checks for new plugin releases, clamped to 1..=168
    /// (default: 12). Read through
    /// [`AppConfig::providers_update_check_interval`].
    #[serde(default = "default_providers_update_check_hours")]
    pub providers_update_check_hours: u64,
    /// GitHub token for the plugin installer and update check
    /// (`RPODDER_GITHUB_TOKEN`). The default: a token saved in Server settings
    /// takes its place. Empty means none. Cleaned by [`clean_token`] at load.
    /// Never logged or returned by an API.
    #[serde(default)]
    pub github_token: String,
}

fn default_database_url() -> String {
    "sqlite://rpodder.db".into()
}
fn default_host() -> String {
    "0.0.0.0".into()
}
fn default_port() -> u16 {
    3005
}
fn default_registration() -> String {
    "open".into()
}
fn default_true() -> bool {
    true
}
fn default_smtp_port() -> u16 {
    25
}
fn default_smtp_security() -> String {
    "none".into()
}
fn default_oauth_provider_name() -> String {
    "SSO".into()
}
fn default_session_duration_days() -> u32 {
    90
}
fn default_metrics_port() -> u16 {
    9091
}
fn default_analysis_workers() -> usize {
    1
}
fn default_analysis_backfill_episodes() -> u32 {
    10
}
fn default_analysis_episodes_per_podcast() -> u32 {
    20
}
fn default_analysis_daily_mb() -> i64 {
    -1
}
fn default_analysis_max_rate_kb() -> u64 {
    2048
}
fn default_analysis_max_episode_mb() -> u64 {
    512
}
fn default_analysis_start_delay_max_minutes() -> u64 {
    60
}
fn default_analysis_user_daily_mb() -> i64 {
    -1
}
fn default_cache_backend() -> String {
    "off".into()
}
fn default_cache_dir() -> String {
    "./data/cache".into()
}
fn default_cache_s3_region() -> String {
    "us-east-1".into()
}
fn default_cache_retention_days() -> u64 {
    30
}
fn default_cache_max_gb() -> u64 {
    20
}
fn default_cache_low_space_gb() -> u64 {
    2
}
fn default_cache_prefetch_episodes() -> u32 {
    3
}
fn default_images_dir() -> String {
    "./data/image-cache".into()
}
fn default_images_max_mb() -> u64 {
    512
}
fn default_images_retention_days() -> u32 {
    90
}
fn default_providers_dir() -> String {
    "./data/providers".into()
}
fn default_providers_github_api() -> String {
    "https://api.github.com".into()
}
fn default_providers_update_check_hours() -> u64 {
    12
}

/// A GitHub token as it will be sent: trimmed; empty when it holds anything
/// but visible ASCII (`'!'..='~'`), because such a value cannot go in an HTTP
/// header. The second value says whether a non-empty value was dropped.
pub(crate) fn clean_token(raw: &str) -> (String, bool) {
    let token = raw.trim();
    if token.bytes().all(|b| b.is_ascii_graphic()) {
        (token.to_owned(), false)
    } else {
        (String::new(), true)
    }
}

/// Bounds of `providers_update_check_hours`: hourly to weekly.
const PROVIDERS_UPDATE_CHECK_HOURS: std::ops::RangeInclusive<u64> = 1..=168;

impl AppConfig {
    /// Load config from environment variables (RPODDER_*) and optional config file.
    pub fn load(config_file: Option<&str>) -> anyhow::Result<Self> {
        let mut builder = config::Config::builder();

        if let Some(path) = config_file {
            builder = builder.add_source(config::File::with_name(path).required(false));
        }

        builder = builder.add_source(
            config::Environment::with_prefix("RPODDER")
                .prefix_separator("_")
                .try_parsing(true),
        );

        let config = builder.build()?;
        let mut cfg: Self = config.try_deserialize()?;
        let (token, dropped) = clean_token(&cfg.github_token);
        if dropped {
            tracing::warn!("RPODDER_GITHUB_TOKEN ignored: it holds spaces or control characters");
        }
        cfg.github_token = token;
        Ok(cfg)
    }

    pub fn smtp_configured(&self) -> bool {
        !self.smtp_host.is_empty()
    }

    pub fn oauth_configured(&self) -> bool {
        !self.oauth_issuer_url.is_empty() && !self.oauth_client_id.is_empty()
    }

    pub fn registration_invite(&self) -> bool {
        self.registration == "invite"
    }

    pub fn podcastindex_configured(&self) -> bool {
        !self.podcastindex_key.is_empty() && !self.podcastindex_secret.is_empty()
    }

    /// The pause between two checks for new plugin releases:
    /// `providers_update_check_hours` clamped to 1..=168.
    pub fn providers_update_check_interval(&self) -> std::time::Duration {
        let hours = self.providers_update_check_hours.clamp(
            *PROVIDERS_UPDATE_CHECK_HOURS.start(),
            *PROVIDERS_UPDATE_CHECK_HOURS.end(),
        );
        std::time::Duration::from_secs(hours * 3600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: serde_json::Value) -> AppConfig {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn provider_defaults() {
        let cfg = config(serde_json::json!({}));
        assert_eq!(cfg.providers_dir, "./data/providers");
        assert_eq!(cfg.providers_github_api, "https://api.github.com");
        assert_eq!(cfg.providers_update_check_hours, 12);
        assert_eq!(
            cfg.providers_update_check_interval(),
            std::time::Duration::from_secs(12 * 3600)
        );
    }

    #[test]
    fn clean_token_trims_and_rejects_inner_whitespace() {
        assert_eq!(clean_token("ghp_x\n"), ("ghp_x".to_owned(), false));
        assert_eq!(clean_token("  "), (String::new(), false));
        assert_eq!(clean_token(""), (String::new(), false));
        assert_eq!(clean_token("ghp x"), (String::new(), true));
        assert_eq!(clean_token("ghp\u{7}x"), (String::new(), true));
        assert_eq!(clean_token("ghp_é"), (String::new(), true));
    }

    #[test]
    fn github_token_defaults_to_empty() {
        assert_eq!(config(serde_json::json!({})).github_token, "");
    }

    #[test]
    fn update_check_interval_is_clamped() {
        for (hours, expected) in [(0, 1), (1, 1), (168, 168), (1000, 168)] {
            let cfg = config(serde_json::json!({ "providers_update_check_hours": hours }));
            assert_eq!(
                cfg.providers_update_check_interval(),
                std::time::Duration::from_secs(expected * 3600),
                "{hours} hours"
            );
        }
    }
}
