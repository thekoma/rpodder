//! Provider plugins (docs/specs/provider-plugins.md, "Verification criteria →
//! rpodder-server"), on the SDK's `FakeProvider` registered as a built-in.
//!
//! The sync, feed and registry tests write the provider's settings with
//! `update_provider_settings`, as the admin PUT does (`settings` below). The
//! call sites (tests 4, 5, 6, 9 and 16) are in `providers/call_sites.rs`, the
//! admin API (1, 2, 3, 8, 10 and 14 through the routes) in
//! `providers/admin.rs`, and the installer (11) in `providers/install.rs`.

mod admin;
mod call_sites;
mod catalog;
mod install;
mod media;
mod plugin_cache;
mod plugin_call;
mod resolve;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use serde_json::{Map, Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use rpodder_core::own_feeds::{FeedBase, check_feed_base};
use rpodder_core::repo::{
    AnalysisRepo, DeviceRepo, EpisodeActionRepo, EpisodeRepo, PodcastRepo, ProviderRepo,
    SubscriptionRepo, UserRepo,
};
use rpodder_core::types::{
    Device, DeviceType, Episode, EpisodeAction, EpisodeActionType, JobOrigin, NewFingerprint,
    PRIORITY_PLAYING, Podcast, ProviderAccess, ProviderRow, ProviderSettings, RebaseCounts,
};
use rpodder_feed::{FeedFetcher, ParsedEpisode};
use rpodder_provider_sdk::{
    Config, ConfigField, Describe, FakeProvider, FieldKind, Media, MediaRequest, Provider,
    ProviderEpisode, ProviderError, ProviderPodcast, SelectOption,
};

use super::feed_refresh::serve_xml;
use super::{TempDir, TestApp, TestUser};
use crate::feed_updater::{self, FeedOutcome, Foreign, PageRefresh, StoredEpisodes};
use crate::providers::config::{Reconciled, effective_config, missing_required, reconcile};
use crate::providers::rebase::{self, RebaseReport};
use crate::providers::sync::{self, SyncError, SyncReport};
use crate::providers::{Entry, Origin, RegisterError, startup_guard};
use crate::routes::helpers::{CANONICAL_FEEDS_HEADER, FeedLinks};

fn base() -> FeedBase {
    FeedBase::new("http://rpodder.test").unwrap()
}

/// The provider podcast `fake`/`external_id`, created and mapped as the sync
/// does it.
async fn provider_podcast(app: &TestApp, external_id: &str) -> Podcast {
    let repo = app.repo();
    repo.ensure_provider("fake", Utc::now()).await.unwrap();
    let (p, _) = PodcastRepo::get_or_create_for_url(&repo, &base().feed_url("fake", external_id))
        .await
        .unwrap();
    repo.map_podcast("fake", external_id, p.id, false)
        .await
        .unwrap();
    p
}

async fn podcast(app: &TestApp, url: &str) -> Podcast {
    PodcastRepo::get_or_create_for_url(&app.repo(), url)
        .await
        .unwrap()
        .0
}

/// An episode as an action upload creates it: its URL as title, nothing else.
async fn stub(app: &TestApp, podcast: &Podcast, url: &str) -> Episode {
    let (ep, created) = EpisodeRepo::get_or_create_for_url(&app.repo(), podcast.id, url)
        .await
        .unwrap();
    assert!(created);
    ep
}

/// An episode as a feed read stores it: a guid, a title and a release date.
async fn feed_episode(app: &TestApp, podcast: &Podcast, url: &str, title: &str) -> Episode {
    let mut ep = stub(app, podcast, url).await;
    ep.guid = Some(format!("guid {url}"));
    ep.title = title.to_string();
    ep.released = Some(Utc.with_ymd_and_hms(2026, 1, 1, 6, 0, 0).unwrap());
    ep.mimetype = Some("audio/mpeg".to_string());
    EpisodeRepo::update(&app.repo(), &ep).await.unwrap();
    ep
}

/// A provider item for `media`, as the sync maps it.
fn item(media: &str, title: &str) -> ParsedEpisode {
    ParsedEpisode {
        guid: Some(format!("provider {media}")),
        title: title.to_string(),
        description: String::new(),
        link: None,
        media_url: Some(media.to_string()),
        released: Some(Utc.with_ymd_and_hms(2026, 1, 2, 6, 0, 0).unwrap()),
        duration: Some(600),
        filesize: Some(1000),
        mimetype: Some("audio/mpeg".to_string()),
        image_url: None,
    }
}

async fn store(app: &TestApp, podcast: &Podcast, items: &[ParsedEpisode]) -> StoredEpisodes {
    feed_updater::store_episodes(
        &app.db,
        podcast.id,
        items,
        "fake/test",
        Foreign::AdoptFromPrivate,
    )
    .await
}

async fn episode(app: &TestApp, id: uuid::Uuid) -> Episode {
    EpisodeRepo::find_by_id(&app.repo(), id)
        .await
        .unwrap()
        .unwrap()
}

async fn count(app: &TestApp, sql: String) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(&app.repo().pool)
        .await
        .unwrap()
}

/// Test 7: the updater never reads, creates or refreshes an own feed.
#[tokio::test]
async fn feed_updater_skips_own_feeds() {
    let app = TestApp::new().await;
    let p1 = provider_podcast(&app, "p1").await;
    let canonical = base().feed_url("fake", "p1");
    podcast(&app, "https://feeds.test/due.xml").await;

    let due = feed_updater::get_due_podcast_urls(&app.db).await;
    assert!(
        due.contains(&"https://feeds.test/due.xml".to_string()),
        "{due:?}"
    );
    assert!(!due.contains(&canonical), "{due:?}");

    // rpodder.test does not resolve: a fetch would fail, not skip.
    let fetcher = FeedFetcher::new();
    let forced = feed_updater::update_podcast_feed_forced(&app.db, &fetcher, &canonical)
        .await
        .unwrap();
    assert_eq!(forced, FeedOutcome::Skipped);
    let reread = feed_updater::reread_podcast_feed(&app.db, &fetcher, &canonical)
        .await
        .unwrap();
    assert_eq!(reread, FeedOutcome::Skipped);
    let tokened = format!("{canonical}?token=abc");
    let with_token = feed_updater::update_podcast_feed_forced(&app.db, &fetcher, &tokened)
        .await
        .unwrap();
    assert_eq!(with_token, FeedOutcome::Skipped);
    assert!(
        PodcastRepo::find_by_id(&app.repo(), p1.id)
            .await
            .unwrap()
            .is_some(),
        "the provider podcast is kept"
    );

    let unknown = base().feed_url("fake", "nope");
    let outcome = feed_updater::update_podcast_feed_forced(&app.db, &fetcher, &unknown)
        .await
        .unwrap();
    assert_eq!(outcome, FeedOutcome::Skipped);
    assert!(
        PodcastRepo::find_by_url(&app.repo(), &unknown)
            .await
            .unwrap()
            .is_none(),
        "no podcast is created for an unknown own URL"
    );

    // With last_update None, an ordinary podcast would start a refresh.
    assert_eq!(
        feed_updater::refresh_if_stale(app.db.clone(), p1.id, &canonical, None).await,
        PageRefresh::Fresh
    );
}

/// Test 9: an episode of a private podcast moves to the provider podcast with
/// its analysis rows; a later read of the old feed leaves it there.
#[tokio::test]
async fn sync_adopts_episodes_of_private_podcasts() {
    let app = TestApp::new().await;
    let repo = app.repo();
    let p1 = provider_podcast(&app, "p1").await;
    let private = podcast(&app, "https://feeds.test/x.xml?token=abc").await;
    let e1_url = "https://media.test/p1/e1.mp3";
    let e1 = feed_episode(&app, &private, e1_url, "Private title").await;

    // A job and a fingerprint, as the analysis worker leaves them.
    let now = Utc::now();
    assert!(
        repo.enqueue(
            e1.id,
            private.id,
            PRIORITY_PLAYING,
            0,
            JobOrigin::Playing,
            None,
            now
        )
        .await
        .unwrap()
    );
    let job = repo
        .claim_next(now, now + Duration::minutes(45), PRIORITY_PLAYING, &[])
        .await
        .unwrap()
        .expect("claimable");
    let fp = NewFingerprint {
        episode_id: e1.id,
        podcast_id: private.id,
        private: true,
        algo_version: 1,
        duration_ms: 150_000,
        content_length: Some(2_400_000),
        etag: None,
        fingerprint: vec![1, 0, 0, 0, 2, 0, 0, 0, 0xff, 0xff, 0xff, 0xff],
        energy: vec![0, 46, 96],
    };
    repo.store_fingerprint(&fp, &[], job.attempts, now)
        .await
        .unwrap()
        .expect("job is current");

    let stored = store(&app, &p1, &[item(e1_url, "Episode 1")]).await;
    assert_eq!(stored.adopted, 1);
    assert_eq!(stored.created, 0, "an adopted episode is not created");
    assert_eq!(stored.updated, 1);
    assert_eq!(stored.skipped_foreign, 0);
    assert!(!stored.incomplete);
    let moved = episode(&app, e1.id).await;
    assert_eq!(moved.podcast_id, p1.id);
    assert_eq!(moved.title, "Episode 1");
    for table in ["episode_fingerprints", "analysis_jobs"] {
        assert_eq!(
            count(
                &app,
                format!(
                    "SELECT COUNT(*) FROM {table} WHERE episode_id = '{}' AND podcast_id = '{}'",
                    e1.id, p1.id
                )
            )
            .await,
            1,
            "{table} moved"
        );
    }

    // The old private feed read again (Share) meets the moved episode: it is
    // skipped, not updated in place.
    let again = feed_updater::store_episodes(
        &app.db,
        private.id,
        &[item(e1_url, "Old title")],
        "podcast old",
        Foreign::Share,
    )
    .await;
    assert_eq!(again.skipped_foreign, 1);
    assert_eq!(again.count, 0);
    let kept = episode(&app, e1.id).await;
    assert_eq!(kept.podcast_id, p1.id);
    assert_eq!(kept.title, "Episode 1");

    // Another provider podcast listing the same media leaves it with p1.
    let p2 = provider_podcast(&app, "p2").await;
    let other = store(&app, &p2, &[item(e1_url, "Episode 1 again")]).await;
    assert_eq!((other.adopted, other.skipped_foreign), (0, 1));
    assert_eq!(episode(&app, e1.id).await.podcast_id, p1.id);
}

