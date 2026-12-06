//! Provider routes of the HTTP API (docs/specs/provider-plugins.md, "HTTP
//! API"): the user's (the provider podcasts they can read, and their feed
//! token) and the admin's (settings, Sync now, install, update, remove, and
//! the GitHub token).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::own_feeds::FeedBase;
use rpodder_core::repo::{
    InstanceSettingsRepo, PodcastRepo, ProviderRepo, SubscriptionRepo, UserRepo,
};
use rpodder_core::types::{Podcast, ProviderAccess, ProviderRow, ProviderSettings};
use rpodder_provider_sdk::{ConfigField, FieldKind, ProcessStatus, validate_value};

use crate::filing::{catalog_key, file_letter};
use crate::images::cover_for;
use crate::middleware::auth::AuthUser;
use crate::providers::config::{effective_config, missing_required, parse_stored};
use crate::providers::icon::icon_url;
use crate::providers::install::{self, GITHUB_TOKEN_KEY, InstallError, TokenSource};
use crate::providers::{Entry, Origin, RegisterError, file_name, sync};
use crate::routes::auth::generate_token;
use crate::routes::directory::PodcastProvider;
use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

macro_rules! with_repo {
    ($state:expr, |$repo:ident| $body:expr) => {
        match &*$state.db {
            Db::Postgres(pool) => {
                let $repo = PgRepo::new(pool.clone());
                $body
            }
            Db::Sqlite(pool) => {
                let $repo = SqliteRepo::new(pool.clone());
                $body
            }
        }
    };
}

