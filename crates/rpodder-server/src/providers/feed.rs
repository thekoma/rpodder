//! `GET /feeds/{provider}/{feed}`: the RSS 2.0 feed of a provider podcast
//! (docs/specs/provider-plugins.md, "The feed route"). Public route that
//! authenticates on its own: the `token` of the link, else a session cookie,
//! else HTTP Basic.
//!
//! The body is the same for every user and holds no token. The request span
//! logs only method and path, so tokens never reach rpodder's logs.

use std::fmt::Write as _;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;

use rpodder_core::repo::{EpisodeRepo, PodcastRepo, ProviderRepo};
use rpodder_core::types::{Episode, Podcast, User};

use crate::feed_updater::MAX_EPISODES_PER_FEED;
use crate::middleware::auth::authenticate;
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
    let podcast = with_repo!(db, |repo| PodcastRepo::find_by_url(&repo, &canonical).await)
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    // Only a podcast the sync mapped to this provider is its feed.
    let owner = with_repo!(db, |repo| ProviderRepo::provider_for_podcast(
        &repo, podcast.id
    )
    .await)
    .map_err(internal)?;
    if owner.as_deref() != Some(provider) {
        return Err(StatusCode::NOT_FOUND);
    }

    let etag = etag(&podcast);
    let etag_value = HeaderValue::from_str(&etag).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if if_none_match(headers, &etag) {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, etag_value)]).into_response());
    }

    let items = feed_items(state, &podcast).await?;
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
/// which both databases keep, so two syncs within a second differ.
fn etag(podcast: &Podcast) -> String {
    format!(
        "W/\"{}-{}\"",
        podcast.updated_at.timestamp_micros(),
        podcast.episode_count
    )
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