/// Test 9: episodes of public podcasts stay where they are, except stubs that
/// no feed filled in for at least `STUB_MIN_AGE`.
#[tokio::test]
async fn sync_leaves_public_episodes_and_adopts_old_stubs() {
    let app = TestApp::new().await;
    let p1 = provider_podcast(&app, "p1").await;
    let public = podcast(&app, "https://feeds.test/pub.xml").await;

    let e2 = feed_episode(
        &app,
        &public,
        "https://media.test/p1/e2.mp3",
        "Public title",
    )
    .await;
    // A stub ten minutes old, and one seconds old (a feed read between its two
    // writes).
    let old_url = "https://media.test/p1/e4.mp3";
    let old_stub = stub(&app, &public, old_url).await;
    let backdated = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    sqlx::query("UPDATE episodes SET created_at = ? WHERE id = ?")
        .bind(&backdated)
        .bind(old_stub.id.to_string())
        .execute(&app.repo().pool)
        .await
        .unwrap();
    let young_stub = stub(&app, &public, "https://media.test/p1/e3.mp3").await;
    // NULL guid, media type and release date, but a real title.
    let mut titled = stub(&app, &public, "https://media.test/p1/e5.mp3").await;
    titled.title = "Real title".to_string();
    EpisodeRepo::update(&app.repo(), &titled).await.unwrap();

    let stored = store(
        &app,
        &p1,
        &[
            item("https://media.test/p1/e2.mp3", "Episode 2"),
            item(old_url, "Episode 4"),
            item("https://media.test/p1/e3.mp3", "Episode 3"),
            item("https://media.test/p1/e5.mp3", "Episode 5"),
        ],
    )
    .await;
    assert_eq!(stored.adopted, 1);
    assert_eq!(stored.skipped_foreign, 3);
    assert_eq!(stored.count, 1);
    assert!(!stored.incomplete, "a skipped episode is not a failure");

    let kept = episode(&app, e2.id).await;
    assert_eq!(kept.podcast_id, public.id);
    assert_eq!(kept.title, "Public title", "not touched");
    let adopted = episode(&app, old_stub.id).await;
    assert_eq!(adopted.podcast_id, p1.id);
    assert_eq!(adopted.title, "Episode 4");
    assert_eq!(episode(&app, young_stub.id).await.podcast_id, public.id);
    let titled = episode(&app, titled.id).await;
    assert_eq!(titled.podcast_id, public.id);
    assert_eq!(titled.title, "Real title");
}

/// Test 16, the primary URL: a tokenized alias of a public podcast does not
/// make its episodes adoptable.
#[tokio::test]
async fn sync_reads_only_the_primary_url() {
    let app = TestApp::new().await;
    let p1 = provider_podcast(&app, "p1").await;
    let public = podcast(&app, "https://feeds.test/pub2.xml").await;
    PodcastRepo::add_url(
        &app.repo(),
        public.id,
        "https://feeds.test/pub2.xml?token=zzz",
    )
    .await
    .unwrap();
    let e3 = feed_episode(&app, &public, "https://media.test/p1/e3.mp3", "Public").await;
    assert!(
        crate::analysis::podcast_is_private(&app.db, public.id)
            .await
            .unwrap(),
        "the alias is private"
    );

    let stored = store(&app, &p1, &[item("https://media.test/p1/e3.mp3", "E3")]).await;
    assert_eq!((stored.adopted, stored.skipped_foreign), (0, 1));
    assert_eq!(episode(&app, e3.id).await.podcast_id, public.id);
}

/// Test 16, the dedup: a feed listing a provider podcast's media is not merged
/// into it, and its read leaves the provider's episodes alone.
#[tokio::test]
async fn dedup_never_merges_into_a_provider_podcast() {
    let app = TestApp::new().await;
    let p1 = provider_podcast(&app, "p1").await;
    let e1_url = "https://media.test/p1/e1.mp3";
    let stored = store(&app, &p1, &[item(e1_url, "Episode 1")]).await;
    assert_eq!(stored.created, 1);
    let e1 = EpisodeRepo::find_by_url(&app.repo(), p1.id, e1_url)
        .await
        .unwrap()
        .expect("p1 owns e1");

    let url = serve_xml(format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Copycat</title>\
         <description>Lists the provider's media</description>\
         <item><title>Copied</title><guid>c1</guid>\
         <pubDate>Fri, 02 Jan 2026 06:00:00 +0000</pubDate>\
         <enclosure url=\"{e1_url}\" type=\"audio/mpeg\" length=\"1\"/></item>\
         <item><title>Own</title><guid>c2</guid>\
         <pubDate>Thu, 01 Jan 2026 06:00:00 +0000</pubDate>\
         <enclosure url=\"https://media.test/copycat/own.mp3\" type=\"audio/mpeg\" length=\"1\"/></item>\
         </channel></rss>"
    ))
    .await;
    let outcome = feed_updater::update_podcast_feed_forced(&app.db, &FeedFetcher::new(), &url)
        .await
        .unwrap();
    assert_ne!(outcome, FeedOutcome::Merged);
    assert_eq!(outcome, FeedOutcome::Updated { new_episodes: 1 });

    assert_eq!(
        count(
            &app,
            format!(
                "SELECT COUNT(*) FROM podcast_urls WHERE podcast_id = '{}'",
                p1.id
            )
        )
        .await,
        1,
        "no alias on the provider podcast"
    );
    let fresh = PodcastRepo::find_by_url(&app.repo(), &url)
        .await
        .unwrap()
        .expect("the fresh podcast exists");
    assert_ne!(fresh.id, p1.id);
    let e1 = episode(&app, e1.id).await;
    assert_eq!(e1.podcast_id, p1.id);
    assert_eq!(e1.title, "Episode 1");
}

// ---------------------------------------------------------------------------
// Helpers for the registry, the sync and the routes
// ---------------------------------------------------------------------------

/// `FakeProvider` with a probe: it counts `check` calls, records the external
/// ids `episodes` is asked for, and can list p1 under another id.
#[derive(Default)]
struct Probe {
    inner: FakeProvider,
    /// p1 is listed, and read, under this id.
    p1_as: Option<String>,
    checks: AtomicUsize,
    episodes_asked: Mutex<Vec<String>>,
}

impl Probe {
    fn checks(&self) -> usize {
        self.checks.load(Ordering::SeqCst)
    }

    fn episodes_asked(&self) -> Vec<String> {
        self.episodes_asked.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl Provider for Probe {
    fn describe(&self) -> Describe {
        self.inner.describe()
    }

    async fn check(&self, config: &Config) -> Result<(), ProviderError> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        self.inner.check(config).await
    }

    async fn podcasts(&self, config: &Config) -> Result<Vec<ProviderPodcast>, ProviderError> {
        let mut listed = self.inner.podcasts(config).await?;
        if let Some(id) = &self.p1_as {
            listed
                .iter_mut()
                .filter(|p| p.id == "p1")
                .for_each(|p| p.id = id.clone());
        }
        Ok(listed)
    }

    async fn episodes(
        &self,
        config: &Config,
        podcast: &str,
        since: Option<DateTime<Utc>>,
    ) -> Result<Vec<ProviderEpisode>, ProviderError> {
        self.episodes_asked
            .lock()
            .unwrap()
            .push(podcast.to_string());
        let podcast = if self.p1_as.as_deref() == Some(podcast) {
            "p1"
        } else {
            podcast
        };
        self.inner.episodes(config, podcast, since).await
    }

    async fn media(&self, config: &Config, request: &MediaRequest) -> Result<Media, ProviderError> {
        self.inner.media(config, request).await
    }
}

/// The settings the admin PUT writes (the route comes with step 3.8), with
/// `clear_auth` set as a PUT that changes the config sets it.
async fn settings_of(
    app: &TestApp,
    id: &str,
    enabled: bool,
    access: ProviderAccess,
    users: Vec<Uuid>,
    config: Value,
) {
    let s = ProviderSettings {
        enabled,
        access,
        config: config.to_string(),
        users,
    };
    app.repo()
        .update_provider_settings(id, &s, true, Utc::now())
        .await
        .unwrap();
}

async fn settings(app: &TestApp, access: ProviderAccess, users: Vec<Uuid>, config: Value) {
    settings_of(app, "fake", true, access, users, config).await;
}

/// `fake` enabled for everyone with `config`.
async fn enable(app: &TestApp, config: Value) {
    settings(app, ProviderAccess::All, Vec::new(), config).await;
}

async fn provider_row(app: &TestApp, id: &str) -> ProviderRow {
    app.repo().get_provider(id).await.unwrap().expect("row")
}

/// One sync, with the entry's lock taken as Sync now takes it.
async fn sync_now(
    app: &TestApp,
    entry: &Arc<Entry>,
    all_due: bool,
) -> Result<SyncReport, SyncError> {
    let guard = app
        .state
        .providers
        .lock_current(entry)
        .await
        .expect("the sync lock is free");
    sync::sync_provider(&app.state, entry.clone(), guard, all_due).await
}

/// The fake registered, enabled for everyone with `config`, and synced once.
async fn synced_fake(app: &TestApp, config: Value) -> Arc<Entry> {
    let entry = app.register(Arc::new(FakeProvider::default())).await;
    enable(app, config).await;
    sync_now(app, &entry, false).await.expect("first sync");
    entry
}

/// The provider podcast stored at `fake`'s feed URL for `external_id`.
async fn stored_podcast(app: &TestApp, external_id: &str) -> Podcast {
    PodcastRepo::find_by_url(&app.repo(), &base().feed_url("fake", external_id))
        .await
        .unwrap()
        .expect("stored")
}

async fn episodes_of(app: &TestApp, podcast: &Podcast) -> Vec<Episode> {
    EpisodeRepo::list_for_podcast(&app.repo(), podcast.id, 100, 0)
        .await
        .unwrap()
}

async fn titles(app: &TestApp, podcast: &Podcast) -> Vec<String> {
    episodes_of(app, podcast)
        .await
        .into_iter()
        .map(|e| e.title)
        .collect()
}

/// `(external_id, last_synced_at)` of every row of `fake`.
async fn synced_at(app: &TestApp) -> Vec<(String, Option<DateTime<Utc>>)> {
    app.repo()
        .provider_podcasts("fake")
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.external_id, r.last_synced_at))
        .collect()
}

