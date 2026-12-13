//! `POST /api/2/me/providers/resolve` (docs/specs/provider-media.md,
//! "Verification criteria → New src/tests/providers/resolve.rs"): a page a
//! user pastes in Add feed, turned into a shared provider podcast.

use super::call_sites::upload;
use super::media::{Mx, disk_config, media_fake, plugin_app};
use super::*;
use crate::providers::resolve::{FIRST_READ_WAIT, ResolveError, store_resolved};

const RESOLVE: &str = "/api/2/me/providers/resolve";

async fn resolve(app: &TestApp, user: &TestUser, url: &str) -> (StatusCode, Value) {
    app.post_json(&user.cookie, RESOLVE, json!({ "url": url }))
        .await
}

/// The disk cache, no prefetch.
async fn resolving_app() -> Mx {
    plugin_app(media_fake(), None, json!({"cache_prefetch_episodes": 0})).await
}

/// Primary URLs of the podcast's episodes.
async fn primary_urls(app: &TestApp, podcast: &Podcast) -> Vec<String> {
    let ids: Vec<Uuid> = episodes_of(app, podcast)
        .await
        .into_iter()
        .map(|e| e.id)
        .collect();
    let mut urls: Vec<String> = EpisodeRepo::primary_urls(&app.repo(), &ids)
        .await
        .unwrap()
        .into_values()
        .collect();
    urls.sort();
    urls
}

async fn row_of(app: &TestApp, external_id: &str) -> rpodder_core::types::ProviderPodcastRow {
    app.repo()
        .provider_podcasts("fake")
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.external_id == external_id)
        .expect("mapped")
}

#[tokio::test]
async fn a_page_becomes_a_shared_podcast_with_its_episodes() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;

    let (status, body) = resolve(app, &u, "https://fake.test/p9").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({
            "feed_url": base().feed_url("fake", "p9"),
            "title": "Fake p9",
            "provider": "Fake",
            "episodes_ready": true,
        })
    );
    let row = row_of(app, "p9").await;
    assert!(row.resolved);
    assert!(row.last_synced_at.is_some());
    let p9 = stored_podcast(app, "p9").await;
    assert_eq!(p9.title, "Fake p9");
    assert_eq!(p9.link.as_deref(), Some("https://fake.test/p9"));
    assert!(
        crate::analysis::podcast_is_private(&app.db, p9.id)
            .await
            .unwrap()
    );
    assert_eq!(titles(app, &p9).await, ["Fake p9 1"]);
    assert_eq!(
        primary_urls(app, &p9).await,
        [base().media_url("fake", "p9", "p9-e1")]
    );
    assert_eq!(mx.fake.episodes_calls(), 1);

    // The same page again: the same feed, and no new read.
    let (status, again) = resolve(app, &u, "https://user:pw@FAKE.test./p9#top").await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["feed_url"], body["feed_url"]);
    assert_eq!(again["episodes_ready"], true);
    assert_eq!(mx.fake.episodes_calls(), 1);

    // Another user resolving the same page gets the same podcast.
    let v = app.create_user("v").await;
    let (status, by_v) = resolve(app, &v, "https://fake.test/p9").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(by_v["feed_url"], body["feed_url"]);
    assert_eq!(app.repo().provider_podcasts("fake").await.unwrap().len(), 1);
}

