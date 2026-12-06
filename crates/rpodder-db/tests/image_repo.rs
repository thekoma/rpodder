//! Repo tests for the image cache (docs/specs/image-cache.md, "Verification
//! criteria → Repo"). Each test runs on SQLite and, with
//! `RPODDER_TEST_PG_URL`, on PostgreSQL.

#[macro_use]
mod common;

use chrono::{DateTime, Duration, TimeZone, Utc};

use rpodder_core::repo::{
    EpisodeActionRepo, EpisodeRepo, ImageRepo, InstanceSettingsRepo, PodcastRepo, UserRepo,
};
use rpodder_core::types::{EpisodeAction, EpisodeActionType, ImageUsage, LatestPlaysFilter};
use uuid::Uuid;

trait Repo:
    ImageRepo + InstanceSettingsRepo + PodcastRepo + EpisodeRepo + UserRepo + EpisodeActionRepo
{
}
impl<T> Repo for T where
    T: ImageRepo + InstanceSettingsRepo + PodcastRepo + EpisodeRepo + UserRepo + EpisodeActionRepo
{
}

both!(
    ready_then_failed_then_ready,
    failed_counts_attempts,
    one_row_per_source,
    expiry_returns_both_states_oldest_first,
    evictable_skips_rows_without_ext,
    usage_counts_ready_and_sums_ext_rows,
    touch_and_delete,
    setting_if_absent_never_overwrites,
    episode_image_url_round_trips,
);

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 6, 10, 0, 0).unwrap()
}

fn at(minutes: i64) -> DateTime<Utc> {
    t0() + Duration::minutes(minutes)
}

async fn ready_then_failed_then_ready(repo: &impl Repo) {
    repo.image_ready("h1", "png", 1234, at(0)).await.unwrap();
    let row = repo.image("h1").await.unwrap().unwrap();
    assert_eq!(row.state, "ready");
    assert_eq!(row.ext.as_deref(), Some("png"));
    assert_eq!(row.bytes, 1234);
    assert_eq!(row.attempts, 0);
    assert_eq!(row.fetched_at, Some(at(0)));
    assert_eq!(row.last_used_at, at(0));
    assert_eq!(row.created_at, at(0));

    let attempts = repo
        .image_failed("h1", "http_429", at(5), at(1))
        .await
        .unwrap();
    assert_eq!(attempts, 1);
    let row = repo.image("h1").await.unwrap().unwrap();
    assert_eq!(row.state, "failed");
    assert_eq!(row.error.as_deref(), Some("http_429"));
    assert_eq!(row.next_attempt_at, Some(at(5)));
    assert_eq!(row.ext.as_deref(), Some("png"), "ext kept for eviction");
    assert_eq!(row.bytes, 1234, "bytes kept for eviction");
    assert_eq!(row.last_used_at, at(1));
    assert_eq!(row.created_at, at(0));

    repo.image_ready("h1", "jpg", 99, at(10)).await.unwrap();
    let row = repo.image("h1").await.unwrap().unwrap();
    assert_eq!(row.state, "ready");
    assert_eq!(row.ext.as_deref(), Some("jpg"));
    assert_eq!(row.bytes, 99);
    assert_eq!(row.attempts, 0);
    assert_eq!(row.error, None);
    assert_eq!(row.next_attempt_at, None);
    assert_eq!(row.fetched_at, Some(at(10)));
}

async fn failed_counts_attempts(repo: &impl Repo) {
    assert_eq!(
        repo.image_failed("h2", "timeout", at(5), at(0))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        repo.image_failed("h2", "network", at(20), at(6))
            .await
            .unwrap(),
        2
    );
    let row = repo.image("h2").await.unwrap().unwrap();
    assert_eq!(row.state, "failed");
    assert_eq!(row.ext, None);
    assert_eq!(row.bytes, 0);
    assert_eq!(row.error.as_deref(), Some("network"));
    assert_eq!(row.fetched_at, None);
    assert!(repo.image("missing").await.unwrap().is_none());
}

async fn one_row_per_source(repo: &impl Repo) {
    repo.image_ready("h3", "jpg", 10, at(0)).await.unwrap();
    repo.image_ready("h3", "jpg", 20, at(1)).await.unwrap();
    repo.image_failed("h3", "http_5xx", at(9), at(2))
        .await
        .unwrap();
    let all = repo.images_to_expire(at(100), 100).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].source_hash, "h3");
}

async fn expiry_returns_both_states_oldest_first(repo: &impl Repo) {
    repo.image_ready("new", "jpg", 1, at(30)).await.unwrap();
    repo.image_failed("mid", "forbidden", at(400), at(20))
        .await
        .unwrap();
    repo.image_ready("old", "png", 1, at(10)).await.unwrap();
    repo.image_ready("fresh", "jpg", 1, at(90)).await.unwrap();

    let rows = repo.images_to_expire(at(60), 100).await.unwrap();
    let hashes: Vec<&str> = rows.iter().map(|r| r.source_hash.as_str()).collect();
    assert_eq!(hashes, ["old", "mid", "new"]);

    let rows = repo.images_to_expire(at(60), 2).await.unwrap();
    let hashes: Vec<&str> = rows.iter().map(|r| r.source_hash.as_str()).collect();
    assert_eq!(hashes, ["old", "mid"], "limit respected");
}