fn internal(e: AppError) -> StatusCode {
    tracing::error!(error = %e, "providers: database error");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// Covers on a closed card's strip.
const STRIP_MAX: usize = 7;
/// Rows of a catalogue page, by default and at most.
const PAGE_DEFAULT: u32 = 20;
const PAGE_MAX: u32 = 100;
/// A longer catalogue filter is cut to this many chars.
const QUERY_MAX_CHARS: usize = 200;

/// One card of the providers page (docs/specs/providers-tessere.md, route 1).
#[derive(Debug, Serialize)]
pub struct MyProvider {
    pub id: String,
    pub name: String,
    /// `/api/2/me/providers/{id}/icon?v=…`; null when the plugin has no usable
    /// icon or is not registered.
    pub icon_url: Option<String>,
    /// The card offers "Add from {name}": resolve can work for this plugin.
    pub adds_pages: bool,
    pub total: usize,
    /// Every podcast of the catalogue the user subscribes to, in catalogue
    /// order.
    pub followed: Vec<MyProviderPodcast>,
    /// The covers of the first catalogue entries that have one.
    pub strip: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct MyProviderPodcast {
    /// The canonical feed URL, as the web UI subscribes with it.
    pub url: String,
    /// `url` with the user's token, for podcast apps.
    pub feed_url: String,
    pub title: String,
    pub description: String,
    pub author: Option<String>,
    pub logo_url: Option<String>,
    /// The user subscribes to this podcast on some device, whatever URL the
    /// subscription was made with.
    pub subscribed: bool,
}

/// GET /api/2/me/providers — one card per provider the user can read, in
/// provider id order. Empty while provider feeds are off (no
/// `RPODDER_BASE_URL`).
pub async fn my_providers(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> Result<Json<Vec<MyProvider>>, StatusCode> {
    let user_id = auth_user.0.id;
    let providers = catalog(&state, user_id).await.map_err(internal)?;
    if providers.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let token = user_feed_token(&state, user_id).await.map_err(internal)?;
    let cache_on = state.cache_on().is_some();
    let mut out = Vec::with_capacity(providers.len());
    for provider in providers {
        let entry = state.providers.entry(&provider.id).await;
        let icon_url = entry
            .as_ref()
            .and_then(|e| e.icon.as_ref())
            .map(|icon| icon_url(&provider.id, icon));
        // The conditions under which resolve can work for this plugin
        // (providers/resolve.rs).
        let adds_pages = entry
            .as_ref()
            .is_some_and(|e| !e.describe.sources.is_empty() && (cache_on || !e.describe.media));
        let strip = provider
            .podcasts
            .iter()
            .filter_map(|e| cover_for(state.images.as_deref(), e.podcast.logo_url.as_deref()))
            .take(STRIP_MAX)
            .collect();
        let total = provider.podcasts.len();
        let followed = provider
            .podcasts
            .into_iter()
            .filter(|e| e.subscribed)
            .map(|entry| MyProviderPodcast {
                feed_url: format!("{}?token={token}", entry.url),
                url: entry.url,
                title: entry.podcast.title,
                description: entry.podcast.description,
                author: entry.podcast.author,
                logo_url: cover_for(state.images.as_deref(), entry.podcast.logo_url.as_deref()),
                subscribed: true,
            })
            .collect();
        out.push(MyProvider {
            id: provider.id,
            name: provider.name,
            icon_url,
            adds_pages,
            total,
            followed,
            strip,
        });
    }
    Ok(Json(out))
}

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    pub offset: Option<u32>,
    pub limit: Option<u32>,
    pub q: Option<String>,
}

/// One page of a provider's catalogue (route 2).
#[derive(Debug, Serialize)]
pub struct ProviderPodcastsPage {
    /// Podcasts in the catalogue.
    pub total: usize,
    /// Podcasts that match `q` (all of them without it).
    pub matched: usize,
    pub offset: u32,
    pub limit: u32,
    pub podcasts: Vec<CatalogRow>,
    /// Where each letter starts in the matched list.
    pub letters: Vec<LetterOffset>,
}

#[derive(Debug, Serialize)]
pub struct CatalogRow {
    pub url: String,
    pub feed_url: String,
    pub title: String,
    pub author: Option<String>,
    pub logo_url: Option<String>,
    pub subscribed: bool,
    pub letter: String,
}

#[derive(Debug, Serialize)]
pub struct LetterOffset {
    pub letter: String,
    pub offset: usize,
}

/// GET /api/2/me/providers/{id}/podcasts?offset=&limit=&q= — a page of one
/// provider's catalogue in catalogue order, filtered by `q` on the title or
/// the author. 404 while provider feeds are off and for a provider the user
/// cannot read, with the same body as an unknown id.
pub async fn provider_podcasts(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path(id): Path<String>,
    Query(page): Query<PageQuery>,
) -> Result<Json<ProviderPodcastsPage>, ApiError> {
    let user_id = auth_user.0.id;
    let Some(feed_base) = state.feed_base.as_ref() else {
        return Err(ApiError::not_found());
    };
    let allowed = with_repo!(state, |repo| ProviderRepo::user_can_access(
        &repo, &id, user_id
    )
    .await)?;
    if !allowed {
        return Err(ApiError::not_found());
    }
    let subscribed = subscribed_podcasts(&state, user_id).await?;
    let catalog = catalog_one(&state, feed_base, id, &subscribed).await?;
    let token = user_feed_token(&state, user_id).await?;

    let offset = page.offset.unwrap_or(0);
    let limit = page.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
    let needle: String = page
        .q
        .as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .take(QUERY_MAX_CHARS)
        .collect::<String>()
        .to_lowercase();
    let total = catalog.podcasts.len();
    let matched: Vec<CatalogEntry> = catalog
        .podcasts
        .into_iter()
        .filter(|entry| needle.is_empty() || matches_query(entry, &needle))
        .collect();
    let row_letters: Vec<String> = matched
        .iter()
        .map(|e| file_letter(&e.podcast.title))
        .collect();
    let mut letters: Vec<LetterOffset> = Vec::new();
    for (i, letter) in row_letters.iter().enumerate() {
        if letters.last().is_none_or(|l| &l.letter != letter) {
            letters.push(LetterOffset {
                letter: letter.clone(),
                offset: i,
            });
        }
    }
    let matched_count = matched.len();
    let podcasts = matched
        .into_iter()
        .zip(row_letters)
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(entry, letter)| CatalogRow {
            feed_url: format!("{}?token={token}", entry.url),
            url: entry.url,
            title: entry.podcast.title,
            author: entry.podcast.author,
            logo_url: cover_for(state.images.as_deref(), entry.podcast.logo_url.as_deref()),
            subscribed: entry.subscribed,
            letter,
        })
        .collect();
    Ok(Json(ProviderPodcastsPage {
        total,
        matched: matched_count,
        offset,
        limit,
        podcasts,
        letters,
    }))
}

/// GET /api/2/me/providers/{id}/icon — the plugin's icon, for a user who can
/// read the provider. The page asks with `?v=`, which changes with the bytes,
/// so the answer is cached for good. 404 with an empty body when the user has
/// no access, the plugin is not registered or it has no usable icon.
pub async fn provider_icon(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Path(id): Path<String>,
) -> Response {
    let allowed = with_repo!(state, |repo| ProviderRepo::user_can_access(
        &repo,
        &id,
        auth_user.0.id
    )
    .await);
    match allowed {
        Ok(true) => {}
        Ok(false) => return StatusCode::NOT_FOUND.into_response(),
        Err(e) => return internal(e).into_response(),
    }
    let Some(entry) = state.providers.entry(&id).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(icon) = entry.icon.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, icon.content_type),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        icon.bytes.clone(),
    )
        .into_response()
}