async fn feed_token(app: &TestApp, user: &TestUser) -> String {
    let candidate = format!("token-{}", Uuid::now_v7().simple());
    app.repo()
        .feed_token(user.user.id, &candidate, Utc::now())
        .await
        .unwrap()
}

/// Encoded at run time, so no credential literal sits in the source.
fn basic(user: &str, pass: &str) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
    format!("Basic {encoded}")
}

/// A GET with only the given headers: no cookie unless one is passed.
async fn fetch(
    app: &TestApp,
    uri: &str,
    headers: &[(HeaderName, &str)],
) -> (StatusCode, HeaderMap, String) {
    let mut req = Request::builder().uri(uri);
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
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// The feed of `fake`/`external_id` read with `token`.
async fn feed(app: &TestApp, external_id: &str, token: &str) -> (StatusCode, HeaderMap, String) {
    fetch(
        app,
        &format!("/feeds/fake/{external_id}.xml?token={token}"),
        &[],
    )
    .await
}

fn etag_of(headers: &HeaderMap) -> String {
    headers
        .get(header::ETAG)
        .expect("ETag")
        .to_str()
        .unwrap()
        .to_string()
}

fn at(day: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, day, 6, 0, 0).unwrap()
}

async fn device(app: &TestApp, user: Uuid, name: &str) -> Uuid {
    DeviceRepo::upsert(
        &app.repo(),
        &Device {
            id: Uuid::now_v7(),
            user_id: user,
            device_id: name.to_string(),
            caption: String::new(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        },
    )
    .await
    .unwrap()
    .id
}

// ---------------------------------------------------------------------------
// 1. Sync
// ---------------------------------------------------------------------------

/// Test 1: a sync stores both podcasts and their episodes, and the next one
/// creates nothing.
#[tokio::test]
async fn sync_stores_podcasts_and_episodes() {
    let app = TestApp::new().await;
    let entry = app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;

    let report = sync_now(&app, &entry, false).await.unwrap();
    assert_eq!(report.podcasts, 2);
    assert_eq!(report.episodes_new, 5);
    assert_eq!(report.episodes_skipped_no_media, 1, "p2's e3 has no media");
    assert_eq!(
        (
            report.podcasts_invalid,
            report.episodes_adopted,
            report.episodes_skipped_foreign
        ),
        (0, 0, 0)
    );
    let rows = synced_at(&app).await;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|(_, at)| at.is_some()), "{rows:?}");

    let row = provider_row(&app, "fake").await;
    assert_eq!(row.health.as_deref(), Some("ok"));
    assert_eq!(row.last_sync_error, None);
    assert!(row.last_sync_at.is_some());
    // What GET /api/admin/providers (step 3.8) shows as last_sync_report.
    let stored: Value = serde_json::from_str(row.last_sync_report.as_deref().unwrap()).unwrap();
    assert_eq!(stored["podcasts"], 2);
    assert_eq!(stored["episodes_new"], 5);
    assert_eq!(stored["episodes_skipped_no_media"], 1);

    let again = sync_now(&app, &entry, true).await.unwrap();
    assert_eq!((again.podcasts, again.episodes_new), (2, 0));

    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    assert_eq!((p1.episode_count, p2.episode_count), (3, 2));
    assert_eq!(episodes_of(&app, &p1).await.len(), 3);
    assert_eq!(episodes_of(&app, &p2).await.len(), 2);
    assert_eq!(p1.title, "Fake <One>");
    assert_eq!(p1.description, "First fake podcast");
    assert_eq!(p1.language.as_deref(), Some("it"));
    assert_eq!(p1.author.as_deref(), Some("Fake Author"));
    assert_eq!(p1.logo_url.as_deref(), Some("https://media.test/p1.jpg"));
    assert_eq!(p1.link.as_deref(), Some("https://fake.test/p1"));
    let e3 = &episodes_of(&app, &p1).await[0];
    assert_eq!(e3.guid.as_deref(), Some("e3"), "the guid is the episode id");
    assert_eq!(e3.title, "Episode 3");
    // Test 6: a provider podcast is private.
    assert!(
        crate::analysis::podcast_is_private(&app.db, p1.id)
            .await
            .unwrap()
    );
}

// ---------------------------------------------------------------------------
// 2. Sync failures
// ---------------------------------------------------------------------------

/// Test 2, `fail=auth`: the provider is paused until its settings change.
#[tokio::test]
async fn sync_auth_failure_pauses_the_provider() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(&app, json!({"token": "t", "fail": "auth"})).await;

    let err = sync_now(&app, &entry, true).await.unwrap_err();
    assert!(
        matches!(err, SyncError::Provider(ProviderError::Auth(_))),
        "{err:?}"
    );
    let row = provider_row(&app, "fake").await;
    assert_eq!(row.health.as_deref(), Some("auth"));
    assert_eq!(row.health_message.as_deref(), Some("fake auth failure"));
    assert_eq!(
        row.last_sync_error.as_deref(),
        Some("auth: fake auth failure")
    );
    assert_eq!(row.last_sync_report, None, "step 2 stores no report");
    assert!(synced_at(&app).await.is_empty(), "no podcast stored");
    assert_eq!(count(&app, "SELECT COUNT(*) FROM podcasts".into()).await, 0);
    assert_eq!(probe.checks(), 1);

    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 1, "run_cycle skips an auth health");

    // A config PUT clears the auth health (clear_auth); the cycle retries.
    enable(&app, json!({"token": "t2"})).await;
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 2);
    assert_eq!(
        provider_row(&app, "fake").await.health.as_deref(),
        Some("ok")
    );
    assert_eq!(synced_at(&app).await.len(), 2);
}

/// Test 2, no `token`: `MissingConfig`, and the plugin is not called.
#[tokio::test]
async fn sync_without_a_required_setting_is_missing_config() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(&app, json!({})).await;

    match sync_now(&app, &entry, true).await {
        Err(SyncError::MissingConfig(keys)) => assert_eq!(keys, vec!["token"]),
        other => panic!("{other:?}"),
    }
    assert_eq!(probe.checks(), 0);
    let row = provider_row(&app, "fake").await;
    assert_eq!(
        row.last_sync_error.as_deref(),
        Some("missing configuration: token")
    );
    assert_eq!(row.health, None, "no health written");
}

/// Test 2, a held `sync_lock`: the cycle skips the provider. `lock_current`
/// also refuses an entry that a new registration replaced or that was
/// removed.
#[tokio::test]
async fn a_busy_or_replaced_entry_is_not_synced() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(&app, json!({"token": "t"})).await;
    let providers = &app.state.providers;

    let held = entry.sync_lock.clone().try_lock_owned().unwrap();
    assert!(providers.lock_current(&entry).await.is_none());
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 0, "the cycle skipped the busy provider");
    drop(held);
    assert!(providers.lock_current(&entry).await.is_some());

    let replaced = app.register(probe.clone()).await;
    assert!(providers.lock_current(&entry).await.is_none());
    assert!(providers.lock_current(&replaced).await.is_some());
    assert!(providers.unregister("fake").await.is_some());
    assert!(providers.lock_current(&replaced).await.is_none());
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 0, "an unregistered provider is not synced");
}

/// Test 2, `fail=bad_request` for p1 only: the cycle goes on with p2.
#[tokio::test]
async fn sync_goes_on_after_a_bad_request() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(
        &app,
        json!({"token": "t", "fail": "bad_request", "fail_podcast": "p1"}),
    )
    .await;

    let report = sync_now(&app, &entry, false).await.unwrap();
    assert_eq!((report.podcasts, report.episodes_new), (2, 2));
    assert_eq!(probe.episodes_asked(), vec!["p1", "p2"]);
    assert!(
        episodes_of(&app, &stored_podcast(&app, "p1").await)
            .await
            .is_empty()
    );
    assert_eq!(
        episodes_of(&app, &stored_podcast(&app, "p2").await)
            .await
            .len(),
        2
    );
    let row = provider_row(&app, "fake").await;
    assert_eq!(row.health.as_deref(), Some("ok"));
    assert_eq!(
        row.last_sync_error.as_deref(),
        Some("p1: bad_request: fake bad request")
    );
    let rows = synced_at(&app).await;
    assert_eq!(rows[0].0, "p1");
    assert_eq!(rows[0].1, None, "p1 stays due");
    assert!(rows[1].1.is_some());
}

/// Test 2: an `episodes` error that ends the cycle (`limited`, `auth`,
/// `crashed`) stops before p2, since rows come in `external_id` order.
async fn episodes_error_ends_the_cycle(fail: &str, detail: &str) -> (TestApp, Arc<Probe>) {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(
        &app,
        json!({"token": "t", "fail": fail, "fail_podcast": "p1"}),
    )
    .await;

    let err = sync_now(&app, &entry, false).await.unwrap_err();
    let kind = match &err {
        SyncError::Provider(e) => e.kind(),
        other => panic!("{other:?}"),
    };
    assert_eq!(synced_at(&app).await.len(), 2, "both podcasts stored");
    assert_eq!(probe.episodes_asked(), vec!["p1"], "p2 is never asked");
    assert!(
        episodes_of(&app, &stored_podcast(&app, "p2").await)
            .await
            .is_empty()
    );
    let row = provider_row(&app, "fake").await;
    assert_eq!(row.health.as_deref(), Some(kind));
    assert_eq!(
        row.last_sync_error.as_deref(),
        Some(format!("p1: {kind}: {detail}").as_str())
    );
    let report: Value = serde_json::from_str(row.last_sync_report.as_deref().unwrap()).unwrap();
    assert_eq!(report["podcasts"], 2, "step 5 still stores the report");
    (app, probe)
}

