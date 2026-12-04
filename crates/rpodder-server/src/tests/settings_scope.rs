//! The gpodder Settings API scopes: `?device=`, `?podcast=` and `?episode=`
//! name the object a device, podcast or episode setting belongs to, as in
//! mygpo, so two podcasts (or devices, or episodes) keep their own values.

use serde_json::json;

use rpodder_core::repo::{EpisodeRepo, PodcastRepo};

use super::TestApp;

const A: &str = "http://example.com/a.xml";
const B: &str = "http://example.com/b.xml";
const EP1: &str = "http://example.com/a/1.mp3";
const EP2: &str = "http://example.com/a/2.mp3";

fn enc(url: &str) -> String {
    urlencoding::encode(url).into_owned()
}

#[tokio::test]
async fn podcast_settings_are_kept_per_podcast() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    for url in [A, B] {
        PodcastRepo::get_or_create_for_url(&app.repo(), url)
            .await
            .unwrap();
    }
    let uri = |url: &str| format!("/api/2/settings/alice/podcast.json?podcast={}", enc(url));

    for (url, value) in [(A, "a"), (B, "b")] {
        let (status, body) = app
            .post_json(&alice.cookie, &uri(url), json!({"set": {"k": value}}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body, json!({"k": value}));
    }

    let (status, body) = app.get(&alice.cookie, &uri(A)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"k": "a"}));
    let (_, body) = app.get(&alice.cookie, &uri(B)).await;
    assert_eq!(body, json!({"k": "b"}));
    let (_, body) = app
        .get(&alice.cookie, "/api/2/settings/alice/account.json")
        .await;
    assert_eq!(body, json!({}), "account settings are untouched");
}

#[tokio::test]
async fn device_settings_are_kept_per_device() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let uri = |dev: &str| format!("/api/2/settings/alice/device.json?device={dev}");

    for (dev, value) in [("phone", 1), ("laptop", 2)] {
        let (status, body) = app
            .post_json(&alice.cookie, &uri(dev), json!({"set": {"n": value}}))
            .await;
        assert_eq!(status, 200, "{body}");
    }

    let (_, body) = app.get(&alice.cookie, &uri("phone")).await;
    assert_eq!(body, json!({"n": 1}));
    let (_, body) = app.get(&alice.cookie, &uri("laptop")).await;
    assert_eq!(body, json!({"n": 2}));
}

#[tokio::test]
async fn episode_settings_are_kept_per_episode() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (podcast, _) = PodcastRepo::get_or_create_for_url(&app.repo(), A)
        .await
        .unwrap();
    for ep in [EP1, EP2] {
        EpisodeRepo::get_or_create_for_url(&app.repo(), podcast.id, ep)
            .await
            .unwrap();
    }
    let uri = |ep: &str| {
        format!(
            "/api/2/settings/alice/episode.json?podcast={}&episode={}",
            enc(A),
            enc(ep)
        )
    };

    for (ep, value) in [(EP1, true), (EP2, false)] {
        let (status, body) = app
            .post_json(&alice.cookie, &uri(ep), json!({"set": {"fav": value}}))
            .await;
        assert_eq!(status, 200, "{body}");
    }

    let (_, body) = app.get(&alice.cookie, &uri(EP1)).await;
    assert_eq!(body, json!({"fav": true}));
    let (_, body) = app.get(&alice.cookie, &uri(EP2)).await;
    assert_eq!(body, json!({"fav": false}));
}

#[tokio::test]
async fn scoped_settings_need_their_object() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    PodcastRepo::get_or_create_for_url(&app.repo(), A)
        .await
        .unwrap();

    for (uri, expected) in [
        ("/api/2/settings/alice/podcast.json".to_string(), 400),
        ("/api/2/settings/alice/device.json".to_string(), 400),
        (
            format!("/api/2/settings/alice/episode.json?podcast={}", enc(A)),
            400,
        ),
        (
            format!("/api/2/settings/alice/podcast.json?podcast={}", enc(B)),
            404,
        ),
        (
            format!(
                "/api/2/settings/alice/episode.json?podcast={}&episode={}",
                enc(A),
                enc(EP1)
            ),
            404,
        ),
    ] {
        let (status, body) = app.get(&alice.cookie, &uri).await;
        assert_eq!(status, expected, "GET {uri}: {body}");
        let (status, body) = app
            .post_json(&alice.cookie, &uri, json!({"set": {"k": 1}}))
            .await;
        assert_eq!(status, expected, "POST {uri}: {body}");
    }
}

#[tokio::test]
async fn private_podcast_settings_need_a_subscription() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    // A clean URL with a tokenized alias: private by any of its addresses.
    let (podcast, _) = PodcastRepo::get_or_create_for_url(&app.repo(), A)
        .await
        .unwrap();
    PodcastRepo::add_url(
        &app.repo(),
        podcast.id,
        &format!("{A}?token=abcdef0123456789abcdef"),
    )
    .await
    .unwrap();
    let (status, body) = app
        .post_json(
            &alice.cookie,
            "/api/2/subscriptions/alice/phone.json",
            json!({"add": [A], "remove": []}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let uri = |user: &str| format!("/api/2/settings/{user}/podcast.json?podcast={}", enc(A));

    let (status, _) = app.get(&bob.cookie, &uri("bob")).await;
    assert_eq!(status, 404, "not subscribed");
    let (status, _) = app
        .post_json(&bob.cookie, &uri("bob"), json!({"set": {"k": 1}}))
        .await;
    assert_eq!(status, 404, "not subscribed");

    let (status, body) = app
        .post_json(&alice.cookie, &uri("alice"), json!({"set": {"k": 1}}))
        .await;
    assert_eq!(status, 200, "{body}");
}