/// The `provider` object of podcast.json for a podcast that `provider_id`
/// serves: name and icon from the registry, or the id as the name when the
/// plugin is not registered. Reads only the registry.
pub(crate) async fn podcast_provider_tag(
    state: &AppState,
    provider_id: Option<&str>,
) -> Option<PodcastProvider> {
    let id = provider_id?;
    let entry = state.providers.entry(id).await;
    Some(PodcastProvider {
        id: id.to_owned(),
        name: entry
            .as_ref()
            .map_or_else(|| id.to_owned(), |e| e.describe.name.clone()),
        icon_url: entry
            .as_ref()
            .and_then(|e| e.icon.as_ref())
            .map(|icon| icon_url(id, icon)),
    })
}

/// A provider podcast the user can read, with its canonical feed URL.
pub(crate) struct CatalogEntry {
    pub url: String,
    pub podcast: Podcast,
    pub subscribed: bool,
}

/// The podcasts of one provider the user can read.
pub(crate) struct Catalog {
    pub id: String,
    pub name: String,
    pub podcasts: Vec<CatalogEntry>,
}

/// The provider podcasts `user_id` can read, by provider (every accessible
/// provider, which has at least one podcast), each in catalogue order
/// (`crate::filing`). Empty when provider feeds are off. Never reads or
/// creates the user's feed token, so a search can call it.
pub(crate) async fn catalog(state: &AppState, user_id: Uuid) -> Result<Vec<Catalog>, AppError> {
    let Some(feed_base) = state.feed_base.as_ref() else {
        return Ok(Vec::new());
    };
    let ids = with_repo!(state, |repo| ProviderRepo::accessible_providers(
        &repo, user_id
    )
    .await)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let subscribed = subscribed_podcasts(state, user_id).await?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        out.push(catalog_one(state, feed_base, id, &subscribed).await?);
    }
    Ok(out)
}

/// The ids of the podcasts the user subscribes to on any device.
async fn subscribed_podcasts(state: &AppState, user_id: Uuid) -> Result<HashSet<Uuid>, AppError> {
    Ok(with_repo!(state, |repo| SubscriptionRepo::list_for_user(
        &repo, user_id
    )
    .await)?
    .into_iter()
    .map(|s| s.podcast_id)
    .collect())
}

/// One provider's podcasts that exist (its `provider_podcasts` rows, then one
/// `find_by_ids`), sorted by title in catalogue order, ties by canonical url.
/// `name` is the registered `describe.name`, or `id` when the plugin is not
/// registered.
async fn catalog_one(
    state: &AppState,
    feed_base: &FeedBase,
    id: String,
    subscribed: &HashSet<Uuid>,
) -> Result<Catalog, AppError> {
    let name = match state.providers.entry(&id).await {
        Some(entry) => entry.describe.name.clone(),
        None => id.clone(),
    };
    let rows = with_repo!(state, |repo| ProviderRepo::provider_podcasts(&repo, &id)
        .await)?;
    let podcast_ids: Vec<Uuid> = rows.iter().map(|r| r.podcast_id).collect();
    let mut podcasts: HashMap<Uuid, Podcast> =
        with_repo!(state, |repo| PodcastRepo::find_by_ids(&repo, &podcast_ids)
            .await)?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let mut list: Vec<CatalogEntry> = rows
        .iter()
        .filter_map(|row| {
            let podcast = podcasts.remove(&row.podcast_id)?;
            Some(CatalogEntry {
                url: feed_base.feed_url(&id, &row.external_id),
                subscribed: subscribed.contains(&podcast.id),
                podcast,
            })
        })
        .collect();
    list.sort_by_cached_key(|e| (catalog_key(&e.podcast.title), e.url.clone()));
    Ok(Catalog {
        id,
        name,
        podcasts: list,
    })
}

/// Whether the title or the author contains `needle`, which is lowercase.
fn matches_query(entry: &CatalogEntry, needle: &str) -> bool {
    entry.podcast.title.to_lowercase().contains(needle)
        || entry
            .podcast
            .author
            .as_deref()
            .is_some_and(|a| a.to_lowercase().contains(needle))
}

/// Most matches a search lists per provider.
const SEARCH_MATCHES_PER_PROVIDER: usize = 20;

#[derive(Debug, Serialize)]
pub struct SearchProvider {
    pub id: String,
    pub name: String,
    pub podcasts: Vec<SearchProviderPodcast>,
}

#[derive(Debug, Serialize)]
pub struct SearchProviderPodcast {
    /// The canonical feed URL, never with a token.
    pub url: String,
    pub title: String,
    pub description: String,
    pub author: Option<String>,
    pub logo_url: Option<String>,
    pub subscribed: bool,
}

