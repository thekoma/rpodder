//! The image cache through `api_router` (docs/specs/image-cache.md,
//! "Verification criteria → HTTP integration"): a disk store in a temp dir,
//! a loopback mock publisher, and in-memory SQLite.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::{Duration, Utc};
use serde_json::json;
use tokio::sync::watch;
use tower::ServiceExt;
use uuid::Uuid;

use rpodder_core::repo::{EpisodeActionRepo, EpisodeRepo, ImageRepo, PodcastRepo, UserRepo};
use rpodder_core::types::{EpisodeAction, EpisodeActionType};

use super::{TempDir, TestApp, TestUser};
use crate::cache::store::image_key;
use crate::images::{ImageCache, cover_for, source_hash};

// ---------------------------------------------------------------------------
// Mock publisher
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Mock {
    hits: Arc<Mutex<HashMap<String, usize>>>,
    /// `/slow/*` answers once this turns true.
    gate: watch::Receiver<bool>,
}

impl Mock {
    fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}

fn png(alpha: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(800, 400, |x, y| {
        image::Rgba([(x % 251) as u8, (y % 241) as u8, 80, alpha])
    });
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

async fn publisher(State(mock): State<Mock>, Path(name): Path<String>) -> Response {
    *mock.hits.lock().unwrap().entry(name.clone()).or_default() += 1;
    let image = |alpha| ([(header::CONTENT_TYPE, "image/png")], png(alpha)).into_response();
    match name.as_str() {
        "alpha.png" => image(128),
        "opaque.png" => image(255),
        "octet" => (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            png(255),
        )
            .into_response(),
        "busy" => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::CONTENT_TYPE, "text/html")],
            "<html>slow down</html>",
        )
            .into_response(),
        "redirect" => (StatusCode::FOUND, [(header::LOCATION, "/img/hop")]).into_response(),
        "hop" => (StatusCode::FOUND, [(header::LOCATION, "/img/opaque.png")]).into_response(),
        "page" => ([(header::CONTENT_TYPE, "text/html")], "<p>hi</p>").into_response(),
        slow if slow.starts_with("slow") => {
            let mut gate = mock.gate.clone();
            let _ = gate.wait_for(|open| *open).await;
            image(255)
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The mock's base URL, its counters and the switch that opens `/slow/*`.
async fn serve_mock() -> (String, Mock, watch::Sender<bool>) {
    let (open, gate) = watch::channel(false);
    let mock = Mock {
        hits: Arc::default(),
        gate,
    };
    let router = Router::new()
        .route("/img/{name}", get(publisher))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/img", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (base, mock, open)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn image_app(dir: &TempDir) -> TestApp {
    TestApp::with_images(&dir.0, true, json!({"public_directory": false})).await
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    }
}

/// An anonymous request with the given extra headers.
async fn fetch(app: &TestApp, method: &str, uri: &str, extra: &[(&str, &str)]) -> Reply {
    let mut req = Request::builder().method(method).uri(uri);
    for (k, v) in extra {
        req = req.header(*k, *v);
    }
    let resp = app
        .router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

const IMG: (&str, &str) = ("sec-fetch-dest", "image");

async fn get_img(app: &TestApp, uri: &str) -> Reply {
    fetch(app, "GET", uri, &[IMG]).await
}

fn row_of(
    app: &TestApp,
    source: &str,
) -> impl std::future::Future<Output = Option<rpodder_core::types::ImageSource>> {
    let repo = app.repo();
    let hash = source_hash(source);
    async move { ImageRepo::image(&repo, &hash).await.unwrap() }
}

async fn admin(app: &TestApp, name: &str) -> TestUser {
    let user = app.create_user(name).await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

// ---------------------------------------------------------------------------
// Serving
// ---------------------------------------------------------------------------

#[tokio::test]
async fn first_get_fetches_then_serves_from_the_store() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, mock, _open) = serve_mock().await;
    let source = format!("{base}/alpha.png");
    let url = app.images().cover_url(&source);
    assert!(url.starts_with("/api/2/images/"), "{url}");

    // No credentials, and the directory is private: the route stays public.
    let first = get_img(&app, &url).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.header("content-type"), "image/png");
    assert_eq!(
        first.header("cache-control"),
        "public, max-age=604800, stale-while-revalidate=86400"
    );
    assert_eq!(first.header("x-content-type-options"), "nosniff");
    assert_eq!(first.header("vary"), "Sec-Fetch-Dest, Accept");
    assert_eq!(first.header("content-length"), first.body.len().to_string());
    assert!(first.headers.get("etag").is_none());
    let large = image::load_from_memory(&first.body).unwrap();
    assert_eq!((large.width(), large.height()), (600, 300));

    let again = get_img(&app, &url).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.body, first.body);
    let head = fetch(&app, "HEAD", &url, &[IMG]).await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.body.is_empty());
    let small = get_img(&app, &format!("{url}&w=160")).await;
    assert_eq!(small.status, StatusCode::OK);
    assert!(small.body.len() < first.body.len());
    assert_eq!(mock.hits("alpha.png"), 1, "fetched once");

    let row = row_of(&app, &source).await.unwrap();
    assert_eq!(row.state, "ready");
    assert_eq!(row.ext.as_deref(), Some("png"));
    assert_eq!(row.bytes as usize, first.body.len() + small.body.len());
    assert!(dir.files("tmp").is_empty(), "temp files removed");
}