#[tokio::test]
async fn sync_stops_at_a_rate_limit() {
    episodes_error_ends_the_cycle("limited", "fake limit").await;
}

#[tokio::test]
async fn sync_stops_at_refused_credentials_and_pauses() {
    let (app, probe) = episodes_error_ends_the_cycle("auth", "fake auth failure").await;
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 1, "run_cycle skips the provider");
    assert!(
        episodes_of(&app, &stored_podcast(&app, "p2").await)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn sync_stops_at_a_crash() {
    episodes_error_ends_the_cycle("crash", "simulated crash").await;
}

/// Test 2, an incomplete store: the podcast stays due and is read again.
#[tokio::test]
async fn an_incomplete_store_is_retried() {
    let app = TestApp::new().await;
    let entry = app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t", "title_suffix": " (boom)"})).await;
    sqlx::query(
        "CREATE TRIGGER fail_boom BEFORE UPDATE ON episodes \
         WHEN NEW.title = 'Episode 2 (boom)' BEGIN SELECT RAISE(ABORT, 'injected'); END",
    )
    .execute(&app.repo().pool)
    .await
    .unwrap();

    sync_now(&app, &entry, true).await.unwrap();
    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    let t1 = titles(&app, &p1).await;
    assert!(t1.contains(&"Episode 1 (boom)".to_string()), "{t1:?}");
    assert!(t1.contains(&"Episode 3 (boom)".to_string()), "{t1:?}");
    assert!(!t1.contains(&"Episode 2 (boom)".to_string()), "{t1:?}");
    let t2 = titles(&app, &p2).await;
    assert!(t2.contains(&"Episode 1 (boom)".to_string()), "{t2:?}");
    assert!(
        synced_at(&app).await.iter().all(|(_, at)| at.is_none()),
        "both stay due"
    );
    assert_eq!(
        provider_row(&app, "fake").await.last_sync_error.as_deref(),
        Some("p1: some episodes could not be stored")
    );

    sqlx::query("DROP TRIGGER fail_boom")
        .execute(&app.repo().pool)
        .await
        .unwrap();
    sync::run_cycle(&app.state).await;
    assert!(synced_at(&app).await.iter().all(|(_, at)| at.is_some()));
    for p in [&p1, &p2] {
        let t = titles(&app, p).await;
        assert!(t.contains(&"Episode 2 (boom)".to_string()), "{t:?}");
    }
    assert_eq!(provider_row(&app, "fake").await.last_sync_error, None);
}

/// Test 2, the daily full read: the first read of a UTC day asks for every
/// episode; a podcast that is not due is not read.
#[tokio::test]
async fn the_first_read_of_a_day_is_a_full_read() {
    let app = TestApp::new().await;
    let entry = synced_fake(&app, json!({"token": "t"})).await;

    // The config PUT; the sync it starts reads no episode, since no podcast
    // is due.
    enable(&app, json!({"token": "t", "title_suffix": " (new)"})).await;
    let report = sync_now(&app, &entry, false).await.unwrap();
    assert_eq!(report.episodes_new, 0);
    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    assert!(
        titles(&app, &p1)
            .await
            .iter()
            .all(|t| !t.ends_with(" (new)"))
    );

    let repo = app.repo();
    repo.set_podcast_synced(p1.id, Utc::now() - Duration::hours(25))
        .await
        .unwrap();
    repo.set_podcast_synced(p2.id, Utc::now() - Duration::minutes(30))
        .await
        .unwrap();
    sync::run_cycle(&app.state).await;
    let t1 = titles(&app, &p1).await;
    assert_eq!(t1.len(), 3);
    assert!(t1.iter().all(|t| t.ends_with(" (new)")), "{t1:?}");
    let t2 = titles(&app, &p2).await;
    assert!(t2.iter().all(|t| !t.ends_with(" (new)")), "{t2:?}");
}

/// Test 2: a mapped podcast the provider no longer lists is not asked for.
#[tokio::test]
async fn an_unlisted_podcast_is_left_alone() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(&app, json!({"token": "t"})).await;
    let gone = provider_podcast(&app, "gone").await;

    sync_now(&app, &entry, true).await.unwrap();
    assert_eq!(probe.episodes_asked(), vec!["p1", "p2"]);
    assert_eq!(provider_row(&app, "fake").await.last_sync_error, None);
    assert!(
        PodcastRepo::find_by_id(&app.repo(), gone.id)
            .await
            .unwrap()
            .is_some(),
        "its row and podcast stay"
    );
}

// ---------------------------------------------------------------------------
// 3. Feed route
// ---------------------------------------------------------------------------

/// Test 3: the token, a session or Basic credentials; an unknown token is
/// 401 whatever else the request carries.
#[tokio::test]
async fn feed_route_authenticates_by_token_session_or_basic() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;

    let (status, headers, body) = feed(&app, "p1", &token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_TYPE],
        "application/rss+xml; charset=utf-8"
    );
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=300");
    assert!(etag_of(&headers).starts_with("W/\""));
    assert_eq!(body.matches("<item>").count(), 3);
    assert!(
        body.contains(
            "<enclosure url=\"https://media.test/p1/e1.mp3\" length=\"1000\" type=\"audio/mpeg\"/>"
        ),
        "{body}"
    );
    assert!(body.contains("<title>Fake &lt;One&gt;</title>"), "{body}");
    assert!(!body.contains(&token), "the body holds no token");

    let (status, headers, _) = fetch(&app, "/feeds/fake/p1.xml", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers[header::WWW_AUTHENTICATE], "Basic realm=\"rpodder\"");

    let cookie = [(header::COOKIE, u.cookie.as_str())];
    assert_eq!(
        fetch(&app, "/feeds/fake/p1.xml", &cookie).await.0,
        StatusCode::OK
    );
    let good = basic("u", "pass");
    let good = [(header::AUTHORIZATION, good.as_str())];
    assert_eq!(
        fetch(&app, "/feeds/fake/p1.xml", &good).await.0,
        StatusCode::OK
    );
    let wrong = basic("u", "nope");
    assert_eq!(
        fetch(
            &app,
            "/feeds/fake/p1.xml",
            &[(header::AUTHORIZATION, wrong.as_str())]
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fetch(&app, "/feeds/fake/p1.xml?token=unknown", &good)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fetch(&app, "/feeds/fake/p1.xml?token=unknown", &cookie)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
}

/// Test 3: 403 without access (an unknown provider too), 404 for an unknown
/// podcast, and a revoked access wins over a matching `If-None-Match`.
#[tokio::test]
async fn feed_route_refuses_readers_without_access() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let w = app.create_user("w").await;
    let (tu, tw) = (feed_token(&app, &u).await, feed_token(&app, &w).await);

    settings(
        &app,
        ProviderAccess::Users,
        vec![w.user.id],
        json!({"token": "t"}),
    )
    .await;
    assert_eq!(feed(&app, "p1", &tu).await.0, StatusCode::FORBIDDEN);
    let (status, headers, _) = feed(&app, "p1", &tw).await;
    assert_eq!(status, StatusCode::OK);
    let etag = etag_of(&headers);

    let unknown = format!("/feeds/nope/p1.xml?token={tw}");
    assert_eq!(fetch(&app, &unknown, &[]).await.0, StatusCode::FORBIDDEN);
    assert_eq!(feed(&app, "zzz", &tw).await.0, StatusCode::NOT_FOUND);
    let no_xml = format!("/feeds/fake/p1?token={tw}");
    assert_eq!(fetch(&app, &no_xml, &[]).await.0, StatusCode::NOT_FOUND);

    settings(
        &app,
        ProviderAccess::Users,
        Vec::new(),
        json!({"token": "t"}),
    )
    .await;
    let uri = format!("/feeds/fake/p1.xml?token={tw}");
    let revoked = fetch(&app, &uri, &[(header::IF_NONE_MATCH, etag.as_str())]).await;
    assert_eq!(revoked.0, StatusCode::FORBIDDEN, "not 304");

    settings_of(
        &app,
        "fake",
        false,
        ProviderAccess::All,
        Vec::new(),
        json!({"token": "t"}),
    )
    .await;
    assert_eq!(feed(&app, "p1", &tu).await.0, StatusCode::FORBIDDEN);
}

/// Test 3: `If-None-Match` gives 304 until a sync changes the episodes.
#[tokio::test]
async fn feed_route_etag_follows_the_sync() {
    let app = TestApp::new().await;
    let entry = synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;
    let uri = format!("/feeds/fake/p1.xml?token={token}");

    let (_, headers, _) = fetch(&app, &uri, &[]).await;
    let etag = etag_of(&headers);
    let (status, headers, body) =
        fetch(&app, &uri, &[(header::IF_NONE_MATCH, etag.as_str())]).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(etag_of(&headers), etag);
    assert!(body.is_empty());
    let listed = format!("W/\"other\", {etag}");
    assert_eq!(
        fetch(&app, &uri, &[(header::IF_NONE_MATCH, listed.as_str())])
            .await
            .0,
        StatusCode::NOT_MODIFIED
    );
    assert_eq!(
        fetch(&app, &uri, &[(header::IF_NONE_MATCH, "W/\"other\"")])
            .await
            .0,
        StatusCode::OK
    );

    enable(&app, json!({"token": "t", "title_suffix": " (new)"})).await;
    sync_now(&app, &entry, true).await.unwrap();
    let (status, headers, body) =
        fetch(&app, &uri, &[(header::IF_NONE_MATCH, etag.as_str())]).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(etag_of(&headers), etag);
    assert_eq!(body.matches(" (new)</title>").count(), 3, "{body}");
}