/// The provider podcasts `user_id` can read whose title or author contains
/// `query` (case-insensitive), at most 20 per provider in catalogue order; a
/// provider without a match is left out (docs/specs/provider-search.md).
pub(crate) async fn search(
    state: &AppState,
    user_id: Uuid,
    query: &str,
) -> Result<Vec<SearchProvider>, AppError> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    Ok(catalog(state, user_id)
        .await?
        .into_iter()
        .filter_map(|provider| {
            let podcasts: Vec<SearchProviderPodcast> = provider
                .podcasts
                .into_iter()
                .filter(|entry| matches_query(entry, &needle))
                .take(SEARCH_MATCHES_PER_PROVIDER)
                .map(|entry| SearchProviderPodcast {
                    url: entry.url,
                    title: entry.podcast.title,
                    description: entry.podcast.description,
                    author: entry.podcast.author,
                    logo_url: cover_for(state.images.as_deref(), entry.podcast.logo_url.as_deref()),
                    subscribed: entry.subscribed,
                })
                .collect();
            (!podcasts.is_empty()).then_some(SearchProvider {
                id: provider.id,
                name: provider.name,
                podcasts,
            })
        })
        .collect())
}

#[derive(Debug, Serialize)]
pub struct FeedTokenResponse {
    pub token: String,
}

/// POST /api/2/me/feed-token — a new feed token for the user. Every link
/// with the old one stops working (401).
pub async fn rotate_feed_token(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
) -> Result<Json<FeedTokenResponse>, StatusCode> {
    let user_id = auth_user.0.id;
    let token = generate_token();
    with_repo!(state, |repo| {
        ProviderRepo::rotate_feed_token(&repo, user_id, &token, Utc::now()).await
    })
    .map_err(internal)?;
    Ok(Json(FeedTokenResponse { token }))
}

/// The user's feed token, created on first use.
async fn user_feed_token(state: &AppState, user_id: Uuid) -> Result<String, AppError> {
    let candidate = generate_token();
    with_repo!(state, |repo| {
        ProviderRepo::feed_token(&repo, user_id, &candidate, Utc::now()).await
    })
}

#[derive(Debug, Deserialize)]
pub struct ResolveBody {
    pub url: String,
}

/// POST /api/2/me/providers/resolve `{"url": ...}`: the URL turned into a
/// provider podcast by the plugin that claims its host
/// (docs/specs/provider-media.md, "Resolve"). Errors are
/// `{"error": code, "message": text}`.
pub async fn resolve_url(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Json(body): Json<ResolveBody>,
) -> Result<Json<crate::providers::resolve::Resolved>, ApiError> {
    use crate::providers::resolve::{ResolveFailure, resolve};

    match resolve(&state, auth_user.0.id, &body.url).await {
        Ok(r) => Ok(Json(r)),
        Err(failure) => Err(match failure {
            ResolveFailure::NoProvider => ApiError::new(
                StatusCode::NOT_FOUND,
                "no_provider",
                "No plugin handles this address.",
            ),
            ResolveFailure::Unavailable => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "provider_unavailable",
                "The plugin for this address is not available right now.",
            ),
            ResolveFailure::CacheOff => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "cache_off",
                "Episodes from this plugin need the episode cache, which is off.",
            ),
            ResolveFailure::RateLimited => ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "Too many attempts, try again in a while.",
            ),
            ResolveFailure::NotResolvable => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "not_resolvable",
                "The plugin cannot add this address.",
            ),
            ResolveFailure::Full => ApiError::new(
                StatusCode::CONFLICT,
                "provider_full",
                "This plugin already holds as many podcasts as it can.",
            ),
            ResolveFailure::Internal => ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error",
            ),
        }),
    }
}

/// Whether the user can read at least one provider that has podcasts (the
/// `providers` flag of `GET /api/2/me`). False while provider feeds are off,
/// since the page would be empty, and on a database error, which is logged.
pub async fn has_providers(state: &AppState, user_id: Uuid) -> bool {
    if state.feed_base.is_none() {
        return false;
    }
    match with_repo!(state, |repo| ProviderRepo::accessible_providers(
        &repo, user_id
    )
    .await)
    {
        Ok(ids) => !ids.is_empty(),
        Err(e) => {
            tracing::warn!(error = %e, "providers: accessible providers not read");
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Admin
// ---------------------------------------------------------------------------

/// An error of the admin provider routes: `{"error": code, "message": text}`,
/// plus `fields` for the 422 codes about config keys.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    fields: Option<Vec<String>>,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            fields: None,
        }
    }

    fn with_fields(mut self, fields: Vec<String>) -> Self {
        self.fields = Some(fields);
        self
    }

    fn not_found() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "no provider has this id",
        )
    }

    fn not_loaded() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "not_loaded",
            "the plugin of this provider is not loaded",
        )
    }

    fn busy() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "busy",
            "the provider is syncing, or another install, update or removal is running; try again shortly",
        )
    }
}

