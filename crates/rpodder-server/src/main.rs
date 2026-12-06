mod analysis;
mod cache;
mod config;
mod email;
mod features;
mod feed_updater;
mod filing;
mod images;
mod middleware;
mod podcast_index;
mod providers;
mod routes;
mod settings;
mod state;
#[cfg(test)]
mod tests;
#[cfg(feature = "web-ui")]
mod web_ui;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Router, middleware as axum_mw,
    routing::{get, post, put},
};
use clap::{Parser, Subcommand};
use tower::limit::ConcurrencyLimitLayer;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

use rpodder_db::Db;
use state::AppState;

/// rpodder — a modern gpodder.net-compatible podcast sync server
#[derive(Parser)]
#[command(name = "rpodder", version, about)]
struct Cli {
    /// Path to config file (TOML)
    #[arg(short, long, global = true)]
    config: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the HTTP server
    Serve,

    /// Run database migrations
    Migrate,

    /// User management
    User {
        #[command(subcommand)]
        action: UserAction,
    },

    /// Repair database (rebuild FTS5 index)
    Repair,

    /// Audio analysis (recurring jingles and ads)
    Analysis {
        #[command(subcommand)]
        action: AnalysisAction,
    },

    /// Provider plugins
    Providers {
        #[command(subcommand)]
        action: ProvidersAction,
    },
}

