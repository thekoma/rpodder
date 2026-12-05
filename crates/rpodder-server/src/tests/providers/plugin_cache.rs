//! The episode cache downloading through a plugin, and the prefetch
//! (docs/specs/provider-media.md, "Verification criteria → Cache tests" and
//! "Prefetch tests").

use tokio::sync::Semaphore;

use rpodder_core::repo::EpisodeCacheRepo;
use rpodder_core::types::{CacheMatch, CacheState};
use rpodder_provider_sdk::CONTRACT_MAJOR;

use super::call_sites::upload;
use super::media::{
    AUDIO, cache_entry, disk_config, entry_when, media_episode, media_fake, plugin_app,
    preparing_row, ready_entry, synced_media,
};
use super::*;
use crate::cache::{Claim, EpisodeCache};
use crate::providers::media::PluginMediaHandle;

const MIB: usize = 1024 * 1024;

fn today() -> chrono::NaiveDate {
    Utc::now().date_naive()
}

async fn usage_today(app: &TestApp) -> i64 {
    AnalysisRepo::usage_for(&app.repo(), today()).await.unwrap()
}

async fn failed_entry(app: &TestApp, episode: Uuid) -> rpodder_core::types::CacheEntry {
    entry_when(app, episode, |e| e.state == CacheState::Failed).await
}

/// p9, resolved through the route: its one episode has no public URL.
async fn resolve_p9(app: &TestApp, user: &TestUser) -> Episode {
    let (status, body) = app
        .post_json(
            &user.cookie,
            "/api/2/me/providers/resolve",
            json!({"url": "https://fake.test/p9"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    media_episode(app, "p9", "p9-e1").await
}

async fn claim(app: &TestApp, user: Option<Uuid>, episode: &Episode) -> Claim {
    let primary = EpisodeRepo::primary_urls(&app.repo(), &[episode.id])
        .await
        .unwrap()
        .remove(&episode.id)
        .expect("a primary URL");
    app.cache()
        .claim(user, episode.id, &primary, 2)
        .await
        .unwrap()
}

// ---------------------------------------------------------------------------
// Downloads through the plugin
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_plugin_download_is_ready_and_unmatched_without_a_decode() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let e3 = media_episode(app, "p2", "e3").await;

    assert!(matches!(
        claim(app, Some(u.user.id), &e3).await,
        Claim::Preparing(_)
    ));
    let ready = ready_entry(app, e3.id).await;
    let settled = entry_when(app, e3.id, |e| e.match_kind != CacheMatch::Pending).await;
    assert_eq!(settled.match_kind, CacheMatch::Unmatched);
    assert_eq!(app.cache().match_decodes(), 0);
    assert_eq!(ready.content_length, Some(AUDIO.len() as i64));
    let path = app.cache().store().local_path(&ready.storage_key).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), AUDIO);
    // A listener's download is not counted in the daily cap.
    assert_eq!(usage_today(app).await, 0);
    let dir = mx.dir.as_ref().unwrap();
    assert!(dir.files("tmp").is_empty(), "{:?}", dir.files("tmp"));
}

#[tokio::test]
async fn a_file_the_plugin_refuses_as_too_large_fails_too_large() {
    let big = vec![0u8; 2 * MIB];
    let fake = FakeProvider::default().with_file_media(&big);
    let mx = plugin_app(
        fake,
        None,
        json!({"analysis_max_episode_mb": 1, "cache_prefetch_episodes": 0}),
    )
    .await;
    let app = &mx.app;
    sync_now(app, &mx.entry, false).await.unwrap();
    let u = app.create_user("u").await;
    let e3 = media_episode(app, "p2", "e3").await;

    claim(app, Some(u.user.id), &e3).await;
    let failed = failed_entry(app, e3.id).await;
    assert_eq!(failed.error.as_deref(), Some("too_large"));
    assert_eq!(mx.fake.media_calls(), 1);
    let dir = mx.dir.as_ref().unwrap();
    assert!(dir.files("tmp").is_empty(), "{:?}", dir.files("tmp"));
}