impl From<AppError> for ApiError {
    fn from(e: AppError) -> Self {
        tracing::error!(error = %e, "providers: database error");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal error",
        )
    }
}

impl From<InstallError> for ApiError {
    fn from(e: InstallError) -> Self {
        if let InstallError::Internal(inner) = e {
            return inner.into();
        }
        Self::new(e.status(), e.code(), e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({ "error": self.code, "message": self.message });
        if let Some(fields) = self.fields {
            body["fields"] = Value::from(fields);
        }
        (self.status, Json(body)).into_response()
    }
}

#[derive(Debug, Serialize)]
pub struct AdminProviders {
    pub feeds_enabled: bool,
    pub dir: String,
    /// Where the active GitHub token comes from: `"saved"`, `"environment"`
    /// or null. Never the token.
    pub github_token_source: Option<TokenSource>,
    /// Whether `RPODDER_GITHUB_TOKEN` is set, so the form can say that Clear
    /// goes back to it. Never the value.
    pub github_token_env: bool,
    pub providers: Vec<AdminProvider>,
}

#[derive(Debug, Serialize)]
pub struct Attention {
    pub reason: String,
    pub detail: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Health {
    pub status: String,
    pub message: Option<String>,
    pub checked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct AdminProvider {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub origin: &'static str,
    pub repo: Option<String>,
    pub installed_tag: Option<String>,
    pub latest_tag: Option<String>,
    pub update_available: bool,
    /// The last time the latest release was read.
    pub latest_checked_at: Option<DateTime<Utc>>,
    pub process: Option<&'static str>,
    pub process_message: Option<String>,
    pub config_version: Option<u32>,
    pub enabled: bool,
    pub access: ProviderAccess,
    pub users: Vec<String>,
    pub attention: Option<Attention>,
    pub config_fields: Vec<ConfigField>,
    /// One key per schema field; a secret is always null.
    pub config: Map<String, Value>,
    pub secrets_set: Vec<String>,
    pub health: Option<Health>,
    pub syncing: bool,
    pub last_sync_at: Option<DateTime<Utc>>,
    pub last_sync_error: Option<String>,
    pub last_sync_report: Option<Value>,
    pub podcasts: usize,
}

/// User id → username, from one `UserRepo::list_all` per request.
type Usernames = HashMap<Uuid, String>;

async fn usernames(state: &AppState) -> Result<Usernames, ApiError> {
    let users = with_repo!(state, |repo| UserRepo::list_all(&repo).await)?;
    Ok(users.into_iter().map(|u| (u.id, u.username)).collect())
}

async fn provider_row(state: &AppState, id: &str) -> Result<ProviderRow, ApiError> {
    with_repo!(state, |repo| ProviderRepo::get_provider(&repo, id).await)?
        .ok_or_else(ApiError::not_found)
}

/// The admin card of one provider row, with its entry when the plugin is
/// loaded.
async fn admin_provider(
    state: &AppState,
    row: ProviderRow,
    entry: Option<&Entry>,
    names: &Usernames,
) -> Result<AdminProvider, ApiError> {
    let ids = with_repo!(state, |repo| ProviderRepo::provider_users(&repo, &row.id)
        .await)?;
    let mut users: Vec<String> = ids.iter().filter_map(|id| names.get(id).cloned()).collect();
    users.sort_by_key(|name| name.to_lowercase());
    let podcasts = with_repo!(state, |repo| ProviderRepo::provider_podcasts(
        &repo, &row.id
    )
    .await)?
    .len();

    let stored = parse_stored(&row.config).unwrap_or_default();
    let (config_fields, config, secrets_set) = match entry {
        Some(entry) => {
            let fields = entry.describe.config.clone();
            let effective = effective_config(&stored, &fields);
            let mut config = Map::new();
            let mut secrets_set = Vec::new();
            for field in &fields {
                let value = effective.get(&field.key);
                if field.kind == FieldKind::Secret {
                    if value.is_some() {
                        secrets_set.push(field.key.clone());
                    }
                    config.insert(field.key.clone(), Value::Null);
                } else {
                    config.insert(field.key.clone(), value.cloned().unwrap_or(Value::Null));
                }
            }
            (fields, config, secrets_set)
        }
        None => (Vec::new(), Map::new(), Vec::new()),
    };
    let (origin, process, process_message) = match entry.map(|e| &e.origin) {
        None => ("missing", None, None),
        Some(Origin::BuiltIn) => ("builtin", None, None),
        Some(Origin::External { process, .. }) => {
            let origin = if row.install_repo.is_some() {
                "github"
            } else {
                "file"
            };
            match process.status() {
                ProcessStatus::Running => (origin, Some("running"), None),
                ProcessStatus::Down { last_error } => (origin, Some("down"), Some(last_error)),
            }
        }
    };
    let update_available = matches!(
        (&row.latest_tag, &row.install_tag),
        (Some(latest), Some(installed)) if latest != installed
    );
    Ok(AdminProvider {
        name: entry.map_or_else(|| row.id.clone(), |e| e.describe.name.clone()),
        version: entry.map(|e| e.describe.version.clone()),
        origin,
        repo: row.install_repo,
        installed_tag: row.install_tag,
        latest_tag: row.latest_tag,
        update_available,
        latest_checked_at: row.latest_checked_at,
        process,
        process_message,
        config_version: entry.map(|e| e.describe.config_version),
        enabled: row.enabled,
        access: row.access,
        users,
        attention: row.disabled_reason.map(|reason| Attention {
            reason,
            detail: row.disabled_detail,
        }),
        config_fields,
        config,
        secrets_set,
        health: row.health.map(|status| Health {
            status,
            message: row.health_message,
            checked_at: row.health_checked_at,
        }),
        syncing: entry.is_some_and(|e| e.sync_lock.try_lock().is_err()),
        last_sync_at: row.last_sync_at,
        last_sync_error: row.last_sync_error,
        last_sync_report: row
            .last_sync_report
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok()),
        podcasts,
        id: row.id,
    })
}

/// The card of provider `id`, read again.
async fn card(state: &AppState, id: &str) -> Result<AdminProvider, ApiError> {
    let row = provider_row(state, id).await?;
    let entry = state.providers.entry(id).await;
    let names = usernames(state).await?;
    admin_provider(state, row, entry.as_deref(), &names).await
}

/// GET /api/admin/providers
pub async fn admin_providers(
    State(state): State<AppState>,
) -> Result<Json<AdminProviders>, ApiError> {
    Ok(Json(admin_list(&state).await?))
}

/// Every plugin row sorted by id, with the token's source.
async fn admin_list(state: &AppState) -> Result<AdminProviders, ApiError> {
    let mut rows = with_repo!(state, |repo| ProviderRepo::list_providers(&repo).await)?;
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    let names = usernames(state).await?;
    let mut providers = Vec::with_capacity(rows.len());
    for row in rows {
        let entry = state.providers.entry(&row.id).await;
        providers.push(admin_provider(state, row, entry.as_deref(), &names).await?);
    }
    let github_token_source = install::github_token(state)
        .await?
        .map(|(_, source)| source);
    Ok(AdminProviders {
        feeds_enabled: state.feed_base.is_some(),
        dir: state.providers.dir().display().to_string(),
        github_token_source,
        github_token_env: !state.config.github_token.is_empty(),
        providers,
    })
}

#[derive(Debug, Serialize)]
pub struct CheckUpdatesResponse {
    pub check: install::UpdateCheck,
    pub list: AdminProviders,
}

/// POST /api/admin/providers/check-updates: reads the latest release of each
/// plugin installed from GitHub now, then answers with the summary and the
/// fresh list. 409 `busy` while another check runs; failures are in the
/// summary, with a 200.
pub async fn check_provider_updates(
    State(state): State<AppState>,
) -> Result<Json<CheckUpdatesResponse>, ApiError> {
    let check = {
        let _check = state
            .providers
            .update_check_lock()
            .try_lock()
            .map_err(|_| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    "busy",
                    "An update check is already running.",
                )
            })?;
        install::check_updates(&state).await
    };
    let list = admin_list(&state).await?;
    Ok(Json(CheckUpdatesResponse { check, list }))
}