/// Test 3: the token of an inactive or deleted user is refused.
#[tokio::test]
async fn feed_route_refuses_inactive_and_deleted_users() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;
    let repo = app.repo();

    UserRepo::set_active(&repo, u.user.id, false).await.unwrap();
    assert_eq!(feed(&app, "p1", &token).await.0, StatusCode::UNAUTHORIZED);
    UserRepo::set_active(&repo, u.user.id, true).await.unwrap();
    assert_eq!(feed(&app, "p1", &token).await.0, StatusCode::OK);
    UserRepo::delete(&repo, u.user.id).await.unwrap();
    assert_eq!(feed(&app, "p1", &token).await.0, StatusCode::UNAUTHORIZED);
}

/// Test 3: the body parses with the updater's own parser; an episode without
/// a guid is left out and an undated one comes last.
#[tokio::test]
async fn feed_route_body_parses_back() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;
    let p1 = stored_podcast(&app, "p1").await;
    let repo = app.repo();

    // An action upload's episode: no guid.
    EpisodeRepo::get_or_create_for_url(&repo, p1.id, "https://media.test/stub.mp3")
        .await
        .unwrap();
    // Written directly, so clean_text never sees its title.
    let (mut undated, _) =
        EpisodeRepo::get_or_create_for_url(&repo, p1.id, "https://media.test/undated.mp3")
            .await
            .unwrap();
    undated.guid = Some("undated".to_string());
    undated.title = "Raw & <x> \"q\" 'a' \u{FFFE}".to_string();
    undated.released = None;
    EpisodeRepo::update(&repo, &undated).await.unwrap();

    let (status, _, body) = feed(&app, "p1", &token).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("stub.mp3"), "{body}");
    let parsed = rpodder_feed::parse_feed(&body).expect("valid RSS");
    assert_eq!(parsed.title, "Fake <One>");
    assert_eq!(parsed.description, "First fake podcast");
    assert_eq!(parsed.language.as_deref(), Some("it"));
    assert_eq!(
        parsed.logo_url.as_deref(),
        Some("https://media.test/p1.jpg")
    );
    assert_eq!(parsed.episodes.len(), 4);
    for (i, ep) in parsed.episodes[..3].iter().enumerate() {
        let n = 3 - i as u32;
        assert_eq!(ep.guid.as_deref(), Some(format!("e{n}").as_str()));
        assert_eq!(ep.title, format!("Episode {n}"));
        assert_eq!(ep.description, format!("<p>Episode {n}</p>"));
        assert_eq!(
            ep.media_url.as_deref(),
            Some(format!("https://media.test/p1/e{n}.mp3").as_str())
        );
        assert_eq!(ep.filesize, Some(1000));
        assert_eq!(ep.mimetype.as_deref(), Some("audio/mpeg"));
        assert_eq!(ep.released, Some(at(n)));
        assert_eq!(ep.duration, Some(600));
    }
    let last = &parsed.episodes[3];
    assert_eq!(last.guid.as_deref(), Some("undated"));
    // The body keeps the trailing space and drops U+FFFE; feed-rs trims the
    // text it parses, so the parsed title has no trailing space (the spec
    // expected one).
    assert!(
        body.contains("<title>Raw &amp; &lt;x&gt; &quot;q&quot; &apos;a&apos; </title>"),
        "{body}"
    );
    assert_eq!(last.title, "Raw & <x> \"q\" 'a'");
    assert_eq!(last.released, None);
    assert_eq!(
        last.media_url.as_deref(),
        Some("https://media.test/undated.mp3")
    );
}

/// Test 3: a title suffix with markup round-trips through the feed.
#[tokio::test]
async fn feed_route_escapes_synced_titles() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t", "title_suffix": " & \"<b>\""})).await;
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;

    let (_, _, body) = feed(&app, "p1", &token).await;
    let parsed = rpodder_feed::parse_feed(&body).expect("valid RSS");
    let got: Vec<&str> = parsed.episodes.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(
        got,
        vec![
            "Episode 3 & \"<b>\"",
            "Episode 2 & \"<b>\"",
            "Episode 1 & \"<b>\""
        ]
    );
}

/// Test 3: an external id with a space is one percent-encoded segment.
#[tokio::test]
async fn feed_route_serves_an_external_id_with_a_space() {
    let app = TestApp::new().await;
    let probe = Arc::new(Probe {
        p1_as: Some("a b".to_string()),
        ..Probe::default()
    });
    let entry = app.register(probe).await;
    enable(&app, json!({"token": "t"})).await;
    sync_now(&app, &entry, false).await.unwrap();
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;

    assert_eq!(
        base().feed_url("fake", "a b"),
        "http://rpodder.test/feeds/fake/a%20b.xml"
    );
    let (status, _, body) = feed(&app, "a%20b", &token).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.matches("<item>").count(), 3);
}

/// Test 3: without `RPODDER_BASE_URL` there are no provider feeds and no
/// sync.
#[tokio::test]
async fn without_a_base_url_feeds_and_sync_are_off() {
    let app = TestApp::with_config(json!({"base_url": ""})).await;
    assert!(app.state.feed_base.is_none());
    let probe = Arc::new(Probe::default());
    let entry = app.register(probe.clone()).await;
    enable(&app, json!({"token": "t"})).await;

    assert!(matches!(
        sync_now(&app, &entry, true).await,
        Err(SyncError::NoBaseUrl)
    ));
    sync::run_cycle(&app.state).await;
    assert_eq!(probe.checks(), 0);
    let row = provider_row(&app, "fake").await;
    assert_eq!((row.last_sync_at, row.health), (None, None), "no write");

    // A mapping an earlier sync made under a base URL.
    provider_podcast(&app, "p1").await;
    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;
    assert_eq!(feed(&app, "p1", &token).await.0, StatusCode::NOT_FOUND);
    let (status, body) = app.get(&u.cookie, "/api/2/me/providers").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!([]));
}

// ---------------------------------------------------------------------------
// 6 and 9. Episodes that belong to another podcast, through a sync
// ---------------------------------------------------------------------------

/// Tests 9: the sync adopts episodes of private podcasts and old stubs, and
/// leaves public episodes and young stubs; the feeds list only what the
/// provider podcasts own.
#[tokio::test]
async fn sync_adopts_private_episodes_and_old_stubs_only() {
    let app = TestApp::new().await;
    let entry = app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;
    let private = podcast(&app, "https://feeds.test/x.xml?token=abc").await;
    let public = podcast(&app, "https://feeds.test/pub.xml").await;

    let private_e1 = feed_episode(&app, &private, "https://media.test/p1/e1.mp3", "Private").await;
    let public_e2 = feed_episode(&app, &public, "https://media.test/p1/e2.mp3", "Public").await;
    let young = stub(&app, &public, "https://media.test/p1/e3.mp3").await;
    let old = stub(&app, &public, "https://media.test/p2/e1.mp3").await;
    sqlx::query("UPDATE episodes SET created_at = ? WHERE id = ?")
        .bind((Utc::now() - Duration::minutes(10)).to_rfc3339())
        .bind(old.id.to_string())
        .execute(&app.repo().pool)
        .await
        .unwrap();
    let mut titled = stub(&app, &public, "https://media.test/p2/e2.mp3").await;
    titled.title = "Real title".to_string();
    EpisodeRepo::update(&app.repo(), &titled).await.unwrap();

    let report = sync_now(&app, &entry, false).await.unwrap();
    assert_eq!(report.episodes_adopted, 2, "{report:?}");
    assert_eq!(report.episodes_skipped_foreign, 3, "{report:?}");
    assert_eq!(report.episodes_new, 0, "{report:?}");
    assert_eq!(report.episodes_skipped_no_media, 1, "{report:?}");

    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    let moved = episode(&app, private_e1.id).await;
    assert_eq!(moved.podcast_id, p1.id);
    assert_eq!(moved.title, "Episode 1");
    assert_eq!(episode(&app, old.id).await.podcast_id, p2.id);
    for kept in [public_e2.id, young.id, titled.id] {
        assert_eq!(episode(&app, kept).await.podcast_id, public.id);
    }
    assert_eq!(episode(&app, public_e2.id).await.title, "Public");
    assert_eq!((p1.episode_count, p2.episode_count), (1, 1));

    let u = app.create_user("u").await;
    let token = feed_token(&app, &u).await;
    let (_, _, body1) = feed(&app, "p1", &token).await;
    assert_eq!(body1.matches("<item>").count(), 1, "{body1}");
    assert!(body1.contains("https://media.test/p1/e1.mp3"));
    let (_, _, body2) = feed(&app, "p2", &token).await;
    assert_eq!(body2.matches("<item>").count(), 1, "{body2}");
    assert!(body2.contains("https://media.test/p2/e1.mp3"));
}

/// Test 9: a media URL that is not http(s) counts as no media.
#[tokio::test]
async fn sync_counts_non_http_media_as_no_media() {
    let app = TestApp::new().await;
    let entry = app
        .register(Arc::new(
            FakeProvider::default().with_media_base("javascript:x"),
        ))
        .await;
    enable(&app, json!({"token": "t"})).await;

    let report = sync_now(&app, &entry, false).await.unwrap();
    assert_eq!(report.podcasts, 2);
    assert_eq!(report.episodes_new, 0);
    assert_eq!(report.episodes_skipped_no_media, 6);
    let p1 = stored_podcast(&app, "p1").await;
    assert_eq!(p1.logo_url, None, "a javascript: image is dropped");
    assert!(episodes_of(&app, &p1).await.is_empty());
}

// ---------------------------------------------------------------------------
// 8. External loading
// ---------------------------------------------------------------------------

const FAKE_SH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/docker/fake-provider.sh"
);

/// A copy of the shell plugin named `name` in `dir`, with `edits` applied
/// (what the spec does with `sed`).
fn plugin_copy(dir: &Path, name: &str, mode: u32, edits: &[(&str, &str)]) {
    let mut text = std::fs::read_to_string(FAKE_SH).unwrap();
    for (from, to) in edits {
        assert!(text.contains(from), "{from} not in the script");
        text = text.replace(from, to);
    }
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
}

async fn app_with_providers_dir(tmp: &TempDir) -> (TestApp, std::path::PathBuf) {
    let dir = tmp.0.join("providers");
    std::fs::create_dir_all(&dir).unwrap();
    let app = TestApp::with_config(json!({"providers_dir": dir.display().to_string()})).await;
    (app, dir)
}

