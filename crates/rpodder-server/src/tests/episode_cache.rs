//! The shared episode cache (docs/specs/episode-cache.md, "Verification
//! criteria → Rust, src/tests/episode_cache.rs"): preparing and sharing, the
//! audio route, access, limits, recovery, the analysis filling and reading
//! the cache, matching, and eviction. Audio is podcast A of
//! `rpodder_audio::testkit`, served by a loopback site that counts requests
//! and can hold downloads.
#![cfg_attr(not(feature = "audio-analysis"), allow(unused_imports, dead_code))]

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower::ServiceExt;
use uuid::Uuid;

use rpodder_audio::testkit::{FixtureEpisode, insert_clip, melody, podcast_a};
use rpodder_core::repo::{
    AnalysisRepo, CopyRepo, EpisodeCacheRepo, EpisodeRepo, PodcastRepo, SegmentRepo, UserRepo,
};
use rpodder_core::types::{
    CacheEntry, CacheMatch, CacheState, ClaimOutcome, JobOrigin, PRIORITY_NEW, Podcast, ReadyFile,
    SegmentKind,
};
use rpodder_core::url::normalize_url;
use rpodder_feed::FeedFetcher;

use super::{TestApp, TestUser};
use crate::cache::s3::tests::{
    AK as S3_AK, BUCKET as S3_BUCKET, REGION as S3_REGION, SK as S3_SK, start_fake,
};
use crate::cache::store::{Store, new_key};
use crate::cache::{EpisodeCache, PROBLEM_S3, read_warning};

const TOKEN_QUERY: &str = "?token=0123456789abcdef0123456789abcdef";
const MIB: i64 = 1 << 20;
const GIB: i64 = 1 << 30;
const WAIT: StdDuration = StdDuration::from_secs(60);

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

