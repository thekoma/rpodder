//! `GET /api/2/me/listening` (docs/specs/player-phase-d.md), through the
//! real router: play actions uploaded as a client does, skips reported as the
//! web player does.

use axum::http::StatusCode;
use chrono::{Datelike, Duration, Utc};
use serde_json::{Value, json};

use super::{TestApp, TestUser};

const FEED: &str = "http://example.com/listening.xml";
const EPISODE: &str = "http://media.example/listening-1.mp3";

/// A play action with total 1800 and an integer (Unix seconds) timestamp.
fn play(device: &str, started: i64, position: i64, timestamp: i64) -> Value {
    json!({
        "podcast": FEED,
        "episode": EPISODE,
        "device": device,
        "action": "play",
        "started": started,
        "position": position,
        "total": 1800,
        "timestamp": timestamp,
    })
}

/// Uploads the actions; the upload creates the podcast, episode and devices.
async fn upload(app: &TestApp, user: &TestUser, actions: Vec<Value>) {
    let uri = format!("/api/2/episodes/{}.json", user.user.username);
    let (status, _) = app
        .post_json(&user.cookie, &uri, Value::Array(actions))
        .await;
    assert_eq!(status, StatusCode::OK);
}

async fn stats(app: &TestApp, user: &TestUser, query: &str) -> Value {
    let (status, body) = app
        .get(&user.cookie, &format!("/api/2/me/listening{query}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{query}");
    body
}

fn now() -> i64 {
    Utc::now().timestamp()
}

/// The phone stretch (started 0, up to 300) in three actions from `t`.
fn phone_stretch(t: i64) -> Vec<Value> {
    vec![
        play("phone", 0, 60, t),
        play("phone", 0, 120, t + 1),
        play("phone", 0, 300, t + 2),
    ]
}

#[tokio::test]
async fn groups_play_actions_by_stretch() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let t = now();
    let mut actions = phone_stretch(t);
    actions.push(play("rpodder-web", 300, 600, t + 3));
    upload(&app, &alice, actions).await;

    let s = stats(&app, &alice, "?period=all").await;
    assert_eq!(s["totals"]["listened_seconds"], 600);
    assert_eq!(s["podcasts"][0]["listened_seconds"], 600);
    assert_eq!(s["totals"]["browser_seconds"], 0);
    assert_eq!(s["skips_since"], Value::Null);
    assert_eq!(s["totals"]["finished_episodes"], 0);
    // The feed was never fetched, so its stored title is its URL: never sent.
    assert_eq!(s["podcasts"][0]["title"], "");
    assert!(!s.to_string().contains("://"), "{s}");
}

#[tokio::test]
async fn counts_skips_since_the_first_day() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    upload(&app, &alice, phone_stretch(now())).await;
    let skipped = json!({
        "podcast": FEED,
        "episode": EPISODE,
        "skipped": [{"kind": "ad", "seconds": 90}, {"kind": "intro", "seconds": 20}],
    });
    let (status, _) = app
        .post_json(&alice.cookie, "/api/2/me/skips", skipped)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Read after the report, so the web stretch's day is never before the skip day.
    upload(&app, &alice, vec![play("rpodder-web", 300, 600, now())]).await;

    let s = stats(&app, &alice, "?period=all").await;
    assert_eq!(s["totals"]["ad_seconds"], 90);
    assert_eq!(s["totals"]["intro_outro_seconds"], 20);
    assert_eq!(s["totals"]["skips"], 2);
    assert!(s["skips_since"].is_string());
    assert_eq!(s["totals"]["browser_seconds"], 300);
    assert_eq!(s["podcasts"][0]["ad_seconds"], 90);
    assert_eq!(s["podcasts"][0]["browser_seconds"], 300);
}

#[tokio::test]
async fn filters_by_period() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let two_years_ago = (Utc::now() - Duration::days(730)).timestamp();
    upload(&app, &alice, vec![play("phone", 0, 1000, two_years_ago)]).await;

    assert_eq!(
        stats(&app, &alice, "?period=all").await["totals"]["listened_seconds"],
        1000
    );
    assert_eq!(
        stats(&app, &alice, "?period=year").await["totals"]["listened_seconds"],
        0
    );
    assert_eq!(
        stats(&app, &alice, "?period=30d").await["totals"]["listened_seconds"],
        0
    );
    let default = stats(&app, &alice, "").await;
    assert_eq!(default["unit"], "month");
    assert_eq!(default["from"], format!("{}-01-01", Utc::now().year()));
    assert_eq!(default["totals"]["listened_seconds"], 0);
}

#[tokio::test]
async fn rejects_an_unknown_period() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    for query in ["?period=week", "?period="] {
        let (status, _) = app
            .get(&alice.cookie, &format!("/api/2/me/listening{query}"))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
    }
}

#[tokio::test]
async fn needs_auth() {
    let app = TestApp::new().await;
    let (status, _) = app.get("", "/api/2/me/listening").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn is_per_user() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    upload(&app, &alice, phone_stretch(now())).await;
    let bob = app.create_user("bob").await;

    let s = stats(&app, &bob, "?period=all").await;
    assert_eq!(s["totals"]["listened_seconds"], 0);
    assert_eq!(s["podcasts"], json!([]));
}