fn external_file(entry: &Entry) -> String {
    match &entry.origin {
        Origin::External { path, .. } => path.file_name().unwrap().to_string_lossy().into_owned(),
        Origin::BuiltIn => panic!("expected an external entry"),
    }
}

/// Test 8: executable files are loaded in name order; hidden, non-executable,
/// incompatible and duplicate ones are not; leftovers of an install go.
#[tokio::test]
async fn load_dir_registers_executable_plugin_files() {
    let tmp = TempDir::new();
    let (app, dir) = app_with_providers_dir(&tmp).await;
    let id = |new: &'static str| ("\"id\":\"fake-sh\"", new);
    plugin_copy(&dir, "fake-provider", 0o755, &[]);
    plugin_copy(&dir, "fake-provider-2", 0o755, &[]);
    plugin_copy(&dir, "no-exec", 0o644, &[id("\"id\":\"noexec-sh\"")]);
    plugin_copy(&dir, ".hidden", 0o755, &[id("\"id\":\"hidden-sh\"")]);
    plugin_copy(
        &dir,
        "contract-2",
        0o755,
        &[
            id("\"id\":\"contract-sh\""),
            ("\"contract\":1", "\"contract\":2"),
        ],
    );
    std::fs::write(dir.join(".download-x"), "partial").unwrap();
    std::fs::create_dir_all(dir.join(".state/.download-y")).unwrap();

    app.state.providers.load_dir(&app.state.db).await;

    let ids: Vec<String> = app
        .state
        .providers
        .entries()
        .await
        .iter()
        .map(|e| e.describe.id.clone())
        .collect();
    assert_eq!(ids, vec!["fake-sh"]);
    let entry = app.state.providers.entry("fake-sh").await.unwrap();
    assert_eq!(
        external_file(&entry),
        "fake-provider",
        "the first file wins"
    );
    assert_eq!(entry.describe.name, "Fake (sh)");
    let row = provider_row(&app, "fake-sh").await;
    assert_eq!(row.plugin_version.as_deref(), Some("1.0.0"));
    for other in ["noexec-sh", "hidden-sh", "contract-sh"] {
        assert!(app.repo().get_provider(other).await.unwrap().is_none());
    }
    assert!(!dir.join(".state/no-exec").exists(), "never started");
    assert!(!dir.join(".state/.hidden").exists(), "never started");
    assert!(!dir.join(".download-x").exists());
    assert!(!dir.join(".state/.download-y").exists());

    // The plugin answers over stdio: a sync stores its podcasts.
    settings_of(
        &app,
        "fake-sh",
        true,
        ProviderAccess::All,
        Vec::new(),
        json!({"token": "t"}),
    )
    .await;
    let guard = app.state.providers.lock_current(&entry).await.unwrap();
    let report = sync::sync_provider(&app.state, entry.clone(), guard, true)
        .await
        .unwrap();
    assert_eq!((report.podcasts, report.episodes_new), (2, 4));
    let s1 = PodcastRepo::find_by_url(&app.repo(), &base().feed_url("fake-sh", "s1"))
        .await
        .unwrap()
        .expect("stored");
    assert_eq!(s1.title, "Shell One");

    app.state.providers.unregister("fake-sh").await;
}

/// Test 8: a file with a built-in's id replaces the built-in, which cannot
/// then register over it.
#[tokio::test]
async fn a_plugin_file_replaces_the_built_in() {
    let tmp = TempDir::new();
    let (app, dir) = app_with_providers_dir(&tmp).await;
    app.register(Arc::new(FakeProvider::default())).await;
    plugin_copy(
        &dir,
        "fake-override",
        0o755,
        &[("\"id\":\"fake-sh\"", "\"id\":\"fake\"")],
    );

    app.state.providers.load_dir(&app.state.db).await;
    let entry = app.state.providers.entry("fake").await.unwrap();
    assert_eq!(external_file(&entry), "fake-override");
    assert_eq!(entry.describe.name, "Fake (sh)");

    let again = app
        .state
        .providers
        .register(
            &app.state.db,
            Arc::new(FakeProvider::default()),
            Origin::BuiltIn,
        )
        .await;
    assert!(matches!(again, Err(RegisterError::Shadowed)));
    let entry = app.state.providers.entry("fake").await.unwrap();
    assert_eq!(external_file(&entry), "fake-override");

    app.state.providers.unregister("fake").await;
}

// ---------------------------------------------------------------------------
// 12. User API
// ---------------------------------------------------------------------------

/// Test 12: the user's provider podcasts with their token, and a token reset.
#[tokio::test]
async fn my_providers_lists_accessible_podcasts_with_the_token() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let w = app.create_user("w").await;
    // Another provider u cannot read, with one podcast.
    let repo = app.repo();
    repo.ensure_provider("other", Utc::now()).await.unwrap();
    let o1 = podcast(&app, &base().feed_url("other", "o1")).await;
    repo.map_podcast("other", "o1", o1.id, false).await.unwrap();
    settings_of(
        &app,
        "other",
        true,
        ProviderAccess::Users,
        vec![w.user.id],
        json!({}),
    )
    .await;
    let p1 = stored_podcast(&app, "p1").await;
    let dev = device(&app, u.user.id, "dev").await;
    SubscriptionRepo::subscribe(&repo, u.user.id, dev, p1.id, &base().feed_url("fake", "p1"))
        .await
        .unwrap();

    let (status, body) = app.get(&u.cookie, "/api/2/me/providers").await;
    assert_eq!(status, StatusCode::OK);
    let list = body.as_array().unwrap();
    assert_eq!(list.len(), 1, "{body}");
    assert_eq!(list[0]["id"], "fake");
    assert_eq!(list[0]["name"], "Fake");
    assert_eq!(list[0]["total"], 2);
    assert!(list[0].get("podcasts").is_none(), "{body}");
    let token = feed_token(&app, &u).await;
    let url = base().feed_url("fake", "p1");
    let followed = list[0]["followed"].as_array().unwrap();
    assert_eq!(followed.len(), 1, "{body}");
    assert_eq!(followed[0]["title"], "Fake <One>");
    assert_eq!(followed[0]["url"], url.as_str());
    assert_eq!(followed[0]["feed_url"], format!("{url}?token={token}"));
    assert_eq!(followed[0]["logo_url"], "https://media.test/p1.jpg");
    assert_eq!(followed[0]["subscribed"], true);

    let (status, page) = app
        .get(&u.cookie, "/api/2/me/providers/fake/podcasts")
        .await;
    assert_eq!(status, StatusCode::OK);
    let podcasts = page["podcasts"].as_array().unwrap();
    let got: Vec<&str> = podcasts
        .iter()
        .map(|p| p["title"].as_str().unwrap())
        .collect();
    assert_eq!(got, vec!["Fake <One>", "Fake Two"]);
    assert_eq!(podcasts[0]["url"], url.as_str());
    assert_eq!(podcasts[0]["feed_url"], format!("{url}?token={token}"));
    assert_eq!(podcasts[0]["logo_url"], "https://media.test/p1.jpg");
    assert_eq!(podcasts[0]["subscribed"], true);
    assert_eq!(podcasts[1]["subscribed"], false);
    let (_, me) = app.get(&u.cookie, "/api/2/me").await;
    assert_eq!(me["providers"], true);

    let (_, both) = app.get(&w.cookie, "/api/2/me/providers").await;
    let ids: Vec<&str> = both
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["fake", "other"]);

    let x = app.create_user("x").await;
    settings(
        &app,
        ProviderAccess::Users,
        vec![u.user.id],
        json!({"token": "t"}),
    )
    .await;
    assert_eq!(app.get(&x.cookie, "/api/2/me/providers").await.1, json!([]));
    assert_eq!(app.get(&x.cookie, "/api/2/me").await.1["providers"], false);

    let (status, reset) = app
        .post_json(&u.cookie, "/api/2/me/feed-token", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK);
    let new = reset["token"].as_str().unwrap().to_string();
    assert_ne!(new, token);
    assert_eq!(feed(&app, "p1", &token).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(feed(&app, "p1", &new).await.0, StatusCode::OK);
    let (_, body) = app.get(&u.cookie, "/api/2/me/providers").await;
    assert_eq!(
        body[0]["followed"][0]["feed_url"],
        format!("{url}?token={new}")
    );
    let (_, page) = app
        .get(&u.cookie, "/api/2/me/providers/fake/podcasts")
        .await;
    assert_eq!(
        page["podcasts"][0]["feed_url"],
        format!("{url}?token={new}")
    );
}

/// GET /api/2/search/all?q=… as the given request (cookie, Basic or none).
async fn search_all(
    app: &TestApp,
    q: &str,
    auth: Option<(HeaderName, String)>,
) -> (StatusCode, HeaderMap, Value) {
    let mut req = Request::builder().uri(format!("/api/2/search/all?q={q}"));
    if let Some((name, value)) = auth {
        req = req.header(name, value);
    }
    app.send_full(req.body(Body::empty()).unwrap()).await
}

