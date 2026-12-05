//! `GET /feeds/{provider}/{feed}`: the RSS 2.0 feed of a provider podcast
//! (docs/specs/provider-plugins.md, "The feed route"), and
//! `GET /feeds/{provider}/{podcast}/media/{episode}`: the audio of an episode
//! rpodder fetches through the plugin (docs/specs/provider-media.md, "Media
//! route"). Public routes that authenticate on their own: the `token` of the
//! link, else a session cookie, else HTTP Basic.
//!
//! Without `?token=` the body is the same for every user and holds no token;
//! with it, enclosures of episodes rpodder fetches through the plugin carry
//! that token. The request span logs only method and path, so tokens never
//! reach rpodder's logs.

use std::fmt::Write as _;

use axum::{
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use serde::Deserialize;

use rpodder_core::own_feeds::parse_own_media;
use rpodder_core::repo::{
    EpisodeCacheRepo, EpisodeRepo, PodcastRepo, ProviderRepo, SubscriptionRepo,
};
use rpodder_core::types::{CacheEntry, CacheState, Episode, Podcast, User};

use crate::cache::store::{Playback, Presence};
use crate::cache::{Claim, EpisodeCache, MAX_PREPARING_PER_USER};
use crate::feed_updater::MAX_EPISODES_PER_FEED;
use crate::middleware::auth::authenticate;
use crate::routes::cache::serve_ready;
use crate::routes::helpers::xml_escape;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct FeedQuery {
    pub token: Option<String>,
}

const CHALLENGE: &str = "Basic realm=\"rpodder\"";

pub async fn feed(
    State(state): State<AppState>,
    Path((provider, feed)): Path<(String, String)>,
    Query(query): Query<FeedQuery>,
    headers: HeaderMap,
) -> Response {
    match serve(&state, &provider, &feed, query.token.as_deref(), &headers).await {
        Ok(response) => response,
        Err(status) => status.into_response(),
    }
}

/// A recent failure is answered without a new download for this long.
const FAILED_RECENTLY: chrono::Duration = chrono::Duration::hours(1);
/// `Retry-After` while a download runs (and for HEAD, which never starts one).
const RETRY_PREPARING: &str = "30";
/// `Retry-After` when the requester's downloads or the queue are full.
const RETRY_BUSY: &str = "120";
/// `Retry-After` after a recent failure.
const RETRY_FAILED: &str = "3600";

/// `GET` and `HEAD /feeds/{provider}/{podcast}/media/{episode}`: the audio of
/// an episode only the plugin can fetch, from the episode cache. Serving a
/// cached file needs access to the plugin; starting a download also needs a
/// subscription to the podcast. Every response is `Cache-Control: private`,
/// and the 503s are `no-store`.
pub async fn media(
    State(state): State<AppState>,
    Path((provider, podcast, episode)): Path<(String, String, String)>,
    Query(query): Query<FeedQuery>,
    req: Request,
) -> Response {
    let mut response = match serve_media(
        &state,
        &provider,
        &podcast,
        &episode,
        query.token.as_deref(),
        req,
    )
    .await
    {
        Ok(response) => response,
        Err(status) => status.into_response(),
    };
    let cache_control = if response.status() == StatusCode::SERVICE_UNAVAILABLE {
        "private, no-store"
    } else {
        "private"
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response
}

fn unavailable(retry_after: Option<&'static str>) -> Response {
    match retry_after {
        Some(seconds) => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, seconds)],
        )
            .into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The steps of docs/specs/provider-media.md, "Media route". axum's `Path`
/// already percent-decoded the three segments.
async fn serve_media(
    state: &AppState,
    provider: &str,
    podcast_id: &str,
    episode_id: &str,
    token: Option<&str>,
    req: Request,
) -> Result<Response, StatusCode> {
    let db = &*state.db;
    // 1-3: the base, the reader, access to the plugin.
    let Some(feed_base) = state.feed_base.as_ref() else {
        return Err(StatusCode::NOT_FOUND);
    };
    let Some(user) = feed_user(state, token, req.headers()).await? else {
        return Ok((
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, CHALLENGE)],
        )
            .into_response());
    };
    let allowed = with_repo!(db, |repo| ProviderRepo::user_can_access(
        &repo, provider, user.id
    )
    .await)
    .map_err(internal)?;
    if !allowed {
        return Err(StatusCode::FORBIDDEN);
    }

    // 4-5: the mapped podcast and the episode at this media URL.
    let podcast =
        mapped_podcast(state, provider, &feed_base.feed_url(provider, podcast_id)).await?;
    let primary = feed_base.media_url(provider, podcast_id, episode_id);
    let episode = with_repo!(db, |repo| EpisodeRepo::find_by_url(
        &repo, podcast.id, &primary
    )
    .await)
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;

    // 6: the cache does the fetching; switched off, it neither serves nor
    // stores.
    let Some(cache) = state.cache_on() else {
        return Ok(unavailable(None));
    };

    // 7: what is cached answers everyone who got this far.
    let existing = with_repo!(db, |repo| EpisodeCacheRepo::entry_for_episode(
        &repo, episode.id
    )
    .await)
    .map_err(internal)?;
    match &existing {
        Some(entry)
            if entry.state == CacheState::Ready
                && cache.store().presence(&entry.storage_key).await != Presence::Absent =>
        {
            return Ok(serve_cached(&cache, entry, req).await);
        }
        // A download that failed in the last hour, not a full queue
        // (`busy`) nor the cache switch (`off`): those start again at once.
        Some(entry)
            if entry.state == CacheState::Failed
                && !matches!(entry.error.as_deref(), Some("busy" | "off"))
                && Utc::now() - entry.last_used_at < FAILED_RECENTLY =>
        {
            return Ok(unavailable(Some(RETRY_FAILED)));
        }
        _ => {}
    }

    // 8: anything else may start a download, which needs a subscription.
    let subscribed = with_repo!(db, |repo| SubscriptionRepo::is_subscribed(
        &repo, user.id, podcast.id
    )
    .await)
    .map_err(internal)?;
    if !subscribed {
        return Err(StatusCode::NOT_FOUND);
    }

    // 9: a HEAD never starts a download.
    if req.method() == Method::HEAD {
        return Ok(unavailable(Some(RETRY_PREPARING)));
    }

    // 10.
    let claimed = cache
        .claim(Some(user.id), episode.id, &primary, MAX_PREPARING_PER_USER)
        .await
        .map_err(internal)?;
    Ok(match claimed {
        Claim::Ready(entry) => serve_cached(&cache, &entry, req).await,
        Claim::Preparing(_) | Claim::Failed(_) => unavailable(Some(RETRY_PREPARING)),
        Claim::LimitReached | Claim::QueueFull => unavailable(Some(RETRY_BUSY)),
    })
}