/// A fresh directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("rpodder-cache-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// File names directly under `sub`.
    fn files(&self, sub: &str) -> Vec<String> {
        match std::fs::read_dir(self.0.join(sub)) {
            Ok(entries) => entries
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Hook = Arc<dyn Fn(usize) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

struct SiteState {
    /// Path → (body, Content-Type). Read at request time.
    files: Mutex<HashMap<String, (Bytes, &'static str)>>,
    hits: Mutex<HashMap<String, usize>>,
    /// Run before a media path answers, with its hit number (1 = first).
    hooks: Mutex<HashMap<String, Hook>>,
    held: AtomicBool,
    gate: Semaphore,
}

impl Default for SiteState {
    fn default() -> Self {
        Self {
            files: Mutex::default(),
            hits: Mutex::default(),
            hooks: Mutex::default(),
            held: AtomicBool::new(false),
            gate: Semaphore::new(0),
        }
    }
}

/// The publisher: feed `/feed/a.xml`, episode n at `/media/a-ep{n}.wav`.
#[derive(Clone)]
struct Site {
    base: String,
    state: Arc<SiteState>,
}

fn media_path(n: usize) -> String {
    format!("/media/a-ep{n}.wav")
}

fn rss(base: &str, count: usize) -> String {
    let first = Utc::now() - Duration::days(2);
    let items: String = (1..=count)
        .map(|n| {
            let date = (first + Duration::hours(n as i64)).to_rfc2822();
            format!(
                "<item><title>a episode {n}</title><guid>a-{n}</guid><pubDate>{date}</pubDate>\
                 <enclosure url=\"{base}{}\" type=\"audio/wav\" length=\"1\"/></item>",
                media_path(n)
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Show a</title>\
         <description>Synthetic audio</description><link>http://a.example</link>\
         {items}</channel></rss>"
    )
}

async fn serve(State(site): State<Arc<SiteState>>, uri: Uri) -> Response {
    let path = uri.path().to_string();
    let hit = {
        let mut hits = site.hits.lock().unwrap();
        let n = hits.entry(path.clone()).or_insert(0);
        *n += 1;
        *n
    };
    if path.starts_with("/media/") {
        if site.held.load(Ordering::SeqCst) {
            site.gate.acquire().await.unwrap().forget();
        }
        let hook = site.hooks.lock().unwrap().get(&path).cloned();
        if let Some(hook) = hook {
            hook(hit).await;
        }
    }
    let found = site.files.lock().unwrap().get(&path).cloned();
    match found {
        Some((body, content_type)) => {
            ([(header::CONTENT_TYPE, content_type)], body).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

impl Site {
    async fn start(wavs: &[Vec<u8>]) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(SiteState::default());
        {
            let mut files = state.files.lock().unwrap();
            files.insert(
                "/feed/a.xml".into(),
                (Bytes::from(rss(&base, wavs.len())), "application/rss+xml"),
            );
            for (i, wav) in wavs.iter().enumerate() {
                files.insert(media_path(i + 1), (Bytes::from(wav.clone()), "audio/wav"));
            }
        }
        let router = Router::new().fallback(serve).with_state(state.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { base, state }
    }

    fn hits(&self, n: usize) -> usize {
        let hits = self.state.hits.lock().unwrap();
        hits.get(&media_path(n)).copied().unwrap_or(0)
    }

    fn put(&self, n: usize, wav: Vec<u8>, content_type: &'static str) {
        let mut files = self.state.files.lock().unwrap();
        files.insert(media_path(n), (Bytes::from(wav), content_type));
    }

    fn remove(&self, n: usize) {
        self.state.files.lock().unwrap().remove(&media_path(n));
    }

    fn hook(&self, n: usize, hook: Hook) {
        self.state.hooks.lock().unwrap().insert(media_path(n), hook);
    }

    /// Media requests wait until `release`.
    fn hold(&self) {
        self.state.held.store(true, Ordering::SeqCst);
    }

    fn release(&self) {
        self.state.held.store(false, Ordering::SeqCst);
        self.state.gate.add_permits(1000);
    }
}

/// Podcast A published on a site, with alice subscribed.
struct Fx {
    app: TestApp,
    dir: TempDir,
    site: Site,
    alice: TestUser,
    podcast: Podcast,
    ids: Vec<Uuid>,
    feed: String,
    eps: Vec<FixtureEpisode>,
}

async fn subscribe(app: &TestApp, user: &TestUser, feed: &str) {
    let uri = format!("/api/2/subscriptions/{}/phone.json", user.user.username);
    let (status, body) = app
        .post_json(&user.cookie, &uri, json!({"add": [feed], "remove": []}))
        .await;
    assert_eq!(status, 200, "{body}");
}

async fn unsubscribe(app: &TestApp, user: &TestUser, feed: &str) {
    let uri = format!("/api/2/subscriptions/{}/phone.json", user.user.username);
    let (status, body) = app
        .post_json(&user.cookie, &uri, json!({"add": [], "remove": [feed]}))
        .await;
    assert_eq!(status, 200, "{body}");
}

/// The cache on, under a fresh directory, with `config` on top.
async fn fixture(config: Value) -> Fx {
    fixture_with(config, "", true).await
}

async fn fixture_with(config: Value, query: &str, cache: bool) -> Fx {
    let dir = TempDir::new();
    let app = if cache {
        TestApp::with_cache_config(&dir.0, config).await
    } else {
        TestApp::with_config(config).await
    };
    let eps = podcast_a();
    let wavs: Vec<Vec<u8>> = eps.iter().map(|e| e.wav.clone()).collect();
    let site = Site::start(&wavs).await;
    let alice = app.create_user("alice").await;
    let feed = normalize_url(&format!("{}/feed/a.xml{query}", site.base));
    subscribe(&app, &alice, &feed).await;
    crate::feed_updater::update_podcast_feed_forced(&app.db, &FeedFetcher::new(), &feed)
        .await
        .expect("feed read");
    let repo = app.repo();
    let podcast = PodcastRepo::find_by_url(&repo, &feed)
        .await
        .unwrap()
        .unwrap();
    let mut ids = Vec::new();
    for n in 1..=eps.len() {
        let url = normalize_url(&format!("{}{}", site.base, media_path(n)));
        let episode = EpisodeRepo::find_by_url(&repo, podcast.id, &url)
            .await
            .unwrap()
            .expect("episode stored");
        ids.push(episode.id);
    }
    Fx {
        app,
        dir,
        site,
        alice,
        podcast,
        ids,
        feed,
        eps,
    }
}

/// Poll `f` until it gives a value (60 s at most).
async fn eventually<T, F, Fut>(what: &str, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(StdDuration::from_millis(20)).await;
    }
}

/// The matcher (or the analysis) wrote its result.
fn settled(e: &CacheEntry) -> bool {
    e.state == CacheState::Ready && (e.match_kind != CacheMatch::Pending || e.duration_ms.is_some())
}

impl Fx {
    fn cache(&self) -> &Arc<EpisodeCache> {
        self.app.cache()
    }

    fn ep_url(&self, n: usize) -> String {
        normalize_url(&format!("{}{}", self.site.base, media_path(n)))
    }

    async fn post(&self, user: &TestUser, n: usize) -> (StatusCode, Value) {
        let body = json!({"podcast": self.feed, "episode": self.ep_url(n)});
        self.app
            .post_json(&user.cookie, "/api/2/me/cache", body)
            .await
    }

    async fn lookup(&self, user: &TestUser, n: usize) -> (StatusCode, Value) {
        let uri = format!(
            "/api/2/me/cache?podcast={}&episode={}",
            urlencoding::encode(&self.feed),
            urlencoding::encode(&self.ep_url(n))
        );
        self.app.get(&user.cookie, &uri).await
    }

    async fn by_id(&self, user: &TestUser, id: &str) -> (StatusCode, Value) {
        self.app
            .get(&user.cookie, &format!("/api/2/me/cache/{id}"))
            .await
    }

    async fn segments(&self, user: &TestUser, n: usize, cache: Option<&str>) -> Value {
        let mut uri = format!(
            "/api/2/me/segments?podcast={}&episode={}",
            urlencoding::encode(&self.feed),
            urlencoding::encode(&self.ep_url(n))
        );
        if let Some(id) = cache {
            uri.push_str(&format!("&cache={}", urlencoding::encode(id)));
        }
        let (status, body) = self.app.get(&user.cookie, &uri).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn entry(&self, n: usize) -> Option<CacheEntry> {
        EpisodeCacheRepo::entry_for_episode(&self.app.repo(), self.ids[n - 1])
            .await
            .unwrap()
    }

    async fn entry_by_id(&self, id: Uuid) -> Option<CacheEntry> {
        EpisodeCacheRepo::entry_by_id(&self.app.repo(), id)
            .await
            .unwrap()
    }

    /// Wait until the entry leaves `preparing`.
    async fn done(&self, id: Uuid) -> CacheEntry {
        eventually("the download", || async {
            self.entry_by_id(id)
                .await
                .filter(|e| e.state != CacheState::Preparing)
        })
        .await
    }

    /// Wait until episode n's entry is matched.
    async fn settled(&self, n: usize) -> CacheEntry {
        eventually("the match", || async {
            self.entry(n).await.filter(settled)
        })
        .await
    }

    /// POST, wait until ready, and return the ready view.
    async fn ready(&self, user: &TestUser, n: usize) -> Value {
        let (status, body) = self.post(user, n).await;
        assert!(status == 200 || status == 202, "{status} {body}");
        let id = Uuid::parse_str(body["id"].as_str().expect("an id")).unwrap();
        let entry = self.done(id).await;
        assert_eq!(entry.state, CacheState::Ready, "{entry:?}");
        let (status, view) = self.by_id(user, &id.to_string()).await;
        assert_eq!(status, 200, "{view}");
        view
    }

    fn stored_path(&self, entry: &CacheEntry) -> PathBuf {
        self.cache()
            .store()
            .local_path(&entry.storage_key)
            .expect("disk")
    }
}

fn id_of(view: &Value) -> String {
    view["id"].as_str().expect("an id").to_string()
}

async fn raw(app: &TestApp, req: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let resp = app.router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, bytes)
}

fn audio_req(cookie: &str, id: &str, range: Option<&str>) -> Request<Body> {
    let mut req = Request::builder()
        .uri(format!("/api/2/me/cache/{id}/audio"))
        .header(header::COOKIE, cookie);
    if let Some(range) = range {
        req = req.header(header::RANGE, range);
    }
    req.body(Body::empty()).unwrap()
}

/// An admin of `app`.
async fn root(app: &TestApp) -> TestUser {
    let user = app.create_user("root").await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

/// The cache switch through `PUT /api/admin/settings`: 0, 1, or null to go
/// back to the configuration.
async fn switch(app: &TestApp, cookie: &str, value: Value) -> StatusCode {
    let req = Request::builder()
        .method("PUT")
        .uri("/api/admin/settings")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"cache": {"enabled": value}}).to_string()))
        .unwrap();
    app.send_full(req).await.0
}

/// A `preparing` row for episode n, claimed without a job.
async fn claim_row(fx: &Fx, n: usize) -> CacheEntry {
    match EpisodeCacheRepo::claim_entry(
        &fx.app.repo(),
        fx.alice.user.id,
        fx.ids[n - 1],
        Uuid::now_v7(),
        &new_key(Some("wav")),
        false,
        2,
        Utc::now(),
    )
    .await
    .unwrap()
    {
        ClaimOutcome::Claimed { entry, .. } => entry,
        ClaimOutcome::LimitReached => panic!("limit"),
    }
}

/// Episode n's file written under the entry's key, and the row made ready
/// (its match still `pending`).
async fn store_ready(fx: &Fx, entry: &CacheEntry, n: usize) {
    let path = fx.stored_path(entry);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &fx.eps[n - 1].wav).unwrap();
    let ready = ReadyFile {
        bytes: fx.eps[n - 1].wav.len() as i64,
        mime: Some("audio/wav".into()),
        etag: None,
        content_length: None,
    };
    assert!(
        EpisodeCacheRepo::entry_ready(&fx.app.repo(), entry.id, &entry.storage_key, &ready)
            .await
            .unwrap()
    );
}

// ---------------------------------------------------------------------------
// Preparing and sharing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn post_prepares_then_polling_gives_ready() {
    let fx = fixture(json!({})).await;
    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["state"], "preparing");
    assert!(body["received"].is_u64(), "{body}");
    assert!(body.get("total").is_some(), "{body}");
    let id = id_of(&body);

    let view = fx.ready(&fx.alice, 1).await;
    assert_eq!(view["state"], "ready", "{view}");
    assert_eq!(view["id"], id.as_str());
    assert_eq!(view["url"], format!("/api/2/me/cache/{id}/audio"));
    assert_eq!(view["expires_at"], Value::Null);
    assert!(view["match"].is_string(), "{view}");
    // Never the publisher URL or who started it.
    assert!(!view.to_string().contains(&fx.site.base), "{view}");
    assert!(view.get("requested_by").is_none());

    let entry = fx.entry(1).await.unwrap();
    assert_eq!(entry.requested_by, Some(fx.alice.user.id));
    assert_eq!(entry.mime.as_deref(), Some("audio/wav"));
    assert_eq!(entry.bytes, fx.eps[0].wav.len() as i64);
    assert_eq!(
        std::fs::read(fx.stored_path(&entry)).unwrap(),
        fx.eps[0].wav
    );
    assert_eq!(fx.site.hits(1), 1);
}

#[tokio::test]
async fn concurrent_posts_download_once() {
    let fx = fixture(json!({})).await;
    fx.site.hold();
    let (a, b, c) = tokio::join!(
        fx.post(&fx.alice, 1),
        fx.post(&fx.alice, 1),
        fx.post(&fx.alice, 1)
    );
    for (status, body) in [&a, &b, &c] {
        assert_eq!(*status, 202, "{body}");
    }
    assert_eq!(id_of(&a.1), id_of(&b.1));
    assert_eq!(id_of(&a.1), id_of(&c.1));
    fx.site.release();
    let entry = fx.done(Uuid::parse_str(&id_of(&a.1)).unwrap()).await;
    assert_eq!(entry.state, CacheState::Ready);
    assert_eq!(fx.site.hits(1), 1);
}

#[tokio::test]
async fn second_user_reuses_a_ready_entry() {
    let fx = fixture(json!({})).await;
    let bob = fx.app.create_user("bob").await;
    let view = fx.ready(&fx.alice, 1).await;
    let (status, body) = fx.post(&bob, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "ready");
    assert_eq!(body["id"], view["id"]);
    assert_eq!(fx.site.hits(1), 1);
}

#[tokio::test]
async fn second_user_joins_a_download_without_a_slot() {
    let fx = fixture(json!({})).await;
    let bob = fx.app.create_user("bob").await;
    fx.site.hold();
    let (status, first) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{first}");
    let (status, joined) = fx.post(&bob, 1).await;
    assert_eq!(status, 202, "{joined}");
    assert_eq!(joined["state"], "preparing");
    assert_eq!(joined["id"], first["id"]);
    // Bob still has both of his own slots.
    for n in [2, 3] {
        let (status, body) = fx.post(&bob, n).await;
        assert_eq!(status, 202, "episode {n}: {body}");
    }
    fx.site.release();
    let entry = fx.done(Uuid::parse_str(&id_of(&first)).unwrap()).await;
    assert_eq!(entry.state, CacheState::Ready);
    assert_eq!(entry.requested_by, Some(fx.alice.user.id));
}

#[tokio::test]
async fn lookup_never_starts_a_download() {
    let fx = fixture(json!({})).await;
    let (status, body) = fx.lookup(&fx.alice, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"state": "none"}));
    assert_eq!(fx.site.hits(1), 0);
    assert!(fx.entry(1).await.is_none());

    let view = fx.ready(&fx.alice, 1).await;
    let (status, body) = fx.lookup(&fx.alice, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "ready");
    assert_eq!(body["id"], view["id"]);
    assert_eq!(fx.site.hits(1), 1);

    let (status, _) = fx
        .app
        .get(&fx.alice.cookie, "/api/2/me/cache?podcast=x")
        .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn post_refuses_anonymous_garbage_and_unknown_and_skips_non_feed_episodes() {
    let fx = fixture(json!({})).await;
    let body = json!({"podcast": fx.feed, "episode": fx.ep_url(1)}).to_string();
    let post = |cookie: &str, body: String| {
        Request::builder()
            .method("POST")
            .uri("/api/2/me/cache")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let (status, _, _) = raw(&fx.app, post("", body)).await;
    assert_eq!(status, 401);
    let (status, _, bytes) = raw(&fx.app, post(&fx.alice.cookie, "not json".into())).await;
    assert_eq!(status, 400);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"error": "invalid body"})
    );

    let unknown = json!({"podcast": fx.feed, "episode": "http://nowhere.example/x.mp3"});
    let (status, body) = fx
        .app
        .post_json(&fx.alice.cookie, "/api/2/me/cache", unknown)
        .await;
    assert_eq!(status, 404, "{body}");
    let uri = format!(
        "/api/2/me/cache?podcast={}&episode={}",
        urlencoding::encode(&fx.feed),
        urlencoding::encode("http://nowhere.example/x.mp3")
    );
    let (status, _) = fx.app.get(&fx.alice.cookie, &uri).await;
    assert_eq!(status, 404);

    // Known only from an episode action, never from a feed read.
    let stray = "http://media.example/stray.mp3";
    EpisodeRepo::get_or_create_for_url(&fx.app.repo(), fx.podcast.id, stray)
        .await
        .unwrap();
    let (status, body) = fx
        .app
        .post_json(
            &fx.alice.cookie,
            "/api/2/me/cache",
            json!({"podcast": fx.feed, "episode": stray}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"state": "off"}));
    assert_eq!(fx.site.hits(1), 0);
}