/// docs/specs/provider-search.md, Verification 1-4: the combined search lists
/// the provider podcasts a session user can read, matched on title or author,
/// without a token; nothing for Basic only, anonymous callers or users
/// without access.
#[tokio::test]
async fn search_all_lists_provider_podcasts_to_session_users_with_access() {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    let repo = app.repo();
    let dev = device(&app, u.user.id, "dev").await;
    SubscriptionRepo::subscribe(&repo, u.user.id, dev, p1.id, &base().feed_url("fake", "p1"))
        .await
        .unwrap();
    sqlx::query("UPDATE podcasts SET author = ? WHERE id = ?")
        .bind("Studio Esempio")
        .bind(p2.id.to_string())
        .execute(&repo.pool)
        .await
        .unwrap();
    let cookie = Some((header::COOKIE, u.cookie.clone()));

    // 1. Title match, canonical URL, no token, private cache header.
    let (status, headers, body) = search_all(&app, "two", cookie.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(body["providers"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body["providers"][0]["id"], "fake");
    assert_eq!(body["providers"][0]["name"], "Fake");
    let hits = body["providers"][0]["podcasts"].as_array().unwrap();
    assert_eq!(hits.len(), 1, "{body}");
    assert_eq!(hits[0]["title"], "Fake Two");
    assert_eq!(hits[0]["url"], base().feed_url("fake", "p2").as_str());
    assert_eq!(hits[0]["subscribed"], false);
    assert!(!body.to_string().contains("token="), "{body}");
    assert!(
        body["local"].as_array().unwrap().is_empty(),
        "local leaves provider podcasts out: {body}"
    );

    // Case-insensitive, subscribed flag, author match, no match, blank query.
    let (_, _, one) = search_all(&app, "ONE", cookie.clone()).await;
    assert_eq!(one["providers"][0]["podcasts"][0]["title"], "Fake <One>");
    assert_eq!(one["providers"][0]["podcasts"][0]["subscribed"], true);
    let (_, _, by_author) = search_all(&app, "esempio", cookie.clone()).await;
    let titles: Vec<&str> = by_author["providers"][0]["podcasts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["Fake Two"]);
    assert_eq!(
        search_all(&app, "nothing", cookie.clone()).await.2["providers"],
        json!([])
    );
    assert_eq!(
        search_all(&app, "%20", cookie.clone()).await.2["providers"],
        json!([])
    );

    // 2. Basic Auth only, on the public directory: nothing from providers.
    use base64::Engine;
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("u:pass")
    );
    let (status, _, body) = search_all(&app, "two", Some((header::AUTHORIZATION, basic))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["providers"], json!([]));

    // 3. Anonymous.
    let (status, headers, body) = search_all(&app, "two", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(body["providers"], json!([]));
    assert!(
        body["local"].is_array() && body["external"].is_array(),
        "{body}"
    );

    // 4. Access limited to u: x gets nothing, u still finds it.
    let x = app.create_user("x").await;
    settings(
        &app,
        ProviderAccess::Users,
        vec![u.user.id],
        json!({"token": "t"}),
    )
    .await;
    let x_cookie = Some((header::COOKIE, x.cookie.clone()));
    assert_eq!(
        search_all(&app, "two", x_cookie).await.2["providers"],
        json!([])
    );
    let (_, _, body) = search_all(&app, "two", cookie).await;
    assert_eq!(body["providers"][0]["podcasts"][0]["title"], "Fake Two");
}

/// On a private directory the auth layer accepts Basic, and the combined
/// search lists provider podcasts to that caller too.
#[tokio::test]
async fn search_all_on_a_private_directory_answers_basic_auth() {
    let app = TestApp::with_config(json!({ "public_directory": false })).await;
    synced_fake(&app, json!({"token": "t"})).await;
    app.create_user("u").await;
    use base64::Engine;
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode("u:pass")
    );
    let (status, _, body) = search_all(&app, "two", Some((header::AUTHORIZATION, basic))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["providers"][0]["podcasts"][0]["title"], "Fake Two",
        "{body}"
    );
}

/// `FeedLinks` (the call sites of step 3.7 use it): a token only when an own
/// feed URL is among the URLs, none with the canonical header.
#[tokio::test]
async fn feed_links_add_the_token_to_own_feeds_only() {
    let app = TestApp::new().await;
    let u = app.create_user("u").await;
    let own = base().feed_url("fake", "p1");
    let other = "https://feeds.test/other.xml";
    let none = HeaderMap::new();

    let links = FeedLinks::for_urls(&app.state, &none, u.user.id, [other])
        .await
        .unwrap();
    assert_eq!(links.link(other), other);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM feed_tokens".into()).await,
        0,
        "no token row for a user without own feeds"
    );

    let mut canonical = HeaderMap::new();
    canonical.insert(CANONICAL_FEEDS_HEADER, "1".parse().unwrap());
    let links = FeedLinks::for_urls(&app.state, &canonical, u.user.id, [own.as_str()])
        .await
        .unwrap();
    assert_eq!(links.link(&format!("{own}?token=old")), own);
    assert_eq!(
        count(&app, "SELECT COUNT(*) FROM feed_tokens".into()).await,
        0
    );

    let links = FeedLinks::for_urls(&app.state, &none, u.user.id, [other, own.as_str()])
        .await
        .unwrap();
    let token = feed_token(&app, &u).await;
    assert_eq!(links.link(&own), format!("{own}?token={token}"));
    assert_eq!(
        links.link(&format!("{own}?token=stale")),
        format!("{own}?token={token}")
    );
    assert_eq!(links.link(other), other);
}

// ---------------------------------------------------------------------------
// 13 and 14. Reconcile
// ---------------------------------------------------------------------------

fn field(key: &str, kind: FieldKind, required: bool, default: Option<Value>) -> ConfigField {
    ConfigField {
        key: key.to_string(),
        label: key.to_string(),
        kind,
        required,
        help: None,
        default,
        options: Vec::new(),
        multiline: false,
    }
}

fn select(key: &str, required: bool, default: Option<&str>, options: &[&str]) -> ConfigField {
    ConfigField {
        options: options
            .iter()
            .map(|o| SelectOption {
                value: o.to_string(),
                label: o.to_string(),
            })
            .collect(),
        ..field(key, FieldKind::Select, required, default.map(Value::from))
    }
}

fn object(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

/// Test 13: `reconcile`, pure.
#[test]
fn reconcile_follows_the_schema() {
    let v1 = vec![
        field("token", FieldKind::Secret, true, None),
        select("mode", false, Some("a"), &["a", "b"]),
    ];

    // Same schema, a valid config.
    let stored = object(json!({"token": "t", "mode": "b"}));
    assert_eq!(
        reconcile(&stored, &v1),
        Reconciled {
            config: stored.clone(),
            ..Reconciled::default()
        }
    );

    // A removed field.
    let r = reconcile(&object(json!({"token": "t", "old": 1})), &v1);
    assert_eq!(r.removed, vec!["old"]);
    assert_eq!(r.config, object(json!({"token": "t", "mode": "a"})));
    assert!(r.invalid.is_empty() && r.breaking.is_empty());

    // New fields: with a default it is set, optional without one stays unset,
    // required without one is breaking.
    let v2 = [
        v1.clone(),
        vec![
            select("region", false, Some("eu"), &["eu", "us"]),
            field("note", FieldKind::Text, false, None),
            field("channels", FieldKind::TextList, true, None),
        ],
    ]
    .concat();
    let r = reconcile(&object(json!({"token": "t"})), &v2);
    assert_eq!(
        r.config,
        object(json!({"token": "t", "mode": "a", "region": "eu"}))
    );
    assert_eq!(r.breaking, vec!["channels: needs a value"]);
    assert!(r.removed.is_empty() && r.invalid.is_empty());

    // Values that no longer fit: the kind changed (required, no default:
    // breaking), an option gone (optional with a default: the default;
    // without one: unset).
    let v3 = vec![
        field("token", FieldKind::Secret, true, None),
        select("mode", false, Some("a"), &["a"]),
        select("level", false, None, &["low"]),
    ];
    let r = reconcile(
        &object(json!({"token": 5, "mode": "b", "level": "high"})),
        &v3,
    );
    assert_eq!(r.invalid, vec!["token", "mode", "level"]);
    assert_eq!(r.breaking, vec!["token: needs a value"]);
    assert_eq!(r.config, object(json!({"mode": "a"})));
    assert!(r.removed.is_empty());

    // The effective config agrees: defaults fill in, invalid values do not
    // count, and the missing required keys are listed.
    let effective = effective_config(&object(json!({"token": 5, "mode": "b"})), &v3);
    assert_eq!(effective, object(json!({"mode": "a"})));
    assert_eq!(missing_required(&v3, &effective), vec!["token"]);
}

/// Test 14: an update that adds a required field disables an enabled row
/// and keeps the settings the new schema still declares.
#[tokio::test]
async fn an_update_with_a_new_required_field_disables_the_provider() {
    let app = TestApp::new().await;
    app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t", "title_suffix": "x"})).await;
    let channels = field("channels", FieldKind::TextList, true, None);

    let v2 = FakeProvider::default().with_schema(
        2,
        [FakeProvider::default_fields(), vec![channels.clone()]].concat(),
    );
    let entry = app.register(Arc::new(v2)).await;
    assert_eq!(entry.describe.config_version, 2);
    let row = provider_row(&app, "fake").await;
    assert!(!row.enabled);
    assert_eq!(row.disabled_reason.as_deref(), Some("config_changed"));
    assert_eq!(
        row.disabled_detail.as_deref(),
        Some("channels: needs a value")
    );
    assert_eq!(row.config_version, Some(2));
    let config: Value = serde_json::from_str(&row.config).unwrap();
    assert_eq!(
        config,
        json!({"token": "t", "fail": "none", "title_suffix": "x"})
    );

    // A row that is not enabled is left alone by the next update.
    let region = field("region", FieldKind::Text, true, None);
    let v3 = FakeProvider::default().with_schema(
        3,
        [FakeProvider::default_fields(), vec![channels, region]].concat(),
    );
    app.register(Arc::new(v3)).await;
    let row = provider_row(&app, "fake").await;
    assert!(!row.enabled);
    assert_eq!(
        row.disabled_detail.as_deref(),
        Some("channels: needs a value")
    );
    assert_eq!(row.config_version, Some(3));
}

// ---------------------------------------------------------------------------
// 15. Rebase and the startup guard
// ---------------------------------------------------------------------------

fn old_base() -> FeedBase {
    FeedBase::new("http://old.test").unwrap()
}

/// p1 and p2 of `fake` created under `http://old.test`, with a subscription
/// (and its change) and an episode action on p1. Returns p1 and p2.
async fn podcasts_under_the_old_base(app: &TestApp) -> (Podcast, Podcast) {
    let repo = app.repo();
    repo.ensure_provider("fake", Utc::now()).await.unwrap();
    let mut mapped = Vec::new();
    for id in ["p1", "p2"] {
        let p = podcast(app, &old_base().feed_url("fake", id)).await;
        repo.map_podcast("fake", id, p.id, false).await.unwrap();
        mapped.push(p);
    }
    let (p1, p2) = (mapped[0].clone(), mapped[1].clone());
    let u = app.create_user("u").await;
    let dev = device(app, u.user.id, "dev").await;
    let url = old_base().feed_url("fake", "p1");
    SubscriptionRepo::subscribe(&repo, u.user.id, dev, p1.id, &url)
        .await
        .unwrap();
    let (ep, _) = EpisodeRepo::get_or_create_for_url(&repo, p1.id, "https://media.test/p1/e1.mp3")
        .await
        .unwrap();
    EpisodeActionRepo::create(
        &repo,
        &EpisodeAction {
            id: Uuid::now_v7(),
            user_id: u.user.id,
            device_id: Some(dev),
            episode_id: ep.id,
            action: EpisodeActionType::Download,
            podcast_ref_url: Some(url),
            episode_ref_url: None,
            started: None,
            position: None,
            total: None,
            timestamp: Utc::now(),
            created_at: Utc::now(),
        },
    )
    .await
    .unwrap();
    (p1, p2)
}

/// Rows of `podcast_urls`, `subscriptions`, `subscription_changes` and
/// `episode_actions` whose URL starts with `base`.
async fn rows_under(app: &TestApp, base: &str) -> Vec<i64> {
    let mut v = Vec::new();
    for (table, column) in [
        ("podcast_urls", "url"),
        ("subscriptions", "ref_url"),
        ("subscription_changes", "ref_url"),
        ("episode_actions", "podcast_ref_url"),
    ] {
        v.push(
            count(
                app,
                format!("SELECT COUNT(*) FROM {table} WHERE {column} LIKE '{base}/%'"),
            )
            .await,
        );
    }
    v
}

fn config_with_base(app: &TestApp, base_url: &str) -> crate::config::AppConfig {
    let mut config = (*app.state.config).clone();
    config.base_url = base_url.to_string();
    config
}

/// Test 15: the dry run counts and rolls back, `--yes` moves the URLs, and a
/// run at the same base changes nothing.
#[tokio::test]
async fn rebase_moves_provider_feeds_to_the_new_base() {
    let app = TestApp::new().await;
    let config = config_with_base(&app, "http://rpodder.test");
    let new = FeedBase::new("http://rpodder.test").unwrap();
    assert!(startup_guard(&app.db, Some(&new)).await.is_ok());
    assert!(startup_guard(&app.db, None).await.is_ok());
    let nothing = rebase::run(&app.db, &config, true).await.unwrap();
    assert_eq!(
        nothing.old_base, None,
        "nothing to move on a fresh database"
    );

    let (p1, _) = podcasts_under_the_old_base(&app).await;
    assert!(startup_guard(&app.db, Some(&old_base())).await.is_ok());
    for base in [Some(new.clone()), None] {
        let e = startup_guard(&app.db, base.as_ref())
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("http://old.test"), "{e}");
        assert!(e.contains("rpodder providers rebase"), "{e}");
    }

    let counts = RebaseCounts {
        podcasts: 2,
        subscriptions: 1,
        subscription_changes: 1,
        episode_actions: 1,
        episode_urls: 0,
        episode_refs: 0,
    };
    let dry = rebase::run(&app.db, &config, false).await.unwrap();
    assert_eq!(
        dry,
        RebaseReport {
            old_base: Some("http://old.test".to_string()),
            new_base: "http://rpodder.test".to_string(),
            applied: false,
            counts: counts.clone(),
        }
    );
    assert_eq!(rows_under(&app, "http://old.test").await, vec![2, 1, 1, 1]);
    assert_eq!(rows_under(&app, "http://rpodder.test").await, vec![0; 4]);

    let applied = rebase::run(&app.db, &config, true).await.unwrap();
    assert_eq!(
        applied,
        RebaseReport {
            applied: true,
            ..dry
        }
    );
    assert_eq!(rows_under(&app, "http://old.test").await, vec![0; 4]);
    assert_eq!(
        rows_under(&app, "http://rpodder.test").await,
        vec![2, 1, 1, 1]
    );
    let urls = app.repo().provider_podcast_urls().await.unwrap();
    assert!(check_feed_base(Some(&new), Some(urls[0].3.as_str())).is_ok());
    assert!(startup_guard(&app.db, Some(&new)).await.is_ok());

    enable(&app, json!({"token": "t"})).await;
    let reader = app.create_user("reader").await;
    let token = feed_token(&app, &reader).await;
    assert_eq!(feed(&app, "p1", &token).await.0, StatusCode::OK);
    assert_eq!(
        PodcastRepo::find_by_url(&app.repo(), &new.feed_url("fake", "p1"))
            .await
            .unwrap()
            .map(|p| p.id),
        Some(p1.id)
    );

    let again = rebase::run(&app.db, &config, true).await.unwrap();
    assert_eq!(
        again,
        RebaseReport {
            old_base: Some("http://rpodder.test".to_string()),
            new_base: "http://rpodder.test".to_string(),
            applied: false,
            counts: RebaseCounts::default(),
        }
    );

    // A mapping under a third base: refused, naming it, nothing changed.
    let stray = podcast(
        &app,
        &FeedBase::new("http://stray.test")
            .unwrap()
            .feed_url("fake", "p3"),
    )
    .await;
    app.repo()
        .map_podcast("fake", "p3", stray.id, false)
        .await
        .unwrap();
    let e = rebase::run(&app.db, &config_with_base(&app, "http://next.test"), true)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains(&stray.id.to_string()), "{e}");
    assert_eq!(
        rows_under(&app, "http://rpodder.test").await,
        vec![2, 1, 1, 1]
    );
    assert_eq!(
        rows_under(&app, "http://stray.test").await,
        vec![1, 0, 0, 0]
    );
}

