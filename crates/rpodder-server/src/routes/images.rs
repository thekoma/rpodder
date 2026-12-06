//! `GET /api/2/images/{mac}?u=<source>&w=160|600` (HEAD too): the cached
//! covers (docs/specs/image-cache.md, "Route"). Public on purpose: an
//! `<img>` sends no credentials. The HMAC limits the route to sources
//! rpodder put in a response.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;

use rpodder_core::types::ImageSource;

use crate::cache::store::image_key;
use crate::images::{ImageCache, LARGE, MAX_SOURCE_LEN, SMALL, backing_off, source_hash};
use crate::state::AppState;

/// How long a request waits for a fetch it started or joined.
const WAIT: Duration = Duration::from_secs(3);
/// The cap on a stored variant read into memory (a 600×600 RGBA PNG is at
/// most about 1.45 MB).
const MAX_READ: u64 = 2 << 20;
const VARY: &str = "Sec-Fetch-Dest, Accept";
const CACHE_SERVED: &str = "public, max-age=604800, stale-while-revalidate=86400";
const CACHE_FAILED: &str = "public, max-age=300";
const NO_STORE: &str = "no-store";

fn reply(status: StatusCode, cache_control: &'static str) -> Response {
    let mut r = status.into_response();
    let h = r.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    h.insert(header::VARY, HeaderValue::from_static(VARY));
    r
}

/// 503 with `Retry-After: 2`: the request may come back shortly.
fn busy() -> Response {
    let mut r = reply(StatusCode::SERVICE_UNAVAILABLE, NO_STORE);
    r.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
    r
}

fn served(bytes: Vec<u8>, ext: &str) -> Response {
    let mut r = (StatusCode::OK, bytes).into_response();
    let h = r.headers_mut();
    let mime = crate::images::mime_of(ext);
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_SERVED),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::VARY, HeaderValue::from_static(VARY));
    r
}

/// An `<img>` load: `Sec-Fetch-Dest: image`, or no `Sec-Fetch-Dest` (a
/// plain-HTTP origin gets none) and an `Accept` that names an image type but
/// not `text/html`. A browser navigation's `Accept` names image types too,
/// and always `text/html`; an image load's never does.
fn image_load(headers: &HeaderMap) -> bool {
    match headers.get("sec-fetch-dest") {
        Some(dest) => dest.as_bytes().eq_ignore_ascii_case(b"image"),
        None => headers
            .get(header::ACCEPT)
            .and_then(|a| a.to_str().ok())
            .map(str::to_ascii_lowercase)
            .is_some_and(|a| a.contains("image/") && !a.contains("text/html")),
    }
}

/// A source the server could not fetch: an image load is sent to the
/// original (the browser loads it as it did before the cache), anything
/// else gets 404, so the route never redirects a page.
fn failed(source: &str, headers: &HeaderMap) -> Response {
    if !image_load(headers) {
        return reply(StatusCode::NOT_FOUND, CACHE_FAILED);
    }
    let location = reqwest::Url::parse(source)
        .ok()
        .and_then(|u| HeaderValue::from_str(u.as_str()).ok());
    let Some(location) = location else {
        return reply(StatusCode::NOT_FOUND, NO_STORE);
    };
    let mut r = reply(StatusCode::FOUND, CACHE_FAILED);
    r.headers_mut().insert(header::LOCATION, location);
    r
}

pub async fn image(
    State(state): State<AppState>,
    Path(mac): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let Some(cache) = state.images.clone() else {
        return reply(StatusCode::NOT_FOUND, NO_STORE);
    };
    let Some(_permit) = cache.try_serve() else {
        return busy();
    };
    let Some(source) = query
        .get("u")
        .filter(|u| u.len() <= MAX_SOURCE_LEN && cache.verify(u, &mac))
    else {
        return reply(StatusCode::NOT_FOUND, NO_STORE);
    };
    let width = match query.get("w").map(String::as_str) {
        None => LARGE,
        Some("160") => SMALL,
        Some("600") => LARGE,
        Some(_) => return reply(StatusCode::BAD_REQUEST, NO_STORE),
    };
    let hash = source_hash(source);
    let row = match cache.row(&hash).await {
        Ok(row) => row,
        Err(e) => {
            tracing::warn!(%hash, error = %e, "image lookup failed");
            return reply(StatusCode::SERVICE_UNAVAILABLE, NO_STORE);
        }
    };
    match &row {
        Some(r) if r.state == "ready" => match read(&cache, r, width).await {
            Ok(Some(bytes)) => {
                cache.touch(r).await;
                return served(bytes, r.ext.as_deref().unwrap_or("jpg"));
            }
            // The object is gone (a wiped disk, another replica's file):
            // fetch it again; the upsert overwrites the row.
            Ok(None) => {}
            Err(()) => return reply(StatusCode::SERVICE_UNAVAILABLE, NO_STORE),
        },
        Some(r) if backing_off(r, Utc::now()) => {
            cache.touch(r).await;
            return failed(source, &headers);
        }
        _ => {}
    }
    let prev_attempts = row
        .as_ref()
        .filter(|r| r.state == "failed")
        .map_or(0, |r| r.attempts);
    fetch_then_serve(&cache, &hash, source, prev_attempts, width, &headers).await
}

/// Join or start the fetch, wait up to 3 s, then answer from the new row.
async fn fetch_then_serve(
    cache: &Arc<ImageCache>,
    hash: &str,
    source: &str,
    prev_attempts: i32,
    width: u32,
    headers: &HeaderMap,
) -> Response {
    let Some(mut done) = cache.start_fetch(hash, source, prev_attempts) else {
        return busy();
    };
    if tokio::time::timeout(WAIT, done.wait_for(|d| *d))
        .await
        .is_err()
    {
        return busy();
    }
    match cache.row(hash).await {
        Ok(Some(r)) if r.state == "ready" => match read(cache, &r, width).await {
            Ok(Some(bytes)) => served(bytes, r.ext.as_deref().unwrap_or("jpg")),
            // Eviction or another replica raced the serve: no second fetch.
            Ok(None) => busy(),
            Err(()) => reply(StatusCode::SERVICE_UNAVAILABLE, NO_STORE),
        },
        Ok(Some(_)) => failed(source, headers),
        Ok(None) => busy(),
        Err(e) => {
            tracing::warn!(%hash, error = %e, "image lookup failed");
            reply(StatusCode::SERVICE_UNAVAILABLE, NO_STORE)
        }
    }
}

/// The stored variant: `Ok(None)` when the object is missing, `Err` on a
/// store failure (logged).
async fn read(cache: &ImageCache, row: &ImageSource, width: u32) -> Result<Option<Vec<u8>>, ()> {
    let Some(ext) = row.ext.as_deref() else {
        return Ok(None);
    };
    let key = image_key(&row.source_hash, width, ext);
    cache.store().read_bytes(&key, MAX_READ).await.map_err(|e| {
        let hash = &row.source_hash;
        tracing::warn!(%hash, error = format!("{e:#}"), "image read failed");
    })
}
