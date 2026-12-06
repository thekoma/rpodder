//! The media route and the tokened links of episodes rpodder fetches through
//! the plugin (docs/specs/provider-media.md, "Verification criteria → New
//! src/tests/providers/media.rs"), through the real `api_router`.
//!
//! The fixture here is shared with the resolve, cache and prefetch tests.

use rpodder_core::repo::EpisodeCacheRepo;
use rpodder_core::types::{CacheEntry, CacheState, ClaimOutcome, ReadyFile};

use super::call_sites::{
    CANONICAL, actions_of, canon, get_json, play, tokened, upload, upload_actions,
};
use super::*;

/// What the fake writes for an episode without a public URL.
pub(super) const AUDIO: &[u8] = b"fake audio";

/// The fake as the spec's tests build it: it resolves `https://fake.test/<id>`
/// and writes [`AUDIO`] for p2/e3 and every resolved episode.
pub(super) fn media_fake() -> FakeProvider {
    FakeProvider::default()
        .with_sources(&["fake.test"])
        .with_file_media(AUDIO)
}

/// An app with a plugin that fetches media itself.
pub(super) struct Mx {
    pub app: TestApp,
    /// A clone of the registered fake: it reads the shared call counters.
    pub fake: FakeProvider,
    pub entry: Arc<Entry>,
    /// The disk cache's directory; dropped with the fixture.
    pub dir: Option<TempDir>,
}

/// The disk cache keys of `with_cache_config`, plus `extra`.
pub(super) fn disk_config(dir: &TempDir, extra: Value) -> Value {
    let mut config = json!({
        "cache_backend": "disk",
        "cache_dir": dir.0.display().to_string(),
    });
    if let (Some(config), Value::Object(extra)) = (config.as_object_mut(), extra) {
        config.extend(extra);
    }
    config
}

/// `fake` registered and enabled for everyone (token `t`), not synced, on an
/// app built from `config` (`None` for the disk cache with `extra`).
pub(super) async fn plugin_app(fake: FakeProvider, config: Option<Value>, extra: Value) -> Mx {
    let (config, dir) = match config {
        Some(config) => (config, None),
        None => {
            let dir = TempDir::new();
            (disk_config(&dir, extra), Some(dir))
        }
    };
    let app = TestApp::with_builtins(config, vec![Arc::new(fake.clone())]).await;
    let entry = app.register(Arc::new(fake.clone())).await;
    enable(&app, json!({"token": "t"})).await;
    Mx {
        app,
        fake,
        entry,
        dir,
    }
}

/// [`plugin_app`] on the disk cache without a prefetch, synced once: p2/e3,
/// which has no public URL, is stored under its own media URL.
pub(super) async fn synced_media() -> Mx {
    let mx = plugin_app(media_fake(), None, json!({"cache_prefetch_episodes": 0})).await;
    sync_now(&mx.app, &mx.entry, false).await.expect("sync");
    mx
}

/// p2/e3's own media URL.
pub(super) fn e3_url() -> String {
    base().media_url("fake", "p2", "e3")
}

pub(super) const E3_PATH: &str = "/feeds/fake/p2/media/e3";

/// The episode stored at `fake`/`podcast`'s own media URL for `episode`.
pub(super) async fn media_episode(app: &TestApp, podcast: &str, episode: &str) -> Episode {
    let p = stored_podcast(app, podcast).await;
    EpisodeRepo::find_by_url(
        &app.repo(),
        p.id,
        &base().media_url("fake", podcast, episode),
    )
    .await
    .unwrap()
    .expect("stored under its own media URL")
}

pub(super) async fn cache_entry(app: &TestApp, episode: Uuid) -> Option<CacheEntry> {
    EpisodeCacheRepo::entry_for_episode(&app.repo(), episode)
        .await
        .unwrap()
}