/// A ready entry: the file from disk (Range, HEAD), or on S3 a redirect to a
/// presigned URL, 302 (for HEAD too: presigning is local). Touches the entry.
async fn serve_cached(cache: &EpisodeCache, entry: &CacheEntry, req: Request) -> Response {
    if cache.store().local_path(&entry.storage_key).is_some() {
        return serve_ready(cache, entry, req).await;
    }
    let mime = entry.mime.as_deref().unwrap_or("application/octet-stream");
    match cache.store().playback(&entry.storage_key, mime, Utc::now()) {
        Ok(Playback::Url { url, .. }) => {
            if cache.throttle(entry.id, std::time::Instant::now()) {
                cache.touch(entry.id).await;
            }
            match HeaderValue::from_str(&url) {
                // 302, as podcast apps expect from a download redirect.
                Ok(location) => (StatusCode::FOUND, [(header::LOCATION, location)]).into_response(),
                Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            }
        }
        Ok(Playback::Local { .. }) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => {
            let entry_id = entry.id;
            tracing::warn!(%entry_id, error = format!("{e:#}"), "plugin media: no playback for the entry");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// axum's `Path` already percent-decoded both segments.
async fn serve(
    state: &AppState,
    provider: &str,
    feed: &str,
    token: Option<&str>,
    headers: &HeaderMap,
) -> Result<Response, StatusCode> {
    let db = &*state.db;
    let Some(feed_base) = state.feed_base.as_ref() else {
        return Err(StatusCode::NOT_FOUND);
    };
    let Some(external_id) = feed.strip_suffix(".xml").filter(|id| !id.is_empty()) else {
        return Err(StatusCode::NOT_FOUND);
    };

    let Some(user) = feed_user(state, token, headers).await? else {
        return Ok((
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, CHALLENGE)],
        )
            .into_response());
    };
    // An unknown provider is 403 too: a guessed URL tells nothing more.
    let allowed = with_repo!(db, |repo| ProviderRepo::user_can_access(
        &repo, provider, user.id
    )
    .await)
    .map_err(internal)?;
    if !allowed {
        return Err(StatusCode::FORBIDDEN);
    }

    let canonical = feed_base.feed_url(provider, external_id);
    let podcast = mapped_podcast(state, provider, &canonical).await?;

    // With a token, the enclosures rpodder fetches through the plugin carry
    // it, and the ETag says so. Decided from the token alone, so a 304 costs
    // no episode query.
    let etag = etag(&podcast, token.is_some());
    let etag_value = HeaderValue::from_str(&etag).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if if_none_match(headers, &etag) {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, etag_value)]).into_response());
    }

    let mut items = feed_items(state, &podcast).await?;
    if let Some(token) = token {
        for (_, url) in &mut items {
            if parse_own_media(url).is_some() {
                *url = format!("{url}?token={token}");
            }
        }
    }
    let body = render(&podcast, &canonical, &items);
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/rss+xml; charset=utf-8"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            ),
            (header::ETAG, etag_value),
        ],
        body,
    )
        .into_response())
}

