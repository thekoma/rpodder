//! Repo tests for provider plugins (docs/specs/provider-plugins.md,
//! "Verification criteria → rpodder-db"). Each test runs on SQLite and, when
//! `RPODDER_TEST_PG_URL` is set, on PostgreSQL (see `common/mod.rs`).

#[macro_use]
mod common;

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use uuid::Uuid;

use rpodder_core::own_feeds::FeedBase;
use rpodder_core::repo::{
    AnalysisRepo, DeviceRepo, EpisodeActionRepo, EpisodeRepo, ListeningRepo, PodcastRepo,
    ProviderRepo, SubscriptionRepo, UserRepo,
};
use rpodder_core::types::*;
use rpodder_db::postgres::PgRepo;
use rpodder_db::sqlite::SqliteRepo;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// Backend-specific SQL for setups and reads the repo traits do not cover.
/// The SQL is built from test-controlled values only.
trait Raw {
    async fn exec(&self, sql: String);
    async fn count(&self, sql: String) -> i64;
}

impl Raw for SqliteRepo {
    async fn exec(&self, sql: String) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn count(&self, sql: String) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

impl Raw for PgRepo {
    async fn exec(&self, sql: String) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn count(&self, sql: String) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

trait Repo:
    ProviderRepo
    + PodcastRepo
    + EpisodeRepo
    + UserRepo
    + DeviceRepo
    + SubscriptionRepo
    + EpisodeActionRepo
    + AnalysisRepo
    + ListeningRepo
    + Raw
{
}

impl<T> Repo for T where
    T: ProviderRepo
        + PodcastRepo
        + EpisodeRepo
        + UserRepo
        + DeviceRepo
        + SubscriptionRepo
        + EpisodeActionRepo
        + AnalysisRepo
        + ListeningRepo
        + Raw
{
}

both!(
    provider_rows_and_settings,
    user_can_access_rules,
    map_podcast_and_mappings,
    feed_tokens,
    accessible_providers_need_podcasts,
    adopt_episode_moves_analysis_rows,
    provider_podcast_urls_primary_url,
    rebase_feed_urls_rules,
    find_by_ids_known_only,
    toplist_and_search_leave_out_provider_podcasts,
);

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap()
}

fn mins(m: i64) -> Duration {
    Duration::minutes(m)
}

async fn user<R: Repo>(r: &R) -> Uuid {
    let name = format!("u{}", Uuid::now_v7().simple());
    UserRepo::create(r, &name, "hash", None).await.unwrap().id
}

async fn device<R: Repo>(r: &R, user: Uuid) -> Uuid {
    DeviceRepo::upsert(
        r,
        &Device {
            id: Uuid::now_v7(),
            user_id: user,
            device_id: "phone".to_string(),
            caption: String::new(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: t0(),
            updated_at: t0(),
        },
    )
    .await
    .unwrap()
    .id
}

/// A podcast at `url` with the given title, language and subscriber count.
async fn podcast_at<R: Repo>(
    r: &R,
    url: &str,
    title: &str,
    language: Option<&str>,
    subscribers: i64,
) -> Podcast {
    let (mut p, created) = PodcastRepo::get_or_create_for_url(r, url).await.unwrap();
    assert!(created);
    p.title = title.to_string();
    p.language = language.map(str::to_string);
    PodcastRepo::update(r, &p).await.unwrap();
    r.exec(format!(
        "UPDATE podcasts SET subscribers = {subscribers} WHERE id = '{}'",
        p.id
    ))
    .await;
    PodcastRepo::find_by_id(r, p.id).await.unwrap().unwrap()
}

async fn podcast<R: Repo>(r: &R, subscribers: i64) -> Podcast {
    let url = format!("https://feeds.example.com/{}.xml", Uuid::now_v7());
    podcast_at(r, &url, "Some podcast", None, subscribers).await
}

async fn episode<R: Repo>(r: &R, podcast: Uuid) -> Episode {
    let url = format!("https://media.example.com/{}.mp3", Uuid::now_v7());
    let (mut ep, created) = EpisodeRepo::get_or_create_for_url(r, podcast, &url)
        .await
        .unwrap();
    assert!(created);
    ep.title = format!("Episode {}", ep.id);
    ep.mimetype = Some("audio/mpeg".to_string());
    EpisodeRepo::update(r, &ep).await.unwrap();
    ep
}

fn settings(enabled: bool, access: ProviderAccess, users: Vec<Uuid>) -> ProviderSettings {
    ProviderSettings {
        enabled,
        access,
        config: r#"{"token":"t"}"#.to_string(),
        users,
    }
}

async fn row<R: Repo>(r: &R, id: &str) -> ProviderRow {
    r.get_provider(id).await.unwrap().expect("provider row")
}

/// A provider that every active user may read.
async fn open_provider<R: Repo>(r: &R, id: &str) {
    r.ensure_provider(id, t0()).await.unwrap();
    r.update_provider_settings(
        id,
        &settings(true, ProviderAccess::All, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
}

fn sorted<T: Ord>(mut v: Vec<T>) -> Vec<T> {
    v.sort();
    v
}

// ---------------------------------------------------------------------------
// 1. Rows, settings, reconcile, health and sync results
// ---------------------------------------------------------------------------

async fn provider_rows_and_settings<R: Repo>(r: &R) {
    let first = r.ensure_provider("fake", t0()).await.unwrap();
    assert_eq!(first.id, "fake");
    assert!(!first.enabled);
    assert_eq!(first.access, ProviderAccess::All);
    assert_eq!(first.config, "{}");
    assert_eq!(first.settings_rev, 0);
    assert_eq!(first.plugin_version, None);
    assert_eq!(first.created_at, t0());
    // Idempotent: a second call changes nothing.
    assert_eq!(
        r.ensure_provider("fake", t0() + mins(5)).await.unwrap(),
        first
    );
    assert_eq!(r.get_provider("nope").await.unwrap(), None);

    // The user list is replaced, and each update adds 1 to settings_rev.
    let (u1, u2) = (user(r).await, user(r).await);
    r.update_provider_settings(
        "fake",
        &settings(false, ProviderAccess::Users, vec![u1, u2]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        r.provider_users("fake").await.unwrap(),
        sorted(vec![u1, u2])
    );
    let after = row(r, "fake").await;
    assert_eq!(after.access, ProviderAccess::Users);
    assert_eq!(after.config, r#"{"token":"t"}"#);
    assert_eq!(after.settings_rev, 1);
    r.update_provider_settings(
        "fake",
        &settings(false, ProviderAccess::Users, vec![u2]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(r.provider_users("fake").await.unwrap(), vec![u2]);
    assert_eq!(row(r, "fake").await.settings_rev, 2);

    // reconcile_provider with a detail disables the row; without one it
    // keeps the state.
    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::All, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
    r.reconcile_provider("fake", r#"{"token":"x"}"#, "1.2.0", 2, None, t0())
        .await
        .unwrap();
    let kept = row(r, "fake").await;
    assert!(kept.enabled);
    assert_eq!(kept.disabled_reason, None);
    assert_eq!(kept.plugin_version.as_deref(), Some("1.2.0"));
    assert_eq!(kept.config_version, Some(2));
    assert_eq!(kept.config, r#"{"token":"x"}"#);
    r.reconcile_provider(
        "fake",
        r#"{"token":"x"}"#,
        "1.3.0",
        3,
        Some("new required field: channels"),
        t0(),
    )
    .await
    .unwrap();
    let disabled = row(r, "fake").await;
    assert!(!disabled.enabled);
    assert_eq!(disabled.disabled_reason.as_deref(), Some("config_changed"));
    assert_eq!(
        disabled.disabled_detail.as_deref(),
        Some("new required field: channels")
    );
    assert_eq!(disabled.config_version, Some(3));

    // Saving clears disabled_* even when the row stays disabled: the admin
    // has seen the notice (docs/specs/status-plugins.md, scope item 6).
    r.update_provider_settings(
        "fake",
        &settings(false, ProviderAccess::All, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
    let saved_off = row(r, "fake").await;
    assert!(!saved_off.enabled);
    assert_eq!(saved_off.disabled_reason, None);
    assert_eq!(saved_off.disabled_detail, None);
    r.reconcile_provider(
        "fake",
        r#"{"token":"x"}"#,
        "1.3.0",
        3,
        Some("new required field: channels"),
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        row(r, "fake").await.disabled_reason.as_deref(),
        Some("config_changed"),
        "the notice is back for the enabling case below"
    );

    // Enabling clears disabled_*; an auth health is cleared only with
    // clear_auth, and only when the result is enabled.
    r.set_health("fake", "auth", Some("rejected"), t0(), None)
        .await
        .unwrap();
    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::All, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
    let enabled = row(r, "fake").await;
    assert!(enabled.enabled);
    assert_eq!(enabled.disabled_reason, None);
    assert_eq!(enabled.disabled_detail, None);
    assert_eq!(
        enabled.health.as_deref(),
        Some("auth"),
        "kept without clear_auth"
    );
    r.update_provider_settings(
        "fake",
        &settings(false, ProviderAccess::All, vec![]),
        true,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(
        row(r, "fake").await.health.as_deref(),
        Some("auth"),
        "kept while disabled"
    );
    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::All, vec![]),
        true,
        t0(),
    )
    .await
    .unwrap();
    let cleared = row(r, "fake").await;
    assert_eq!(cleared.health, None);
    assert_eq!(cleared.health_message, None);
    // Another health is never cleared by a settings change.
    r.set_health("fake", "limited", None, t0(), None)
        .await
        .unwrap();
    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::All, vec![]),
        true,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(row(r, "fake").await.health.as_deref(), Some("limited"));

    // set_sync_result stores the report, and None writes NULL.
    r.set_sync_result("fake", t0(), Some("p1: boom"), Some(r#"{"podcasts":2}"#))
        .await
        .unwrap();
    let synced = row(r, "fake").await;
    assert_eq!(synced.last_sync_at, Some(t0()));
    assert_eq!(synced.last_sync_error.as_deref(), Some("p1: boom"));
    assert_eq!(
        synced.last_sync_report.as_deref(),
        Some(r#"{"podcasts":2}"#)
    );
    r.set_sync_result("fake", t0() + mins(1), None, None)
        .await
        .unwrap();
    let synced = row(r, "fake").await;
    assert_eq!(synced.last_sync_at, Some(t0() + mins(1)));
    assert_eq!(synced.last_sync_error, None);
    assert_eq!(synced.last_sync_report, None);

    // set_health with the rev read before a settings change writes nothing.
    let before = row(r, "fake").await.settings_rev;
    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::All, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(row(r, "fake").await.settings_rev, before + 1);
    r.set_health("fake", "auth", Some("x"), t0(), Some(before))
        .await
        .unwrap();
    assert_eq!(row(r, "fake").await.health.as_deref(), Some("limited"));
    r.set_health(
        "fake",
        "crashed",
        Some("y"),
        t0() + mins(2),
        Some(before + 1),
    )
    .await
    .unwrap();
    let current = row(r, "fake").await;
    assert_eq!(current.health.as_deref(), Some("crashed"));
    assert_eq!(current.health_message.as_deref(), Some("y"));
    assert_eq!(current.health_checked_at, Some(t0() + mins(2)));
    r.set_health("fake", "ok", None, t0(), None).await.unwrap();
    let ok = row(r, "fake").await;
    assert_eq!(ok.health.as_deref(), Some("ok"));
    assert_eq!(ok.health_message, None);

    // set_install and set_latest; None, None also clears the latest tag.
    r.set_install("fake", Some("owner/repo"), Some("v1.0.0"), t0())
        .await
        .unwrap();
    r.set_latest("fake", "v1.1.0", t0() + mins(3))
        .await
        .unwrap();
    let installed = row(r, "fake").await;
    assert_eq!(installed.install_repo.as_deref(), Some("owner/repo"));
    assert_eq!(installed.install_tag.as_deref(), Some("v1.0.0"));
    assert_eq!(installed.latest_tag.as_deref(), Some("v1.1.0"));
    assert_eq!(installed.latest_checked_at, Some(t0() + mins(3)));
    r.set_install("fake", None, None, t0()).await.unwrap();
    let removed = row(r, "fake").await;
    assert_eq!(removed.install_repo, None);
    assert_eq!(removed.install_tag, None);
    assert_eq!(removed.latest_tag, None);
    assert_eq!(removed.latest_checked_at, None);

    // list_providers, sorted by id.
    r.ensure_provider("another", t0()).await.unwrap();
    let ids: Vec<String> = r
        .list_providers()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(ids, vec!["another", "fake"]);
}

// ---------------------------------------------------------------------------
// 2. user_can_access
// ---------------------------------------------------------------------------

async fn user_can_access_rules<R: Repo>(r: &R) {
    let (u, other) = (user(r).await, user(r).await);
    r.ensure_provider("fake", t0()).await.unwrap();
    assert!(!r.user_can_access("fake", u).await.unwrap(), "disabled");

    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::All, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert!(r.user_can_access("fake", u).await.unwrap());
    assert!(r.user_can_access("fake", other).await.unwrap());

    UserRepo::set_active(r, u, false).await.unwrap();
    assert!(!r.user_can_access("fake", u).await.unwrap(), "inactive");
    UserRepo::set_active(r, u, true).await.unwrap();

    r.update_provider_settings(
        "fake",
        &settings(true, ProviderAccess::Users, vec![u]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert!(r.user_can_access("fake", u).await.unwrap());
    assert!(
        !r.user_can_access("fake", other).await.unwrap(),
        "not listed"
    );

    r.update_provider_settings(
        "fake",
        &settings(false, ProviderAccess::Users, vec![u]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert!(
        !r.user_can_access("fake", u).await.unwrap(),
        "disabled again"
    );

    assert!(
        !r.user_can_access("nope", u).await.unwrap(),
        "unknown provider"
    );
    assert!(
        !r.user_can_access("fake", Uuid::now_v7()).await.unwrap(),
        "unknown user"
    );
}

// ---------------------------------------------------------------------------
// 3. map_podcast, provider_podcasts, provider_for_podcast, set_podcast_synced
// ---------------------------------------------------------------------------

async fn map_podcast_and_mappings<R: Repo>(r: &R) {
    r.ensure_provider("fake", t0()).await.unwrap();
    let (p, q) = (podcast(r, 3).await, podcast(r, 0).await);

    r.map_podcast("fake", "p1", q.id, false).await.unwrap();
    // Upsert on (provider, external id): the mapping moves to p.
    r.map_podcast("fake", "p1", p.id, false).await.unwrap();
    r.map_podcast("fake", "p1", p.id, false).await.unwrap();
    let rows = r.provider_podcasts("fake").await.unwrap();
    assert_eq!(
        rows,
        vec![ProviderPodcastRow {
            provider_id: "fake".to_string(),
            external_id: "p1".to_string(),
            podcast_id: p.id,
            last_synced_at: None,
            subscribers: 3,
            resolved: false,
        }]
    );
    let subscribers: i64 = rows[0].subscribers;
    assert_eq!(subscribers, 3);

    // `resolved` is kept with OR: a later listing never clears it.
    r.map_podcast("fake", "p1", p.id, true).await.unwrap();
    r.map_podcast("fake", "p1", p.id, false).await.unwrap();
    assert!(r.provider_podcasts("fake").await.unwrap()[0].resolved);

    assert_eq!(
        r.provider_for_podcast(p.id).await.unwrap().as_deref(),
        Some("fake")
    );
    assert_eq!(r.provider_for_podcast(q.id).await.unwrap(), None);
    assert!(r.provider_podcasts("other").await.unwrap().is_empty());

    r.set_podcast_synced(p.id, t0()).await.unwrap();
    assert_eq!(
        r.provider_podcasts("fake").await.unwrap()[0].last_synced_at,
        Some(t0())
    );
}

// ---------------------------------------------------------------------------
// 4. Feed tokens
// ---------------------------------------------------------------------------

async fn feed_tokens<R: Repo>(r: &R) {
    let (u, other) = (user(r).await, user(r).await);
    assert_eq!(r.feed_token(u, "tok-a", t0()).await.unwrap(), "tok-a");
    assert_eq!(
        r.feed_token(u, "tok-b", t0()).await.unwrap(),
        "tok-a",
        "the first token stays"
    );
    r.rotate_feed_token(u, "tok-c", t0()).await.unwrap();
    assert_eq!(r.feed_token(u, "tok-d", t0()).await.unwrap(), "tok-c");

    let found = r.user_by_feed_token("tok-c").await.unwrap().expect("user");
    assert_eq!(found.id, u);
    assert_eq!(
        r.user_by_feed_token("tok-a").await.unwrap().map(|u| u.id),
        None
    );

    // Another user's token as a candidate is an error, not a shared token.
    assert!(r.feed_token(other, "tok-c", t0()).await.is_err());

    UserRepo::delete(r, u).await.unwrap();
    assert_eq!(
        r.user_by_feed_token("tok-c").await.unwrap().map(|u| u.id),
        None
    );
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM feed_tokens WHERE user_id = '{u}'"
        ))
        .await,
        0
    );
}

// ---------------------------------------------------------------------------
// 5. accessible_providers
// ---------------------------------------------------------------------------

async fn accessible_providers_need_podcasts<R: Repo>(r: &R) {
    let u = user(r).await;
    for id in ["a", "b", "c"] {
        open_provider(r, id).await;
    }
    r.map_podcast("a", "1", podcast(r, 0).await.id, false)
        .await
        .unwrap();
    r.map_podcast("c", "1", podcast(r, 0).await.id, false)
        .await
        .unwrap();
    // c has a podcast but the user is not on its list.
    r.update_provider_settings(
        "c",
        &settings(true, ProviderAccess::Users, vec![]),
        false,
        t0(),
    )
    .await
    .unwrap();
    assert_eq!(r.accessible_providers(u).await.unwrap(), vec!["a"]);
}

// ---------------------------------------------------------------------------
// 6. adopt_episode
// ---------------------------------------------------------------------------

async fn adopt_episode_moves_analysis_rows<R: Repo>(r: &R) {
    let (old, new) = (podcast(r, 0).await, podcast(r, 0).await);
    let e = episode(r, old.id).await;
    let other = episode(r, old.id).await;

    // A job and a fingerprint for the episode, as the worker leaves them.
    assert!(
        r.enqueue(
            e.id,
            old.id,
            PRIORITY_PLAYING,
            0,
            JobOrigin::Playing,
            None,
            t0()
        )
        .await
        .unwrap()
    );
    let job = r
        .claim_next(t0(), t0() + mins(45), PRIORITY_PLAYING, &[])
        .await
        .unwrap()
        .expect("claimable");
    let fp = NewFingerprint {
        episode_id: e.id,
        podcast_id: old.id,
        private: true,
        algo_version: 1,
        duration_ms: 150_000,
        content_length: Some(2_400_000),
        etag: None,
        fingerprint: vec![1, 0, 0, 0, 2, 0, 0, 0, 0xff, 0xff, 0xff, 0xff],
        energy: vec![0, 46, 96],
    };
    r.store_fingerprint(&fp, &[], job.attempts, t0())
        .await
        .unwrap()
        .expect("job is current");
    let u = user(r).await;
    let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    r.add_skips(u, old.id, day, &[(SegmentKind::Ad, 30)])
        .await
        .unwrap();

    r.adopt_episode(e.id, new.id).await.unwrap();

    let moved = EpisodeRepo::find_by_id(r, e.id).await.unwrap().unwrap();
    assert_eq!(moved.podcast_id, new.id);
    assert_eq!(moved.title, e.title, "same episode, same id");
    for table in ["episode_fingerprints", "analysis_jobs"] {
        assert_eq!(
            r.count(format!(
                "SELECT COUNT(*) FROM {table} WHERE episode_id = '{}' AND podcast_id = '{}'",
                e.id, new.id
            ))
            .await,
            1,
            "{table} moved"
        );
    }
    assert_eq!(
        r.count(format!(
            "SELECT COUNT(*) FROM listening_skips WHERE podcast_id = '{}'",
            old.id
        ))
        .await,
        1,
        "listening_skips keep the old podcast"
    );
    let untouched = EpisodeRepo::find_by_id(r, other.id).await.unwrap().unwrap();
    assert_eq!(untouched.podcast_id, old.id);
}

// ---------------------------------------------------------------------------
// 7. provider_podcast_urls
// ---------------------------------------------------------------------------

async fn provider_podcast_urls_primary_url<R: Repo>(r: &R) {
    assert!(r.provider_podcast_urls().await.unwrap().is_empty());
    let base = FeedBase::new("http://rpodder.test").unwrap();
    let url = base.feed_url("fake", "p1");
    let p = podcast_at(r, &url, "P1", None, 0).await;
    // An ordinary podcast is not listed.
    podcast(r, 0).await;
    r.ensure_provider("fake", t0()).await.unwrap();
    r.map_podcast("fake", "p1", p.id, false).await.unwrap();
    // A second URL has a higher order and is not the primary one.
    PodcastRepo::add_url(r, p.id, "https://feeds.test/alias.xml")
        .await
        .unwrap();
    assert_eq!(
        r.provider_podcast_urls().await.unwrap(),
        vec![(p.id, "fake".to_string(), "p1".to_string(), url)]
    );
}

// ---------------------------------------------------------------------------
// 8. rebase_feed_urls, and the byte order of provider_podcasts
// ---------------------------------------------------------------------------

async fn rebase_feed_urls_rules<R: Repo>(r: &R) {
    let (old, new) = (
        FeedBase::new("http://old.test").unwrap(),
        FeedBase::new("http://rpodder.test").unwrap(),
    );
    r.ensure_provider("fake", t0()).await.unwrap();
    let mut pairs = Vec::new();
    let mut podcasts = Vec::new();
    for id in ["p2", "p10", "p3"] {
        let url = old.feed_url("fake", id);
        let p = podcast_at(r, &url, id, None, 0).await;
        r.map_podcast("fake", id, p.id, false).await.unwrap();
        pairs.push((url, new.feed_url("fake", id)));
        podcasts.push(p);
    }
    let other_url = "https://feeds.test/other.xml";
    let other = podcast_at(r, other_url, "Other", None, 0).await;

    // A subscription (and its change) and an episode action on p2 and on the
    // ordinary podcast.
    let u = user(r).await;
    let d = device(r, u).await;
    let p2 = &podcasts[0];
    for (podcast_id, url) in [(p2.id, pairs[0].0.as_str()), (other.id, other_url)] {
        SubscriptionRepo::subscribe(r, u, d, podcast_id, url)
            .await
            .unwrap();
        let ep = episode(r, podcast_id).await;
        EpisodeActionRepo::create(
            r,
            &EpisodeAction {
                id: Uuid::now_v7(),
                user_id: u,
                device_id: Some(d),
                episode_id: ep.id,
                action: EpisodeActionType::Download,
                podcast_ref_url: Some(url.to_string()),
                episode_ref_url: None,
                started: None,
                position: None,
                total: None,
                timestamp: t0(),
                created_at: t0(),
            },
        )
        .await
        .unwrap();
    }

    // An episode of p2 under an own media URL, with an action that names it,
    // and one of p3 that the media moves leave alone (p3 has no move).
    let media_url = old.media_url("fake", "p2", "e_1%");
    let (media_ep, _) = EpisodeRepo::get_or_create_for_url(r, p2.id, &media_url)
        .await
        .unwrap();
    EpisodeActionRepo::create(
        r,
        &EpisodeAction {
            id: Uuid::now_v7(),
            user_id: u,
            device_id: Some(d),
            episode_id: media_ep.id,
            action: EpisodeActionType::Play,
            podcast_ref_url: None,
            episode_ref_url: Some(media_url.clone()),
            started: None,
            position: Some(1),
            total: None,
            timestamp: t0(),
            created_at: t0(),
        },
    )
    .await
    .unwrap();
    let p3_url = old.media_url("fake", "p3", "e1");
    EpisodeRepo::get_or_create_for_url(r, podcasts[2].id, &p3_url)
        .await
        .unwrap();
    let media = vec![MediaMove {
        podcast_id: p2.id,
        old_prefix: old.media_prefix("fake", "p2"),
        new_prefix: new.media_prefix("fake", "p2"),
    }];
    let where_url = |table: &str, column: &str, url: &str| {
        format!("SELECT COUNT(*) FROM {table} WHERE {column} = '{url}'")
    };
    let new_media_url = new.media_url("fake", "p2", "e_1%");
    let media_state = || async {
        (
            r.count(where_url("episode_urls", "url", &media_url)).await,
            r.count(where_url("episode_urls", "url", &new_media_url))
                .await,
            r.count(where_url(
                "episode_actions",
                "episode_ref_url",
                &new_media_url,
            ))
            .await,
            r.count(where_url("episode_urls", "url", &p3_url)).await,
        )
    };

    let counts = RebaseCounts {
        podcasts: 3,
        subscriptions: 1,
        subscription_changes: 1,
        episode_actions: 1,
        episode_urls: 1,
        episode_refs: 1,
    };
    let state = |url: String| async move {
        let mut v = Vec::new();
        for (table, column) in [
            ("podcast_urls", "url"),
            ("subscriptions", "ref_url"),
            ("subscription_changes", "ref_url"),
            ("episode_actions", "podcast_ref_url"),
        ] {
            v.push(r.count(where_url(table, column, &url)).await);
        }
        v
    };

    // The dry run counts and rolls back.
    assert_eq!(
        r.rebase_feed_urls(&pairs, &media, false).await.unwrap(),
        counts
    );
    assert_eq!(media_state().await, (1, 0, 0, 1));
    assert_eq!(state(pairs[0].0.clone()).await, vec![1, 1, 1, 1]);
    assert_eq!(state(pairs[0].1.clone()).await, vec![0, 0, 0, 0]);
    assert_eq!(
        PodcastRepo::find_by_url(r, &pairs[1].0)
            .await
            .unwrap()
            .map(|p| p.id),
        Some(podcasts[1].id)
    );

    // The real run changes the rows of the pairs only.
    assert_eq!(
        r.rebase_feed_urls(&pairs, &media, true).await.unwrap(),
        counts
    );
    assert_eq!(media_state().await, (0, 1, 1, 1));
    assert_eq!(state(pairs[0].0.clone()).await, vec![0, 0, 0, 0]);
    assert_eq!(state(pairs[0].1.clone()).await, vec![1, 1, 1, 1]);
    for ((_, to), p) in pairs.iter().zip(&podcasts) {
        assert_eq!(
            PodcastRepo::find_by_url(r, to).await.unwrap().map(|p| p.id),
            Some(p.id)
        );
    }
    assert_eq!(state(other_url.to_string()).await, vec![1, 1, 1, 1]);
    // Run again: nothing left to change.
    assert_eq!(
        r.rebase_feed_urls(&pairs, &media, true).await.unwrap(),
        RebaseCounts::default()
    );
    assert_eq!(
        r.rebase_feed_urls(&[], &[], true).await.unwrap(),
        RebaseCounts::default()
    );

    // provider_podcasts in byte order of external_id on both databases.
    let ids: Vec<String> = r
        .provider_podcasts("fake")
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.external_id)
        .collect();
    assert_eq!(ids, vec!["p10", "p2", "p3"]);
}

// ---------------------------------------------------------------------------
// 9. PodcastRepo::find_by_ids
// ---------------------------------------------------------------------------

async fn find_by_ids_known_only<R: Repo>(r: &R) {
    let (a, b) = (podcast(r, 0).await, podcast(r, 2).await);
    podcast(r, 0).await;
    let found = r.find_by_ids(&[a.id, b.id, Uuid::now_v7()]).await.unwrap();
    assert_eq!(
        sorted(found.iter().map(|p| p.id).collect()),
        sorted(vec![a.id, b.id])
    );
    let b_found = found.iter().find(|p| p.id == b.id).unwrap();
    assert_eq!(b_found.subscribers, 2);
    assert!(r.find_by_ids(&[]).await.unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// 10. toplist and search leave provider podcasts out
// ---------------------------------------------------------------------------

async fn toplist_and_search_leave_out_provider_podcasts<R: Repo>(r: &R) {
    let titles = |v: Vec<Podcast>| sorted(v.into_iter().map(|p| p.title).collect::<Vec<_>>());
    podcast_at(
        r,
        "https://feeds.test/ordinary.xml",
        "Shell Ordinary",
        Some("it"),
        1,
    )
    .await;
    let base = FeedBase::new("http://rpodder.test").unwrap();
    let provider = podcast_at(
        r,
        &base.feed_url("fake", "p1"),
        "Shell Provider",
        Some("it"),
        5,
    )
    .await;
    r.ensure_provider("fake", t0()).await.unwrap();
    r.map_podcast("fake", "p1", provider.id, false)
        .await
        .unwrap();

    let only_ordinary = vec!["Shell Ordinary".to_string()];
    assert_eq!(
        titles(PodcastRepo::toplist(r, 10, None).await.unwrap()),
        only_ordinary
    );
    assert_eq!(
        titles(PodcastRepo::toplist(r, 10, Some("it")).await.unwrap()),
        only_ordinary
    );
    // The full-text path, and the substring fallback (full-text search
    // matches word prefixes only).
    assert_eq!(
        titles(PodcastRepo::search(r, "Shell", 10).await.unwrap()),
        only_ordinary
    );
    assert_eq!(
        titles(PodcastRepo::search(r, "hell", 10).await.unwrap()),
        only_ordinary
    );

    // The provider podcast, first by subscribers, takes no slot.
    podcast_at(r, "https://feeds.test/two.xml", "Two", Some("it"), 2).await;
    podcast_at(r, "https://feeds.test/three.xml", "Three", Some("it"), 3).await;
    let three = sorted(vec![
        "Shell Ordinary".to_string(),
        "Three".to_string(),
        "Two".to_string(),
    ]);
    assert_eq!(
        titles(PodcastRepo::toplist(r, 3, None).await.unwrap()),
        three
    );
    assert_eq!(
        titles(PodcastRepo::toplist(r, 3, Some("it")).await.unwrap()),
        three
    );
}