#[tokio::test]
async fn octet_stream_and_redirects_are_decoded() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, _mock, _open) = serve_mock().await;
    for name in ["octet", "redirect"] {
        let url = app.images().cover_url(&format!("{base}/{name}"));
        let reply = get_img(&app, &url).await;
        assert_eq!(reply.status, StatusCode::OK, "{name}");
        assert_eq!(reply.header("content-type"), "image/jpeg", "{name}");
    }
}

#[tokio::test]
async fn concurrent_cold_requests_make_one_fetch() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, mock, _open) = serve_mock().await;
    let url = app.images().cover_url(&format!("{base}/opaque.png"));
    let (a, b) = tokio::join!(get_img(&app, &url), get_img(&app, &url));
    assert_eq!((a.status, b.status), (StatusCode::OK, StatusCode::OK));
    assert_eq!(mock.hits("opaque.png"), 1);
}

#[tokio::test]
async fn a_missing_object_is_fetched_again() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, mock, _open) = serve_mock().await;
    let source = format!("{base}/opaque.png");
    let url = app.images().cover_url(&source);
    assert_eq!(get_img(&app, &url).await.status, StatusCode::OK);
    let key = image_key(&source_hash(&source), 600, "jpg");
    std::fs::remove_file(dir.0.join(key)).unwrap();
    assert_eq!(get_img(&app, &url).await.status, StatusCode::OK);
    assert_eq!(mock.hits("opaque.png"), 2);
}

// ---------------------------------------------------------------------------
// Failures and the redirect to the original
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_failed_source_redirects_image_loads_only() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, mock, _open) = serve_mock().await;
    let source = format!("{base}/busy");
    let url = app.images().cover_url(&source);

    let first = get_img(&app, &url).await;
    assert_eq!(first.status, StatusCode::FOUND);
    assert_eq!(first.header("location"), source);
    assert_eq!(first.header("cache-control"), "public, max-age=300");
    assert_eq!(first.header("vary"), "Sec-Fetch-Dest, Accept");

    let accept = fetch(
        &app,
        "GET",
        &url,
        &[("accept", "image/avif,image/webp,*/*")],
    )
    .await;
    assert_eq!(accept.status, StatusCode::FOUND);
    let page = fetch(&app, "GET", &url, &[("sec-fetch-dest", "document")]).await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    assert_eq!(page.header("cache-control"), "public, max-age=300");
    let bare = fetch(&app, "GET", &url, &[]).await;
    assert_eq!(bare.status, StatusCode::NOT_FOUND, "curl without Accept");
    // A plain-HTTP origin gets no Sec-Fetch-*: a tab opened on the link
    // sends a navigation Accept, which names image types too.
    let tab = fetch(
        &app,
        "GET",
        &url,
        &[(
            "accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8",
        )],
    )
    .await;
    assert_eq!(
        tab.status,
        StatusCode::NOT_FOUND,
        "a navigation is never redirected"
    );
    assert_eq!(mock.hits("busy"), 1, "no refetch inside the backoff");

    // A request that read "absent" before the first fetch ended, and starts
    // its own fetch afterwards, must not hit the publisher inside the backoff.
    let mut done = app
        .images()
        .start_fetch(&source_hash(&source), &source, 0)
        .expect("a free queue slot");
    done.wait_for(|d| *d).await.unwrap();
    assert_eq!(mock.hits("busy"), 1, "a late fetch respects the backoff");

    let row = row_of(&app, &source).await.unwrap();
    assert_eq!(row.state, "failed");
    assert_eq!(row.error.as_deref(), Some("http_429"));
    assert_eq!(row.attempts, 1);
    let wait = row.next_attempt_at.unwrap() - Utc::now();
    assert!(wait > Duration::minutes(4) && wait <= Duration::minutes(5));
}