/// Polls the episode's entry until `done` holds (60 s at most).
pub(super) async fn entry_when(
    app: &TestApp,
    episode: Uuid,
    done: impl Fn(&CacheEntry) -> bool,
) -> CacheEntry {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(e) = cache_entry(app, episode).await
            && done(&e)
        {
            return e;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the entry"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

pub(super) async fn ready_entry(app: &TestApp, episode: Uuid) -> CacheEntry {
    entry_when(app, episode, |e| e.state == CacheState::Ready).await
}

/// A request with `method`, `uri` and `headers`; the body as bytes.
pub(super) async fn send(
    app: &TestApp,
    method: &str,
    uri: &str,
    headers: &[(HeaderName, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        req = req.header(name, *value);
    }
    let resp = app
        .router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

fn header_of(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// `user` subscribed to p2 from device `dev`.
pub(super) async fn subscribe_p2(app: &TestApp, user: &TestUser) {
    upload(app, user, "dev", &[&canon("p2")], &[], &[]).await;
}

/// A `preparing` row for `episode`, claimed without a download.
pub(super) async fn preparing_row(app: &TestApp, user: Option<Uuid>, episode: Uuid) -> CacheEntry {
    match app
        .repo()
        .claim_entry(
            user,
            episode,
            Uuid::now_v7(),
            &format!("episodes/{}", Uuid::now_v7()),
            false,
            2,
            Utc::now(),
        )
        .await
        .unwrap()
    {
        ClaimOutcome::Claimed { entry, .. } => entry,
        ClaimOutcome::LimitReached => panic!("a slot is free"),
    }
}

// ---------------------------------------------------------------------------
// The sync
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_media_plugin_keeps_episodes_without_a_public_url() {
    let mx = plugin_app(media_fake(), None, json!({"cache_prefetch_episodes": 0})).await;
    let app = &mx.app;

    let report = sync_now(app, &mx.entry, false).await.unwrap();
    assert_eq!(report.episodes_new, 6);
    assert_eq!(report.episodes_skipped_no_media, 0);
    let e3 = media_episode(app, "p2", "e3").await;
    assert_eq!(e3.title, "Episode 3");
    assert_eq!(e3.mimetype.as_deref(), Some("audio/mpeg"));
    let urls = EpisodeRepo::primary_urls(&app.repo(), &[e3.id])
        .await
        .unwrap();
    assert_eq!(urls.get(&e3.id), Some(&e3_url()));
    // Nothing is downloaded by the sync itself.
    assert!(cache_entry(app, e3.id).await.is_none());
    assert_eq!(mx.fake.media_calls(), 0);
}

// ---------------------------------------------------------------------------
// The media route
// ---------------------------------------------------------------------------

#[tokio::test]
async fn media_route_needs_a_reader_access_and_a_known_episode() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let w = app.create_user("w").await;
    let tu = feed_token(app, &u).await;
    let tw = feed_token(app, &w).await;

    let (status, headers, _) = send(app, "GET", E3_PATH, &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        header_of(&headers, header::WWW_AUTHENTICATE),
        Some("Basic realm=\"rpodder\"")
    );
    assert_eq!(header_of(&headers, header::CACHE_CONTROL), Some("private"));
    let unknown = format!("{E3_PATH}?token=nope");
    assert_eq!(
        send(app, "GET", &unknown, &[]).await.0,
        StatusCode::UNAUTHORIZED
    );

    settings(
        app,
        ProviderAccess::Users,
        vec![u.user.id],
        json!({"token": "t"}),
    )
    .await;
    let by_w = format!("{E3_PATH}?token={tw}");
    assert_eq!(send(app, "GET", &by_w, &[]).await.0, StatusCode::FORBIDDEN);
    let unknown_provider = format!("/feeds/other/p2/media/e3?token={tu}");
    assert_eq!(
        send(app, "GET", &unknown_provider, &[]).await.0,
        StatusCode::FORBIDDEN
    );

    // A wrong podcast or episode, and an episode with a public URL.
    for path in [
        "/feeds/fake/p9/media/e3",
        "/feeds/fake/p2/media/e9",
        "/feeds/fake/p1/media/e1",
    ] {
        let uri = format!("{path}?token={tu}");
        assert_eq!(
            send(app, "GET", &uri, &[]).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    assert_eq!(mx.fake.media_calls(), 0);
}

#[tokio::test]
async fn media_route_without_a_cache_is_503() {
    let mx = plugin_app(media_fake(), Some(json!({})), json!({})).await;
    let app = &mx.app;
    // Without a cache the sync drops e3 as it did before plugins had media.
    let report = sync_now(app, &mx.entry, false).await.unwrap();
    assert_eq!(report.episodes_skipped_no_media, 1);
    let p2 = stored_podcast(app, "p2").await;
    assert_eq!(episodes_of(app, &p2).await.len(), 2);
    // An episode stored at its URL anyway (a cache turned off later) gets 503.
    EpisodeRepo::get_or_create_for_url(&app.repo(), p2.id, &e3_url())
        .await
        .unwrap();
    let u = app.create_user("u").await;
    subscribe_p2(app, &u).await;

    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);
    let (status, headers, _) = send(app, "GET", &uri, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header_of(&headers, header::RETRY_AFTER), None);
    assert_eq!(
        header_of(&headers, header::CACHE_CONTROL),
        Some("private, no-store")
    );
}

#[tokio::test]
async fn a_subscriber_starts_the_download_and_then_plays_it() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    subscribe_p2(app, &u).await;
    let e3 = media_episode(app, "p2", "e3").await;
    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);

    let (status, headers, _) = send(app, "GET", &uri, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header_of(&headers, header::RETRY_AFTER), Some("30"));
    assert_eq!(
        header_of(&headers, header::CACHE_CONTROL),
        Some("private, no-store")
    );
    let started = cache_entry(app, e3.id).await.expect("the claim made a row");
    assert_eq!(started.requested_by, Some(u.user.id));

    let ready = ready_entry(app, e3.id).await;
    assert_eq!(ready.mime.as_deref(), Some("audio/mpeg"));
    assert_eq!(ready.bytes, AUDIO.len() as i64);
    let (status, _, body) = send(app, "GET", &uri, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, AUDIO);
    assert_eq!(mx.fake.media_calls(), 1);
}

#[tokio::test]
async fn only_a_subscriber_starts_a_download() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let v = app.create_user("v").await;
    let e3 = media_episode(app, "p2", "e3").await;
    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);

    // Not cached, not subscribed: 404, and nothing is claimed.
    assert_eq!(send(app, "GET", &uri, &[]).await.0, StatusCode::NOT_FOUND);
    assert!(cache_entry(app, e3.id).await.is_none());

    // Preparing for someone else, still not subscribed: 404.
    let row = preparing_row(app, Some(v.user.id), e3.id).await;
    assert_eq!(send(app, "GET", &uri, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(cache_entry(app, e3.id).await.unwrap().id, row.id);
    assert_eq!(mx.fake.media_calls(), 0);
}

#[tokio::test]
async fn head_never_starts_a_download() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    subscribe_p2(app, &u).await;
    let e3 = media_episode(app, "p2", "e3").await;
    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);

    let (status, headers, _) = send(app, "HEAD", &uri, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header_of(&headers, header::RETRY_AFTER), Some("30"));
    assert!(cache_entry(app, e3.id).await.is_none());
}

#[tokio::test]
async fn a_recent_failure_is_not_retried() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    subscribe_p2(app, &u).await;
    let e3 = media_episode(app, "p2", "e3").await;
    let row = preparing_row(app, Some(u.user.id), e3.id).await;
    app.repo()
        .entry_failed(row.id, &row.storage_key, "download", Utc::now())
        .await
        .unwrap();
    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);

    let (status, headers, _) = send(app, "GET", &uri, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header_of(&headers, header::RETRY_AFTER), Some("3600"));
    let after = cache_entry(app, e3.id).await.unwrap();
    assert_eq!(after.state, CacheState::Failed);
    assert_eq!(mx.fake.media_calls(), 0);

    // An hour later the same GET starts again.
    app.repo()
        .touch_entry(row.id, Utc::now() - Duration::minutes(61))
        .await
        .unwrap();
    let (status, headers, _) = send(app, "GET", &uri, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header_of(&headers, header::RETRY_AFTER), Some("30"));
    ready_entry(app, e3.id).await;
    assert_eq!(mx.fake.media_calls(), 1);
}