/// The fake, whose `media` writes 2 MiB whatever `max_bytes` says.
struct Oversize(FakeProvider);

#[async_trait::async_trait]
impl Provider for Oversize {
    fn describe(&self) -> Describe {
        self.0.describe()
    }

    async fn check(&self, config: &Config) -> Result<(), ProviderError> {
        self.0.check(config).await
    }

    async fn podcasts(&self, config: &Config) -> Result<Vec<ProviderPodcast>, ProviderError> {
        self.0.podcasts(config).await
    }

    async fn episodes(
        &self,
        config: &Config,
        podcast: &str,
        since: Option<DateTime<Utc>>,
    ) -> Result<Vec<ProviderEpisode>, ProviderError> {
        self.0.episodes(config, podcast, since).await
    }

    async fn media(
        &self,
        _config: &Config,
        request: &MediaRequest,
    ) -> Result<Media, ProviderError> {
        let size = 2 * MIB;
        std::fs::write(&request.dest, vec![0u8; size]).unwrap();
        Ok(Media::File {
            mime: "audio/mpeg".into(),
            size: size as u64,
        })
    }
}

#[tokio::test]
async fn a_plugin_writing_past_the_limit_fails_too_large() {
    let dir = TempDir::new();
    let oversize = Arc::new(Oversize(media_fake()));
    let config = disk_config(
        &dir,
        json!({"analysis_max_episode_mb": 1, "cache_prefetch_episodes": 0}),
    );
    let app = TestApp::with_builtins(config, vec![oversize.clone()]).await;
    let entry = app.register(oversize).await;
    enable(&app, json!({"token": "t"})).await;
    sync_now(&app, &entry, false).await.unwrap();
    let u = app.create_user("u").await;
    let e3 = media_episode(&app, "p2", "e3").await;

    claim(&app, Some(u.user.id), &e3).await;
    let failed = failed_entry(&app, e3.id).await;
    assert_eq!(failed.error.as_deref(), Some("too_large"));
    assert!(dir.files("tmp").is_empty(), "{:?}", dir.files("tmp"));
}

#[tokio::test]
async fn refused_cookies_fail_the_download_and_stop_the_plugin() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let e3 = media_episode(app, "p2", "e3").await;
    let p9e1 = resolve_p9(app, &u).await;
    enable(app, json!({"token": "t", "fail": "auth"})).await;
    let before = Utc::now();

    claim(app, Some(u.user.id), &e3).await;
    let failed = failed_entry(app, e3.id).await;
    assert_eq!(failed.error.as_deref(), Some("download"));
    assert!(failed.last_used_at >= before, "the failure time");
    assert_eq!(
        provider_row(app, "fake").await.health.as_deref(),
        Some("auth")
    );
    assert_eq!(mx.fake.media_calls(), 1);

    // Another episode fails without asking the plugin.
    claim(app, Some(u.user.id), &p9e1).await;
    let failed = failed_entry(app, p9e1.id).await;
    assert_eq!(failed.error.as_deref(), Some("download"));
    assert_eq!(mx.fake.media_calls(), 1);

    // The sync cycle skips it too, until the admin saves new settings.
    let episodes_calls = mx.fake.episodes_calls();
    sync::run_cycle(&app.state).await;
    assert_eq!(mx.fake.episodes_calls(), episodes_calls);
}

#[tokio::test]
async fn only_a_prefetch_download_counts_toward_the_daily_cap() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let e3 = media_episode(app, "p2", "e3").await;
    let p9e1 = resolve_p9(app, &u).await;

    claim(app, Some(u.user.id), &e3).await;
    ready_entry(app, e3.id).await;
    assert_eq!(usage_today(app).await, 0);

    claim(app, None, &p9e1).await;
    let ready = ready_entry(app, p9e1.id).await;
    assert_eq!(ready.requested_by, None);
    assert_eq!(usage_today(app).await, AUDIO.len() as i64);
}

