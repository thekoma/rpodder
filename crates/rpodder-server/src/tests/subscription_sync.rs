//! Subscription delta endpoints: the returned cursor lags the clock, so a
//! device may see its own recent changes again; the delta must stay coherent.

use chrono::{Duration, TimeZone, Utc};
use serde_json::{Value, json};

use rpodder_core::repo::{EpisodeRepo, PodcastRepo};

use super::TestApp;

const X: &str = "http://example.com/x.xml";

#[tokio::test]
async fn resubscribe_within_cursor_window_is_only_an_add() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let url = "/api/2/subscriptions/alice/phone.json";

    let mut since = 0;
    for (add, remove) in [(vec![X], vec![]), (vec![], vec![X]), (vec![X], vec![])] {
        let (status, body) = app
            .post_json(&alice.cookie, url, json!({"add": add, "remove": remove}))
            .await;
        assert_eq!(status, 200, "{body}");
        since = body["timestamp"].as_i64().unwrap();
    }

    let (_, body) = app
        .get(&alice.cookie, &format!("{url}?since={since}"))
        .await;
    assert_eq!(body["add"], json!([X]), "{body}");
    assert_eq!(body["remove"], json!([]), "{body}");

    let (_, body) = app
        .get(&alice.cookie, "/api/2/updates/alice/phone.json?since=0")
        .await;
    let add = body["add"].as_array().expect("add array");
    assert_eq!(add.len(), 1, "{body}");
    assert_eq!(add[0]["url"], X, "{body}");
    assert_eq!(body["remove"], json!([]), "{body}");
    assert_eq!(body["rem"], json!([]), "{body}");
}

#[tokio::test]
async fn repeated_remove_still_reports_the_url() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let url = "/api/2/subscriptions/alice/phone.json";

    let mut since = 0;
    for (add, remove) in [(vec![X], vec![]), (vec![], vec![X]), (vec![], vec![X])] {
        let (status, body) = app
            .post_json(&alice.cookie, url, json!({"add": add, "remove": remove}))
            .await;
        assert_eq!(status, 200, "{body}");
        since = body["timestamp"].as_i64().unwrap();
    }

    let (_, body) = app
        .get(&alice.cookie, &format!("{url}?since={since}"))
        .await;
    assert_eq!(body["add"], json!([]), "{body}");
    assert_eq!(body["remove"], json!([X]), "{body}");
}

/// `/api/2/updates` as in mygpo: podcast objects in `add`, and in `updates`
/// the episodes released (or found) after `since` in the device's podcasts
/// (among the newest 5 per podcast, newest first) with the user's latest
/// action as `status`.
#[tokio::test]
async fn updates_lists_new_episodes_of_the_device_podcasts() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (status, body) = app
        .post_json(
            &alice.cookie,
            "/api/2/subscriptions/alice/phone.json",
            json!({"add": [X], "remove": []}),
        )
        .await;
    assert_eq!(status, 200, "{body}");

    let repo = app.repo();
    let (mut podcast, _) = PodcastRepo::get_or_create_for_url(&repo, X).await.unwrap();
    podcast.title = "Show X".into();
    PodcastRepo::update(&repo, &podcast).await.unwrap();
    let day = |d: i64| Utc.with_ymd_and_hms(2026, 1, 1, 8, 0, 0).unwrap() + Duration::days(d);
    let mut episode_ids = Vec::new();
    for d in 1..=6 {
        let url = format!("http://example.com/x/{d}.mp3");
        let (mut ep, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, &url)
            .await
            .unwrap();
        ep.title = format!("Episode {d}");
        ep.link = Some(format!("http://example.com/x/{d}"));
        ep.released = Some(day(d));
        EpisodeRepo::update(&repo, &ep).await.unwrap();
        episode_ids.push(ep.id);
    }
    // Each episode found by rpodder an hour after its release.
    let found = |id: uuid::Uuid, at: chrono::DateTime<Utc>| {
        let pool = repo.pool.clone();
        async move {
            sqlx::query("UPDATE episodes SET created_at = ? WHERE id = ?")
                .bind(at.to_rfc3339())
                .bind(id.to_string())
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    for (d, id) in (1..).zip(&episode_ids) {
        found(*id, day(d) + Duration::hours(1)).await;
    }

    // Episode 6 played on another device.
    let (status, body) = app
        .post_json(
            &alice.cookie,
            "/api/2/episodes/alice.json",
            json!([{
                "podcast": X,
                "episode": "http://example.com/x/6.mp3",
                "device": "laptop",
                "action": "play",
                "timestamp": "2026-01-08T09:00:00",
                "started": 0,
                "position": 120,
                "total": 3600,
            }]),
        )
        .await;
    assert_eq!(status, 200, "{body}");

    let (status, body) = app
        .get(&alice.cookie, "/api/2/updates/alice/phone.json?since=0")
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["add"][0]["title"], "Show X", "{body}");
    let updates: &Vec<Value> = body["updates"].as_array().expect("updates array");
    let titles: Vec<&str> = updates
        .iter()
        .map(|u| u["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "Episode 6",
            "Episode 5",
            "Episode 4",
            "Episode 3",
            "Episode 2"
        ],
        "{body}"
    );
    let newest = &updates[0];
    assert_eq!(newest["url"], "http://example.com/x/6.mp3", "{body}");
    assert_eq!(newest["podcast_url"], X, "{body}");
    assert_eq!(newest["podcast_title"], "Show X", "{body}");
    assert_eq!(newest["website"], "http://example.com/x/6", "{body}");
    assert_eq!(newest["released"], "2026-01-07T08:00:00", "{body}");
    assert_eq!(newest["status"], "play", "{body}");
    assert_eq!(updates[1]["status"], "new", "{body}");

    // After episode 4 was released and found.
    let since = (day(4) + Duration::hours(2)).timestamp();
    let (_, body) = app
        .get(
            &alice.cookie,
            &format!("/api/2/updates/alice/phone.json?since={since}"),
        )
        .await;
    let updates: &Vec<Value> = body["updates"].as_array().expect("updates array");
    let titles: Vec<&str> = updates
        .iter()
        .map(|u| u["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["Episode 6", "Episode 5"],
        "released after since only: {body}"
    );

    // Episode 3 found late, when the feed was next read after `since`.
    found(episode_ids[2], day(4) + Duration::hours(3)).await;
    let (_, body) = app
        .get(
            &alice.cookie,
            &format!("/api/2/updates/alice/phone.json?since={since}"),
        )
        .await;
    let updates: &Vec<Value> = body["updates"].as_array().expect("updates array");
    let titles: Vec<&str> = updates
        .iter()
        .map(|u| u["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["Episode 6", "Episode 5", "Episode 3"],
        "and the episode found after since: {body}"
    );
}