#[tokio::test]
async fn a_full_queue_is_retried_at_once() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    subscribe_p2(app, &u).await;
    let e3 = media_episode(app, "p2", "e3").await;
    let row = preparing_row(app, Some(u.user.id), e3.id).await;
    app.repo()
        .entry_failed(row.id, &row.storage_key, "busy", Utc::now())
        .await
        .unwrap();
    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);

    let (status, headers, _) = send(app, "GET", &uri, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(header_of(&headers, header::RETRY_AFTER), Some("30"));
    ready_entry(app, e3.id).await;
    assert_eq!(mx.fake.media_calls(), 1);
}

#[tokio::test]
async fn a_ready_file_on_disk_plays_for_every_reader_with_access() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let v = app.create_user("v").await;
    subscribe_p2(app, &u).await;
    let e3 = media_episode(app, "p2", "e3").await;
    let by_u = format!("{E3_PATH}?token={}", feed_token(app, &u).await);
    send(app, "GET", &by_u, &[]).await;
    let ready = ready_entry(app, e3.id).await;
    assert!(
        ready.storage_key.ends_with(".bin"),
        "stored with the default extension: {}",
        ready.storage_key
    );

    // v reads p2 but does not follow it.
    let by_v = format!("{E3_PATH}?token={}", feed_token(app, &v).await);
    let (status, headers, body) = send(app, "GET", &by_v, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, AUDIO);
    assert_eq!(
        header_of(&headers, header::CONTENT_TYPE),
        Some("audio/mpeg")
    );
    assert_eq!(
        header_of(&headers, header::CONTENT_DISPOSITION),
        Some("inline; filename=\"episode.mp3\"")
    );
    assert_eq!(header_of(&headers, header::CACHE_CONTROL), Some("private"));

    let (status, headers, body) = send(app, "GET", &by_v, &[(header::RANGE, "bytes=0-3")]).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, b"fake");
    assert_eq!(
        header_of(&headers, header::CONTENT_RANGE),
        Some(format!("bytes 0-3/{}", AUDIO.len()).as_str())
    );

    // A session cookie works too, and HEAD of a ready file is 200.
    let (status, _, body) = send(app, "HEAD", E3_PATH, &[(header::COOKIE, &v.cookie)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    assert_eq!(mx.fake.media_calls(), 1);
}

#[tokio::test]
async fn a_ready_file_on_s3_redirects_to_a_presigned_url() {
    let dir = TempDir::new();
    let config = json!({
        "cache_backend": "s3",
        "cache_dir": dir.0.display().to_string(),
        "cache_s3_endpoint": "http://127.0.0.1:9",
        "cache_s3_bucket": "bucket",
        "cache_s3_access_key": "test-access",
        "cache_s3_secret_key": "test-secret",
        "cache_prefetch_episodes": 0,
    });
    let mx = plugin_app(media_fake(), Some(config), json!({})).await;
    let app = &mx.app;
    sync_now(app, &mx.entry, false).await.unwrap();
    let u = app.create_user("u").await;
    let e3 = media_episode(app, "p2", "e3").await;
    let row = preparing_row(app, Some(u.user.id), e3.id).await;
    let ready = ReadyFile {
        bytes: AUDIO.len() as i64,
        mime: Some("audio/mpeg".into()),
        etag: None,
        content_length: None,
    };
    assert!(
        app.repo()
            .entry_ready(row.id, &row.storage_key, &ready)
            .await
            .unwrap()
    );

    // The presence check fails (nothing listens on port 9), which counts as
    // present; presigning is local.
    let uri = format!("{E3_PATH}?token={}", feed_token(app, &u).await);
    for method in ["GET", "HEAD"] {
        let (status, headers, _) = send(app, method, &uri, &[]).await;
        assert_eq!(status, StatusCode::FOUND, "{method}");
        let location = header_of(&headers, header::LOCATION).expect("Location");
        assert!(
            location.starts_with("http://127.0.0.1:9/bucket/"),
            "{method}: {location}"
        );
        assert!(location.contains("X-Amz-Signature="), "{location}");
        assert_eq!(header_of(&headers, header::CACHE_CONTROL), Some("private"));
    }
    assert_eq!(mx.fake.media_calls(), 0);
}

// ---------------------------------------------------------------------------
// Tokened links
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_tokened_feed_tokens_only_own_media_urls() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let token = feed_token(app, &u).await;

    let (status, headers, body) = feed(app, "p2", &token).await;
    assert_eq!(status, StatusCode::OK);
    let own = format!("{}?token={token}", e3_url());
    assert!(body.contains(&own), "{body}");
    assert!(body.contains("https://media.test/p2/e1.mp3\""), "{body}");
    assert!(!body.contains("e1.mp3?token"), "{body}");
    let tokened_etag = etag_of(&headers);
    assert!(tokened_etag.ends_with("-t\""), "{tokened_etag}");
    // The ETag answers its own revalidation.
    let (status, _, _) = fetch(
        app,
        &format!("/feeds/fake/p2.xml?token={token}"),
        &[(header::IF_NONE_MATCH, &tokened_etag)],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);

    // Without a token (a session), the body holds no token.
    let (status, headers, body) =
        fetch(app, "/feeds/fake/p2.xml", &[(header::COOKIE, &u.cookie)]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(&format!("{}\"", e3_url())), "{body}");
    assert!(!body.contains("token="), "{body}");
    assert!(!etag_of(&headers).ends_with("-t\""));

    // A feed without own media URLs puts the token on no enclosure.
    let (_, _, body) = feed(app, "p1", &token).await;
    assert!(!body.contains("token="), "{body}");
}