#[tokio::test]
async fn an_html_page_is_not_an_image() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, _mock, _open) = serve_mock().await;
    let source = format!("{base}/page");
    assert_eq!(
        get_img(&app, &app.images().cover_url(&source)).await.status,
        StatusCode::FOUND
    );
    let row = row_of(&app, &source).await.unwrap();
    assert_eq!(row.error.as_deref(), Some("not_image"));
}

#[tokio::test]
async fn private_addresses_are_forbidden_without_the_switch() {
    let dir = TempDir::new();
    let app = TestApp::with_images(&dir.0, false, json!({})).await;
    let (base, mock, _open) = serve_mock().await;
    let source = format!("{base}/opaque.png");
    let reply = get_img(&app, &app.images().cover_url(&source)).await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert_eq!(reply.header("location"), source);
    assert_eq!(mock.hits("opaque.png"), 0);
    let row = row_of(&app, &source).await.unwrap();
    assert_eq!(row.error.as_deref(), Some("forbidden"));
}

#[tokio::test]
async fn a_panicking_decode_leaves_a_failed_row_and_no_inflight_entry() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, _mock, _open) = serve_mock().await;
    app.images()
        .panic_on_decode
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let source = format!("{base}/opaque.png");
    let reply = get_img(&app, &app.images().cover_url(&source)).await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert_eq!(app.images().inflight_len(), 0);
    let row = row_of(&app, &source).await.unwrap();
    assert_eq!(row.error.as_deref(), Some("internal"));
}

// ---------------------------------------------------------------------------
// Signature, width and the URL helpers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn signature_is_checked_before_the_width() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, mock, _open) = serve_mock().await;
    let url = app.images().cover_url(&format!("{base}/opaque.png"));
    let (path, query) = url.split_once('?').unwrap();
    let mac = path.rsplit('/').next().unwrap();
    let flipped = format!(
        "{}{}",
        &mac[..31],
        if mac.ends_with('0') { "1" } else { "0" }
    );
    let forged = format!("/api/2/images/{flipped}?{query}");
    for uri in [
        forged.clone(),
        format!("{forged}&w=300"),
        format!("/api/2/images/{}?{query}", &mac[..20]),
        format!("/api/2/images/{mac}"),
    ] {
        let reply = get_img(&app, &uri).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(reply.header("cache-control"), "no-store");
    }
    let wide = get_img(&app, &format!("{url}&w=300")).await;
    assert_eq!(wide.status, StatusCode::BAD_REQUEST);
    assert_eq!(mock.hits("opaque.png"), 0, "nothing fetched");
}

#[tokio::test]
async fn cover_url_signs_only_what_it_should() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let cache: &ImageCache = app.images();
    let long = format!("https://cdn.example/{}", "a".repeat(1024));
    for passed in [
        "data:image/png;base64,AAAA",
        "ftp://cdn.example/x.png",
        "not a url",
        long.as_str(),
        "https://cdn.example/a\nb.png",
        "https://cdn.example/a\u{7}b.png",
        "http://rpodder.test/feeds/x/logo.png",
    ] {
        assert_eq!(cache.cover_url(passed), passed, "{passed:?}");
    }
    // Every reserved character round-trips to the same mac.
    let source = "https://cdn.example/a b+c&d=e%20f#g?h=é";
    let url = cache.cover_url(source);
    let parsed = reqwest::Url::parse(&format!("http://x{url}")).unwrap();
    let u: String = parsed
        .query_pairs()
        .find(|(k, _)| k == "u")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(u, source);
    let mac = parsed.path().rsplit('/').next().unwrap();
    assert_eq!(mac.len(), 32);
    assert!(cache.verify(&u, mac));
    assert!(!cache.verify(&u, &mac[..30]));
    assert!(!cache.verify("https://cdn.example/other", mac));

    assert_eq!(cover_for(Some(cache), None), None);
    assert_eq!(cover_for(Some(cache), Some("")), None);
    assert_eq!(
        cover_for(None, Some("https://cdn.example/x.png")).as_deref(),
        Some("https://cdn.example/x.png")
    );
}