#[derive(Debug, Deserialize)]
pub struct SettingsPatch {
    pub enabled: Option<bool>,
    pub access: Option<ProviderAccess>,
    pub users: Option<Vec<String>>,
    pub config: Option<Map<String, Value>>,
}

/// `stored` with the PUT's `config` applied: for a secret, null keeps it,
/// `""` clears it and any other string sets it; for the other kinds null
/// unsets it and any other value must pass `validate_value`.
fn patch_config(
    stored: &Map<String, Value>,
    patch: &Map<String, Value>,
    fields: &[ConfigField],
) -> Result<Map<String, Value>, ApiError> {
    let unknown: Vec<String> = patch
        .keys()
        .filter(|key| !fields.iter().any(|f| &f.key == *key))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_field",
            format!("not in this plugin's settings: {}", unknown.join(", ")),
        )
        .with_fields(unknown));
    }
    let mut out = stored.clone();
    let mut invalid = Vec::new();
    let mut problems = Vec::new();
    for field in fields {
        let Some(value) = patch.get(&field.key) else {
            continue;
        };
        let secret = field.kind == FieldKind::Secret;
        match value {
            Value::Null if secret => {}
            Value::Null => {
                out.remove(&field.key);
            }
            Value::String(text) if secret && text.is_empty() => {
                out.remove(&field.key);
            }
            value => match validate_value(field, value) {
                Ok(()) => {
                    out.insert(field.key.clone(), value.clone());
                }
                Err(problem) => {
                    invalid.push(field.key.clone());
                    problems.push(problem);
                }
            },
        }
    }
    if !invalid.is_empty() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_value",
            problems.join("; "),
        )
        .with_fields(invalid));
    }
    Ok(out)
}