#[tokio::test]
async fn two_pages_in_a_row_both_get_their_episodes() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;

    for id in ["p9", "p10"] {
        let (status, body) = resolve(app, &u, &format!("https://fake.test/{id}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["episodes_ready"], true, "{id}");
    }
    for id in ["p9", "p10"] {
        let p = stored_podcast(app, id).await;
        assert_eq!(titles(app, &p).await, [format!("Fake {id} 1")]);
    }
}

#[tokio::test]
async fn unknown_hosts_bad_urls_and_readers_without_access_are_404() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;

    let too_long = format!("https://fake.test/{}", "a".repeat(2100));
    for url in [
        "https://other.test/p9",
        "not a url",
        "ftp://fake.test/p9",
        "https:///p9",
        too_long.as_str(),
    ] {
        let (status, body) = resolve(app, &u, url).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{url}: {body}");
        assert_eq!(body["error"], "no_provider", "{url}");
        assert!(body["message"].is_string());
    }

    // The plugin is not open to u: the same answer as no plugin at all.
    let v = app.create_user("v").await;
    settings(
        app,
        ProviderAccess::Users,
        vec![v.user.id],
        json!({"token": "t"}),
    )
    .await;
    let (status, body) = resolve(app, &u, "https://fake.test/p9").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "no_provider");
    assert!(
        app.repo()
            .provider_podcasts("fake")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_page_the_plugin_refuses_is_422() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;

    let (status, body) = resolve(app, &u, "https://fake.test/a/b").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "not_resolvable");
    assert!(
        app.repo()
            .provider_podcasts("fake")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_media_plugin_without_the_cache_is_503() {
    let mx = plugin_app(media_fake(), Some(json!({})), json!({})).await;
    let app = &mx.app;
    let u = app.create_user("u").await;

    let (status, body) = resolve(app, &u, "https://fake.test/p9").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"], "cache_off");
}

#[tokio::test]
async fn the_21st_resolve_in_an_hour_is_429() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;

    for n in 0..20 {
        let (status, body) = resolve(app, &u, "https://fake.test/a/b").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "call {n}: {body}");
    }
    let (status, body) = resolve(app, &u, "https://fake.test/p9").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["error"], "rate_limited");
    // Another user has their own allowance.
    let v = app.create_user("v").await;
    assert_eq!(
        resolve(app, &v, "https://fake.test/p9").await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn resolve_needs_a_session() {
    let mx = resolving_app().await;
    let (status, _) = mx
        .app
        .post_json("", RESOLVE, json!({"url": "https://fake.test/p9"}))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// The fake, whose `resolve` the service refuses as `Auth`.
struct Refused {
    inner: FakeProvider,
    resolves: AtomicUsize,
}

#[async_trait::async_trait]
impl Provider for Refused {
    fn describe(&self) -> Describe {
        self.inner.describe()
    }

    async fn check(&self, config: &Config) -> Result<(), ProviderError> {
        self.inner.check(config).await
    }

    async fn podcasts(&self, config: &Config) -> Result<Vec<ProviderPodcast>, ProviderError> {
        self.inner.podcasts(config).await
    }

    async fn episodes(
        &self,
        config: &Config,
        podcast: &str,
        since: Option<DateTime<Utc>>,
    ) -> Result<Vec<ProviderEpisode>, ProviderError> {
        self.inner.episodes(config, podcast, since).await
    }

    async fn resolve(
        &self,
        _config: &Config,
        _url: &str,
    ) -> Result<ProviderPodcast, ProviderError> {
        self.resolves.fetch_add(1, Ordering::SeqCst);
        Err(ProviderError::Auth("cookies refused".to_owned()))
    }
}

#[tokio::test]
async fn refused_cookies_are_502_and_stop_the_plugin() {
    let dir = TempDir::new();
    let refused = Arc::new(Refused {
        inner: media_fake(),
        resolves: AtomicUsize::new(0),
    });
    let app = TestApp::with_builtins(disk_config(&dir, json!({})), vec![refused.clone()]).await;
    app.register(refused.clone()).await;
    enable(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;

    let (status, body) = resolve(&app, &u, "https://fake.test/p9").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(body["error"], "provider_unavailable");
    let row = provider_row(&app, "fake").await;
    assert_eq!(row.health.as_deref(), Some("auth"));
    assert!(
        !body.to_string().contains("cookies refused"),
        "the plugin's text stays out: {body}"
    );

    // Until the admin saves new settings, the plugin is not asked again.
    let (status, body) = resolve(&app, &u, "https://fake.test/p10").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(refused.resolves.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn store_resolved_refuses_a_new_podcast_at_the_cap() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let podcast = |id: &str| ProviderPodcast {
        id: id.to_owned(),
        title: format!("Fake {id}"),
        description: String::new(),
        author: None,
        image: None,
        link: None,
        language: None,
    };

    let first = store_resolved(&app.state, &mx.entry, podcast("c1"), 1)
        .await
        .unwrap();
    assert_eq!(first.feed_url, base().feed_url("fake", "c1"));
    assert!(first.row.resolved);
    assert!(matches!(
        store_resolved(&app.state, &mx.entry, podcast("c2"), 1).await,
        Err(ResolveError::Full)
    ));
    let again = store_resolved(&app.state, &mx.entry, podcast("c1"), 1)
        .await
        .unwrap();
    assert_eq!(again.row.podcast_id, first.row.podcast_id);
    assert_eq!(app.repo().provider_podcasts("fake").await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_held_sync_lock_answers_without_episodes_then_stores_them() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let guard = mx.entry.sync_lock.clone().lock_owned().await;

    let started = std::time::Instant::now();
    let (status, body) = resolve(app, &u, "https://fake.test/p11").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["episodes_ready"], false);
    assert!(started.elapsed() >= FIRST_READ_WAIT);
    let p11 = stored_podcast(app, "p11").await;
    assert!(episodes_of(app, &p11).await.is_empty());
    assert!(row_of(app, "p11").await.last_synced_at.is_none());

    // The first read goes on once the lock is free.
    drop(guard);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while episodes_of(app, &p11).await.is_empty() {
        assert!(std::time::Instant::now() < deadline, "no first read");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(titles(app, &p11).await, ["Fake p11 1"]);
    assert!(row_of(app, "p11").await.last_synced_at.is_some());
}

#[tokio::test]
async fn a_resolved_podcast_is_synced_while_someone_follows_it() {
    let mx = resolving_app().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    for id in ["p9", "p10", "p1"] {
        let (status, body) = resolve(app, &u, &format!("https://fake.test/{id}")).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
    upload(app, &u, "dev", &[&base().feed_url("fake", "p9")], &[], &[]).await;

    // The plugin does not list p9 or p10; the sync reads p9, which has a
    // subscriber, and leaves p10.
    enable(app, json!({"token": "t", "title_suffix": " (new)"})).await;
    sync_now(app, &mx.entry, true).await.unwrap();
    let p9 = stored_podcast(app, "p9").await;
    let p10 = stored_podcast(app, "p10").await;
    assert_eq!(titles(app, &p9).await, ["Fake p9 1 (new)"]);
    assert_eq!(titles(app, &p10).await, ["Fake p10 1"]);
    // p1 is listed too: the sync's mapping keeps it resolved.
    for id in ["p9", "p10", "p1"] {
        assert!(row_of(app, id).await.resolved, "{id}");
    }
    assert!(!row_of(app, "p2").await.resolved);
}
