//! `POST /api/2/me/skips` (docs/specs/player-phase-a.md), through the real
//! router: counters per user, podcast, UTC day and kind.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::repo::{DeviceRepo, EpisodeRepo, PodcastRepo, SubscriptionRepo};
use rpodder_core::types::{Device, DeviceType, Podcast};
use rpodder_db::Db;

use super::{TestApp, TestUser};

const FEED: &str = "http://example.com/skips.xml";
const EPISODE: &str = "http://media.example/skips-1.mp3";

/// A read podcast (title, description, a recent check), as the feed updater
/// leaves it.
async fn podcast(app: &TestApp, url: &str) -> Podcast {
    let repo = app.repo();
    let (mut p, _) = PodcastRepo::get_or_create_for_url(&repo, url)
        .await
        .unwrap();
    p.title = format!("Podcast {url}");
    p.description = "A podcast".to_string();
    p.last_update = Some(Utc::now());
    PodcastRepo::update(&repo, &p).await.unwrap();
    p
}

async fn episode(app: &TestApp, podcast: &Podcast, url: &str) {
    let repo = app.repo();
    let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, url)
        .await
        .unwrap();
    e.title = "Episode 1".to_string();
    e.mimetype = Some("audio/mpeg".to_string());
    e.released = Some(Utc::now() - Duration::days(1));
    EpisodeRepo::update(&repo, &e).await.unwrap();
}

async fn subscribe(app: &TestApp, user: &TestUser, podcast: &Podcast, url: &str) {
    let repo = app.repo();
    let now = Utc::now();
    let device = DeviceRepo::upsert(
        &repo,
        &Device {
            id: Uuid::now_v7(),
            user_id: user.user.id,
            device_id: "phone".to_string(),
            caption: "Phone".to_string(),
            device_type: DeviceType::Mobile,
            sync_group_id: None,
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    SubscriptionRepo::subscribe(&repo, user.user.id, device.id, podcast.id, url)
        .await
        .unwrap();
}

fn body(feed: &str, episode: &str, skipped: Value) -> String {
    json!({"podcast": feed, "episode": episode, "skipped": skipped}).to_string()
}

async fn post(app: &TestApp, cookie: Option<&str>, body: &str) -> StatusCode {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/2/me/skips")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let req = req.body(Body::from(body.to_string())).unwrap();
    app.send_full(req).await.0
}

/// (user, podcast, day, kind, seconds, skips) of every counter row, by kind.
async fn counters(app: &TestApp) -> Vec<(String, String, String, String, i64, i64)> {
    let Db::Sqlite(pool) = &*app.db else {
        panic!("expected sqlite")
    };
    sqlx::query_as(
        "SELECT user_id, podcast_id, day, kind, seconds, skips FROM listening_skips
         ORDER BY user_id, kind",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn skips_are_counted() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    episode(&app, &p, EPISODE).await;

    let first = json!([{"kind": "ad", "seconds": 15}, {"kind": "intro", "seconds": 8}]);
    assert_eq!(
        post(&app, Some(&alice.cookie), &body(FEED, EPISODE, first)).await,
        StatusCode::NO_CONTENT
    );
    let second = json!([{"kind": "ad", "seconds": 30}]);
    assert_eq!(
        post(&app, Some(&alice.cookie), &body(FEED, EPISODE, second)).await,
        StatusCode::NO_CONTENT
    );

    let (user, podcast_id) = (alice.user.id.to_string(), p.id.to_string());
    let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();
    assert_eq!(
        counters(&app).await,
        vec![
            (
                user.clone(),
                podcast_id.clone(),
                today.clone(),
                "ad".to_string(),
                45,
                2
            ),
            (user, podcast_id, today, "intro".to_string(), 8, 1),
        ]
    );
}

#[tokio::test]
async fn skips_bad_body_400_before_lookup() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    episode(&app, &p, EPISODE).await;
    // An unknown episode: a 400 here proves validation runs before the lookup.
    let unknown = "http://media.example/nope.mp3";
    let ad = json!({"kind": "ad", "seconds": 5});
    let bodies = [
        body(FEED, unknown, json!([{"kind": "unknown", "seconds": 5}])),
        body(FEED, unknown, json!([{"kind": "jingle", "seconds": 5}])),
        body(FEED, unknown, json!([{"kind": "ad", "seconds": 0}])),
        body(FEED, unknown, json!([{"kind": "ad", "seconds": 43_201}])),
        body(FEED, unknown, json!([ad, {"kind": "ad", "seconds": 6}])),
        body(FEED, unknown, json!([])),
        body(
            FEED,
            unknown,
            json!([ad, {"kind": "intro", "seconds": 1}, {"kind": "outro", "seconds": 1}, ad]),
        ),
        "not json".to_string(),
        json!({"podcast": FEED, "episode": unknown}).to_string(),
    ];
    for b in bodies {
        assert_eq!(
            post(&app, Some(&alice.cookie), &b).await,
            StatusCode::BAD_REQUEST,
            "{b}"
        );
    }
    assert!(counters(&app).await.is_empty());
}

#[tokio::test]
async fn skips_unknown_episode_404() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    episode(&app, &p, EPISODE).await;
    let ad = json!([{"kind": "ad", "seconds": 5}]);
    let unknown_episode = body(FEED, "http://media.example/nope.mp3", ad.clone());
    assert_eq!(
        post(&app, Some(&alice.cookie), &unknown_episode).await,
        StatusCode::NOT_FOUND
    );
    let unknown_podcast = body("http://example.com/nope.xml", EPISODE, ad);
    assert_eq!(
        post(&app, Some(&alice.cookie), &unknown_podcast).await,
        StatusCode::NOT_FOUND
    );
    assert!(counters(&app).await.is_empty());
}

#[tokio::test]
async fn skips_private_feed_needs_a_subscription() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    // A clean URL with a tokenized alias: private by any of its addresses.
    let p = podcast(&app, FEED).await;
    PodcastRepo::add_url(
        &app.repo(),
        p.id,
        &format!("{FEED}?token=abcdef0123456789abcdef"),
    )
    .await
    .unwrap();
    episode(&app, &p, EPISODE).await;
    subscribe(&app, &alice, &p, FEED).await;
    let ad = body(FEED, EPISODE, json!([{"kind": "ad", "seconds": 5}]));

    assert_eq!(
        post(&app, Some(&bob.cookie), &ad).await,
        StatusCode::NOT_FOUND
    );
    assert!(counters(&app).await.is_empty());
    assert_eq!(
        post(&app, Some(&alice.cookie), &ad).await,
        StatusCode::NO_CONTENT
    );
    let rows = counters(&app).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, alice.user.id.to_string());
}

#[tokio::test]
async fn skips_require_auth() {
    let app = TestApp::new().await;
    let p = podcast(&app, FEED).await;
    episode(&app, &p, EPISODE).await;
    let ad = body(FEED, EPISODE, json!([{"kind": "ad", "seconds": 5}]));
    assert_eq!(post(&app, None, &ad).await, StatusCode::UNAUTHORIZED);
}