/// The ids of `names`, compared case-insensitively with the usernames.
fn user_ids(names: &[String], users: &Usernames) -> Result<Vec<Uuid>, ApiError> {
    let by_name: HashMap<String, Uuid> = users
        .iter()
        .map(|(id, name)| (name.to_lowercase(), *id))
        .collect();
    let mut ids = Vec::new();
    let mut unknown = Vec::new();
    for name in names {
        match by_name.get(&name.to_lowercase()) {
            Some(id) if !ids.contains(id) => ids.push(*id),
            Some(_) => {}
            None => unknown.push(name.clone()),
        }
    }
    if unknown.is_empty() {
        Ok(ids)
    } else {
        Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_user",
            format!("no such user: {}", unknown.join(", ")),
        ))
    }
}

/// Spawns `sync_provider` with a guard already taken, and logs how it ended.
fn spawn_sync(
    state: &AppState,
    entry: Arc<Entry>,
    guard: tokio::sync::OwnedMutexGuard<()>,
    all_due: bool,
) {
    let state = state.clone();
    tokio::spawn(async move {
        let id = entry.describe.id.clone();
        let result = sync::sync_provider(&state, entry, guard, all_due).await;
        sync::log_result(&id, &result);
    });
}

/// PUT /api/admin/providers/{id}
pub async fn update_provider_settings(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<SettingsPatch>,
) -> Result<Json<AdminProvider>, ApiError> {
    let row = provider_row(&state, &id).await?;
    let entry = state.providers.entry(&id).await;
    if entry.is_none() && (patch.config.is_some() || patch.enabled == Some(true)) {
        return Err(ApiError::not_loaded());
    }
    let names = usernames(&state).await?;
    let fields = entry
        .as_ref()
        .map(|e| e.describe.config.clone())
        .unwrap_or_default();

    let stored = parse_stored(&row.config).unwrap_or_default();
    let (config, config_text) = match &patch.config {
        Some(changes) => {
            let config = patch_config(&stored, changes, &fields)?;
            let text =
                serde_json::to_string(&config).map_err(|e| AppError::Internal(e.to_string()))?;
            (config, text)
        }
        None => (stored, row.config.clone()),
    };
    let users = match &patch.users {
        Some(list) => user_ids(list, &names)?,
        None => with_repo!(state, |repo| ProviderRepo::provider_users(&repo, &id).await)?,
    };
    let enabled = patch.enabled.unwrap_or(row.enabled);
    if enabled && entry.is_some() {
        let missing = missing_required(&fields, &effective_config(&config, &fields));
        if !missing.is_empty() {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "missing_config",
                format!("needs a value: {}", missing.join(", ")),
            )
            .with_fields(missing));
        }
    }
    let turned_on = enabled && !row.enabled;
    let retry = turned_on || patch.config.as_ref().is_some_and(|c| !c.is_empty());
    let settings = ProviderSettings {
        enabled,
        access: patch.access.unwrap_or(row.access),
        config: config_text,
        users,
    };
    with_repo!(state, |repo| ProviderRepo::update_provider_settings(
        &repo,
        &id,
        &settings,
        retry,
        Utc::now()
    )
    .await)?;
    tracing::info!(provider = %id, enabled, "provider settings saved");

    // Taken before the card is built, so it already shows the sync.
    let mut started = None;
    if let Some(entry) = entry.filter(|_| retry && enabled && state.feed_base.is_some())
        && let Some(guard) = state.providers.lock_current(&entry).await
    {
        started = Some((entry, guard));
    }
    let response = card(&state, &id).await;
    if let Some((entry, guard)) = started {
        spawn_sync(&state, entry, guard, turned_on);
    }
    Ok(Json(response?))
}

/// POST /api/admin/providers/{id}/sync
pub async fn sync_provider_now(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<AdminProvider>), ApiError> {
    if state.feed_base.is_none() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "no_base_url",
            "provider feeds are off: RPODDER_BASE_URL is not set",
        ));
    }
    let row = provider_row(&state, &id).await?;
    let entry = state
        .providers
        .entry(&id)
        .await
        .ok_or_else(ApiError::not_loaded)?;
    if !row.enabled {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "disabled",
            "the provider is not enabled",
        ));
    }
    let guard = state
        .providers
        .lock_current(&entry)
        .await
        .ok_or_else(ApiError::busy)?;
    let response = card(&state, &id).await;
    spawn_sync(&state, entry, guard, true);
    Ok((StatusCode::ACCEPTED, Json(response?)))
}