// ---------------------------------------------------------------------------
// Load
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_full_queue_answers_503_without_fetching() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (base, mock, open) = serve_mock().await;
    let cache = app.images().clone();
    for i in 0..64 {
        let source = format!("{base}/slow{i}");
        assert!(
            cache
                .start_fetch(&source_hash(&source), &source, 0)
                .is_some()
        );
    }
    let extra = format!("{base}/opaque.png");
    let reply = get_img(&app, &cache.cover_url(&extra)).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.header("retry-after"), "2");
    assert_eq!(reply.header("cache-control"), "no-store");
    assert_eq!(mock.hits("opaque.png"), 0);
    open.send_replace(true);
}

#[tokio::test]
async fn busy_covers_do_not_starve_the_api() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let user = app.create_user("listener").await;
    let (base, _mock, open) = serve_mock().await;
    let mut held = Vec::new();
    for i in 0..32 {
        let app = app.clone();
        let url = app.images().cover_url(&format!("{base}/slow{i}"));
        held.push(tokio::spawn(
            async move { get_img(&app, &url).await.status },
        ));
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let started = std::time::Instant::now();
    let extra = get_img(&app, &app.images().cover_url(&format!("{base}/opaque.png"))).await;
    assert_eq!(extra.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "at once"
    );
    assert_eq!(
        fetch(&app, "GET", "/health", &[]).await.status,
        StatusCode::OK
    );
    let (status, _) = app.get(&user.cookie, "/api/2/devices/listener.json").await;
    assert_eq!(status, StatusCode::OK);
    for h in held {
        assert_eq!(
            h.await.unwrap(),
            StatusCode::SERVICE_UNAVAILABLE,
            "3 s wait"
        );
    }
    open.send_replace(true);
}

#[tokio::test]
async fn a_database_error_gives_503() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let url = app.images().cover_url("https://cdn.example/x.png");
    if let rpodder_db::Db::Sqlite(pool) = &*app.state.db {
        pool.close().await;
    }
    let reply = get_img(&app, &url).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.header("cache-control"), "no-store");
}

// ---------------------------------------------------------------------------
// Responses that carry covers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn without_a_cache_the_route_is_404_and_covers_are_originals() {
    let app = TestApp::new().await;
    let reply = get_img(&app, "/api/2/images/00000000000000000000000000000000?u=x").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.header("cache-control"), "no-store");

    let (podcast, _) = PodcastRepo::get_or_create_for_url(&app.repo(), "https://feed.example/a")
        .await
        .unwrap();
    let podcast = rpodder_core::types::Podcast {
        logo_url: Some("https://cdn.example/logo.jpg".into()),
        ..podcast
    };
    let response = crate::routes::directory::podcast_to_response(podcast, "u", None);
    assert_eq!(response.cover_url, response.logo_url);
    assert_eq!(response.scaled_logo_url, None);
}

#[tokio::test]
async fn podcast_responses_carry_cover_and_scaled_logo() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let (podcast, _) = PodcastRepo::get_or_create_for_url(&app.repo(), "https://feed.example/a")
        .await
        .unwrap();
    let logo = "https://cdn.example/logo.jpg";
    let podcast = rpodder_core::types::Podcast {
        logo_url: Some(logo.into()),
        ..podcast
    };
    let r = crate::routes::directory::podcast_to_response(podcast, "u", Some(app.images()));
    assert_eq!(r.logo_url.as_deref(), Some(logo), "gpodder field unchanged");
    let cover = r.cover_url.unwrap();
    assert!(cover.starts_with("/api/2/images/"), "{cover}");
    let scaled = r.scaled_logo_url.unwrap();
    assert_eq!(scaled, format!("http://rpodder.test{cover}&w=160"));
}