async fn evictable_skips_rows_without_ext(repo: &impl Repo) {
    repo.image_ready("b", "jpg", 5, at(20)).await.unwrap();
    repo.image_ready("a", "png", 5, at(10)).await.unwrap();
    repo.image_failed("a", "http_429", at(99), at(30))
        .await
        .unwrap();
    repo.image_failed("never", "unsupported", at(99), at(0))
        .await
        .unwrap();
    let rows = repo.evictable_images(100).await.unwrap();
    let hashes: Vec<&str> = rows.iter().map(|r| r.source_hash.as_str()).collect();
    assert_eq!(hashes, ["b", "a"], "LRU order, failed row with ext kept");
    let rows = repo.evictable_images(1).await.unwrap();
    assert_eq!(rows.len(), 1);
}

async fn usage_counts_ready_and_sums_ext_rows(repo: &impl Repo) {
    assert_eq!(repo.image_usage().await.unwrap(), ImageUsage::default());
    repo.image_ready("r1", "jpg", 100, at(0)).await.unwrap();
    repo.image_ready("r2", "png", 50, at(0)).await.unwrap();
    repo.image_ready("f1", "jpg", 7, at(0)).await.unwrap();
    repo.image_failed("f1", "http_5xx", at(9), at(1))
        .await
        .unwrap();
    repo.image_failed("f2", "unsupported", at(9), at(1))
        .await
        .unwrap();
    assert_eq!(
        repo.image_usage().await.unwrap(),
        ImageUsage {
            images: 2,
            bytes: 157
        }
    );
}

async fn touch_and_delete(repo: &impl Repo) {
    repo.image_ready("t", "jpg", 1, at(0)).await.unwrap();
    repo.touch_image("t", at(70)).await.unwrap();
    assert_eq!(repo.image("t").await.unwrap().unwrap().last_used_at, at(70));
    repo.touch_image("missing", at(70)).await.unwrap();
    repo.delete_image("t").await.unwrap();
    assert!(repo.image("t").await.unwrap().is_none());
    repo.delete_image("t").await.unwrap();
}

async fn setting_if_absent_never_overwrites(repo: &impl Repo) {
    repo.insert_setting_if_absent("state.image_key", "\"aa\"", at(0))
        .await
        .unwrap();
    repo.insert_setting_if_absent("state.image_key", "\"bb\"", at(1))
        .await
        .unwrap();
    let rows = repo.all_settings().await.unwrap();
    assert_eq!(
        rows,
        vec![("state.image_key".to_string(), "\"aa\"".to_string())]
    );
}

async fn episode_image_url_round_trips(repo: &impl Repo) {
    let (podcast, _) = PodcastRepo::get_or_create_for_url(repo, "https://example.com/feed.xml")
        .await
        .unwrap();
    let url = "https://example.com/ep1.mp3";
    let (mut episode, _) = EpisodeRepo::get_or_create_for_url(repo, podcast.id, url)
        .await
        .unwrap();
    assert_eq!(episode.image_url, None);
    episode.image_url = Some("https://example.com/ep1.jpg".into());
    episode.title = "Episode 1".into();
    EpisodeRepo::update(repo, &episode).await.unwrap();

    let read = EpisodeRepo::find_by_id(repo, episode.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        read.image_url.as_deref(),
        Some("https://example.com/ep1.jpg")
    );
    let listed = repo.list_for_podcast(podcast.id, 10, 0).await.unwrap();
    assert_eq!(listed[0].image_url, read.image_url);
    let by_url = EpisodeRepo::find_by_url(repo, podcast.id, url)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_url.image_url, read.image_url);

    let user = UserRepo::create(repo, "imguser", "hash", None)
        .await
        .unwrap();
    EpisodeActionRepo::create(
        repo,
        &EpisodeAction {
            id: Uuid::now_v7(),
            user_id: user.id,
            device_id: None,
            episode_id: episode.id,
            action: EpisodeActionType::Play,
            podcast_ref_url: Some("https://example.com/feed.xml".into()),
            episode_ref_url: Some(url.into()),
            started: Some(0),
            position: Some(60),
            total: Some(600),
            timestamp: at(0),
            created_at: at(0),
        },
    )
    .await
    .unwrap();
    let plays = repo
        .latest_plays(user.id, &LatestPlaysFilter::default())
        .await
        .unwrap();
    assert_eq!(plays.len(), 1);
    assert_eq!(
        plays[0].episode_image_url.as_deref(),
        Some("https://example.com/ep1.jpg")
    );
}
