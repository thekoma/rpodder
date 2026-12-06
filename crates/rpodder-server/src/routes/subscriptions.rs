use axum::{
    Extension,
    body::Body,
    extract::{Json, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{TimeZone, Utc};
use serde::{Deserialize, Serialize};

use rpodder_core::own_feeds::own_feed_token;
use rpodder_core::repo::{
    DeviceRepo, EpisodeActionRepo, EpisodeRepo, PodcastRepo, ProviderRepo, SubscriptionRepo,
};
use rpodder_core::types::{Episode, EpisodeActionType, SubscriptionAction, SubscriptionChange};
use rpodder_core::url::{normalize_url, podcast_key};

use super::directory::PodcastResponse;
use crate::middleware::auth::AuthUser;
use crate::routes::helpers::{FeedLinks, UploadGate, xml_escape};
use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

// ---------------------------------------------------------------------------
// Request / response types
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct DeltaUploadRequest {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DeltaResponse {
    pub add: Vec<String>,
    pub remove: Vec<String>,
    pub update_urls: Vec<(String, String)>,
    pub timestamp: i64,
}

#[derive(Debug, Serialize)]
pub struct UploadResponse {
    pub timestamp: i64,
    pub update_urls: Vec<(String, String)>,
}

#[derive(Debug, Deserialize)]
pub struct SinceQuery {
    pub since: Option<i64>,
}

// ---------------------------------------------------------------------------
// Format detection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Format {
    Json,
    Opml,
    Txt,
}

/// Parse the format suffix from a path segment like "device.opml" → ("device", Opml)
fn parse_format_suffix(s: &str) -> (&str, Format) {
    if let Some(name) = s.strip_suffix(".opml") {
        (name, Format::Opml)
    } else if let Some(name) = s.strip_suffix(".txt") {
        (name, Format::Txt)
    } else if let Some(name) = s.strip_suffix(".json") {
        (name, Format::Json)
    } else {
        (s, Format::Json)
    }
}

// ---------------------------------------------------------------------------
// OPML generation / parsing
// ---------------------------------------------------------------------------

/// One `<outline>` per feed. OPML 2.0 requires `text`; it carries the podcast
/// title when the feed has been fetched, the URL otherwise.
fn urls_to_opml(feeds: &[(String, Option<String>)], title: &str) -> String {
    let mut opml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head><title>"#,
    );
    opml.push_str(&xml_escape(title));
    opml.push_str("</title></head>\n  <body>\n");
    for (url, feed_title) in feeds {
        let text = xml_escape(&attribute_text(feed_title.as_deref().unwrap_or(url)));
        opml.push_str(&format!(
            "    <outline type=\"rss\" text=\"{text}\" title=\"{text}\" xmlUrl=\"{}\" />\n",
            xml_escape(url)
        ));
    }
    opml.push_str("  </body>\n</opml>\n");
    opml
}

/// One line of attribute text: whitespace runs (newlines, tabs) become one
/// space and other control characters, which XML 1.0 forbids, are dropped.
fn attribute_text(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

fn opml_to_urls(opml_str: &str) -> Vec<String> {
    // Simple parser: extract xmlUrl="..." from <outline> elements
    let mut urls = Vec::new();
    for line in opml_str.lines() {
        let trimmed = line.trim();
        if (trimmed.starts_with("<outline") || trimmed.starts_with("<Outline"))
            && let Some(url) = extract_xml_attr(trimmed, "xmlUrl")
                .or_else(|| extract_xml_attr(trimmed, "xmlurl"))
                .or_else(|| extract_xml_attr(trimmed, "XMLURL"))
            && !url.is_empty()
        {
            urls.push(xml_unescape(&url));
        }
    }
    urls
}

fn extract_xml_attr(element: &str, attr_name: &str) -> Option<String> {
    let needle = format!("{attr_name}=\"");
    let start = element.find(&needle)? + needle.len();
    let rest = &element[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

// ---------------------------------------------------------------------------
// TXT generation / parsing
// ---------------------------------------------------------------------------

fn urls_to_txt(urls: &[String]) -> String {
    let mut txt = String::new();
    for url in urls {
        txt.push_str(url);
        txt.push('\n');
    }
    txt
}

fn txt_to_urls(txt: &str) -> Vec<String> {
    txt.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// Response helpers
// ---------------------------------------------------------------------------

/// `filename` names the download (no extension); browsers save OPML exports
/// under it instead of a name derived from the URL.
fn respond_urls(
    feeds: &[(String, Option<String>)],
    format: Format,
    title: &str,
    filename: &str,
) -> Response {
    let urls: Vec<String> = feeds.iter().map(|(url, _)| url.clone()).collect();
    match format {
        Format::Json => Json(urls).into_response(),
        Format::Opml => Response::builder()
            .header(header::CONTENT_TYPE, "text/x-opml+xml; charset=utf-8")
            .header(
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}.opml\"", download_name(filename)),
            )
            .body(Body::from(urls_to_opml(feeds, title)))
            .unwrap(),
        Format::Txt => Response::builder()
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Body::from(urls_to_txt(&urls)))
            .unwrap(),
    }
}

/// A file name safe inside a quoted `Content-Disposition` value.
fn download_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Macro
// ---------------------------------------------------------------------------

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

/// Pairs each subscription with its podcast title; titles are looked up only
/// for OPML, the other formats carry URLs alone.
async fn feeds_with_titles(
    state: &AppState,
    subs: Vec<rpodder_core::types::Subscription>,
    format: Format,
) -> Vec<(String, Option<String>)> {
    let titles = if matches!(format, Format::Opml) {
        let ids: Vec<uuid::Uuid> = subs.iter().map(|s| s.podcast_id).collect();
        with_repo!(state, |repo| PodcastRepo::titles_by_ids(&repo, &ids).await).unwrap_or_else(
            |e| {
                tracing::warn!(error = %e, "OPML export: podcast title lookup failed, exporting URLs only");
                Default::default()
            },
        )
    } else {
        Default::default()
    };
    subs.into_iter()
        .map(|sub| {
            let title = titles
                .get(&sub.podcast_id)
                .map(|t| attribute_text(t))
                .filter(|t| !t.is_empty() && *t != sub.ref_url);
            (sub.ref_url, title)
        })
        .collect()
}

/// `feeds` with the caller's token on own feed URLs (`FeedLinks`). Titles
/// were matched against the stored canonical URLs before this runs.
async fn link_feeds(
    state: &AppState,
    headers: &HeaderMap,
    user_id: uuid::Uuid,
    feeds: Vec<(String, Option<String>)>,
) -> Result<Vec<(String, Option<String>)>, StatusCode> {
    let links = FeedLinks::for_urls(
        state,
        headers,
        user_id,
        feeds.iter().map(|(u, _)| u.as_str()),
    )
    .await?;
    Ok(feeds
        .into_iter()
        .map(|(url, title)| (links.link(&url), title))
        .collect())
}

/// `add` and `remove` with the caller's token on own feed URLs.
fn link_all(links: &FeedLinks, urls: Vec<String>) -> Vec<String> {
    urls.iter().map(|u| links.link(u)).collect()
}

// ---------------------------------------------------------------------------
// Simple API: GET /subscriptions/{username}/{deviceid}.{format}
// ---------------------------------------------------------------------------

pub async fn get_device_subscriptions(
    State(state): State<AppState>,
    Path((username_raw, deviceid_raw)): Path<(String, String)>,
    Extension(auth_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let (username, _) = parse_format_suffix(&username_raw);
    let (deviceid, format) = parse_format_suffix(&deviceid_raw);

    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let device = super::helpers::find_or_create_device(&state, auth_user.0.id, deviceid).await?;

    let subs = with_repo!(state, |repo| {
        SubscriptionRepo::list_for_device(&repo, auth_user.0.id, device.id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let feeds = feeds_with_titles(&state, subs, format).await;
    let feeds = link_feeds(&state, &headers, auth_user.0.id, feeds).await?;
    let title = format!("{username} — {deviceid} subscriptions");
    Ok(respond_urls(
        &feeds,
        format,
        &title,
        &format!("rpodder-{username}-{deviceid}"),
    ))
}

// ---------------------------------------------------------------------------
// Simple API: PUT /subscriptions/{username}/{deviceid}.{format}
// ---------------------------------------------------------------------------

pub async fn put_device_subscriptions(
    State(state): State<AppState>,
    Path((username_raw, deviceid_raw)): Path<(String, String)>,
    Extension(auth_user): Extension<AuthUser>,
    body: String,
) -> Result<impl IntoResponse, StatusCode> {
    let (username, _) = parse_format_suffix(&username_raw);
    let (deviceid, format) = parse_format_suffix(&deviceid_raw);

    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    // Parse URLs from body based on format
    let urls = match format {
        Format::Json => {
            serde_json::from_str::<Vec<String>>(&body).map_err(|_| StatusCode::BAD_REQUEST)?
        }
        Format::Opml => opml_to_urls(&body),
        Format::Txt => txt_to_urls(&body),
    };

    let device = super::helpers::find_or_create_device(&state, auth_user.0.id, deviceid).await?;

    let current_subs = with_repo!(state, |repo| {
        SubscriptionRepo::list_for_device(&repo, auth_user.0.id, device.id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let current_urls: std::collections::HashSet<String> =
        current_subs.iter().map(|s| s.ref_url.clone()).collect();
    // A URL the gate refuses is not added, but one the device already holds
    // stays: a user who lost access keeps the subscription.
    let mut gate = UploadGate::new(auth_user.0.id);
    let mut new_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in &urls {
        match gate.accept(&state, raw).await? {
            Some(key) => {
                new_urls.insert(key);
            }
            None => {
                let key = podcast_key(raw);
                if current_urls.contains(&key) {
                    new_urls.insert(key);
                }
            }
        }
    }

    for sub in &current_subs {
        if !new_urls.contains(&sub.ref_url) {
            with_repo!(state, |repo| {
                SubscriptionRepo::unsubscribe(&repo, auth_user.0.id, device.id, sub.podcast_id)
                    .await
            })
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }

    for url in &new_urls {
        if !current_urls.contains(url) {
            let (podcast, _) = with_repo!(state, |repo| {
                PodcastRepo::get_or_create_for_url(&repo, url).await
            })
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

            with_repo!(state, |repo| {
                SubscriptionRepo::subscribe(&repo, auth_user.0.id, device.id, podcast.id, url).await
            })
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
    }

    Ok(StatusCode::OK)
}

// ---------------------------------------------------------------------------
// Simple API: GET /subscriptions/{username}.{format}
// ---------------------------------------------------------------------------

pub async fn get_user_subscriptions(
    State(state): State<AppState>,
    Path(username_raw): Path<String>,
    Extension(auth_user): Extension<AuthUser>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let (username, format) = parse_format_suffix(&username_raw);

    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let subs = with_repo!(state, |repo| {
        SubscriptionRepo::list_for_user(&repo, auth_user.0.id).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let feeds = feeds_with_titles(&state, subs, format).await;
    let feeds = link_feeds(&state, &headers, auth_user.0.id, feeds).await?;
    let title = format!("{username} subscriptions");
    Ok(respond_urls(
        &feeds,
        format,
        &title,
        &format!("rpodder-{username}"),
    ))
}

// ---------------------------------------------------------------------------
// Advanced API: POST /api/2/subscriptions/{username}/{deviceid}.json
// ---------------------------------------------------------------------------

pub async fn upload_subscription_changes(
    State(state): State<AppState>,
    Path((username, deviceid_raw)): Path<(String, String)>,
    Extension(auth_user): Extension<AuthUser>,
    Json(body): Json<DeltaUploadRequest>,
) -> Result<impl IntoResponse, StatusCode> {
    let (deviceid, _) = parse_format_suffix(&deviceid_raw);

    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let device = super::helpers::find_or_create_device(&state, auth_user.0.id, deviceid).await?;

    // Taken before writing, with slack (see helpers::SYNC_CURSOR_SLACK_SECS).
    let timestamp = super::helpers::sync_cursor();

    // Normalize URLs and track mappings for update_urls response
    let add_urls: Vec<String> = body.add.iter().map(|u| normalize_url(u)).collect();
    let remove_urls: Vec<String> = body.remove.iter().map(|u| normalize_url(u)).collect();

    let mut update_urls: Vec<(String, String)> = Vec::new();
    for (orig, normalized) in body.add.iter().zip(&add_urls) {
        if orig != normalized {
            update_urls.push((orig.clone(), normalized.clone()));
        }
    }
    for (orig, normalized) in body.remove.iter().zip(&remove_urls) {
        if orig != normalized {
            update_urls.push((orig.clone(), normalized.clone()));
        }
    }

    for url in &remove_urls {
        // An old link (after a reset) or another user's never removes the
        // subscription its canonical URL points to.
        if let Some(token) = own_feed_token(url) {
            let owner = with_repo!(state, |repo| ProviderRepo::user_by_feed_token(
                &repo, &token
            )
            .await)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            if owner.map(|u| u.id) != Some(auth_user.0.id) {
                continue;
            }
        }
        let key = podcast_key(url);
        let podcast = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &key).await)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        if let Some(podcast) = podcast {
            with_repo!(state, |repo| {
                SubscriptionRepo::unsubscribe(&repo, auth_user.0.id, device.id, podcast.id).await
            })
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

            // Propagate to synced devices
            super::helpers::propagate_to_sync_group(
                &state,
                auth_user.0.id,
                &device,
                podcast.id,
                &key,
                false,
            )
            .await;
        }
    }

    let mut gate = UploadGate::new(auth_user.0.id);
    for url in &add_urls {
        let Some(key) = gate.accept(&state, url).await? else {
            continue;
        };
        let (podcast, _) = with_repo!(state, |repo| {
            PodcastRepo::get_or_create_for_url(&repo, &key).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        with_repo!(state, |repo| {
            SubscriptionRepo::subscribe(&repo, auth_user.0.id, device.id, podcast.id, &key).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

        // Propagate to synced devices
        super::helpers::propagate_to_sync_group(
            &state,
            auth_user.0.id,
            &device,
            podcast.id,
            &key,
            true,
        )
        .await;
    }

    Ok(Json(UploadResponse {
        timestamp,
        update_urls,
    }))
}

/// Collapse a change log (ordered oldest first) to the latest action per
/// podcast, like mygpo's subscription diff: a URL never appears in both lists,
/// even when the log holds a remove and a re-add within the requested window.
/// A repeated unsubscribe is logged with an empty `ref_url`; it keeps the
/// podcast's last known URL rather than replacing it.
fn split_changes(changes: Vec<SubscriptionChange>) -> (Vec<(uuid::Uuid, String)>, Vec<String>) {
    let mut order: Vec<uuid::Uuid> = Vec::new();
    let mut latest: std::collections::HashMap<uuid::Uuid, (SubscriptionAction, String)> =
        std::collections::HashMap::new();
    for change in changes {
        match latest.get_mut(&change.podcast_id) {
            Some(entry) => {
                entry.0 = change.action;
                if !change.ref_url.is_empty() {
                    entry.1 = change.ref_url;
                }
            }
            None => {
                order.push(change.podcast_id);
                latest.insert(change.podcast_id, (change.action, change.ref_url));
            }
        }
    }

    let mut add = Vec::new();
    let mut remove = Vec::new();
    for id in order {
        let Some((action, url)) = latest.remove(&id) else {
            continue;
        };
        if url.is_empty() {
            continue;
        }
        match action {
            SubscriptionAction::Subscribe => add.push((id, url)),
            SubscriptionAction::Unsubscribe => remove.push(url),
        }
    }
    (add, remove)
}

// ---------------------------------------------------------------------------
// Advanced API: GET /api/2/subscriptions/{username}/{deviceid}.json?since=T
// ---------------------------------------------------------------------------

pub async fn download_subscription_changes(
    State(state): State<AppState>,
    Path((username, deviceid_raw)): Path<(String, String)>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<SinceQuery>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let (deviceid, _) = parse_format_suffix(&deviceid_raw);

    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let device = super::helpers::find_or_create_device(&state, auth_user.0.id, deviceid).await?;

    // Taken before querying, with slack (see helpers::SYNC_CURSOR_SLACK_SECS).
    let timestamp = super::helpers::sync_cursor();

    let since = params
        .since
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
        .unwrap_or_else(|| Utc.timestamp_opt(0, 0).single().unwrap());

    let changes = with_repo!(state, |repo| {
        SubscriptionRepo::changes_since(&repo, auth_user.0.id, device.id, since).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let (add, remove) = split_changes(changes);
    let links = FeedLinks::for_urls(
        &state,
        &headers,
        auth_user.0.id,
        add.iter()
            .map(|(_, u)| u.as_str())
            .chain(remove.iter().map(String::as_str)),
    )
    .await?;

    Ok(Json(DeltaResponse {
        add: add.into_iter().map(|(_, url)| links.link(&url)).collect(),
        remove: link_all(&links, remove),
        update_urls: vec![],
        timestamp,
    }))
}

// ---------------------------------------------------------------------------
// Combined updates: GET /api/2/updates/{username}/{deviceid}.json?since=T
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct CombinedUpdatesResponse {
    pub add: Vec<PodcastResponse>,
    pub remove: Vec<String>,
    /// The same list under the key gpodder.net's server sent (mygpo's
    /// documentation says `remove`).
    pub rem: Vec<String>,
    pub updates: Vec<EpisodeUpdate>,
    pub timestamp: i64,
}

/// An episode in `updates`, as mygpo's `episode_data` plus `status`.
#[derive(Debug, Serialize)]
pub struct EpisodeUpdate {
    pub title: String,
    pub url: String,
    pub podcast_title: String,
    pub podcast_url: String,
    pub description: String,
    pub website: Option<String>,
    /// `%Y-%m-%dT%H:%M:%S`.
    pub released: String,
    /// The user's latest action on the episode (any device), or `new`.
    pub status: String,
}

/// Newest episodes per podcast in `updates`, as in mygpo.
const UPDATES_PER_PODCAST: i64 = 5;

/// mygpo's "Get Device Updates": the device's subscription changes since
/// `since` (`add` as podcast objects), and the episodes released after `since`
/// in the podcasts the device subscribes to.
pub async fn combined_updates(
    State(state): State<AppState>,
    Path((username, deviceid_raw)): Path<(String, String)>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<SinceQuery>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let (deviceid, _) = parse_format_suffix(&deviceid_raw);

    if auth_user.0.username.to_lowercase() != username.to_lowercase() {
        return Err(StatusCode::FORBIDDEN);
    }

    let device = super::helpers::find_or_create_device(&state, auth_user.0.id, deviceid).await?;

    // Taken before querying, with slack (see helpers::SYNC_CURSOR_SLACK_SECS).
    let timestamp = super::helpers::sync_cursor();

    let since = params
        .since
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
        .unwrap_or_else(|| Utc.timestamp_opt(0, 0).single().unwrap());

    let changes = with_repo!(state, |repo| {
        SubscriptionRepo::changes_since(&repo, auth_user.0.id, device.id, since).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let (added, remove) = split_changes(changes);

    let mut add = Vec::with_capacity(added.len());
    for (podcast_id, url) in added {
        let podcast = with_repo!(state, |repo| PodcastRepo::find_by_id(&repo, podcast_id)
            .await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if let Some(podcast) = podcast {
            add.push(super::directory::podcast_to_response(
                podcast,
                &url,
                state.images.as_deref(),
            ));
        }
    }

    let updates = episode_updates(&state, auth_user.0.id, device.id, since).await?;

    // Own feed URLs (provider podcasts) carry the caller's feed token.
    let links = FeedLinks::for_urls(
        &state,
        &headers,
        auth_user.0.id,
        add.iter()
            .map(|p| p.url.as_str())
            .chain(remove.iter().map(String::as_str))
            .chain(
                updates
                    .iter()
                    .flat_map(|u| [u.podcast_url.as_str(), u.url.as_str()]),
            ),
    )
    .await?;
    let add = add
        .into_iter()
        .map(|p| PodcastResponse {
            url: links.link(&p.url),
            ..p
        })
        .collect();
    let remove = link_all(&links, remove);
    let updates = updates
        .into_iter()
        .map(|u| EpisodeUpdate {
            podcast_url: links.link(&u.podcast_url),
            url: links.link(&u.url),
            ..u
        })
        .collect();

    Ok(Json(CombinedUpdatesResponse {
        add,
        rem: remove.clone(),
        remove,
        updates,
        timestamp,
    }))
}

/// The episodes released after `since`, or found after it (a feed read late),
/// in the podcasts `device_id` subscribes to: among the newest
/// `UPDATES_PER_PODCAST` of each, newest first, as mygpo returns them. One query per subscribed podcast, as in mygpo; the
/// user's actions are read only for podcasts with new episodes.
async fn episode_updates(
    state: &AppState,
    user_id: uuid::Uuid,
    device_id: uuid::Uuid,
    since: chrono::DateTime<Utc>,
) -> Result<Vec<EpisodeUpdate>, StatusCode> {
    let internal = |_| StatusCode::INTERNAL_SERVER_ERROR;
    let subscriptions = with_repo!(state, |repo| {
        SubscriptionRepo::list_for_device(&repo, user_id, device_id).await
    })
    .map_err(internal)?;
    let ids: Vec<uuid::Uuid> = subscriptions.iter().map(|s| s.podcast_id).collect();
    let titles = with_repo!(state, |repo| PodcastRepo::titles_by_ids(&repo, &ids).await)
        .map_err(internal)?;

    let mut updates = Vec::new();
    for sub in subscriptions {
        let episodes: Vec<Episode> = with_repo!(state, |repo| {
            EpisodeRepo::list_for_podcast(&repo, sub.podcast_id, UPDATES_PER_PODCAST, 0).await
        })
        .map_err(internal)?
        .into_iter()
        .filter(|e| {
            e.released
                .is_some_and(|r| r > since || e.created_at > since)
        })
        .collect();
        if episodes.is_empty() {
            continue;
        }
        let episode_ids: Vec<uuid::Uuid> = episodes.iter().map(|e| e.id).collect();
        let urls = with_repo!(state, |repo| EpisodeRepo::primary_urls(&repo, &episode_ids)
            .await)
        .map_err(internal)?;
        let actions = with_repo!(state, |repo| {
            EpisodeActionRepo::list(&repo, user_id, None, Some(sub.podcast_id), None, None).await
        })
        .map_err(internal)?;
        let status: std::collections::HashMap<uuid::Uuid, EpisodeActionType> =
            super::episodes::latest_per_episode(actions)
                .into_iter()
                .map(|a| (a.episode_id, a.action))
                .collect();
        let podcast_title = titles.get(&sub.podcast_id).cloned().unwrap_or_default();

        for episode in episodes {
            let Some(url) = urls.get(&episode.id) else {
                continue;
            };
            updates.push(EpisodeUpdate {
                title: episode.title,
                url: url.clone(),
                podcast_title: podcast_title.clone(),
                podcast_url: sub.ref_url.clone(),
                description: episode.description,
                website: episode.link,
                released: episode
                    .released
                    .map(|r| r.format("%Y-%m-%dT%H:%M:%S").to_string())
                    .unwrap_or_default(),
                status: status
                    .get(&episode.id)
                    .map_or("new", |a| super::episodes::action_type_str(*a))
                    .to_string(),
            });
        }
    }
    Ok(updates)
}

// ---------------------------------------------------------------------------
// rpodder: GET /api/2/me/holdings[?podcast=URL]
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct HoldingsQuery {
    pub podcast: Option<String>,
}

/// One podcast and the user's devices subscribed to it. `urls` are the URLs
/// those devices subscribed with (plus the queried one): aliases of a single
/// feed, which a client comparing URLs alone would take for different feeds.
#[derive(Debug, Serialize)]
pub struct Holding {
    pub urls: Vec<String>,
    pub devices: Vec<String>,
}

pub async fn holdings(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Query(params): Query<HoldingsQuery>,
) -> Result<Json<Vec<Holding>>, StatusCode> {
    let user_id = auth_user.0.id;
    let devices = with_repo!(state, |repo| DeviceRepo::list_for_user(&repo, user_id)
        .await)
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut held = Vec::new();
    for device in &devices {
        let subs = with_repo!(state, |repo| {
            SubscriptionRepo::list_for_device(&repo, user_id, device.id).await
        })
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        held.extend(subs.into_iter().map(|sub| (&device.device_id, sub)));
    }

    // Resolved like a subscription upload: removing this URL from the devices
    // listed unsubscribes every one of them.
    let wanted = match params.podcast.as_deref().map(podcast_key) {
        None => None,
        Some(url) => {
            let podcast = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &url).await)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            let Some(podcast) = podcast else {
                return Ok(Json(Vec::new()));
            };
            Some((podcast.id, url))
        }
    };

    let mut holdings: Vec<Holding> = Vec::new();
    let mut index: std::collections::HashMap<uuid::Uuid, usize> = Default::default();
    for (device_id, sub) in held {
        if wanted.as_ref().is_some_and(|(id, _)| *id != sub.podcast_id) {
            continue;
        }
        let i = *index.entry(sub.podcast_id).or_insert_with(|| {
            holdings.push(Holding {
                urls: Vec::new(),
                devices: Vec::new(),
            });
            holdings.len() - 1
        });
        let holding = &mut holdings[i];
        if !holding.urls.contains(&sub.ref_url) {
            holding.urls.push(sub.ref_url);
        }
        if !holding.devices.contains(device_id) {
            holding.devices.push(device_id.clone());
        }
    }

    if let Some((_, url)) = wanted {
        for holding in &mut holdings {
            if !holding.urls.contains(&url) {
                holding.urls.push(url.clone());
            }
        }
    }
    Ok(Json(holdings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opml_outlines_carry_titles_and_escape_them() {
        let feeds = vec![
            (
                "http://a.example/feed?x=1&y=2".to_string(),
                Some("Tom & \"Jerry\" <live>".to_string()),
            ),
            ("http://b.example/rss".to_string(), None),
        ];
        let opml = urls_to_opml(&feeds, "alice subscriptions");
        assert!(
            opml.contains(r#"<outline type="rss" text="Tom &amp; &quot;Jerry&quot; &lt;live&gt;" title="Tom &amp; &quot;Jerry&quot; &lt;live&gt;" xmlUrl="http://a.example/feed?x=1&amp;y=2" />"#),
            "{opml}"
        );
        // No title yet: the URL stands in for the required text attribute.
        assert!(
            opml.contains(r#"text="http://b.example/rss" title="http://b.example/rss" xmlUrl="http://b.example/rss""#),
            "{opml}"
        );
        // The parser used for uploads reads the export back.
        assert_eq!(
            opml_to_urls(&opml),
            vec!["http://a.example/feed?x=1&y=2", "http://b.example/rss"]
        );
    }

    #[test]
    fn opml_titles_stay_on_one_line_without_control_characters() {
        let feeds = vec![(
            "http://c.example/rss".to_string(),
            Some("Line one\n\tLine\u{0007} two\r\n".to_string()),
        )];
        let opml = urls_to_opml(&feeds, "t");
        assert!(
            opml.contains(r#"text="Line one Line two" title="Line one Line two""#),
            "{opml}"
        );
        assert_eq!(opml_to_urls(&opml), vec!["http://c.example/rss"]);
    }

    #[test]
    fn download_name_strips_unsafe_characters() {
        assert_eq!(
            download_name("rpodder-alice-pixel.7"),
            "rpodder-alice-pixel.7"
        );
        assert_eq!(download_name("rpodder-a\"b c/d"), "rpodder-a_b_c_d");
    }
}