#[tokio::test]
async fn me_reports_episode_cache() {
    let dir = TempDir::new();
    let app = TestApp::with_cache(&dir.0).await;
    let alice = app.create_user("alice").await;
    let (status, body) = app.get(&alice.cookie, "/api/2/me").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["episode_cache"], true);

    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, body) = app.get(&alice.cookie, "/api/2/me").await;
    assert_eq!(body["episode_cache"], false);
}

// ---------------------------------------------------------------------------
// Audio route
// ---------------------------------------------------------------------------

#[tokio::test]
async fn audio_range_request_is_206_with_safe_headers() {
    let fx = fixture(json!({})).await;
    let id = id_of(&fx.ready(&fx.alice, 1).await);
    let (status, headers, body) = raw(
        &fx.app,
        audio_req(&fx.alice.cookie, &id, Some("bytes=0-99")),
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&body[..], &fx.eps[0].wav[..100]);
    let h = |name: header::HeaderName| headers.get(name).unwrap().to_str().unwrap().to_string();
    assert_eq!(h(header::CONTENT_LENGTH), "100");
    assert_eq!(
        h(header::CONTENT_RANGE),
        format!("bytes 0-99/{}", fx.eps[0].wav.len())
    );
    assert_eq!(h(header::CONTENT_TYPE), "audio/wav");
    assert_eq!(h(header::CONTENT_SECURITY_POLICY), "sandbox");
    assert_eq!(h(header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(h(header::CACHE_CONTROL), "private, max-age=0");
    assert_eq!(
        h(header::CONTENT_DISPOSITION),
        "inline; filename=\"episode.wav\""
    );

    // The whole file, with Accept-Ranges.
    let (status, headers, body) = raw(&fx.app, audio_req(&fx.alice.cookie, &id, None)).await;
    assert_eq!(status, 200);
    assert_eq!(body.len(), fx.eps[0].wav.len());
    assert_eq!(headers.get(header::ACCEPT_RANGES).unwrap(), "bytes");
}

#[tokio::test]
async fn audio_refuses_anonymous_malformed_and_missing() {
    let fx = fixture(json!({})).await;
    let id = id_of(&fx.ready(&fx.alice, 1).await);
    let (status, _, _) = raw(&fx.app, audio_req("", &id, None)).await;
    assert_eq!(status, 401);
    for bad in ["not-a-uuid", &Uuid::now_v7().to_string()] {
        let (status, _, body) = raw(&fx.app, audio_req(&fx.alice.cookie, bad, None)).await;
        assert_eq!(status, 404, "{bad}");
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"error": "not found"})
        );
    }
    let entry = fx.entry(1).await.unwrap();
    std::fs::remove_file(fx.stored_path(&entry)).unwrap();
    let (status, _, _) = raw(&fx.app, audio_req(&fx.alice.cookie, &id, None)).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn audio_from_an_html_enclosure_is_served_as_wav() {
    let fx = fixture(json!({})).await;
    fx.site.put(1, fx.eps[0].wav.clone(), "text/html");
    let id = id_of(&fx.ready(&fx.alice, 1).await);
    assert_eq!(
        fx.entry(1).await.unwrap().mime.as_deref(),
        Some("audio/wav")
    );
    let (status, headers, _) = raw(&fx.app, audio_req(&fx.alice.cookie, &id, None)).await;
    assert_eq!(status, 200);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "audio/wav");
}

// ---------------------------------------------------------------------------
// Access
// ---------------------------------------------------------------------------

#[tokio::test]
async fn private_feed_without_a_subscription_is_404() {
    let fx = fixture_with(json!({}), TOKEN_QUERY, true).await;
    let bob = fx.app.create_user("bob").await;
    let (status, body) = fx.post(&bob, 1).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body, json!({"error": "not found"}));
    assert!(fx.entry(1).await.is_none());

    let id = id_of(&fx.ready(&fx.alice, 1).await);
    let (status, _) = fx.by_id(&bob, &id).await;
    assert_eq!(status, 404);
    let (status, _, _) = raw(&fx.app, audio_req(&bob.cookie, &id, None)).await;
    assert_eq!(status, 404);
    let (status, _) = fx.lookup(&bob, 1).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn unsubscribing_loses_access_but_the_entry_stays() {
    let fx = fixture_with(json!({}), TOKEN_QUERY, true).await;
    let carol = fx.app.create_user("carol").await;
    subscribe(&fx.app, &carol, &fx.feed).await;
    let id = id_of(&fx.ready(&fx.alice, 1).await);

    unsubscribe(&fx.app, &fx.alice, &fx.feed).await;
    let (status, _) = fx.by_id(&fx.alice, &id).await;
    assert_eq!(status, 404);
    let (status, body) = fx.by_id(&carol, &id).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "ready");
    let (status, _, _) = raw(&fx.app, audio_req(&carol.cookie, &id, None)).await;
    assert_eq!(status, 200);
}

// ---------------------------------------------------------------------------
// Limits and failures
// ---------------------------------------------------------------------------

#[tokio::test]
async fn too_large_fails_then_a_post_starts_again() {
    // The fixture's WAVs are about 3 MB.
    let fx = fixture(json!({"analysis_max_episode_mb": 1})).await;
    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    let id = id_of(&body);
    let entry = fx.done(Uuid::parse_str(&id).unwrap()).await;
    assert_eq!(entry.state, CacheState::Failed);
    let (status, view) = fx.by_id(&fx.alice, &id).await;
    assert_eq!(status, 200);
    assert_eq!(
        view,
        json!({"state": "failed", "id": id, "error": "too_large"})
    );
    assert!(fx.dir.files("episodes").is_empty());

    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["state"], "preparing");
    assert_eq!(body["id"], id.as_str());
    fx.done(Uuid::parse_str(&id).unwrap()).await;
    assert_eq!(fx.site.hits(1), 2);
}