fn internal(e: rpodder_core::error::AppError) -> StatusCode {
    tracing::error!(error = %e, "provider feed: database error");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// The reader: with `token`, only the token decides (an unknown one is no
/// user, even when the request also carries a session or Basic credentials,
/// so a stale link fails visibly); without, the session cookie, then Basic.
/// An inactive user is no user.
async fn feed_user(
    state: &AppState,
    token: Option<&str>,
    headers: &HeaderMap,
) -> Result<Option<User>, StatusCode> {
    let Some(token) = token else {
        return Ok(authenticate(state, headers).await);
    };
    let user = with_repo!(&*state.db, |repo| ProviderRepo::user_by_feed_token(
        &repo, token
    )
    .await)
    .map_err(internal)?;
    Ok(user.filter(|u| u.is_active))
}

/// `W/"<updated_at in Unix microseconds>-<episode_count>"`: microseconds,
/// which both databases keep, so two syncs within a second differ. `-t` is
/// appended for a reader with a token, whose plugin-fetched enclosures carry
/// it.
fn etag(podcast: &Podcast, tokened: bool) -> String {
    format!(
        "W/\"{}-{}{}\"",
        podcast.updated_at.timestamp_micros(),
        podcast.episode_count,
        if tokened { "-t" } else { "" }
    )
}

/// The podcast at `canonical`, when the sync (or a resolve) mapped it to
/// `provider`; else 404.
async fn mapped_podcast(
    state: &AppState,
    provider: &str,
    canonical: &str,
) -> Result<Podcast, StatusCode> {
    let db = &*state.db;
    let podcast = with_repo!(db, |repo| PodcastRepo::find_by_url(&repo, canonical).await)
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let owner = with_repo!(db, |repo| ProviderRepo::provider_for_podcast(
        &repo, podcast.id
    )
    .await)
    .map_err(internal)?;
    if owner.as_deref() != Some(provider) {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(podcast)
}

/// Weak comparison against every tag of `If-None-Match` (or `*`).
fn if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    let opaque = |tag: &str| tag.trim().trim_start_matches("W/").to_string();
    let ours = opaque(etag);
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|tag| tag.trim() == "*" || opaque(tag) == ours)
}