#[tokio::test]
async fn a_plugin_download_left_preparing_resumes_at_startup() {
    let mx = synced_media().await;
    let app = &mx.app;
    let u = app.create_user("u").await;
    let e3 = media_episode(app, "p2", "e3").await;
    // A row the previous run left preparing; nothing enqueued it here.
    let row = preparing_row(app, Some(u.user.id), e3.id).await;

    let handle = PluginMediaHandle::new(app.state.providers.clone(), app.db.clone());
    let (restarted, _) = EpisodeCache::from_config(
        &app.state.config,
        app.db.clone(),
        app.state.settings.clone(),
        Some(handle),
    )
    .await;
    assert!(restarted.is_some());
    let ready = ready_entry(app, e3.id).await;
    assert_eq!(ready.id, row.id);
    assert_eq!(mx.fake.media_calls(), 1);
}

// ---------------------------------------------------------------------------
// Prefetch
// ---------------------------------------------------------------------------

/// A media plugin for the prefetch tests: podcasts `a` and `b`, three
/// episodes each without a public URL (`<podcast>-e3` the newest). `media`
/// logs `<id>/<episode>`, waits for a permit of the shared gate, then
/// writes AUDIO.
struct Gated {
    id: &'static str,
    gate: Arc<Semaphore>,
    log: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Provider for Gated {
    fn describe(&self) -> Describe {
        Describe {
            id: self.id.to_owned(),
            name: self.id.to_uppercase(),
            version: "1.0.0".to_owned(),
            contract: CONTRACT_MAJOR,
            config_version: 1,
            media: true,
            ..Describe::default()
        }
    }

    async fn check(&self, _config: &Config) -> Result<(), ProviderError> {
        Ok(())
    }

    async fn podcasts(&self, _config: &Config) -> Result<Vec<ProviderPodcast>, ProviderError> {
        Ok(["a", "b"]
            .into_iter()
            .map(|id| ProviderPodcast {
                id: id.to_owned(),
                title: format!("{} {id}", self.id),
                description: String::new(),
                author: None,
                image: None,
                link: None,
                language: None,
            })
            .collect())
    }

    async fn episodes(
        &self,
        _config: &Config,
        podcast: &str,
        _since: Option<DateTime<Utc>>,
    ) -> Result<Vec<ProviderEpisode>, ProviderError> {
        Ok((1..=3u32)
            .rev()
            .map(|n| ProviderEpisode {
                id: format!("{podcast}-e{n}"),
                title: format!("{podcast} {n}"),
                description: String::new(),
                guid: None,
                link: None,
                released: Some(at(n)),
                duration: None,
                filesize: None,
                mimetype: Some("audio/mpeg".to_owned()),
                media: None,
            })
            .collect())
    }

    async fn media(
        &self,
        _config: &Config,
        request: &MediaRequest,
    ) -> Result<Media, ProviderError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("{}/{}", self.id, request.episode));
        self.gate.acquire().await.unwrap().forget();
        std::fs::write(&request.dest, AUDIO).unwrap();
        Ok(Media::File {
            mime: "audio/mpeg".into(),
            size: AUDIO.len() as u64,
        })
    }
}

struct Px {
    app: TestApp,
    gate: Arc<Semaphore>,
    log: Arc<Mutex<Vec<String>>>,
    _dir: TempDir,
}

impl Px {
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// The episode `<podcast>-e<n>` of provider `id`.
    async fn ep(&self, id: &str, podcast: &str, n: u32) -> Uuid {
        let p = PodcastRepo::find_by_url(&self.app.repo(), &base().feed_url(id, podcast))
            .await
            .unwrap()
            .expect("stored");
        let url = base().media_url(id, podcast, &format!("{podcast}-e{n}"));
        EpisodeRepo::find_by_url(&self.app.repo(), p.id, &url)
            .await
            .unwrap()
            .expect("stored under its own media URL")
            .id
    }

    async fn prefetch(&self) -> Option<Uuid> {
        self.app.cache().prefetch_one().await
    }

    /// `user` follows `<id>/<podcast>`.
    async fn follow(&self, user: &TestUser, id: &str, podcast: &str) {
        upload(
            &self.app,
            user,
            "dev",
            &[&base().feed_url(id, podcast)],
            &[],
            &[],
        )
        .await;
    }