// Server status 12d: the store evidence comes from the real download path.
#[tokio::test]
async fn a_stored_episode_is_good_store_evidence() {
    let fx = fixture(json!({})).await;
    assert!(fx.cache().last_store().is_none());
    fx.ready(&fx.alice, 1).await;
    // Noted right after the entry turns ready.
    let event = eventually("the store event", || async { fx.cache().last_store() }).await;
    assert!(event.ok, "a disk store is good evidence");
}

// Server status 12d: an S3 PUT that keeps failing is failed store evidence.
#[tokio::test]
async fn a_failed_s3_upload_is_bad_store_evidence() {
    let (endpoint, s3) = start_fake().await;
    let tmp = TempDir::new();
    let config = json!({
        "cache_backend": "s3",
        "cache_dir": tmp.0.display().to_string(),
        "cache_s3_endpoint": endpoint,
        "cache_s3_bucket": S3_BUCKET,
        "cache_s3_region": S3_REGION,
        "cache_s3_access_key": S3_AK,
        "cache_s3_secret_key": S3_SK,
    });
    let fx = fixture_with(config, "", false).await;
    // The PUT and its one retry.
    s3.fail_next(&[500, 500]);
    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    let entry = fx.done(Uuid::parse_str(&id_of(&body)).unwrap()).await;
    assert_eq!(entry.state, CacheState::Failed);
    assert_eq!(s3.count(axum::http::Method::PUT), 2);
    assert!(s3.state().objects.is_empty());
    // Noted right after the entry is marked failed.
    let event = eventually("the store event", || async { fx.cache().last_store() }).await;
    assert!(!event.ok, "a failed upload is bad evidence");
}

#[tokio::test]
async fn a_third_download_of_one_user_is_429() {
    let fx = fixture(json!({})).await;
    fx.site.hold();
    for n in [1, 2] {
        let (status, body) = fx.post(&fx.alice, n).await;
        assert_eq!(status, 202, "{body}");
    }
    let (status, body) = fx.post(&fx.alice, 3).await;
    assert_eq!(status, 429, "{body}");
    assert_eq!(body, json!({"error": "too many downloads in progress"}));
    assert!(fx.entry(3).await.is_none());
    fx.site.release();
}

#[tokio::test]
async fn cache_off_answers_off() {
    let fx = fixture_with(json!({}), "", false).await;
    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"state": "off"}));
    let (status, body) = fx.lookup(&fx.alice, 1).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({"state": "off"}));
    // As POST and lookup: a polling tab moves to the publisher at once.
    let (status, body) = fx.by_id(&fx.alice, &Uuid::now_v7().to_string()).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({"state": "off"}));
    assert_eq!(fx.site.hits(1), 0);
}

#[tokio::test]
async fn a_failed_presence_check_keeps_the_entry_ready() {
    let fx = fixture(json!({})).await;
    let view = fx.ready(&fx.alice, 1).await;
    let before = fx.entry(1).await.unwrap();
    std::fs::remove_file(fx.stored_path(&before)).unwrap();
    let Store::Disk(disk) = fx.cache().store() else {
        panic!("disk");
    };
    disk.set_presence_unknown(true);

    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "ready");
    assert_eq!(body["id"], view["id"]);
    let (_, body) = fx.lookup(&fx.alice, 1).await;
    assert_eq!(body["state"], "ready");
    assert_eq!(fx.entry(1).await.unwrap().storage_key, before.storage_key);
    assert_eq!(fx.site.hits(1), 1);
}

// ---------------------------------------------------------------------------
// Recovery
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_ready_row_whose_file_is_gone_is_prepared_again() {
    let fx = fixture(json!({})).await;
    let view = fx.ready(&fx.alice, 1).await;
    let before = fx.entry(1).await.unwrap();
    std::fs::remove_file(fx.stored_path(&before)).unwrap();
    let (_, body) = fx.lookup(&fx.alice, 1).await;
    assert_eq!(body, json!({"state": "none"}));

    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["id"], view["id"]);
    let after = fx.done(before.id).await;
    assert_eq!(after.state, CacheState::Ready);
    assert_ne!(after.storage_key, before.storage_key);
    assert!(fx.stored_path(&after).exists());
    assert_eq!(fx.site.hits(1), 2);
}

#[tokio::test]
async fn get_requeues_a_stale_preparing_row() {
    let fx = fixture(json!({})).await;
    let claimed = EpisodeCacheRepo::claim_entry(
        &fx.app.repo(),
        fx.alice.user.id,
        fx.ids[0],
        Uuid::now_v7(),
        &new_key(Some("wav")),
        false,
        2,
        Utc::now(),
    )
    .await
    .unwrap();
    let ClaimOutcome::Claimed { entry, started } = claimed else {
        panic!("claimed");
    };
    assert!(started);
    assert!(!fx.cache().is_active(entry.id));
    let (status, body) = fx.by_id(&fx.alice, &entry.id.to_string()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "preparing");
    assert_eq!(fx.done(entry.id).await.state, CacheState::Ready);
    assert_eq!(fx.site.hits(1), 1);
}

#[tokio::test]
async fn startup_sweep_requeues_rematches_and_clears_tmp() {
    let fx = fixture(json!({})).await;
    // Episode 1: preparing, its job lost. Episode 2: ready, never matched.
    let lost = claim_row(&fx, 1).await;
    let pending = claim_row(&fx, 2).await;
    store_ready(&fx, &pending, 2).await;
    std::fs::write(fx.dir.0.join("tmp/leftover"), b"x").unwrap();

    // A restart: a new cache over the same database and directory.
    let config: crate::config::AppConfig = serde_json::from_value(json!({
        "cache_backend": "disk",
        "cache_dir": fx.dir.0.display().to_string(),
    }))
    .unwrap();
    let (restarted, status) =
        EpisodeCache::from_config(&config, fx.app.db.clone(), fx.app.state.settings.clone()).await;
    assert!(restarted.is_some(), "{status:?}");
    assert!(!fx.dir.files("tmp").contains(&"leftover".to_string()));

    assert_eq!(fx.done(lost.id).await.state, CacheState::Ready);
    assert_eq!(fx.site.hits(1), 1);
    #[cfg(feature = "audio-analysis")]
    {
        // No analysis job nor fingerprint: unmatched, with its duration.
        let matched = fx.settled(2).await;
        assert_eq!(matched.match_kind, CacheMatch::Unmatched);
        assert!(matched.duration_ms.is_some());
    }
}

#[tokio::test]
async fn startup_sweep_when_off() {
    let fx = fixture(json!({})).await;
    let lost = claim_row(&fx, 1).await;
    let pending = claim_row(&fx, 2).await;
    store_ready(&fx, &pending, 2).await;

    // A restart with the switch off in the configuration.
    let config: crate::config::AppConfig = serde_json::from_value(json!({
        "cache_backend": "disk",
        "cache_dir": fx.dir.0.display().to_string(),
        "cache_enabled": false,
    }))
    .unwrap();
    let settings = crate::settings::LiveSettings::load(&config, &fx.app.db)
        .await
        .unwrap();
    let (restarted, status) = EpisodeCache::from_config(&config, fx.app.db.clone(), settings).await;
    let restarted = restarted.unwrap_or_else(|| panic!("{status:?}"));

    let failed = fx.entry_by_id(lost.id).await.unwrap();
    assert_eq!(failed.state, CacheState::Failed);
    assert_eq!(failed.error.as_deref(), Some("off"));
    assert_eq!(fx.site.hits(1), 0);
    assert_eq!(restarted.match_decodes(), 0);
    assert_eq!(fx.entry(2).await.unwrap().match_kind, CacheMatch::Pending);
}

