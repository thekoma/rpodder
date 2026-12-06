use axum::{
    Extension, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};

use rpodder_core::own_feeds::parse_own_feed;
use rpodder_core::privacy::is_likely_private_url;
use rpodder_core::repo::{EpisodeRepo, PodcastRepo, SegmentRepo, SubscriptionRepo, TagRepo};
use rpodder_core::types::{CutRow, Podcast, PodcastCuts, SegmentKind};
use rpodder_core::url::{normalize_url, podcast_key};

use crate::images::{ImageCache, cover_for, scaled_logo_for};
use crate::middleware::auth::AuthUser;
use crate::routes::analysis_requests::{AnalysisView, analysis_views};
use crate::routes::helpers::require_podcast_read;
use crate::routes::providers::podcast_provider_tag;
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

fn strip_format_suffix(s: &str) -> &str {
    s.strip_suffix(".json")
        .or_else(|| s.strip_suffix(".opml"))
        .or_else(|| s.strip_suffix(".txt"))
        .unwrap_or(s)
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct PodcastResponse {
    pub url: String,
    pub title: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    pub subscribers: i64,
    /// The publisher's logo, as the feed gives it (gpodder clients).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,
    /// mygpo's field: rpodder's 160 px copy of the logo, absolute; only with
    /// `RPODDER_BASE_URL` set (docs/specs/image-cache.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scaled_logo_url: Option<String>,
    /// The web's cover: rpodder's copy of the logo, relative (the original
    /// when the image cache is off).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The plugin that serves the podcast, on podcast.json and on the
    /// `podcast` of episodes.json only (docs/specs/providers-tessere.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<PodcastProvider>,
}

/// The `provider` of a podcast.json answer.
#[derive(Debug, Serialize)]
pub struct PodcastProvider {
    pub id: String,
    pub name: String,
    pub icon_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EpisodeResponse {
    pub title: String,
    pub url: String,
    pub podcast_title: String,
    pub podcast_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filesize: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mimetype: Option<String>,
    /// The episode's web page (`<link>`), when the feed gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Whether the episode's primary URL is a media file rather than its web
    /// page (the rule of the episode list).
    pub media: bool,
    /// The item's own cover (signed when the image cache is on); absent when
    /// the feed gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    #[serde(rename = "scale_logo")]
    pub _scale_logo: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct PodcastDataQuery {
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub struct EpisodeDataQuery {
    pub podcast: String,
    pub url: String,
}

// ---------------------------------------------------------------------------
// GET /search.json?q=query
// ---------------------------------------------------------------------------

pub async fn search(
    State(state): State<AppState>,
    Query(params): Query<SearchQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let podcasts = with_repo!(state, |repo| {
        PodcastRepo::search(&repo, &params.q, 60).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut results = podcasts_to_responses(&state, podcasts).await;
    results.truncate(20);

    Ok(Json(results))
}

// ---------------------------------------------------------------------------
// GET /api/2/search/external?q=query — search external podcast databases
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// GET /api/2/trending?lang=it&max=20 — trending podcasts from Podcast Index
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct TrendingQuery {
    pub lang: Option<String>,
    pub max: Option<u32>,
}

pub async fn trending(
    State(state): State<AppState>,
    Query(params): Query<TrendingQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let max = params.max.unwrap_or(20).clamp(1, 50);
    let results = crate::podcast_index::trending(&state.config, max, params.lang.as_deref()).await;
    Ok(Json(external_covers(state.images.as_deref(), results)))
}

pub async fn search_external(
    State(state): State<AppState>,
    Query(params): Query<SearchQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let external = crate::podcast_index::search(&state.config, &params.q).await;
    Ok(Json(external_covers(state.images.as_deref(), external)))
}

// ---------------------------------------------------------------------------
// GET /api/2/search/all?q=query — combined local + external search
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct CombinedSearchResponse {
    pub local: Vec<PodcastResponse>,
    pub external: Vec<crate::podcast_index::ExternalPodcast>,
    /// The provider podcasts the caller can read that match, by provider
    /// (docs/specs/provider-search.md); empty for an anonymous caller.
    pub providers: Vec<crate::routes::providers::SearchProvider>,
}

pub async fn search_all(
    State(state): State<AppState>,
    auth_user: Option<Extension<AuthUser>>,
    headers: HeaderMap,
    Query(params): Query<SearchQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    // The caller as `analysis_caller` finds it: the user a layer set (the
    // private directory accepts a session or Basic), otherwise the session
    // cookie only, so a public search never pays an argon2 check.
    let caller = match auth_user {
        Some(Extension(AuthUser(user))) => Some(user),
        None => crate::middleware::auth::session_user(&state, &headers).await,
    };
    let providers_future = async {
        let Some(user) = caller else {
            return Vec::new();
        };
        crate::routes::providers::search(&state, user.id, &params.q)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "provider search failed");
                Vec::new()
            })
    };

    // Run local and external search in parallel
    let local_future = async {
        let podcasts = with_repo!(state, |repo| {
            PodcastRepo::search(&repo, &params.q, 60).await
        })
        .unwrap_or_default();
        let mut results = podcasts_to_responses(&state, podcasts).await;
        results.truncate(20);
        results
    };

    let config = state.config.clone();
    let query = params.q.clone();
    let external_future = async move { crate::podcast_index::search(&config, &query).await };

    let (local, external, providers) =
        tokio::join!(local_future, external_future, providers_future);

    // Filter out external results that already exist locally
    let local_urls: std::collections::HashSet<&str> =
        local.iter().map(|p| p.url.as_str()).collect();
    let external: Vec<_> = external
        .into_iter()
        .filter(|e| !local_urls.contains(e.url.as_str()))
        .collect();
    let external = external_covers(state.images.as_deref(), external);

    // The body depends on the caller (the providers group).
    Ok((
        [(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        )],
        Json(CombinedSearchResponse {
            local,
            external,
            providers,
        }),
    ))
}

// ---------------------------------------------------------------------------
// GET /toplist/{count}.json
// ---------------------------------------------------------------------------

pub async fn toplist(
    State(state): State<AppState>,
    Path(count_raw): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let count_str = strip_format_suffix(&count_raw);
    let count: i64 = count_str.parse().unwrap_or(50);
    let count = count.clamp(1, 100);

    // Fetch more than needed because privacy filter may remove some
    let podcasts = with_repo!(state, |repo| {
        PodcastRepo::toplist(&repo, count * 3, None).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut results = podcasts_to_responses(&state, podcasts).await;
    results.truncate(count as usize);

    Ok(Json(results))
}

/// Whether a data request should read the feed now: the podcast doesn't exist
/// or its feed was never read (a feed with an empty description must not be
/// re-read on every request). Only for a logged-in caller: these routes are
/// public by default, and an anonymous request must not make the server fetch
/// an arbitrary URL (SSRF) or store a new podcast.
async fn needs_fetch(
    state: &AppState,
    headers: &HeaderMap,
    podcast: Option<&rpodder_core::types::Podcast>,
    url: &str,
) -> bool {
    let unread = match podcast {
        None => true,
        Some(p) => p.last_update.is_none() && (p.title == url || p.description.is_empty()),
    };
    unread
        && crate::middleware::auth::authenticate(state, headers)
            .await
            .is_some()
}

/// The podcast a read by URL names, and the URL that found it.
///
/// The key (`podcast_key`: normalized, and canonical without a token for an
/// own feed URL) is looked up first. The raw input is tried next, as these
/// routes did before, for rows stored under an un-normalized URL; never for an
/// own feed URL, whose rows are canonical. A found podcast must pass
/// `require_podcast_read` (404 without access); an own feed URL that finds
/// nothing is 404 at once, so it never reaches `first_read`. The returned URL
/// is the one `needs_fetch`, `first_read` and `refresh_if_stale` get: never a
/// feed token. The third value is the provider that serves the podcast found.
async fn find_for_read(
    state: &AppState,
    headers: &HeaderMap,
    raw: &str,
) -> Result<(Option<Podcast>, String, Option<String>), StatusCode> {
    let key = podcast_key(raw);
    let own = parse_own_feed(&key).is_some();
    let mut found = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &key).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(|p| (p, key.clone()));
    if found.is_none() && !own && raw != key {
        found = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, raw).await)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map(|p| (p, raw.to_string()));
    }
    match found {
        Some((podcast, url)) => {
            let provider = require_podcast_read(state, headers, podcast.id).await?;
            Ok((Some(podcast), url, provider))
        }
        None if own => Err(StatusCode::NOT_FOUND),
        None => Ok((None, key, None)),
    }
}

/// The podcast URL a read echoes back: the canonical URL, without a token,
/// for an own feed URL; anything else exactly as the client sent it.
fn echo_url(raw: &str, key: &str) -> String {
    if parse_own_feed(key).is_some() {
        key.to_string()
    } else {
        raw.to_string()
    }
}

// ---------------------------------------------------------------------------
// GET /api/2/data/podcast.json?url=X
// ---------------------------------------------------------------------------

pub async fn podcast_data(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<PodcastDataQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let (podcast, url, provider_id) = find_for_read(&state, &headers, &params.url).await?;

    let needs_fetch = needs_fetch(&state, &headers, podcast.as_ref(), &url).await;

    let podcast = if needs_fetch {
        crate::feed_updater::first_read(state.db.clone(), &url).await;
        with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &url).await)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .or(podcast)
            .ok_or(StatusCode::NOT_FOUND)?
    } else {
        // Unknown and not fetched (anonymous caller).
        podcast.ok_or(StatusCode::NOT_FOUND)?
    };

    // A fetch updates the same row, so the podcast keeps its provider.
    let provider = podcast_provider_tag(&state, provider_id.as_deref()).await;
    let echo = echo_url(&params.url, &podcast_key(&params.url));
    Ok(Json(PodcastResponse {
        provider,
        ..podcast_to_response(podcast, &echo, state.images.as_deref())
    }))
}