#[derive(Debug, Deserialize)]
pub struct InstallRequest {
    pub repo: String,
    #[serde(default)]
    pub accept: bool,
    #[serde(default)]
    pub replace_builtin: bool,
}

/// POST /api/admin/providers/install
pub async fn install_provider(
    State(state): State<AppState>,
    Json(body): Json<InstallRequest>,
) -> Result<Json<AdminProvider>, ApiError> {
    if !body.accept {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "accept_required",
            "confirm that the plugin runs with rpodder's permissions",
        ));
    }
    let entry = install::install(&state, &body.repo, None, body.replace_builtin).await?;
    Ok(Json(card(&state, &entry.describe.id).await?))
}

/// POST /api/admin/providers/{id}/update
pub async fn update_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AdminProvider>, ApiError> {
    provider_row(&state, &id).await?;
    let entry = install::update(&state, &id).await?;
    Ok(Json(card(&state, &entry.describe.id).await?))
}

/// DELETE /api/admin/providers/{id}: stops and deletes an external plugin,
/// keeps its row and mappings, and registers the built-in with the same id
/// again if there is one.
pub async fn remove_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    provider_row(&state, &id).await?;
    let providers = &state.providers;
    let _install = providers
        .install_lock()
        .try_lock()
        .map_err(|_| ApiError::busy())?;
    let entry = providers
        .entry(&id)
        .await
        .ok_or_else(ApiError::not_loaded)?;
    let Origin::External { path, .. } = &entry.origin else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "builtin",
            "a built-in provider cannot be removed",
        ));
    };
    let _guard = entry
        .sync_lock
        .clone()
        .try_lock_owned()
        .map_err(|_| ApiError::busy())?;
    // The install metadata goes first: if that write fails, nothing has
    // changed and DELETE can simply be retried.
    with_repo!(state, |repo| ProviderRepo::set_install(
        &repo,
        &id,
        None,
        None,
        Utc::now()
    )
    .await)?;
    // Then the file: if it can't be deleted, the plugin stays registered and
    // running (its card shows it as a file, not a GitHub install), and DELETE
    // can be retried. A running process keeps its deleted executable.
    let name = file_name(path);
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "download_failed",
                format!("cannot delete the file {name}: {e}"),
            ));
        }
        _ => {}
    }
    providers.unregister(&id).await;
    // A leftover state directory doesn't block the removal.
    match std::fs::remove_dir_all(providers.state_dir(&name)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(provider = %id, error = %e, "cannot delete the plugin's state directory");
        }
        _ => {}
    }
    tracing::info!(provider = %id, "provider removed");
    if let Some(builtin) = providers.builtin(&id) {
        match providers
            .register(&state.db, builtin, Origin::BuiltIn)
            .await
        {
            Ok(_) => {}
            Err(RegisterError::Invalid(problem)) => {
                return Err(ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "incompatible",
                    problem,
                ));
            }
            Err(RegisterError::Db(e)) => return Err(e.into()),
            Err(RegisterError::Shadowed) => {
                return Err(AppError::Internal("built-in shadowed".into()).into());
            }
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct GithubTokenRequest {
    pub token: Option<String>,
}

/// PUT /api/admin/providers/github-token: stored in `instance_settings`
/// under `state.github_token`; null (or a blank string) removes it, and a
/// value that cannot go in an HTTP header is refused with 400
/// `invalid_token`. It takes the place of `RPODDER_GITHUB_TOKEN`. Never
/// returned by any route.
pub async fn set_github_token(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Json(body): Json<GithubTokenRequest>,
) -> Result<StatusCode, ApiError> {
    let token = match body.token.as_deref().map(crate::config::clean_token) {
        Some((_, true)) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_token",
                "A GitHub token holds only visible characters, without spaces.",
            ));
        }
        Some((token, false)) => Some(token).filter(|t| !t.is_empty()),
        None => None,
    };
    let (sets, removes) = match &token {
        Some(token) => (
            vec![(
                GITHUB_TOKEN_KEY.to_owned(),
                serde_json::to_string(token).map_err(|e| AppError::Internal(e.to_string()))?,
            )],
            Vec::new(),
        ),
        None => (Vec::new(), vec![GITHUB_TOKEN_KEY.to_owned()]),
    };
    let by = auth_user.0.id;
    with_repo!(state, |repo| InstanceSettingsRepo::apply_settings(
        &repo,
        &sets,
        &removes,
        Some(by),
        Utc::now()
    )
    .await)?;
    tracing::info!(%by, set = token.is_some(), "providers: GitHub token saved");
    Ok(StatusCode::NO_CONTENT)
}