#[tokio::test]
async fn switched_off_reads_as_off() {
    let fx = fixture(json!({})).await;
    let admin = root(&fx.app).await;
    let id = id_of(&fx.ready(&fx.alice, 1).await);
    assert_eq!(switch(&fx.app, &admin.cookie, json!(0)).await, 200);

    let (_, me) = fx.app.get(&fx.alice.cookie, "/api/2/me").await;
    assert_eq!(me["episode_cache"], false);
    let off = json!({"state": "off"});
    assert_eq!(fx.post(&fx.alice, 1).await, (StatusCode::OK, off.clone()));
    assert_eq!(fx.lookup(&fx.alice, 1).await, (StatusCode::OK, off.clone()));
    assert_eq!(
        fx.by_id(&fx.alice, &id).await,
        (StatusCode::OK, off.clone())
    );
    assert_eq!(
        fx.by_id(&fx.alice, "not-a-uuid").await,
        (StatusCode::OK, off)
    );
    let (status, _, _) = raw(&fx.app, audio_req(&fx.alice.cookie, &id, Some("bytes=0-9"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The card still counts what is stored.
    let (_, card) = fx.app.get(&admin.cookie, "/api/admin/cache").await;
    assert_eq!(card["entries"], 1, "{card}");

    assert_eq!(switch(&fx.app, &admin.cookie, Value::Null).await, 200);
    let (status, view) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["state"], "ready");
    assert_eq!(id_of(&view), id);
    let (status, _, _) = raw(&fx.app, audio_req(&fx.alice.cookie, &id, Some("bytes=0-9"))).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(fx.site.hits(1), 1);
}

#[tokio::test]
async fn switched_off_download_is_dropped() {
    let fx = fixture(json!({})).await;
    let admin = root(&fx.app).await;
    fx.site.hold();
    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    let entry = fx.entry(1).await.unwrap();
    eventually("the download to start", || async {
        (fx.site.hits(1) == 1).then_some(())
    })
    .await;
    assert_eq!(switch(&fx.app, &admin.cookie, json!(0)).await, 200);
    fx.site.release();
    eventually("the job to end", || async {
        (!fx.cache().is_active(entry.id)).then_some(())
    })
    .await;
    let failed = fx.entry(1).await.unwrap();
    assert_eq!(failed.state, CacheState::Failed);
    assert_eq!(failed.error.as_deref(), Some("off"));
    assert!(
        fx.dir.files("episodes").is_empty(),
        "{:?}",
        fx.dir.files("episodes")
    );
    assert!(fx.dir.files("tmp").is_empty(), "{:?}", fx.dir.files("tmp"));
}

#[tokio::test]
async fn switched_off_a_queued_download_never_starts() {
    let fx = fixture(json!({})).await;
    let admin = root(&fx.app).await;
    let entry = claim_row(&fx, 1).await;
    assert_eq!(switch(&fx.app, &admin.cookie, json!(0)).await, 200);
    fx.cache().enqueue(entry.id).unwrap();
    eventually("the job to end", || async {
        (!fx.cache().is_active(entry.id)).then_some(())
    })
    .await;
    let failed = fx.entry_by_id(entry.id).await.unwrap();
    assert_eq!(failed.state, CacheState::Failed);
    assert_eq!(failed.error.as_deref(), Some("off"));
    assert_eq!(fx.site.hits(1), 0);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn resume_rematches_pending() {
    let fx = fixture(json!({})).await;
    let admin = root(&fx.app).await;
    let entry = claim_row(&fx, 2).await;
    store_ready(&fx, &entry, 2).await;
    assert!(
        EpisodeCacheRepo::entry_matched(
            &fx.app.repo(),
            entry.id,
            &entry.storage_key,
            CacheMatch::Identical,
            Some(150_000),
            None,
        )
        .await
        .unwrap()
    );
    assert_eq!(switch(&fx.app, &admin.cookie, json!(0)).await, 200);

    // A match job reaching the matcher after the flip: dropped, marked pending.
    fx.cache().match_now(entry.id, &entry.storage_key).await;
    assert_eq!(fx.cache().match_decodes(), 0);
    assert_eq!(fx.entry(2).await.unwrap().match_kind, CacheMatch::Pending);

    assert_eq!(switch(&fx.app, &admin.cookie, Value::Null).await, 200);
    eventually("the re-match", || async {
        fx.entry(2)
            .await
            .filter(|e| e.match_kind != CacheMatch::Pending)
    })
    .await;
    assert_eq!(fx.cache().match_decodes(), 1);
}

#[tokio::test]
async fn a_row_deleted_during_the_download_leaves_no_object() {
    let fx = fixture(json!({})).await;
    fx.site.hold();
    let (status, body) = fx.post(&fx.alice, 1).await;
    assert_eq!(status, 202, "{body}");
    let entry = fx.entry(1).await.unwrap();
    eventually("the download to start", || async {
        (fx.site.hits(1) == 1).then_some(())
    })
    .await;
    EpisodeCacheRepo::delete_entry(&fx.app.repo(), entry.id, &entry.storage_key)
        .await
        .unwrap();
    fx.site.release();
    eventually("the job to end", || async {
        (!fx.cache().is_active(entry.id)).then_some(())
    })
    .await;
    assert!(fx.entry(1).await.is_none());
    assert!(
        fx.dir.files("episodes").is_empty(),
        "{:?}",
        fx.dir.files("episodes")
    );
    assert!(fx.dir.files("tmp").is_empty(), "{:?}", fx.dir.files("tmp"));
}

// ---------------------------------------------------------------------------
// The analysis fills and reads the cache
// ---------------------------------------------------------------------------

#[cfg(feature = "audio-analysis")]
mod analysis {
    use super::*;
    use crate::analysis::{AnalysisSettings, scheduler, thread::AnalysisThread, worker::Worker};
    use crate::settings::LiveSettings;
    use rpodder_core::types::JobStatus;

    fn settings() -> AnalysisSettings {
        AnalysisSettings {
            workers: 1,
            backfill: 4,
            keep: 20,
            daily_cap_bytes: None,
            user_cap_bytes: None,
            max_rate_bytes: None,
            max_episode_bytes: 64 * 1024 * 1024,
            start_delay_max: std::time::Duration::ZERO,
        }
    }

    /// An analysis worker, with the app's cache or without any.
    fn worker(fx: &Fx, cache: bool) -> Worker {
        Worker::new(
            fx.app.db.clone(),
            LiveSettings::fixed(settings()),
            rpodder_feed::MediaFetcher::with_private("rpodder-test", true),
            AnalysisThread::spawn("test-analysis").unwrap(),
            tokio::time::Instant::now(),
            fx.app.copies.clone(),
        )
        .with_cache(cache.then(|| fx.cache().clone()))
    }

    async fn drain(w: &Worker) -> usize {
        let mut n = 0;
        while w.run_once(Utc::now()).await.unwrap() {
            n += 1;
            assert!(n < 50, "the queue never empties");
        }
        n
    }

    /// Queue the backfill of the 4 episodes and run it.
    async fn analyse_all(fx: &Fx, cache: bool) {
        let queued =
            scheduler::ensure_jobs_for_podcast(&fx.app.db, &settings(), fx.podcast.id, Utc::now())
                .await
                .unwrap();
        assert_eq!(queued, 4);
        assert_eq!(drain(&worker(fx, cache)).await, 4);
    }

    async fn enqueue(fx: &Fx, n: usize) {
        let queued = AnalysisRepo::enqueue(
            &fx.app.repo(),
            fx.ids[n - 1],
            fx.podcast.id,
            PRIORITY_NEW,
            0,
            JobOrigin::New,
            None,
            Utc::now(),
        )
        .await
        .unwrap();
        assert!(queued);
    }

    fn analysis_files(fx: &Fx) -> Vec<String> {
        fx.dir
            .files("tmp")
            .into_iter()
            .filter(|f| f.starts_with("analysis-"))
            .collect()
    }

    #[tokio::test]
    async fn an_analysed_episode_is_ready_and_identical() {
        let fx = fixture(json!({})).await;
        analyse_all(&fx, true).await;
        for n in 1..=4 {
            let entry = fx.entry(n).await.expect("an entry");
            assert_eq!(entry.state, CacheState::Ready, "ep{n}");
            assert_eq!(entry.match_kind, CacheMatch::Identical, "ep{n}");
            assert_eq!(entry.requested_by, None);
            assert!((entry.duration_ms.unwrap() - 150_000).abs() <= 50);
            assert_eq!(entry.bytes, fx.eps[n - 1].wav.len() as i64);
            assert_eq!(fx.site.hits(n), 1);
        }
        assert_eq!(fx.dir.files("episodes").len(), 4);
        assert!(analysis_files(&fx).is_empty());

        let (status, view) = fx.post(&fx.alice, 4).await;
        assert_eq!(status, 200, "{view}");
        assert_eq!(view["state"], "ready");
        assert_eq!(view["match"], "identical");
        assert_eq!(fx.site.hits(4), 1);

        let id = id_of(&view);
        let plain = fx.segments(&fx.alice, 4, None).await;
        let cached = fx.segments(&fx.alice, 4, Some(&id)).await;
        assert!(plain.get("cache_entry").is_none(), "{plain}");
        assert_eq!(cached["cache_entry"], true, "{cached}");
        assert_eq!(cached["segments"], plain["segments"]);
        assert!(!plain["segments"].as_array().unwrap().is_empty());
        assert_eq!(cached["copy"], json!({"status": "matched", "reason": null}));
        let entry = fx.entry(4).await.unwrap();
        assert_eq!(cached["analysed_duration_ms"], entry.duration_ms.unwrap());
        let podcast_id = fx.podcast.id.to_string();
        assert_eq!(plain["podcast_id"], podcast_id, "{plain}");
        assert_eq!(cached["podcast_id"], podcast_id, "{cached}");
    }

    #[tokio::test]
    async fn without_the_cache_the_analysis_keeps_nothing() {
        let fx = fixture(json!({})).await;
        analyse_all(&fx, false).await;
        for n in 1..=4 {
            assert!(fx.entry(n).await.is_none());
        }
        assert!(fx.dir.files("tmp").is_empty());
        assert!(fx.dir.files("episodes").is_empty());
    }

    #[tokio::test]
    async fn switched_off_the_analysis_neither_reads_nor_keeps() {
        let fx = fixture(json!({})).await;
        let view = fx.ready(&fx.alice, 4).await;
        fx.settled(4).await;
        let settings = &fx.app.state.settings;
        let off = json!({"cache": {"enabled": 0}});
        settings
            .update(&fx.app.db, &off, fx.alice.user.id, Utc::now())
            .await
            .unwrap();

        analyse_all(&fx, true).await;
        assert_eq!(fx.site.hits(4), 2, "the analysis downloaded, not read");
        for n in 1..=3 {
            assert!(fx.entry(n).await.is_none(), "ep{n}");
        }
        let entry = fx.entry(4).await.unwrap();
        assert_eq!(entry.id.to_string(), id_of(&view));
        assert_eq!(entry.match_kind, CacheMatch::Pending);
        assert_eq!(fx.dir.files("episodes").len(), 1);
        assert!(analysis_files(&fx).is_empty());

        let back = json!({"cache": {"enabled": null}});
        settings
            .update(&fx.app.db, &back, fx.alice.user.id, Utc::now())
            .await
            .unwrap();
        fx.cache().resume();
        eventually("the re-match", || async {
            fx.entry(4)
                .await
                .filter(|e| e.match_kind != CacheMatch::Pending)
        })
        .await;
    }

    #[tokio::test]
    async fn failed_or_dropped_jobs_leave_nothing() {
        let fx = fixture(json!({})).await;
        // Episode 1: the enclosure is gone. Episode 2: purged mid-download.
        fx.site.remove(1);
        let app = fx.app.clone();
        let episode = fx.ids[1];
        fx.site.hook(
            2,
            Arc::new(move |_| {
                let app = app.clone();
                Box::pin(async move {
                    AnalysisRepo::delete_job(&app.repo(), episode)
                        .await
                        .unwrap();
                })
            }),
        );
        enqueue(&fx, 1).await;
        enqueue(&fx, 2).await;
        assert_eq!(drain(&worker(&fx, true)).await, 2);
        assert!(fx.entry(1).await.is_none());
        assert!(fx.entry(2).await.is_none());
        assert!(fx.dir.files("tmp").is_empty(), "{:?}", fx.dir.files("tmp"));
        assert!(fx.dir.files("episodes").is_empty());
        assert_eq!(fx.site.hits(2), 1);
    }

    #[tokio::test]
    async fn a_players_entry_ready_first_is_kept_and_rematched() {
        let fx = fixture(json!({})).await;
        // While the analysis downloads episode 4, a player's download of it
        // finishes.
        let app = fx.app.clone();
        let alice_cookie = fx.alice.cookie.clone();
        let body = json!({"podcast": fx.feed, "episode": fx.ep_url(4)});
        let episode = fx.ids[3];
        fx.site.hook(
            4,
            Arc::new(move |hit| {
                let (app, cookie, body) = (app.clone(), alice_cookie.clone(), body.clone());
                Box::pin(async move {
                    if hit != 1 {
                        return;
                    }
                    let (status, view) = app.post_json(&cookie, "/api/2/me/cache", body).await;
                    assert_eq!(status, 202, "{view}");
                    eventually("the player's download", || async {
                        EpisodeCacheRepo::entry_for_episode(&app.repo(), episode)
                            .await
                            .unwrap()
                            .filter(|e| e.state == CacheState::Ready)
                    })
                    .await;
                })
            }),
        );
        enqueue(&fx, 4).await;
        assert_eq!(drain(&worker(&fx, true)).await, 1);
        assert_eq!(fx.site.hits(4), 2);

        let players = fx.entry(4).await.unwrap();
        assert_eq!(players.requested_by, Some(fx.alice.user.id));
        let matched = eventually("the re-match", || async {
            fx.entry(4)
                .await
                .filter(|e| e.match_kind == CacheMatch::Identical)
        })
        .await;
        assert_eq!(matched.id, players.id);
        assert_eq!(matched.storage_key, players.storage_key);
        // The analysis's object was deleted.
        assert_eq!(fx.dir.files("episodes").len(), 1);
        // The player's own match, then the re-match after the lost adopt.
        eventually("both matches", || async {
            (fx.cache().match_decodes() >= 2).then_some(())
        })
        .await;
    }

    // -----------------------------------------------------------------------
    // Matching
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn played_first_then_the_analysis_reads_the_entry() {
        let fx = fixture(json!({})).await;
        // The segments request queues the job (and the backfill).
        let body = fx.segments(&fx.alice, 4, None).await;
        assert_eq!(body["status"], "queued", "{body}");
        let view = fx.ready(&fx.alice, 4).await;
        let entry = fx.settled(4).await;
        assert_eq!(entry.match_kind, CacheMatch::Pending);
        let decodes = fx.cache().match_decodes();

        drain(&worker(&fx, true)).await;
        assert_eq!(fx.site.hits(4), 1, "the analysis read the cached file");
        let entry = fx.entry(4).await.unwrap();
        assert_eq!(entry.id.to_string(), id_of(&view));
        assert_eq!(entry.match_kind, CacheMatch::Identical);
        assert_eq!(fx.cache().match_decodes(), decodes, "no matcher decode");
        let cached = fx.segments(&fx.alice, 4, Some(&id_of(&view))).await;
        assert_eq!(cached["cache_entry"], true);
        assert_eq!(cached["copy"]["status"], "matched");
    }

    #[tokio::test]
    async fn an_unreadable_cached_file_falls_back_to_the_download() {
        let fx = fixture(json!({})).await;
        let body = fx.segments(&fx.alice, 4, None).await;
        assert_eq!(body["status"], "queued", "{body}");
        fx.ready(&fx.alice, 4).await;
        let entry = fx.settled(4).await;
        std::fs::write(fx.stored_path(&entry), b"not audio at all").unwrap();

        drain(&worker(&fx, true)).await;
        assert_eq!(fx.site.hits(4), 2, "the analysis downloaded the episode");
        let job = AnalysisRepo::job_for_episode(&fx.app.repo(), fx.ids[3])
            .await
            .unwrap()
            .expect("a job");
        assert_eq!(job.status, JobStatus::Done, "{job:?}");
        assert!(
            analysis_files(&fx).is_empty(),
            "the download is not left behind"
        );
        let after = fx.entry(4).await.expect("the entry stays");
        assert_eq!(
            (after.id, &after.storage_key),
            (entry.id, &entry.storage_key)
        );
        assert_eq!(after.state, CacheState::Ready);
    }

    #[tokio::test]
    async fn a_variant_of_an_analysed_episode_is_aligned() {
        let fx = fixture(json!({})).await;
        analyse_all(&fx, false).await;
        let key = |segs: &[rpodder_core::types::EpisodeSegment]| {
            segs.iter()
                .map(|s| (s.id, s.start_ms, s.end_ms))
                .collect::<Vec<_>>()
        };
        let repo = fx.app.repo();
        let before = SegmentRepo::list_for_episode(&repo, fx.ids[3])
            .await
            .unwrap();
        let outro = before
            .iter()
            .find(|s| s.kind == SegmentKind::Outro)
            .expect("analysed outro")
            .clone();
        // The host now serves episode 4 with a 20 s ad at 60 s.
        let variant = insert_clip(&fx.eps[3].wav, 60.0, &melody(9, 20.0));
        fx.site.put(4, variant, "audio/wav");

        let id = id_of(&fx.ready(&fx.alice, 4).await);
        let entry = fx.settled(4).await;
        assert_eq!(entry.match_kind, CacheMatch::Aligned, "{entry:?}");
        assert!(entry.alignment.is_some());
        assert!((entry.duration_ms.unwrap() - 170_000).abs() <= 50);

        let body = fx.segments(&fx.alice, 4, Some(&id)).await;
        assert_eq!(body["cache_entry"], true, "{body}");
        assert_eq!(body["copy"], json!({"status": "matched", "reason": null}));
        assert_eq!(body["analysed_duration_ms"], entry.duration_ms.unwrap());
        let segments = body["segments"].as_array().unwrap();
        let near = |v: &Value, ms: i64, tol: i64| (v.as_i64().unwrap() - ms).abs() <= tol;
        assert!(
            segments.iter().any(|s| s["kind"] == "ad"
                && s["reportable"] == false
                && near(&s["start_ms"], 60_000, 1_500)
                && near(&s["end_ms"], 80_000, 1_500)),
            "{body}"
        );
        let moved = segments
            .iter()
            .find(|s| s["id"] == outro.id.to_string())
            .expect("the outro");
        assert!(
            near(&moved["start_ms"], outro.start_ms + 20_000, 1_500),
            "{body}"
        );

        // The analysed copy is unchanged, and no publisher copy was stored.
        let after = SegmentRepo::list_for_episode(&repo, fx.ids[3])
            .await
            .unwrap();
        assert_eq!(key(&after), key(&before));
        assert!(
            CopyRepo::copies_for_episode(&repo, fx.ids[3])
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_done_job_without_its_fingerprint_gives_unmatched() {
        let fx = fixture(json!({})).await;
        analyse_all(&fx, false).await;
        if let rpodder_db::Db::Sqlite(pool) = &*fx.app.db {
            sqlx::query("DELETE FROM episode_fingerprints WHERE episode_id = ?")
                .bind(fx.ids[3].to_string())
                .execute(pool)
                .await
                .unwrap();
        }
        fx.ready(&fx.alice, 4).await;
        let entry = fx.settled(4).await;
        assert_eq!(entry.match_kind, CacheMatch::Unmatched);
        assert!(entry.duration_ms.is_some());
    }

    #[tokio::test]
    async fn without_a_job_unmatched_until_the_analysis_ends() {
        let fx = fixture(json!({})).await;
        let id = id_of(&fx.ready(&fx.alice, 4).await);
        let entry = fx.settled(4).await;
        assert_eq!(entry.match_kind, CacheMatch::Unmatched);
        assert!(
            AnalysisRepo::job_for_episode(&fx.app.repo(), fx.ids[3])
                .await
                .unwrap()
                .is_none()
        );

        // The segments request creates the job; the entry is still used.
        let body = fx.segments(&fx.alice, 4, Some(&id)).await;
        assert_eq!(body["cache_entry"], true, "{body}");
        assert_eq!(body["status"], "queued");
        assert_eq!(
            body["copy"],
            json!({"status": "unavailable", "reason": "not_aligned"})
        );
        assert_eq!(body["segments"], json!([]));

        drain(&worker(&fx, true)).await;
        let entry = fx.entry(4).await.unwrap();
        assert_eq!(entry.match_kind, CacheMatch::Identical);
    }

    #[tokio::test]
    async fn a_stale_match_result_is_dropped() {
        let fx = fixture(json!({})).await;
        fx.ready(&fx.alice, 1).await;
        let old = fx.settled(1).await;
        std::fs::remove_file(fx.stored_path(&old)).unwrap();
        let (status, _) = fx.post(&fx.alice, 1).await;
        assert_eq!(status, 202);
        fx.done(old.id).await;
        let current = fx.settled(1).await;
        assert_ne!(current.storage_key, old.storage_key);
        // Make the result differ from what is stored, so a write would show.
        assert!(
            EpisodeCacheRepo::entry_matched(
                &fx.app.repo(),
                current.id,
                &current.storage_key,
                CacheMatch::Pending,
                None,
                None,
            )
            .await
            .unwrap()
        );
        let before = fx.entry(1).await.unwrap();
        fx.cache().match_now(old.id, &old.storage_key).await;
        assert_eq!(fx.entry(1).await.unwrap(), before);
    }

    #[tokio::test]
    async fn segments_ignore_an_unknown_or_foreign_entry() {
        let fx = fixture(json!({})).await;
        analyse_all(&fx, true).await;
        let plain = fx.segments(&fx.alice, 4, None).await;
        let foreign = fx.entry(1).await.unwrap().id.to_string();
        for id in [Uuid::now_v7().to_string(), foreign, "garbage".to_string()] {
            let body = fx.segments(&fx.alice, 4, Some(&id)).await;
            assert_eq!(body, plain, "cache={id}");
            assert!(body.get("cache_entry").is_none());
        }
    }
}

// ---------------------------------------------------------------------------
// Eviction
// ---------------------------------------------------------------------------

/// A podcast with `n` episodes, not from a feed (eviction needs rows only).
async fn plain_episodes(app: &TestApp, n: usize) -> (Podcast, Vec<Uuid>) {
    let repo = app.repo();
    let (podcast, _) = PodcastRepo::get_or_create_for_url(&repo, "http://example.com/evict.xml")
        .await
        .unwrap();
    let mut ids = Vec::new();
    for i in 0..n {
        let url = format!("http://media.example/evict-{i}.mp3");
        let (episode, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, &url)
            .await
            .unwrap();
        ids.push(episode.id);
    }
    (podcast, ids)
}

/// A ready entry of `bytes` (as recorded; its file is tiny), last used at `used_at`.
async fn ready_entry(
    app: &TestApp,
    episode_id: Uuid,
    bytes: i64,
    used_at: chrono::DateTime<Utc>,
) -> CacheEntry {
    let repo = app.repo();
    let key = new_key(Some("wav"));
    let path = app.cache().store().local_path(&key).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"x").unwrap();
    let ready = ReadyFile {
        bytes,
        mime: Some("audio/wav".into()),
        etag: None,
        content_length: None,
    };
    let adopted = EpisodeCacheRepo::adopt_entry(
        &repo,
        Uuid::now_v7(),
        episode_id,
        &key,
        &ready,
        1000,
        Utc::now(),
    )
    .await
    .unwrap();
    assert!(adopted);
    let entry = EpisodeCacheRepo::entry_for_episode(&repo, episode_id)
        .await
        .unwrap()
        .unwrap();
    EpisodeCacheRepo::touch_entry(&repo, entry.id, used_at)
        .await
        .unwrap();
    entry
}

async fn exists(app: &TestApp, entry: &CacheEntry) -> bool {
    let row = EpisodeCacheRepo::entry_by_id(&app.repo(), entry.id)
        .await
        .unwrap();
    let file = app.cache().store().local_path(&entry.storage_key).unwrap();
    assert_eq!(row.is_some(), file.exists(), "row and object go together");
    row.is_some()
}

#[tokio::test]
async fn eviction_expires_unused_entries() {
    let dir = TempDir::new();
    let app = TestApp::with_cache_config(&dir.0, json!({"cache_low_space_gb": 0})).await;
    let (_, ids) = plain_episodes(&app, 2).await;
    let now = Utc::now();
    let old = ready_entry(&app, ids[0], 10, now - Duration::days(31)).await;
    let recent = ready_entry(&app, ids[1], 10, now - Duration::days(1)).await;
    app.cache().run_eviction(now).await;
    assert!(!exists(&app, &old).await);
    assert!(exists(&app, &recent).await);
    // Expiry is not a deletion for space.
    assert_eq!(read_warning(&app.db).await.unwrap(), None);
}

#[tokio::test]
async fn eviction_drains_while_off() {
    let dir = TempDir::new();
    let app = TestApp::with_cache_config(
        &dir.0,
        json!({"cache_low_space_gb": 0, "cache_enabled": false}),
    )
    .await;
    assert!(!app.cache().enabled());
    let (_, ids) = plain_episodes(&app, 2).await;
    let now = Utc::now();
    let old = ready_entry(&app, ids[0], 10, now - Duration::days(31)).await;
    let recent = ready_entry(&app, ids[1], 10, now - Duration::days(1)).await;
    app.cache().run_eviction(now).await;
    assert!(!exists(&app, &old).await);
    assert!(exists(&app, &recent).await);
}

#[tokio::test]
async fn eviction_removes_entries_of_deleted_episodes() {
    let dir = TempDir::new();
    let app = TestApp::with_cache_config(&dir.0, json!({"cache_low_space_gb": 0})).await;
    let (podcast, ids) = plain_episodes(&app, 1).await;
    let entry = ready_entry(&app, ids[0], 10, Utc::now()).await;
    PodcastRepo::delete(&app.repo(), podcast.id).await.unwrap();
    let orphan = EpisodeCacheRepo::entry_by_id(&app.repo(), entry.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(orphan.episode_id, None);
    app.cache().run_eviction(Utc::now()).await;
    assert!(!exists(&app, &entry).await);
}

#[tokio::test]
async fn eviction_enforces_max_gb_lru_with_the_recent_use_guard() {
    let dir = TempDir::new();
    let app =
        TestApp::with_cache_config(&dir.0, json!({"cache_max_gb": 1, "cache_low_space_gb": 0}))
            .await;
    let (_, ids) = plain_episodes(&app, 5).await;
    let now = Utc::now();
    let a = ready_entry(&app, ids[0], 400 * MIB, now - Duration::hours(3)).await;
    let b = ready_entry(&app, ids[1], 400 * MIB, now - Duration::hours(2)).await;
    let c = ready_entry(&app, ids[2], 400 * MIB, now - Duration::hours(1)).await;
    let d = ready_entry(&app, ids[3], 600 * MIB, now - Duration::minutes(5)).await;
    // 1.75 GiB: the two least recently used go, down to 1 GiB.
    app.cache().run_eviction(now).await;
    assert!(!exists(&app, &a).await);
    assert!(!exists(&app, &b).await);
    assert!(exists(&app, &c).await);
    assert!(exists(&app, &d).await);
    let warning = read_warning(&app.db).await.unwrap().expect("a warning");
    assert_eq!(warning["deleted"], 2);
    assert_eq!(warning["freed_bytes"], 800 * MIB);
    assert_eq!(warning["reason"], "max_gb");
    assert_eq!(warning["still_low"], false);

    // Over the cap again, but only with entries used in the last 10 minutes.
    EpisodeCacheRepo::touch_entry(&app.repo(), c.id, now - Duration::minutes(2))
        .await
        .unwrap();
    let e = ready_entry(&app, ids[4], 400 * MIB, now - Duration::minutes(1)).await;
    app.cache().run_eviction(now).await;
    assert!(exists(&app, &c).await);
    assert!(exists(&app, &d).await);
    assert!(exists(&app, &e).await);
    assert_eq!(read_warning(&app.db).await.unwrap(), Some(warning));
}

#[tokio::test]
async fn eviction_for_low_space_deletes_20_per_pass() {
    let dir = TempDir::new();
    let app = TestApp::with_cache_config(&dir.0, json!({"cache_low_space_gb": 2})).await;
    let (_, ids) = plain_episodes(&app, 22).await;
    let now = Utc::now();
    let mut entries = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let used = now - Duration::hours(30 - i as i64);
        entries.push(ready_entry(&app, *id, MIB, used).await);
    }
    let Store::Disk(disk) = app.cache().store() else {
        panic!("disk");
    };
    disk.set_free_bytes(Some(GIB as u64));
    app.cache().run_eviction(now).await;
    for (i, entry) in entries.iter().enumerate() {
        assert_eq!(exists(&app, entry).await, i >= 20, "entry {i}");
    }
    let warning = read_warning(&app.db).await.unwrap().expect("a warning");
    assert_eq!(warning["deleted"], 20);
    assert_eq!(warning["freed_bytes"], 20 * MIB);
    assert_eq!(warning["reason"], "low_space");
    assert_eq!(warning["still_low"], true);

    // Space is back: nothing more goes.
    disk.set_free_bytes(Some(10 * GIB as u64));
    app.cache().run_eviction(now).await;
    assert!(exists(&app, &entries[20]).await);
}

#[tokio::test]
async fn eviction_warns_only_when_it_deleted_something() {
    let dir = TempDir::new();
    let app =
        TestApp::with_cache_config(&dir.0, json!({"cache_max_gb": 1, "cache_low_space_gb": 0}))
            .await;
    let (_, ids) = plain_episodes(&app, 2).await;
    let now = Utc::now();
    let small = ready_entry(&app, ids[0], 100 * MIB, now - Duration::hours(2)).await;
    app.cache().run_eviction(now).await;
    assert!(exists(&app, &small).await);
    assert_eq!(read_warning(&app.db).await.unwrap(), None);

    let big = ready_entry(&app, ids[1], GIB, now - Duration::hours(1)).await;
    app.cache().run_eviction(now).await;
    assert!(!exists(&app, &small).await);
    assert!(exists(&app, &big).await);
    let warning = read_warning(&app.db).await.unwrap().expect("a warning");
    assert_eq!(warning["deleted"], 1);

    let later = now + Duration::minutes(1);
    app.cache().run_eviction(later).await;
    assert_eq!(read_warning(&app.db).await.unwrap(), Some(warning));
}

#[tokio::test]
async fn eviction_cleans_failed_rows() {
    let dir = TempDir::new();
    let app = TestApp::with_cache_config(&dir.0, json!({"cache_low_space_gb": 0})).await;
    let user = app.create_user("alice").await;
    let (_, ids) = plain_episodes(&app, 2).await;
    let repo = app.repo();
    let now = Utc::now();
    let mut failed = Vec::new();
    for (id, used) in [(ids[0], now - Duration::days(2)), (ids[1], now)] {
        let ClaimOutcome::Claimed { entry, .. } = EpisodeCacheRepo::claim_entry(
            &repo,
            user.user.id,
            id,
            Uuid::now_v7(),
            &new_key(Some("mp3")),
            false,
            2,
            now,
        )
        .await
        .unwrap() else {
            panic!("claimed");
        };
        EpisodeCacheRepo::entry_failed(&repo, entry.id, &entry.storage_key, "download")
            .await
            .unwrap();
        EpisodeCacheRepo::touch_entry(&repo, entry.id, used)
            .await
            .unwrap();
        failed.push(entry.id);
    }
    app.cache().run_eviction(now).await;
    let row = |id| {
        let repo = repo.clone();
        async move { EpisodeCacheRepo::entry_by_id(&repo, id).await.unwrap() }
    };
    assert!(row(failed[0]).await.is_none());
    assert!(row(failed[1]).await.is_some());
}

// ---------------------------------------------------------------------------
// Admin card
// ---------------------------------------------------------------------------

async fn admin(app: &TestApp, name: &str) -> TestUser {
    let user = app.create_user(name).await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

#[tokio::test]
async fn admin_cache_card() {
    let dir = TempDir::new();
    let app = TestApp::with_cache_config(&dir.0, json!({"cache_low_space_gb": 0})).await;
    let root = admin(&app, "root").await;
    let bob = app.create_user("bob").await;
    let (status, _) = app.get("", "/api/admin/cache").await;
    assert_eq!(status, 401);
    let (status, _) = app.get(&bob.cookie, "/api/admin/cache").await;
    assert_eq!(status, 403);

    let (_, ids) = plain_episodes(&app, 1).await;
    let used = Utc::now() - Duration::hours(1);
    ready_entry(&app, ids[0], 123, used).await;
    let (status, body) = app.get(&root.cookie, "/api/admin/cache").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["backend"], "disk");
    assert_eq!(body["problem"], Value::Null);
    assert_eq!(body["where"], dir.0.display().to_string());
    assert_eq!(body["entries"], 1);
    assert_eq!(body["bytes"], 123);
    assert_eq!(body["preparing"], 0);
    assert!(body["oldest_used"].is_string(), "{body}");
    assert!(body["free_bytes"].is_u64(), "{body}");
    assert_eq!(
        body["limits"],
        json!({"retention_days": 30, "max_bytes": 20 * GIB, "low_space_bytes": 0})
    );
    assert_eq!(body["warning"], Value::Null);

    // Off, and misconfigured.
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let (_, body) = app.get(&root.cookie, "/api/admin/cache").await;
    assert_eq!(body["backend"], "off");
    assert_eq!(body["entries"], 0);
    assert_eq!(body["free_bytes"], Value::Null);

    let app = TestApp::with_config(json!({"cache_backend": "s3"})).await;
    let root = admin(&app, "root").await;
    let (_, body) = app.get(&root.cookie, "/api/admin/cache").await;
    assert_eq!(body["backend"], "s3");
    assert_eq!(body["problem"], PROBLEM_S3);
    assert_eq!(body["where"], Value::Null);
    let (_, me) = app.get(&root.cookie, "/api/2/me").await;
    assert_eq!(me["episode_cache"], false);
}