// ---------------------------------------------------------------------------
// GET /api/2/data/podcast/episodes.json?url=X&page=0&per_page=50
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct PodcastEpisodesQuery {
    pub url: String,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct EpisodeListItem {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub released: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mimetype: Option<String>,
    /// Primary URL of the episode: its enclosure, or its `<link>` page when the
    /// feed item has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Whether `url` is a media file (enclosure) rather than a web page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<bool>,
    /// The episode's own cover, through the image cache; absent when the
    /// item has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    /// Audio analysis found recurring segments (intro, outro, ads) in it.
    pub has_segments: bool,
    /// The episode's analysis, for an authenticated subscriber (the web UI).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<AnalysisView>,
    /// The episode's stored segments, for its cut map; same condition as
    /// `analysis`, absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_map: Option<CutMap>,
}

/// The podcast's cut totals for the caller (`SegmentRepo::podcast_cuts`).
#[derive(Debug, Serialize)]
pub struct CutSummary {
    pub podcast_id: uuid::Uuid,
    #[serde(flatten)]
    pub cuts: PodcastCuts,
}

/// One episode's segments drawn to scale on its row.
#[derive(Debug, Serialize)]
pub struct CutMap {
    /// The analysed file's length; null when the job has none.
    pub duration_ms: Option<i64>,
    pub cuts: Vec<CutView>,
}

#[derive(Debug, Serialize)]
pub struct CutView {
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: SegmentKind,
    pub reported_by_me: bool,
    pub suppressed: bool,
}

/// Whether the episode's primary URL (normalised) is its media, not the item's
/// web page: the feed parser sets `mimetype` only from an enclosure, and an
/// item without one is stored under its `<link>`.
pub(crate) fn primary_is_media(episode: &rpodder_core::types::Episode, primary: &str) -> bool {
    is_media(
        episode.mimetype.as_deref(),
        episode.link.as_deref(),
        primary,
    )
}

/// [`primary_is_media`] on the columns themselves.
pub(crate) fn is_media(mimetype: Option<&str>, link: Option<&str>, primary: &str) -> bool {
    mimetype.is_some() || link.map(normalize_url).as_deref() != Some(primary)
}

/// Groups `cut_rows` by episode, keeping each episode's rows in order; one
/// job per episode, so the first row's duration is the episode's.
fn cut_maps(rows: Vec<CutRow>) -> std::collections::HashMap<uuid::Uuid, CutMap> {
    let mut maps = std::collections::HashMap::<uuid::Uuid, CutMap>::new();
    for row in rows {
        maps.entry(row.episode_id)
            .or_insert_with(|| CutMap {
                duration_ms: row.analysed_duration_ms,
                cuts: Vec::new(),
            })
            .cuts
            .push(CutView {
                start_ms: row.start_ms,
                end_ms: row.end_ms,
                kind: row.kind,
                reported_by_me: row.reported_by_me,
                suppressed: row.suppressed,
            });
    }
    maps
}

#[derive(Debug, Serialize)]
pub struct PodcastEpisodesResponse {
    pub podcast: PodcastResponse,
    /// The feed is being re-read in the background: ask again shortly for
    /// episodes published since the last check.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refreshing: bool,
    /// The podcast's cut totals; same condition as each episode's `analysis`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_summary: Option<CutSummary>,
    pub episodes: Vec<EpisodeListItem>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
}

pub async fn podcast_episodes(
    State(state): State<AppState>,
    auth_user: Option<Extension<AuthUser>>,
    headers: HeaderMap,
    Query(params): Query<PodcastEpisodesQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let (podcast, url, provider_id) = find_for_read(&state, &headers, &params.url).await?;

    let needs_fetch = needs_fetch(&state, &headers, podcast.as_ref(), &url).await;

    let mut refreshing = false;
    let podcast = if needs_fetch {
        crate::feed_updater::first_read(state.db.clone(), &url).await;
        with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &url).await)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .or(podcast)
            .ok_or(StatusCode::NOT_FOUND)?
    } else {
        let podcast = podcast.ok_or(StatusCode::NOT_FOUND)?;
        // Opening the first page re-reads a feed that hasn't been checked for
        // a while, so new episodes show up without waiting for the updater.
        if params.page.unwrap_or(0) == 0 {
            use crate::feed_updater::{PageRefresh, refresh_if_stale};
            match refresh_if_stale(state.db.clone(), podcast.id, &url, podcast.last_update).await {
                PageRefresh::Fresh => podcast,
                PageRefresh::Pending => {
                    refreshing = true;
                    podcast
                }
                PageRefresh::Done => with_repo!(state, |repo| {
                    PodcastRepo::find_by_url(&repo, &url).await
                })
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .unwrap_or(podcast),
            }
        } else {
            podcast
        }
    };

    let page = params.page.unwrap_or(0);
    let per_page = params.per_page.unwrap_or(50).clamp(1, 100);
    let offset = page * per_page;

    let episodes = with_repo!(state, |repo| {
        EpisodeRepo::list_for_podcast(&repo, podcast.id, per_page, offset).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let episode_ids: Vec<_> = episodes.iter().map(|e| e.id).collect();
    let mut urls = with_repo!(state, |repo| {
        EpisodeRepo::primary_urls(&repo, &episode_ids).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let with_segments =
        visible_segment_counts(&state, &headers, &params.url, podcast.id, &episode_ids).await?;
    let listed: Vec<(&rpodder_core::types::Episode, Option<&str>)> = episodes
        .iter()
        .map(|e| (e, urls.get(&e.id).map(String::as_str)))
        .collect();
    let caller = auth_user.map(|Extension(AuthUser(user))| user);
    let (mut analysis, mut cuts, cut_summary) =
        match analysis_caller(&state, &headers, caller, &podcast).await? {
            Some(user) => {
                let s = state.settings.analysis();
                let today = chrono::Utc::now().date_naive();
                let views = analysis_views(&state, &s, today, &podcast, &listed).await?;
                let rows = with_repo!(state, |repo| {
                    SegmentRepo::cut_rows(&repo, &episode_ids, user.id).await
                })
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                let totals = with_repo!(state, |repo| {
                    SegmentRepo::podcast_cuts(&repo, podcast.id, user.id).await
                })
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                (
                    views,
                    cut_maps(rows),
                    Some(CutSummary {
                        podcast_id: podcast.id,
                        cuts: totals,
                    }),
                )
            }
            None => Default::default(),
        };

    let episode_items: Vec<EpisodeListItem> = episodes
        .into_iter()
        .map(|e| {
            let url = urls.remove(&e.id);
            let media = url.as_deref().map(|u| primary_is_media(&e, u));
            let cover_url = cover_for(state.images.as_deref(), e.image_url.as_deref());
            EpisodeListItem {
                cover_url,
                title: e.title,
                description: if e.description.is_empty() {
                    None
                } else {
                    Some(e.description)
                },
                released: e.released.map(|r| r.to_rfc3339()),
                duration: e.duration,
                mimetype: e.mimetype,
                url,
                media,
                has_segments: with_segments.contains_key(&e.id),
                analysis: analysis.remove(&e.id),
                cut_map: cuts.remove(&e.id),
            }
        })
        .collect();

    let provider = podcast_provider_tag(&state, provider_id.as_deref()).await;
    let echo = echo_url(&params.url, &podcast_key(&params.url));
    Ok(Json(PodcastEpisodesResponse {
        podcast: PodcastResponse {
            provider,
            ..podcast_to_response(podcast, &echo, state.images.as_deref())
        },
        refreshing,
        cut_summary,
        episodes: episode_items,
        total: 0, // TODO: count total episodes
        page,
        per_page,
    }))
}

/// Segment counts of the given episodes that this caller may know
/// about: none when analysis is off (no query runs), and none of a private
/// feed (by any of its addresses) unless the caller is logged in and
/// subscribed.
async fn visible_segment_counts(
    state: &AppState,
    headers: &HeaderMap,
    feed_url: &str,
    podcast_id: uuid::Uuid,
    episode_ids: &[uuid::Uuid],
) -> Result<std::collections::HashMap<uuid::Uuid, i64>, StatusCode> {
    if !crate::analysis::enabled(&state.config) || episode_ids.is_empty() {
        return Ok(Default::default());
    }
    let private = crate::analysis::feed_is_private(&state.db, feed_url, podcast_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if private {
        let Some(user) = crate::middleware::auth::authenticate(state, headers).await else {
            return Ok(Default::default());
        };
        let subscribed = with_repo!(state, |repo| {
            SubscriptionRepo::is_subscribed(&repo, user.id, podcast_id).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if !subscribed {
            return Ok(Default::default());
        }
    }
    with_repo!(state, |repo| {
        SegmentRepo::segment_counts(&repo, episode_ids).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// The caller who gets the analysis fields (each episode's `analysis` and
/// `cut_map`, the page's `cut_summary`): only when analysis is on and the
/// caller subscribes to the podcast. The caller is the user the auth layer
/// resolved (private directory), else the session cookie's user only: Basic
/// Auth on the public route is ignored here, so gpodder clients pay no
/// password check for fields the web UI uses.
async fn analysis_caller(
    state: &AppState,
    headers: &HeaderMap,
    caller: Option<rpodder_core::types::User>,
    podcast: &rpodder_core::types::Podcast,
) -> Result<Option<rpodder_core::types::User>, StatusCode> {
    if !crate::analysis::enabled(&state.config) {
        return Ok(None);
    }
    let caller = match caller {
        Some(user) => Some(user),
        None => crate::middleware::auth::session_user(state, headers).await,
    };
    let Some(user) = caller else {
        return Ok(None);
    };
    let subscribed = with_repo!(state, |repo| {
        SubscriptionRepo::is_subscribed(&repo, user.id, podcast.id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(subscribed.then_some(user))
}

// ---------------------------------------------------------------------------
// GET /api/2/data/episode.json?podcast=X&url=Y
// ---------------------------------------------------------------------------

/// Primary URL, title, description, link, release date, duration, file size
/// and media type of an episode, as `episode_data` reads them.
type EpRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

/// The episode of `podcast_id` stored under exactly `url` in `episode_urls`.
async fn episode_row(
    state: &AppState,
    podcast_id: uuid::Uuid,
    url: &str,
) -> Result<Option<EpRow>, StatusCode> {
    match &*state.db {
        Db::Postgres(pool) => sqlx::query_as(
            "SELECT (SELECT p.url FROM episode_urls p WHERE p.episode_id = e.id ORDER BY p.\"order\" LIMIT 1),
                    e.title, e.description, e.link, e.released::text, e.duration, e.filesize, e.mimetype,
                    e.image_url
             FROM episodes e
             JOIN episode_urls eu ON eu.episode_id = e.id
             WHERE eu.url = $1 AND e.podcast_id = $2",
        )
        .bind(url)
        .bind(podcast_id)
        .fetch_optional(pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR),
        Db::Sqlite(pool) => sqlx::query_as(
            "SELECT (SELECT p.url FROM episode_urls p WHERE p.episode_id = e.id ORDER BY p.\"order\" LIMIT 1),
                    e.title, e.description, e.link, e.released, e.duration, e.filesize, e.mimetype,
                    e.image_url
             FROM episodes e
             JOIN episode_urls eu ON eu.episode_id = e.id
             WHERE eu.url = ? AND e.podcast_id = ?",
        )
        .bind(url)
        .bind(podcast_id.to_string())
        .fetch_optional(pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// GET /api/2/data/episode.json?podcast=<feed url>&url=<episode url>
///
/// The podcast is looked up as `find_for_read` does (its key, then the URL as
/// given). The episode URL is tried as given first, and only on a miss in its
/// normalised form (the form the feed updater stores): a trailing slash, an
/// empty fragment or an upper-case host still finds the episode. `url` in the
/// answer is the episode's primary URL, and `media` says whether that URL is
/// its audio or its web page.
pub async fn episode_data(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<EpisodeDataQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let (podcast, _, _) = find_for_read(&state, &headers, &params.podcast).await?;
    let podcast = podcast.ok_or(StatusCode::NOT_FOUND)?;

    let episode = match episode_row(&state, podcast.id, &params.url).await? {
        Some(row) => Some(row),
        None => episode_row(&state, podcast.id, &normalize_url(&params.url)).await?,
    };
    // `url` is the episode's primary URL (lowest "order", as `primary_urls`
    // and History read it), the one the episode list shows, whichever of its
    // URLs the caller sent (as mygpo does).
    let (url, title, description, link, released, duration, filesize, mimetype, image_url) =
        episode.ok_or(StatusCode::NOT_FOUND)?;
    let link = link.filter(|l| !l.is_empty());
    let media = is_media(mimetype.as_deref(), link.as_deref(), &url);

    Ok(Json(EpisodeResponse {
        title,
        url,
        podcast_title: podcast.title,
        podcast_url: echo_url(&params.podcast, &podcast_key(&params.podcast)),
        description: if description.is_empty() {
            None
        } else {
            Some(description)
        },
        released,
        duration,
        filesize,
        mimetype,
        link,
        media,
        cover_url: cover_for(state.images.as_deref(), image_url.as_deref()),
    }))
}

// ---------------------------------------------------------------------------
// GET /api/2/tags/{count}.json
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct TagResponse {
    pub tag: String,
    pub usage: i64,
}

pub async fn top_tags(
    State(state): State<AppState>,
    Path(count_raw): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let count_str = strip_format_suffix(&count_raw);
    let count: i64 = count_str.parse().unwrap_or(50);
    let count = count.clamp(1, 200);

    let tags = with_repo!(state, |repo| TagRepo::top_tags(&repo, count).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let results: Vec<TagResponse> = tags
        .into_iter()
        .map(|(tag, usage)| TagResponse { tag, usage })
        .collect();

    Ok(Json(results))
}

// ---------------------------------------------------------------------------
// GET /api/2/tag/{tag}/{count}.json
// ---------------------------------------------------------------------------

pub async fn podcasts_for_tag(
    State(state): State<AppState>,
    Path((tag, count_raw)): Path<(String, String)>,
) -> Result<impl IntoResponse, StatusCode> {
    let count_str = strip_format_suffix(&count_raw);
    let count: i64 = count_str.parse().unwrap_or(50);
    let count = count.clamp(1, 100);

    let podcasts = with_repo!(state, |repo| {
        TagRepo::podcasts_for_tag(&repo, &tag, count).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let results = podcasts_to_responses(&state, podcasts).await;

    Ok(Json(results))
}

// ---------------------------------------------------------------------------
// GET /suggestions/{count}.json
// ---------------------------------------------------------------------------

pub async fn suggestions(
    State(state): State<AppState>,
    Path(count_raw): Path<String>,
    axum::Extension(auth_user): axum::Extension<crate::middleware::auth::AuthUser>,
) -> Result<impl IntoResponse, StatusCode> {
    let count_str = strip_format_suffix(&count_raw);
    let count: i64 = count_str.parse().unwrap_or(10);
    let count = count.clamp(1, 100);

    // Get user's subscribed podcast IDs
    let user_subs = with_repo!(state, |repo| {
        SubscriptionRepo::list_for_user(&repo, auth_user.0.id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let subscribed_ids: std::collections::HashSet<uuid::Uuid> =
        user_subs.iter().map(|s| s.podcast_id).collect();

    if subscribed_ids.is_empty() {
        // No subscriptions — suggest top podcasts
        let podcasts = with_repo!(state, |repo| {
            PodcastRepo::toplist(&repo, count, None).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        let results = podcasts_to_responses(&state, podcasts).await;

        return Ok(Json(results));
    }

    // Get tags from user's subscribed podcasts
    let tags: Vec<String> = match &*state.db {
        Db::Postgres(pool) => {
            let sub_ids: Vec<uuid::Uuid> = subscribed_ids.iter().copied().collect();
            let rows: Vec<(String,)> =
                sqlx::query_as("SELECT DISTINCT tag FROM tags WHERE podcast_id = ANY($1)")
                    .bind(&sub_ids)
                    .fetch_all(pool)
                    .await
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            rows.into_iter().map(|(t,)| t).collect()
        }
        Db::Sqlite(pool) => {
            // SQLite doesn't have ANY, build IN clause
            let placeholders: Vec<String> =
                subscribed_ids.iter().map(|_| "?".to_string()).collect();
            let sql = format!(
                "SELECT DISTINCT tag FROM tags WHERE podcast_id IN ({})",
                placeholders.join(",")
            );
            let mut q = sqlx::query_as::<_, (String,)>(sqlx::AssertSqlSafe(sql));
            for id in &subscribed_ids {
                q = q.bind(id.to_string());
            }
            let rows = q
                .fetch_all(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            rows.into_iter().map(|(t,)| t).collect()
        }
    };

    if tags.is_empty() {
        // No tags — fall back to toplist
        let podcasts = with_repo!(state, |repo| {
            PodcastRepo::toplist(&repo, count, None).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        let filtered: Vec<_> = podcasts
            .into_iter()
            .filter(|p| !subscribed_ids.contains(&p.id))
            .collect();
        let results = podcasts_to_responses(&state, filtered).await;

        return Ok(Json(results));
    }

    // Find podcasts with the same tags, excluding already-subscribed ones
    let suggested: Vec<rpodder_core::types::Podcast> = match &*state.db {
        Db::Postgres(pool) => {
            let sub_ids: Vec<uuid::Uuid> = subscribed_ids.iter().copied().collect();
            sqlx::query_as::<_, PodcastRow>(
                "SELECT DISTINCT p.id, p.title, p.description, p.link, p.language, p.logo_url, p.author,
                        p.subscribers, p.episode_count, p.last_update, p.update_interval_hours,
                        p.content_hash, p.etag, p.http_last_modified, p.created_at, p.updated_at
                 FROM podcasts p
                 JOIN tags t ON t.podcast_id = p.id
                 WHERE t.tag = ANY($1) AND p.id != ALL($2)
                 ORDER BY p.subscribers DESC
                 LIMIT $3",
            )
            .bind(&tags)
            .bind(&sub_ids)
            .bind(count)
            .fetch_all(pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .into_iter()
            .map(Into::into)
            .collect()
        }
        Db::Sqlite(pool) => {
            let tag_placeholders: Vec<String> = tags.iter().map(|_| "?".to_string()).collect();
            let sub_placeholders: Vec<String> =
                subscribed_ids.iter().map(|_| "?".to_string()).collect();
            let sql = format!(
                "SELECT DISTINCT p.id, p.title, p.description, p.link, p.language, p.logo_url, p.author,
                        p.subscribers, p.episode_count, p.last_update, p.update_interval_hours,
                        p.content_hash, p.etag, p.http_last_modified, p.created_at, p.updated_at
                 FROM podcasts p
                 JOIN tags t ON t.podcast_id = p.id
                 WHERE t.tag IN ({}) AND p.id NOT IN ({})
                 ORDER BY p.subscribers DESC
                 LIMIT ?",
                tag_placeholders.join(","),
                sub_placeholders.join(",")
            );
            let mut q = sqlx::query_as::<_, SqlitePodcastRow>(sqlx::AssertSqlSafe(sql));
            for tag in &tags {
                q = q.bind(tag);
            }
            for id in &subscribed_ids {
                q = q.bind(id.to_string());
            }
            q = q.bind(count);
            q.fetch_all(pool)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .into_iter()
                .map(Into::into)
                .collect()
        }
    };

    let results = podcasts_to_responses(&state, suggested).await;

    Ok(Json(results))
}

#[derive(sqlx::FromRow)]
struct SqlitePodcastRow {
    id: String,
    title: String,
    description: String,
    link: Option<String>,
    language: Option<String>,
    logo_url: Option<String>,
    author: Option<String>,
    subscribers: i64,
    episode_count: i64,
    last_update: Option<String>,
    update_interval_hours: i32,
    content_hash: i64,
    etag: Option<String>,
    http_last_modified: Option<String>,
    created_at: String,
    updated_at: String,
}

impl From<SqlitePodcastRow> for rpodder_core::types::Podcast {
    fn from(r: SqlitePodcastRow) -> Self {
        rpodder_core::types::Podcast {
            id: r.id.parse().unwrap_or_default(),
            title: r.title,
            description: r.description,
            link: r.link,
            language: r.language,
            logo_url: r.logo_url,
            author: r.author,
            subscribers: r.subscribers,
            episode_count: r.episode_count,
            last_update: r.last_update.and_then(|s| s.parse().ok()),
            update_interval_hours: r.update_interval_hours,
            content_hash: r.content_hash,
            etag: r.etag,
            http_last_modified: r.http_last_modified,
            created_at: r.created_at.parse().unwrap_or_default(),
            updated_at: r.updated_at.parse().unwrap_or_default(),
        }
    }
}

#[derive(sqlx::FromRow)]
struct PodcastRow {
    id: uuid::Uuid,
    title: String,
    description: String,
    link: Option<String>,
    language: Option<String>,
    logo_url: Option<String>,
    author: Option<String>,
    subscribers: i64,
    episode_count: i64,
    last_update: Option<chrono::DateTime<chrono::Utc>>,
    update_interval_hours: i32,
    content_hash: i64,
    etag: Option<String>,
    http_last_modified: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
}

impl From<PodcastRow> for rpodder_core::types::Podcast {
    fn from(r: PodcastRow) -> Self {
        rpodder_core::types::Podcast {
            id: r.id,
            title: r.title,
            description: r.description,
            link: r.link,
            language: r.language,
            logo_url: r.logo_url,
            author: r.author,
            subscribers: r.subscribers,
            episode_count: r.episode_count,
            last_update: r.last_update,
            update_interval_hours: r.update_interval_hours,
            content_hash: r.content_hash,
            etag: r.etag,
            http_last_modified: r.http_last_modified,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// Podcast Index results with rpodder's cover URL in `logo_url` (a web-only
/// struct).
pub(crate) fn external_covers(
    images: Option<&ImageCache>,
    list: Vec<crate::podcast_index::ExternalPodcast>,
) -> Vec<crate::podcast_index::ExternalPodcast> {
    list.into_iter()
        .map(|e| crate::podcast_index::ExternalPodcast {
            logo_url: cover_for(images, e.logo_url.as_deref()),
            ..e
        })
        .collect()
}

pub(crate) fn podcast_to_response(
    p: rpodder_core::types::Podcast,
    url_hint: &str,
    images: Option<&ImageCache>,
) -> PodcastResponse {
    PodcastResponse {
        scaled_logo_url: scaled_logo_for(images, p.logo_url.as_deref()),
        cover_url: cover_for(images, p.logo_url.as_deref()),
        url: if url_hint.is_empty() {
            String::new()
        } else {
            url_hint.to_string()
        },
        title: p.title,
        description: p.description,
        website: p.link,
        subscribers: p.subscribers,
        logo_url: p.logo_url,
        author: p.author,
        language: p.language,
        provider: None,
    }
}

/// Convert podcasts to responses, looking up feed URLs from the DB.
/// Filters out podcasts with private/token URLs.
/// Deduplicates HTTP/HTTPS variants, preferring HTTPS.
async fn podcasts_to_responses(
    state: &AppState,
    podcasts: Vec<rpodder_core::types::Podcast>,
) -> Vec<PodcastResponse> {
    let mut results: Vec<PodcastResponse> = Vec::with_capacity(podcasts.len());
    let mut seen_urls: std::collections::HashSet<String> = std::collections::HashSet::new();

    for p in podcasts {
        let url = lookup_podcast_url(state, p.id).await.unwrap_or_default();
        // Skip private feeds from public directory
        if !url.is_empty() && is_likely_private_url(&url) {
            continue;
        }

        // Dedup HTTP/HTTPS: use the URL without scheme as key
        let dedup_key = url.replacen("http://", "", 1).replacen("https://", "", 1);
        if seen_urls.contains(&dedup_key) {
            // If we already have the HTTPS version, skip this one.
            // If we have HTTP and this is HTTPS, replace it.
            if url.starts_with("https://") {
                // Replace the existing HTTP entry with this HTTPS one
                if let Some(existing) = results.iter_mut().find(|r| {
                    r.url.replacen("http://", "", 1).replacen("https://", "", 1) == dedup_key
                }) {
                    existing.url = url;
                    existing.subscribers += p.subscribers;
                }
            }
            continue;
        }
        seen_urls.insert(dedup_key);
        results.push(podcast_to_response(p, &url, state.images.as_deref()));
    }
    results
}

async fn lookup_podcast_url(state: &AppState, podcast_id: uuid::Uuid) -> Option<String> {
    let result: Option<(String,)> = match &*state.db {
        Db::Postgres(pool) => {
            sqlx::query_as("SELECT url FROM podcast_urls WHERE podcast_id = $1 AND \"order\" = 0")
                .bind(podcast_id)
                .fetch_optional(pool)
                .await
                .ok()?
        }
        Db::Sqlite(pool) => {
            sqlx::query_as("SELECT url FROM podcast_urls WHERE podcast_id = ? AND \"order\" = 0")
                .bind(podcast_id.to_string())
                .fetch_optional(pool)
                .await
                .ok()?
        }
    };
    result.map(|(url,)| url)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rpodder_core::types::Episode;
    use uuid::Uuid;

    use super::primary_is_media;

    fn episode(mimetype: Option<&str>, link: Option<&str>) -> Episode {
        Episode {
            id: Uuid::now_v7(),
            podcast_id: Uuid::now_v7(),
            guid: None,
            title: String::new(),
            description: String::new(),
            link: link.map(str::to_string),
            released: None,
            duration: None,
            filesize: None,
            mimetype: mimetype.map(str::to_string),
            image_url: None,
            content_hash: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn primary_is_media_cases() {
        let page = "https://example.com/ep1";
        // An enclosure: media whatever the link says.
        assert!(primary_is_media(
            &episode(Some("audio/mpeg"), Some(page)),
            page
        ));
        // Link-only item: stored under its link, a web page.
        assert!(!primary_is_media(&episode(None, Some(page)), page));
        // No link: the URL came from somewhere else (an action upload).
        assert!(primary_is_media(
            &episode(None, None),
            "https://cdn.example.com/a.mp3"
        ));
    }
}