#[derive(Subcommand)]
enum ProvidersAction {
    /// Move the provider feeds to the current RPODDER_BASE_URL. Run it with
    /// rpodder stopped; podcast apps must add the feeds again. Without --yes
    /// it only counts what would change
    Rebase {
        /// Apply the changes
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum AnalysisAction {
    /// Print job and segment counts as JSON
    Status,
    /// Re-queue analysed, failed and unsupported episodes
    Reanalyse {
        /// Feed URL of one podcast (default: every podcast)
        #[arg(long)]
        podcast: Option<String>,
    },
    /// Delete fingerprints, segments and jobs
    Purge {
        /// Feed URL of one podcast (default: every podcast)
        #[arg(long)]
        podcast: Option<String>,
    },
    /// Re-derive segments from stored matches (no download). Run it while
    /// analysis is idle, or run it again afterwards: an episode analysed
    /// meanwhile can leave a neighbour's segments derived from older matches
    Recompute {
        /// Feed URL of one podcast (default: every podcast with fingerprints)
        #[arg(long)]
        podcast: Option<String>,
    },
}

#[derive(Subcommand)]
enum UserAction {
    /// Create a new user
    Create {
        /// Username
        username: String,
        /// Password
        password: String,
        /// Email (optional)
        #[arg(long)]
        email: Option<String>,
        /// Make user an admin
        #[arg(long)]
        admin: bool,
    },
    /// Delete a user
    Delete {
        /// Username
        username: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "rpodder=info,tower_http=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let cfg = config::AppConfig::load(cli.config.as_deref())?;
    // Before any subcommand: core code that has no state (privacy, podcast
    // keys, the feed updater guard) recognises rpodder's own feed URLs by it.
    rpodder_core::own_feeds::set_feed_base(rpodder_core::own_feeds::FeedBase::new(&cfg.base_url));

    match cli.command {
        Commands::Serve => cmd_serve(cfg).await,
        Commands::Migrate => cmd_migrate(cfg).await,
        Commands::User { action } => cmd_user(cfg, action).await,
        Commands::Repair => {
            let db = Db::connect(&cfg.database_url).await?;
            db.repair().await
        }
        Commands::Analysis { action } => cmd_analysis(cfg, action).await,
        Commands::Providers { action } => cmd_providers(cfg, action).await,
    }
}

async fn cmd_serve(cfg: config::AppConfig) -> anyhow::Result<()> {
    // Before any fetcher is built.
    rpodder_feed::allow_private_addresses(cfg.allow_private_feeds);
    let proxy_env = [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some());
    if proxy_env && !cfg.allow_private_feeds {
        tracing::warn!(
            "feed fetches ignore the proxy set in the environment unless RPODDER_ALLOW_PRIVATE_FEEDS=true"
        );
    }
    let db = Db::connect(&cfg.database_url).await?;

    if cfg.run_migrations {
        tracing::info!("running migrations");
        db.migrate().await?;
    }

    // Provider feeds (docs/specs/provider-plugins.md). The guard runs before
    // the registry and the listener: provider podcasts are private only
    // while their URLs parse against this base.
    let feed_base = rpodder_core::own_feeds::FeedBase::new(&cfg.base_url);
    if let Err(e) = providers::startup_guard(&db, feed_base.as_ref()).await {
        tracing::error!("{e}");
        return Err(e);
    }
    if feed_base.is_none() {
        if cfg.base_url.trim().is_empty() {
            tracing::info!("providers: RPODDER_BASE_URL is not set, provider feeds are off");
        } else {
            tracing::warn!(
                "providers: RPODDER_BASE_URL is not an http(s) URL without query or fragment, provider feeds are off"
            );
        }
    }

    tracing::info!(
        registration = cfg.registration,
        smtp = cfg.smtp_configured(),
        oauth = cfg.oauth_configured(),
        podcastindex = cfg.podcastindex_configured(),
        allow_private_feeds = cfg.allow_private_feeds,
        audio_analysis = analysis::enabled(&cfg),
        "server config"
    );

    let live = settings::LiveSettings::load(&cfg, &db).await?;
    let db = Arc::new(db);
    // Awaited before the listener and the sync: no request and no sync sees
    // a half-loaded registry. Also before the cache, whose startup sweep
    // re-queues interrupted plugin downloads (docs/specs/provider-media.md).
    let provider_registry =
        providers::Providers::start(&cfg, db.clone(), providers::Providers::builtins()).await;
    // Its startup sweep runs before any analysis job.
    let plugins = providers::media::PluginMediaHandle::new(provider_registry.clone(), db.clone());
    let (episode_cache, cache_status) =
        cache::EpisodeCache::from_config(&cfg, db.clone(), live.clone(), Some(plugins)).await;
    let (image_cache, images_problem) =
        images::ImageCache::from_config(&cfg, db.clone(), live.clone(), feed_base.clone()).await;
    if let Some(images) = &image_cache {
        images.spawn_eviction();
    }
    let state = AppState {
        db: db.clone(),
        config: Arc::new(cfg.clone()),
        copies: Arc::new(analysis::copy_queue::CopyQueue::default()),
        settings: live.clone(),
        cache: episode_cache,
        cache_status,
        feature_tests: Arc::default(),
        providers: provider_registry,
        feed_base: feed_base.clone(),
        images: image_cache,
        images_problem,
    };
    let app = api_router(state.clone());

    if state.feed_base.is_some() {
        providers::sync::spawn(state.clone());
    }
    providers::install::spawn_update_loop(state.clone());

    // Spawn background feed updater (every 30 minutes)
    let db_for_updater = db.clone();
    tokio::spawn(async move {
        // Wait a bit before first update to let the server start
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        feed_updater::run_feed_update_loop(db_for_updater, 1800).await;
    });

    #[cfg(feature = "audio-analysis")]
    if analysis::enabled(&cfg)
        && let Err(e) = analysis::start(
            db.clone(),
            live.clone(),
            state.cache.clone(),
            state.copies.clone(),
        )
        .await
    {
        tracing::error!(error = %e, "audio analysis not started");
    }

    // Spawn dedicated metrics server on a separate port (if enabled)
    if cfg.metrics_enabled {
        let metrics_state = state.clone();
        let metrics_addr: SocketAddr =
            format!("{}:{}", cfg.metrics_host, cfg.metrics_port).parse()?;
        tracing::info!("metrics server listening on {metrics_addr}");

        tokio::spawn(async move {
            let metrics_app = Router::new()
                .route("/metrics", get(routes::health::metrics))
                .with_state(metrics_state);

            let listener = tokio::net::TcpListener::bind(metrics_addr)
                .await
                .expect("failed to bind metrics server");
            axum::serve(listener, metrics_app)
                .with_graceful_shutdown(shutdown_signal())
                .await
                .expect("metrics server error");
        });
    }

    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port).parse()?;
    tracing::info!("rpodder listening on {addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("server shut down gracefully");
    Ok(())
}

async fn cmd_analysis(cfg: config::AppConfig, action: AnalysisAction) -> anyhow::Result<()> {
    use routes::analysis_admin::{purge, requeue, stats};

    let db = Db::connect(&cfg.database_url).await?;
    match action {
        AnalysisAction::Status => {
            println!("{}", serde_json::to_string_pretty(&stats(&db).await?)?);
        }
        AnalysisAction::Reanalyse { podcast } => {
            let n = requeue(&db, &analysis_scope(&db, podcast.as_deref()).await?).await?;
            println!("{}", serde_json::json!({ "requeued": n }));
        }
        AnalysisAction::Purge { podcast } => {
            let n = purge(&db, &analysis_scope(&db, podcast.as_deref()).await?).await?;
            println!("{}", serde_json::json!({ "purged": n }));
        }
        AnalysisAction::Recompute { podcast } => {
            let podcast_id = analysis_scope(&db, podcast.as_deref()).await?.podcast_id();
            recompute(db, &cfg, podcast_id).await?;
        }
    }
    Ok(())
}

/// `rpodder analysis recompute`: re-derive segments from stored matches.
#[cfg(feature = "audio-analysis")]
async fn recompute(
    db: Db,
    cfg: &config::AppConfig,
    podcast: Option<uuid::Uuid>,
) -> anyhow::Result<()> {
    // Configuration defaults by design: admin overrides are not read.
    let settings = settings::LiveSettings::from_config(cfg);
    let (podcasts, fingerprints) =
        analysis::recompute_scope(Arc::new(db), settings, podcast).await?;
    println!(
        "{}",
        serde_json::json!({ "podcasts": podcasts, "fingerprints": fingerprints })
    );
    Ok(())
}

#[cfg(not(feature = "audio-analysis"))]
async fn recompute(_: Db, _: &config::AppConfig, _: Option<uuid::Uuid>) -> anyhow::Result<()> {
    anyhow::bail!("this build has no audio analysis (the audio-analysis feature is off)")
}

/// The podcast a CLI analysis command applies to (all when no URL is given).
async fn analysis_scope(
    db: &Db,
    podcast_url: Option<&str>,
) -> anyhow::Result<routes::analysis_admin::Scope> {
    use routes::analysis_admin::{Scope, scope};
    match scope(db, podcast_url).await? {
        Scope::Unknown => anyhow::bail!("unknown podcast"),
        known => Ok(known),
    }
}

/// `rpodder providers …`. A refusal is printed and exits with code 1.
async fn cmd_providers(cfg: config::AppConfig, action: ProvidersAction) -> anyhow::Result<()> {
    let db = Db::connect(&cfg.database_url).await?;
    if cfg.run_migrations {
        db.migrate().await?;
    }
    match action {
        ProvidersAction::Rebase { yes } => match providers::rebase::run(&db, &cfg, yes).await {
            Ok(report) => providers::rebase::print(&report),
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        },
    }
    Ok(())
}

async fn cmd_migrate(cfg: config::AppConfig) -> anyhow::Result<()> {
    let db = Db::connect(&cfg.database_url).await?;
    tracing::info!("running migrations");
    db.migrate().await?;
    tracing::info!("migrations complete");
    Ok(())
}

async fn cmd_user(cfg: config::AppConfig, action: UserAction) -> anyhow::Result<()> {
    use rpodder_core::repo::UserRepo;
    use rpodder_db::{postgres::PgRepo, sqlite::SqliteRepo};

    let db = Db::connect(&cfg.database_url).await?;

    match action {
        UserAction::Create {
            username,
            password,
            email,
            admin,
        } => {
            let hash = middleware::auth::hash_password(&password)
                .map_err(|e| anyhow::anyhow!("failed to hash password: {e}"))?;

            let user = match &db {
                Db::Postgres(pool) => {
                    let repo = PgRepo::new(pool.clone());
                    UserRepo::create(&repo, &username, &hash, email.as_deref()).await?
                }
                Db::Sqlite(pool) => {
                    let repo = SqliteRepo::new(pool.clone());
                    UserRepo::create(&repo, &username, &hash, email.as_deref()).await?
                }
            };

            if admin {
                match &db {
                    Db::Postgres(pool) => {
                        let repo = PgRepo::new(pool.clone());
                        UserRepo::set_admin(&repo, user.id, true).await?;
                    }
                    Db::Sqlite(pool) => {
                        let repo = SqliteRepo::new(pool.clone());
                        UserRepo::set_admin(&repo, user.id, true).await?;
                    }
                }
            }

            tracing::info!(
                "user '{}' created{}",
                username,
                if admin { " (admin)" } else { "" }
            );
        }
        UserAction::Delete { username } => {
            // For now, just deactivate the user
            match &db {
                Db::Postgres(pool) => {
                    sqlx::query(
                        "UPDATE users SET is_active = false WHERE LOWER(username) = LOWER($1)",
                    )
                    .bind(&username)
                    .execute(pool)
                    .await?;
                    sqlx::query(
                        "DELETE FROM sessions WHERE user_id IN
                         (SELECT id FROM users WHERE LOWER(username) = LOWER($1))",
                    )
                    .bind(&username)
                    .execute(pool)
                    .await?;
                }
                Db::Sqlite(pool) => {
                    sqlx::query("UPDATE users SET is_active = 0 WHERE username = ? COLLATE NOCASE")
                        .bind(&username)
                        .execute(pool)
                        .await?;
                    sqlx::query(
                        "DELETE FROM sessions WHERE user_id IN
                         (SELECT id FROM users WHERE username = ? COLLATE NOCASE)",
                    )
                    .bind(&username)
                    .execute(pool)
                    .await?;
                }
            }

            tracing::info!("user '{}' deactivated", username);
        }
    }

    Ok(())
}

fn api_router(state: AppState) -> Router {
    // Routes that require authentication
    let authenticated = Router::new()
        .route(
            "/api/2/auth/{username}/login.json",
            post(routes::auth::login),
        )
        .route(
            "/api/2/devices/{username}/{deviceid_json}",
            post(routes::devices::update_device).delete(routes::devices::delete_device),
        )
        .route(
            "/api/2/devices/{username_json}",
            get(routes::devices::list_devices),
        )
        // Simple subscription API
        .route(
            "/subscriptions/{username}/{deviceid_json}",
            get(routes::subscriptions::get_device_subscriptions)
                .put(routes::subscriptions::put_device_subscriptions),
        )
        .route(
            "/subscriptions/{username_json}",
            get(routes::subscriptions::get_user_subscriptions),
        )
        // Advanced subscription API
        .route(
            "/api/2/subscriptions/{username}/{deviceid_json}",
            get(routes::subscriptions::download_subscription_changes)
                .post(routes::subscriptions::upload_subscription_changes),
        )
        // Combined updates (subscription + episode in one call)
        .route(
            "/api/2/updates/{username}/{deviceid_json}",
            get(routes::subscriptions::combined_updates),
        )
        // Suggestions
        .route(
            "/suggestions/{count_json}",
            get(routes::directory::suggestions),
        )
        // Sync devices
        .route(
            "/api/2/sync-devices/{username_json}",
            get(routes::sync::get_sync_status).post(routes::sync::update_sync_status),
        )
        .route(
            "/api/2/sync-group/{group_id}/rename",
            post(routes::sync::rename_sync_group),
        )
        // Settings
        .route(
            "/api/2/settings/{username}/{scope_json}",
            get(routes::settings::get_settings).post(routes::settings::update_settings),
        )
        // Favorites
        .route(
            "/api/2/favorites/{username_json}",
            get(routes::favorites::get_favorites),
        )
        // Chapters
        .route(
            "/api/2/chapters/{username_json}",
            get(routes::chapters::get_chapters).post(routes::chapters::update_chapters),
        )
        // Podcast lists
        .route(
            "/api/2/lists/{username}/create.json",
            post(routes::lists::create_list),
        )
        .route(
            "/api/2/lists/{username_json}",
            get(routes::lists::get_lists),
        )
        .route(
            "/api/2/lists/{username}/list/{slug_json}",
            get(routes::lists::get_list)
                .put(routes::lists::update_list)
                .delete(routes::lists::delete_list),
        )
        // Episode actions API
        .route(
            "/api/2/episodes/{username_json}",
            get(routes::episodes::download_episode_actions)
                .post(routes::episodes::upload_episode_actions),
        )
        // Episode history
        .route(
            "/api/2/history/{username_json}",
            get(routes::admin::episode_history),
        )
        // Current user info + password change + subscription upgrades (authenticated)
        .route("/api/2/me", get(routes::admin::me))
        .route("/api/2/me/in-progress", get(routes::episodes::in_progress))
        .route("/api/2/me/positions", get(routes::episodes::positions))
        .route("/api/2/me/holdings", get(routes::subscriptions::holdings))
        .route("/api/2/me/password", post(routes::admin::change_password))
        .route("/api/2/me/build", get(routes::health::build_info))
        .route("/api/2/me/segments", get(routes::segments::me_segments))
        .route("/api/2/me/skips", post(routes::skips::report_skips))
        .route("/api/2/me/listening", get(routes::listening::listening))
        .route(
            "/api/2/me/cache",
            get(routes::cache::lookup).post(routes::cache::prepare),
        )
        .route("/api/2/me/cache/{id}", get(routes::cache::by_id))
        .route("/api/2/me/cache/{id}/audio", get(routes::cache::audio))
        .route(
            "/api/2/me/analysis/requests",
            post(routes::analysis_requests::request_analysis),
        )
        .route(
            "/api/2/me/up-next",
            get(routes::up_next::list)
                .post(routes::up_next::add)
                .put(routes::up_next::reorder)
                .delete(routes::up_next::clear),
        )
        .route(
            "/api/2/me/up-next/{episode_id}",
            axum::routing::delete(routes::up_next::remove),
        )
        .route(
            "/api/2/me/segments/report",
            post(routes::segment_reports::report_segment)
                .delete(routes::segment_reports::unreport_segment),
        )
        .route(
            "/api/2/me/upgrades",
            get(routes::admin::subscription_upgrades),
        )
        // Provider podcasts the user can read, and their feed token
        .route("/api/2/me/providers", get(routes::providers::my_providers))
        .route(
            "/api/2/me/providers/{id}/podcasts",
            get(routes::providers::provider_podcasts),
        )
        .route(
            "/api/2/me/providers/{id}/icon",
            get(routes::providers::provider_icon),
        )
        .route(
            "/api/2/me/providers/resolve",
            post(routes::providers::resolve_url),
        )
        .route(
            "/api/2/me/feed-token",
            post(routes::providers::rotate_feed_token),
        )
        .route_layer(axum_mw::from_fn(middleware::auth::require_auth_layer(
            state.clone(),
        )));

    // Admin-only routes (requires auth + admin role)
    let admin = Router::new()
        .route(
            "/api/admin/users",
            get(routes::admin::list_users).post(routes::admin::create_user),
        )
        .route(
            "/api/admin/users/{username}",
            axum::routing::delete(routes::admin::delete_user),
        )
        .route(
            "/api/admin/users/{username}/activate",
            post(routes::admin::activate_user),
        )
        .route(
            "/api/admin/users/{username}/deactivate",
            post(routes::admin::deactivate_user),
        )
        .route(
            "/api/admin/users/{username}/role",
            post(routes::admin::set_user_role),
        )
        .route(
            "/api/admin/users/{username}/reset-password",
            post(routes::admin::admin_reset_password),
        )
        .route(
            "/api/admin/users/{username}/password",
            post(routes::admin::admin_set_password),
        )
        .route("/api/admin/stats", get(routes::admin::stats))
        .route(
            "/api/admin/feeds/update",
            post(routes::admin::force_feed_update),
        )
        .route(
            "/api/admin/feeds/update/single",
            post(routes::admin::force_single_feed_update),
        )
        .route("/api/admin/analysis", get(routes::analysis_admin::status))
        .route(
            "/api/admin/analysis/reanalyse",
            post(routes::analysis_admin::reanalyse),
        )
        .route(
            "/api/admin/analysis/purge",
            post(routes::analysis_admin::purge_analysis),
        )
        .route(
            "/api/admin/settings",
            get(routes::admin_settings::get_settings).put(routes::admin_settings::put_settings),
        )
        .route("/api/admin/cache", get(routes::admin_settings::get_cache))
        .route("/api/admin/images", get(routes::admin_settings::get_images))
        .route("/api/admin/features", get(routes::features::list))
        .route(
            "/api/admin/features/{id}/test",
            post(routes::features::test),
        )
        // Provider plugins: the static paths before `{id}`.
        .route(
            "/api/admin/providers",
            get(routes::providers::admin_providers),
        )
        .route(
            "/api/admin/providers/install",
            post(routes::providers::install_provider),
        )
        .route(
            "/api/admin/providers/github-token",
            put(routes::providers::set_github_token),
        )
        .route(
            "/api/admin/providers/check-updates",
            post(routes::providers::check_provider_updates),
        )
        .route(
            "/api/admin/providers/{id}",
            put(routes::providers::update_provider_settings)
                .delete(routes::providers::remove_provider),
        )
        .route(
            "/api/admin/providers/{id}/sync",
            post(routes::providers::sync_provider_now),
        )
        .route(
            "/api/admin/providers/{id}/update",
            post(routes::providers::update_provider),
        )
        .route_layer(axum_mw::from_fn(middleware::auth::require_admin_layer()))
        .route_layer(axum_mw::from_fn(middleware::auth::require_auth_layer(
            state.clone(),
        )));

    // Public routes (no auth required)
    let public = Router::new()
        .route("/health", get(routes::health::health))
        // Cached covers: public whatever RPODDER_PUBLIC_DIRECTORY says, as
        // an <img> sends no credentials (docs/specs/image-cache.md).
        .route("/api/2/images/{mac}", get(routes::images::image))
        .route(
            "/api/2/auth/{username}/logout.json",
            post(routes::auth::logout),
        )
        // User registration (public, respects RPODDER_REGISTRATION mode)
        .route("/api/2/register", post(routes::registration::register))
        // Account activation (from email link)
        .route("/api/2/activate", get(routes::admin::activate_account))
        // Password reset (public, self-service)
        .route(
            "/api/2/password-reset",
            post(routes::admin::request_password_reset),
        )
        .route(
            "/api/2/password-reset/confirm",
            post(routes::admin::confirm_password_reset),
        )
        // SSO/OAuth2 (public)
        .route("/auth/sso/login", get(routes::oauth::sso_login))
        .route("/auth/sso/callback", get(routes::oauth::sso_callback))
        .route("/auth/sso/info", get(routes::oauth::sso_info))
        // Provider podcast feeds: authenticate on their own (token, session,
        // Basic)
        .route("/feeds/{provider}/{feed}", get(providers::feed::feed))
        .route(
            "/feeds/{provider}/{podcast}/media/{episode}",
            get(providers::feed::media),
        );

    // Directory & search: public unless RPODDER_PUBLIC_DIRECTORY=false
    let directory = Router::new()
        .route("/search.json", get(routes::directory::search))
        .route("/api/2/search/all", get(routes::directory::search_all))
        .route(
            "/api/2/search/external",
            get(routes::directory::search_external),
        )
        .route("/api/2/trending", get(routes::directory::trending))
        .route("/toplist/{count_json}", get(routes::directory::toplist))
        .route(
            "/api/2/data/podcast.json",
            get(routes::directory::podcast_data),
        )
        .route(
            "/api/2/data/episode.json",
            get(routes::directory::episode_data),
        )
        .route(
            "/api/2/data/podcast/episodes.json",
            get(routes::directory::podcast_episodes),
        )
        .route("/api/2/tags/{count_json}", get(routes::directory::top_tags))
        .route(
            "/api/2/tag/{tag}/{count_json}",
            get(routes::directory::podcasts_for_tag),
        );
    let directory = if state.config.public_directory {
        directory
    } else {
        directory.route_layer(axum_mw::from_fn(middleware::auth::require_auth_layer(
            state.clone(),
        )))
    };

    #[allow(unused_mut)]
    let mut app = authenticated
        .merge(admin)
        .merge(public)
        .merge(directory)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http().make_span_with(request_span))
        .layer(ConcurrencyLimitLayer::new(200)) // Max 200 concurrent requests
        .with_state(state);

    // Embed web UI if feature is enabled
    #[cfg(feature = "web-ui")]
    {
        app = app.fallback(web_ui::serve_ui);
    }

    app
}

/// The span of a request: method and path only. The query string is left
/// out, since feed and episode URLs passed as parameters can hold tokens.
fn request_span(req: &axum::http::Request<axum::body::Body>) -> tracing::Span {
    tracing::debug_span!("request", method = %req.method(), path = %req.uri().path())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => tracing::info!("received Ctrl+C"),
        _ = terminate => tracing::info!("received SIGTERM"),
    }
}