#[tokio::test]
async fn updates_keep_logo_url_and_gain_cover_url() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let user = app.create_user("sync").await;
    let feed = "https://feed.example/podcast.xml";
    let (podcast, _) = PodcastRepo::get_or_create_for_url(&app.repo(), feed)
        .await
        .unwrap();
    PodcastRepo::update(
        &app.repo(),
        &rpodder_core::types::Podcast {
            logo_url: Some("https://cdn.example/logo.jpg".into()),
            ..podcast
        },
    )
    .await
    .unwrap();
    let (status, _) = app
        .post_json(
            &user.cookie,
            "/api/2/subscriptions/sync/phone.json",
            json!({"add": [feed], "remove": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = app
        .get(&user.cookie, "/api/2/updates/sync/phone.json?since=0")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let added = &body["add"][0];
    assert_eq!(added["logo_url"], "https://cdn.example/logo.jpg");
    assert!(
        added["cover_url"]
            .as_str()
            .unwrap()
            .starts_with("/api/2/images/")
    );
}

#[tokio::test]
async fn in_progress_rewrites_the_logo_and_adds_the_episode_cover() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let user = app.create_user("player").await;
    let repo = app.repo();
    let feed = "https://feed.example/show.xml";
    let (podcast, _) = PodcastRepo::get_or_create_for_url(&repo, feed)
        .await
        .unwrap();
    PodcastRepo::update(
        &repo,
        &rpodder_core::types::Podcast {
            logo_url: Some("https://cdn.example/show.jpg".into()),
            ..podcast.clone()
        },
    )
    .await
    .unwrap();
    let media = "https://cdn.example/ep1.mp3";
    let (episode, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, media)
        .await
        .unwrap();
    EpisodeRepo::update(
        &repo,
        &rpodder_core::types::Episode {
            image_url: Some("https://cdn.example/ep1.jpg".into()),
            title: "One".into(),
            ..episode.clone()
        },
    )
    .await
    .unwrap();
    EpisodeActionRepo::create(
        &repo,
        &EpisodeAction {
            id: Uuid::now_v7(),
            user_id: user.user.id,
            device_id: None,
            episode_id: episode.id,
            action: EpisodeActionType::Play,
            podcast_ref_url: Some(feed.into()),
            episode_ref_url: Some(media.into()),
            started: Some(0),
            position: Some(60),
            total: Some(600),
            timestamp: Utc::now(),
            created_at: Utc::now(),
        },
    )
    .await
    .unwrap();
    let (status, body) = app.get(&user.cookie, "/api/2/me/in-progress").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let item = &body[0];
    let cache = app.images();
    assert_eq!(
        item["podcast_logo_url"],
        cache.cover_url("https://cdn.example/show.jpg")
    );
    assert_eq!(
        item["cover_url"],
        cache.cover_url("https://cdn.example/ep1.jpg")
    );
}

// ---------------------------------------------------------------------------
// Admin card and eviction
// ---------------------------------------------------------------------------

#[tokio::test]
async fn admin_images_needs_an_admin_and_reports_usage() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let reply = fetch(&app, "GET", "/api/admin/images", &[]).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let user = app.create_user("someone").await;
    let (status, _) = app.get(&user.cookie, "/api/admin/images").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    ImageRepo::image_ready(&app.repo(), "h", "jpg", 4096, Utc::now())
        .await
        .unwrap();
    let root = admin(&app, "root").await;
    let (status, body) = app.get(&root.cookie, "/api/admin/images").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({
            "on": true,
            "problem": null,
            "backend": "disk",
            "where": dir.0.display().to_string(),
            "usage": {"images": 1, "bytes": 4096},
        })
    );

    let off = TestApp::new().await;
    let root = admin(&off, "root").await;
    let (status, body) = off.get(&root.cookie, "/api/admin/images").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["on"], false);
    assert_eq!(body["backend"], serde_json::Value::Null);
    assert_eq!(body["usage"], json!({"images": 0, "bytes": 0}));
}