/// Test 15: a podcast that already has a new URL stops the run.
#[tokio::test]
async fn rebase_refuses_a_url_another_podcast_has() {
    let app = TestApp::new().await;
    let (_, p2) = podcasts_under_the_old_base(&app).await;
    let squatter = podcast(&app, "http://rpodder.test/feeds/fake/p2.xml").await;
    let config = config_with_base(&app, "http://rpodder.test");

    for apply in [false, true] {
        let e = rebase::run(&app.db, &config, apply)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains(&p2.id.to_string()), "{e}");
        assert!(e.contains(&squatter.id.to_string()), "{e}");
    }
    assert_eq!(rows_under(&app, "http://old.test").await, vec![2, 1, 1, 1]);
}

/// Test 15: an empty base URL is refused before anything is read.
#[tokio::test]
async fn rebase_needs_a_base_url() {
    let app = TestApp::new().await;
    podcasts_under_the_old_base(&app).await;
    let e = rebase::run(&app.db, &config_with_base(&app, ""), true)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(e, "RPODDER_BASE_URL is empty or invalid");
    assert_eq!(rows_under(&app, "http://old.test").await, vec![2, 1, 1, 1]);
}

/// The plugins entry on Status (docs/specs/status-plugins.md): its state,
/// reason and requirement `met` values, from the snapshot.
async fn plugins_lamp(app: &TestApp) -> (crate::features::State, String, Vec<Option<bool>>) {
    let snap = crate::features::snapshot(&app.state, Utc::now()).await;
    let f = snap
        .features
        .into_iter()
        .find(|f| f.id == crate::features::FeatureId::Plugins)
        .unwrap();
    let met = f.requirements.iter().map(|r| r.met).collect();
    (f.state, f.reason, met)
}

/// P11: an external plugin whose process is down turns the lamp to
/// attention.
#[tokio::test]
async fn plugins_lamp_sees_a_process_down() {
    use crate::features::State;
    let tmp = TempDir::new();
    let (app, dir) = app_with_providers_dir(&tmp).await;
    plugin_copy(&dir, "fake-provider", 0o755, &[]);
    app.state.providers.load_dir(&app.state.db).await;
    assert!(app.state.providers.dir_usable());
    settings_of(
        &app,
        "fake-sh",
        true,
        ProviderAccess::All,
        Vec::new(),
        json!({"token": "t"}),
    )
    .await;
    let (state, reason, _) = plugins_lamp(&app).await;
    assert_eq!((state, reason.as_str()), (State::On, "Enabled: Fake (sh)"));

    let entry = app.state.providers.entry("fake-sh").await.unwrap();
    match &entry.origin {
        Origin::External { process, .. } => process.shutdown().await,
        Origin::BuiltIn => panic!("expected an external entry"),
    }
    let (state, reason, _) = plugins_lamp(&app).await;
    assert_eq!(
        (state, reason.as_str()),
        (State::Attention, "Fake (sh): process down")
    );

    app.state.providers.unregister("fake-sh").await;
}

/// P12: a providers directory that cannot be created is an unmet "writable
/// directory" on Status.
#[tokio::test]
async fn providers_dir_that_is_a_file_is_not_usable() {
    let tmp = TempDir::new();
    let path = tmp.0.join("providers");
    std::fs::write(&path, "not a directory").unwrap();
    let app = TestApp::with_config(json!({"providers_dir": path.display().to_string()})).await;
    app.state.providers.load_dir(&app.state.db).await;
    assert!(!app.state.providers.dir_usable());
    let (_, _, met) = plugins_lamp(&app).await;
    assert_eq!(met, vec![Some(true), Some(false), None]);
}

/// P13: a read-only providers directory is not usable. Skipped when the
/// tests run as root, where the mode does not stop a write.
#[tokio::test]
async fn read_only_providers_dir_is_not_usable() {
    let tmp = TempDir::new();
    let (app, dir) = app_with_providers_dir(&tmp).await;
    let mode = |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    if crate::providers::dir_is_usable(&dir) {
        mode(0o755);
        eprintln!("skipped: the directory is still writable (running as root)");
        return;
    }
    app.state.providers.load_dir(&app.state.db).await;
    let usable = app.state.providers.dir_usable();
    mode(0o755);
    assert!(!usable);
}