#[tokio::test]
async fn episode_actions_store_canonical_media_urls_and_return_tokened_ones() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let token = feed_token(app, &u).await;
    let link = tokened("p2", &token);
    upload(app, &u, "dev", &[&link], &[], &[]).await;
    let e3 = media_episode(app, "p2", "e3").await;
    let tokened_media = format!("{}?token={token}", e3_url());

    upload_actions(app, &u, json!([play(&link, &tokened_media)])).await;
    let stored = actions_of(app, &u).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].episode_id, e3.id);
    assert_eq!(
        stored[0].episode_ref_url.as_deref(),
        Some(e3_url().as_str())
    );
    assert_eq!(
        stored[0].podcast_ref_url.as_deref(),
        Some(canon("p2").as_str())
    );

    let down = get_json(app, &u, "/api/2/episodes/u.json?since=0", &[]).await;
    assert_eq!(down["actions"][0]["episode"], json!(tokened_media));
    assert_eq!(down["actions"][0]["podcast"], json!(link));
    let down = get_json(app, &u, "/api/2/episodes/u.json?since=0", &[CANONICAL]).await;
    assert_eq!(down["actions"][0]["episode"], json!(e3_url()));

    let uri = "/api/2/updates/u/dev.json?since=0";
    let update_urls = |updates: &serde_json::Value| -> Vec<serde_json::Value> {
        updates["updates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["url"].clone())
            .collect()
    };
    let updates = get_json(app, &u, uri, &[]).await;
    assert!(update_urls(&updates).contains(&json!(tokened_media)));
    let updates = get_json(app, &u, uri, &[CANONICAL]).await;
    assert!(update_urls(&updates).contains(&json!(e3_url())));
}