#[tokio::test]
async fn eviction_expires_then_trims_to_the_cap() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let root = admin(&app, "root").await;
    let (status, _) = app
        .send_full(
            Request::builder()
                .method("PUT")
                .uri("/api/admin/settings")
                .header(header::COOKIE, &root.cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"images": {"max_mb": 16, "retention_days": 1}}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .into_status();
    assert_eq!(status, StatusCode::OK);

    let repo = app.repo();
    let now = Utc::now();
    let mib = 1i64 << 20;
    // Two old rows (one failed, no files), then three recent ones of 8 MiB.
    ImageRepo::image_failed(
        &repo,
        "old-failed",
        "http_429",
        now,
        now - Duration::days(3),
    )
    .await
    .unwrap();
    ImageRepo::image_ready(&repo, "old-ready", "jpg", mib, now - Duration::days(2))
        .await
        .unwrap();
    for (i, hash) in ["lru", "mid", "new"].iter().enumerate() {
        ImageRepo::image_ready(
            &repo,
            hash,
            "png",
            8 * mib,
            now - Duration::minutes(30 - i as i64),
        )
        .await
        .unwrap();
        for w in [160, 600] {
            let path = dir.0.join(image_key(hash, w, "png"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"x").unwrap();
        }
    }
    app.images().run_eviction(now).await;

    for gone in ["old-failed", "old-ready", "lru"] {
        assert!(
            ImageRepo::image(&repo, gone).await.unwrap().is_none(),
            "{gone}"
        );
    }
    for kept in ["mid", "new"] {
        assert!(
            ImageRepo::image(&repo, kept).await.unwrap().is_some(),
            "{kept}"
        );
    }
    assert!(!dir.0.join(image_key("lru", 600, "png")).exists());
    assert!(dir.0.join(image_key("new", 160, "png")).exists());
    assert_eq!(ImageRepo::image_usage(&repo).await.unwrap().bytes, 16 * mib);
}

trait IntoStatus {
    fn into_status(self) -> (StatusCode, ());
}

impl IntoStatus for (StatusCode, HeaderMap, serde_json::Value) {
    fn into_status(self) -> (StatusCode, ()) {
        (self.0, ())
    }
}

#[tokio::test]
async fn external_results_get_covers_and_keep_the_rest() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let result = |logo: Option<&str>| crate::podcast_index::ExternalPodcast {
        title: "Show".into(),
        url: "https://feed.example/show.xml".into(),
        description: None,
        author: None,
        logo_url: logo.map(str::to_string),
        language: None,
        source: "podcastindex".into(),
    };
    let list = vec![result(Some("https://cdn.example/a.jpg")), result(None)];
    let out = crate::routes::directory::external_covers(Some(app.images()), list.clone());
    assert_eq!(
        out[0].logo_url.as_deref(),
        Some(app.images().cover_url("https://cdn.example/a.jpg").as_str())
    );
    assert_eq!(out[1].logo_url, None);
    assert_eq!(out[0].url, list[0].url);
    let off = crate::routes::directory::external_covers(None, list.clone());
    assert_eq!(off[0].logo_url, list[0].logo_url);
}

/// A feed read stores the item's image, and the podcast page gives it back
/// as the episode's `cover_url`; an item without one has none.
#[tokio::test]
async fn a_feed_item_image_becomes_the_episode_cover() {
    let dir = TempDir::new();
    let app = image_app(&dir).await;
    let user = app.create_user("reader").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let rss = format!(
        r#"<?xml version="1.0"?>
        <rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
        <channel><title>Covers</title><description>d</description>
        <itunes:image href="{base}/show.jpg"/>
        <item><title>Two</title><guid>two</guid>
          <pubDate>Tue, 13 Oct 2026 06:00:00 +0000</pubDate>
          <itunes:title>Two</itunes:title>
          <itunes:image href="{base}/two.jpg"/>
          <enclosure url="{base}/two.mp3" type="audio/mpeg" length="1"/></item>
        <item><title>One</title><guid>one</guid>
          <pubDate>Mon, 12 Oct 2026 06:00:00 +0000</pubDate>
          <enclosure url="{base}/one.mp3" type="audio/mpeg" length="1"/></item>
        </channel></rss>"#
    );
    let router = Router::new().route(
        "/feed.xml",
        get(move || {
            let rss = rss.clone();
            async move { ([(header::CONTENT_TYPE, "application/rss+xml")], rss) }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let feed = format!("{base}/feed.xml");
    let uri = format!(
        "/api/2/data/podcast/episodes.json?url={}",
        urlencoding::encode(&feed)
    );
    let (status, body) = app.get(&user.cookie, &uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cache = app.images();
    assert_eq!(
        body["podcast"]["cover_url"],
        cache.cover_url(&format!("{base}/show.jpg"))
    );
    let episodes = body["episodes"].as_array().unwrap();
    assert_eq!(episodes.len(), 2, "{body}");
    assert_eq!(
        episodes[0]["cover_url"],
        cache.cover_url(&format!("{base}/two.jpg"))
    );
    assert!(episodes[1]["cover_url"].is_null(), "{body}");

    // The episode page reads the same cover from episode.json.
    let episode = |media: &str| {
        format!(
            "/api/2/data/episode.json?podcast={}&url={}",
            urlencoding::encode(&feed),
            urlencoding::encode(&format!("{base}/{media}"))
        )
    };
    let (status, two) = app.get(&user.cookie, &episode("two.mp3")).await;
    assert_eq!(status, StatusCode::OK, "{two}");
    assert_eq!(
        two["cover_url"],
        cache.cover_url(&format!("{base}/two.jpg"))
    );
    let (status, one) = app.get(&user.cookie, &episode("one.mp3")).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert!(one.get("cover_url").is_none(), "{one}");
}