/// The episodes with a guid (the sync always sets one; an action upload's
/// episode has none), in the SQL order (newest first, undated last), each
/// with its primary URL; an episode without one is left out.
async fn feed_items(
    state: &AppState,
    podcast: &Podcast,
) -> Result<Vec<(Episode, String)>, StatusCode> {
    let db = &*state.db;
    let limit = MAX_EPISODES_PER_FEED as i64;
    let episodes: Vec<Episode> = with_repo!(db, |repo| {
        EpisodeRepo::list_for_podcast(&repo, podcast.id, limit, 0).await
    })
    .map_err(internal)?
    .into_iter()
    .filter(|e| e.guid.is_some())
    .collect();
    let ids: Vec<_> = episodes.iter().map(|e| e.id).collect();
    let mut urls =
        with_repo!(db, |repo| EpisodeRepo::primary_urls(&repo, &ids).await).map_err(internal)?;
    Ok(episodes
        .into_iter()
        .filter_map(|e| {
            let url = urls.remove(&e.id)?;
            Some((e, url))
        })
        .collect())
}

/// The RSS 2.0 body, every string through `xml_escape`.
fn render(podcast: &Podcast, canonical: &str, items: &[(Episode, String)]) -> String {
    let mut x = String::with_capacity(1024 + items.len() * 512);
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    x.push_str(
        "<rss version=\"2.0\" xmlns:itunes=\"http://www.itunes.com/dtds/podcast-1.0.dtd\">\n<channel>\n",
    );
    let title = xml_escape(&podcast.title);
    let link = xml_escape(podcast.link.as_deref().unwrap_or(canonical));
    element(&mut x, "title", &podcast.title);
    let _ = writeln!(x, "<link>{link}</link>");
    element(&mut x, "description", &podcast.description);
    if let Some(language) = &podcast.language {
        element(&mut x, "language", language);
    }
    if let Some(author) = &podcast.author {
        element(&mut x, "itunes:author", author);
    }
    if let Some(logo) = &podcast.logo_url {
        let logo = xml_escape(logo);
        let _ = writeln!(x, "<itunes:image href=\"{logo}\"/>");
        let _ = writeln!(
            x,
            "<image><url>{logo}</url><title>{title}</title><link>{link}</link></image>"
        );
    }
    for (episode, url) in items {
        render_item(&mut x, episode, url);
    }
    x.push_str("</channel>\n</rss>\n");
    x
}

fn render_item(x: &mut String, e: &Episode, url: &str) {
    x.push_str("<item>\n");
    element(x, "title", &e.title);
    // feed-rs keeps an item's iTunes data only when it has a title,
    // summary or content besides the duration, so `itunes:duration` alone
    // would be lost to readers built on it.
    element(x, "itunes:title", &e.title);
    if let Some(guid) = &e.guid {
        let _ = writeln!(x, "<guid isPermaLink=\"false\">{}</guid>", xml_escape(guid));
    }
    if let Some(link) = &e.link {
        element(x, "link", link);
    }
    element(x, "description", &e.description);
    if let Some(released) = e.released {
        let _ = writeln!(x, "<pubDate>{}</pubDate>", released.to_rfc2822());
    }
    let _ = writeln!(
        x,
        "<enclosure url=\"{}\" length=\"{}\" type=\"{}\"/>",
        xml_escape(url),
        e.filesize.unwrap_or(0),
        xml_escape(e.mimetype.as_deref().unwrap_or("audio/mpeg"))
    );
    if let Some(duration) = e.duration {
        let _ = writeln!(x, "<itunes:duration>{duration}</itunes:duration>");
    }
    x.push_str("</item>\n");
}

fn element(x: &mut String, name: &str, text: &str) {
    let _ = writeln!(x, "<{name}>{}</{name}>", xml_escape(text));
}