/// History names an own episode by its canonical media URL and its podcast by
/// the canonical feed URL, even for a row stored with a token, and the episode
/// page finds the episode from those two URLs.
#[tokio::test]
async fn history_canonicalises_own_urls_and_the_episode_page_finds_them() {
    use rpodder_core::repo::EpisodeActionRepo;
    use rpodder_core::types::{EpisodeAction, EpisodeActionType};

    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    subscribe_p2(app, &u).await;
    let e3 = media_episode(app, "p2", "e3").await;
    // A row written before uploads stored canonical URLs.
    EpisodeActionRepo::create(
        &app.repo(),
        &EpisodeAction {
            id: Uuid::now_v7(),
            user_id: u.user.id,
            device_id: None,
            episode_id: e3.id,
            action: EpisodeActionType::Play,
            podcast_ref_url: Some(format!("{}?token=abc", canon("p2"))),
            episode_ref_url: Some(format!("{}?token=abc", e3_url())),
            started: Some(0),
            position: Some(10),
            total: Some(100),
            timestamp: chrono::Utc::now(),
            created_at: chrono::Utc::now(),
        },
    )
    .await
    .unwrap();

    let (status, rows) = app.get(&u.cookie, "/api/2/history/u.json").await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    assert_eq!(rows[0]["episode_url"], json!(e3_url()));
    assert_eq!(rows[0]["podcast_url"], json!(canon("p2")));
    assert!(!rows.to_string().contains("token"), "{rows}");

    let uri = format!(
        "/api/2/data/episode.json?podcast={}&url={}",
        urlencoding::encode(&canon("p2")),
        urlencoding::encode(&e3_url())
    );
    let (status, json) = app.get(&u.cookie, &uri).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["media"], true);
    assert_eq!(json["url"], json!(e3_url()));
}