    /// Polls until the gate's log holds `n` calls.
    async fn calls(&self, n: usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while self.log().len() < n {
            assert!(
                std::time::Instant::now() < deadline,
                "{} calls, expected {n}: {:?}",
                self.log().len(),
                self.log()
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

/// `ids` registered, enabled for everyone and synced before anyone follows
/// them (so no sync wakes the prefetch). The disk check for free space is
/// off: the test machine's disk is not under test.
async fn prefetch_app(ids: &[&'static str], extra: Value) -> Px {
    let dir = TempDir::new();
    let gate = Arc::new(Semaphore::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let gated: Vec<Arc<Gated>> = ids
        .iter()
        .map(|id| {
            Arc::new(Gated {
                id,
                gate: gate.clone(),
                log: log.clone(),
            })
        })
        .collect();
    let mut config = json!({"cache_low_space_gb": 0});
    if let (Some(c), Value::Object(extra)) = (config.as_object_mut(), extra) {
        c.extend(extra);
    }
    let builtins = gated
        .iter()
        .map(|g| g.clone() as Arc<dyn Provider>)
        .collect();
    let app = TestApp::with_builtins(disk_config(&dir, config), builtins).await;
    for g in &gated {
        let entry = app.register(g.clone()).await;
        settings_of(&app, g.id, true, ProviderAccess::All, Vec::new(), json!({})).await;
        sync_now(&app, &entry, false).await.expect("sync");
    }
    Px {
        app,
        gate,
        log,
        _dir: dir,
    }
}

async fn set_health(app: &TestApp, id: &str, health: &str) {
    sqlx::query("UPDATE providers SET health = ? WHERE id = ?")
        .bind(health)
        .bind(id)
        .execute(&app.repo().pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn prefetch_takes_only_followed_podcasts_of_running_providers() {
    let px = prefetch_app(&["fa"], json!({})).await;
    let u = px.app.create_user("u").await;

    assert_eq!(px.prefetch().await, None, "nobody follows anything");
    px.follow(&u, "fa", "a").await;
    for paused in ["auth", "blocked", "limited"] {
        set_health(&px.app, "fa", paused).await;
        assert_eq!(px.prefetch().await, None, "{paused}");
    }
    set_health(&px.app, "fa", "ok").await;
    let newest = px.ep("fa", "a", 3).await;
    assert_eq!(px.prefetch().await, Some(newest));
    let entry = cache_entry(&px.app, newest).await.unwrap();
    assert_eq!(entry.requested_by, None);
    px.calls(1).await;
    assert_eq!(px.log(), ["fa/a-e3"]);
    // b is not followed: none of its episodes is claimed.
    for n in 1..=3 {
        assert!(
            cache_entry(&px.app, px.ep("fa", "b", n).await)
                .await
                .is_none()
        );
    }
    px.gate.add_permits(10);
}

#[tokio::test]
async fn prefetch_goes_by_rank_one_at_a_time_across_providers() {
    let px = prefetch_app(&["fa", "fb"], json!({"cache_prefetch_episodes": 2})).await;
    let (u, v) = (px.app.create_user("u").await, px.app.create_user("v").await);
    px.follow(&u, "fa", "a").await;
    px.follow(&v, "fa", "a").await;
    px.follow(&u, "fb", "b").await;

    // The first pass claims one; while it downloads, a pass claims nothing.
    assert_eq!(px.prefetch().await, Some(px.ep("fa", "a", 3).await));
    px.calls(1).await;
    assert_eq!(px.prefetch().await, None, "one at a time");

    // Each download that ends wakes the next pass.
    for n in 2..=4 {
        px.gate.add_permits(1);
        px.calls(n).await;
    }
    px.gate.add_permits(1);
    let last = px.ep("fb", "b", 2).await;
    ready_entry(&px.app, last).await;
    // Followed podcasts with more subscribers first; every podcast's
    // newest, then every podcast's second newest; two per podcast.
    assert_eq!(px.log(), ["fa/a-e3", "fb/b-e3", "fa/a-e2", "fb/b-e2"]);
    assert_eq!(px.prefetch().await, None, "two per podcast");
    for (id, podcast) in [("fa", "a"), ("fb", "b")] {
        assert!(
            cache_entry(&px.app, px.ep(id, podcast, 1).await)
                .await
                .is_none()
        );
    }
}

#[tokio::test]
async fn prefetch_waits_for_a_listener_download() {
    let px = prefetch_app(&["fa"], json!({})).await;
    let u = px.app.create_user("u").await;
    px.follow(&u, "fa", "a").await;
    let listened = px.ep("fa", "b", 1).await;
    let primary = base().media_url("fa", "b", "b-e1");

    let claimed = px
        .app
        .cache()
        .claim(Some(u.user.id), listened, &primary, 2)
        .await
        .unwrap();
    assert!(matches!(claimed, Claim::Preparing(_)));
    px.calls(1).await;
    assert_eq!(px.prefetch().await, None, "a listener's download runs");

    // Once it ends, the prefetch goes on by itself.
    px.gate.add_permits(1);
    let newest = px.ep("fa", "a", 3).await;
    let entry = entry_when(&px.app, newest, |_| true).await;
    assert_eq!(entry.requested_by, None);
    px.gate.add_permits(10);
}

#[tokio::test]
async fn prefetch_skips_failed_entries() {
    let px = prefetch_app(&["fa"], json!({})).await;
    let u = px.app.create_user("u").await;
    px.follow(&u, "fa", "a").await;
    let (e3, e2, e1) = (
        px.ep("fa", "a", 3).await,
        px.ep("fa", "a", 2).await,
        px.ep("fa", "a", 1).await,
    );
    // A failed prefetch, and a listener's failed download.
    for (episode, by) in [(e3, None), (e2, Some(u.user.id))] {
        let row = preparing_row(&px.app, by, episode).await;
        px.app
            .repo()
            .entry_failed(row.id, &row.storage_key, "download", Utc::now())
            .await
            .unwrap();
    }

    assert_eq!(px.prefetch().await, Some(e1));
    px.gate.add_permits(10);
}

#[tokio::test]
async fn prefetch_claims_nothing_at_the_daily_cap() {
    let px = prefetch_app(&["fa"], json!({"analysis_daily_mb": 1})).await;
    let u = px.app.create_user("u").await;
    px.follow(&u, "fa", "a").await;
    px.app.repo().add_usage(today(), MIB as i64).await.unwrap();

    assert_eq!(px.prefetch().await, None);
    assert!(px.log().is_empty());
}

#[tokio::test]
async fn prefetch_claims_nothing_without_room_for_a_full_episode() {
    let px = prefetch_app(
        &["fa"],
        json!({"cache_max_gb": 1, "analysis_max_episode_mb": 2048}),
    )
    .await;
    let u = px.app.create_user("u").await;
    px.follow(&u, "fa", "a").await;

    assert_eq!(px.prefetch().await, None);
    assert!(px.log().is_empty());
}

#[tokio::test]
async fn prefetch_set_to_zero_claims_nothing() {
    let px = prefetch_app(&["fa"], json!({"cache_prefetch_episodes": 0})).await;
    let u = px.app.create_user("u").await;
    px.follow(&u, "fa", "a").await;

    assert_eq!(px.prefetch().await, None);
    assert!(px.log().is_empty());
}

#[tokio::test]
async fn prefetch_claims_nothing_with_the_cache_switched_off() {
    let px = prefetch_app(&["fa"], json!({})).await;
    let u = px.app.create_user("u").await;
    px.app
        .state
        .settings
        .update(
            &px.app.db,
            &json!({"cache": {"enabled": 0}}),
            u.user.id,
            Utc::now(),
        )
        .await
        .unwrap();
    px.follow(&u, "fa", "a").await;

    assert_eq!(px.prefetch().await, None);
    assert!(px.log().is_empty());
    // No claim, so no `failed: off` row to hold the episode back later.
    let episode = px.ep("fa", "a", 1).await;
    let entry = EpisodeCacheRepo::entry_for_episode(&px.app.repo(), episode)
        .await
        .unwrap();
    assert!(entry.is_none(), "{entry:?}");
}
