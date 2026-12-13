//! `GET /api/2/history/{username}.json` through the real router: the episode
//! URL each row links to (docs/specs/episode-details.md, "Server changes").

use axum::http::StatusCode;
use serde_json::{Value, json};

use rpodder_core::repo::{EpisodeRepo, PodcastRepo};
use rpodder_core::types::Episode;

use rpodder_core::own_feeds::FeedBase;

use super::directory_access::add_secondary_url;
use super::{TEST_BASE_URL, TestApp, TestUser};
use crate::routes::admin::history_item;

/// A titled podcast at `feed` with one titled episode at `url`.
async fn seed(app: &TestApp, feed: &str, url: &str, title: &str) -> Episode {
    let repo = app.repo();
    let (mut p, _) = PodcastRepo::get_or_create_for_url(&repo, feed)
        .await
        .unwrap();
    p.title = format!("{title} show");
    PodcastRepo::update(&repo, &p).await.unwrap();
    let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, p.id, url)
        .await
        .unwrap();
    e.title = title.to_string();
    EpisodeRepo::update(&repo, &e).await.unwrap();
    e
}

async fn play(app: &TestApp, user: &TestUser, feed: &str, episode: &str) {
    let uri = format!("/api/2/episodes/{}.json", user.user.username);
    let body = json!([{
        "podcast": feed,
        "episode": episode,
        "action": "play",
        "started": 0,
        "position": 30,
        "total": 600,
    }]);
    let (status, json) = app.post_json(&user.cookie, &uri, body).await;
    assert_eq!(status, StatusCode::OK, "{json}");
}

async fn history(app: &TestApp, user: &TestUser) -> Vec<Value> {
    let uri = format!("/api/2/history/{}.json", user.user.username);
    let (status, json) = app.get(&user.cookie, &uri).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json.as_array().cloned().unwrap_or_default()
}

/// The row links to the episode's primary URL, whichever spelling the client
/// played, and that URL opens the episode.
#[tokio::test]
async fn history_returns_the_primary_episode_url() {
    let app = TestApp::new().await;
    let user = app.create_user("hist").await;
    let feed = "https://feeds.example.com/h.xml";
    let primary = "https://media.example.com/h1.mp3";
    let e = seed(&app, feed, primary, "History one").await;
    add_secondary_url(&app, e.id, "https://media.example.com/h1-old.mp3").await;

    play(&app, &user, feed, "https://MEDIA.example.com/h1-old.mp3").await;
    let rows = history(&app, &user).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["episode_url"], primary);
    assert_eq!(rows[0]["podcast_url"], feed);
    assert_eq!(rows[0]["episode_title"], "History one");

    let uri = format!(
        "/api/2/data/episode.json?podcast={}&url={}",
        urlencoding::encode(feed),
        urlencoding::encode(primary)
    );
    let (status, json) = app.get(&user.cookie, &uri).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["url"], primary);
}

/// A feed whose URL carries a token gets no episode link: its row falls back
/// to the podcast page, so the token never lands in an episode page URL.
#[tokio::test]
async fn history_hides_the_episode_url_of_tokened_feeds() {
    let app = TestApp::new().await;
    let user = app.create_user("paid").await;
    let paid = "https://feeds.example.com/paid.xml?token=0123456789abcdef";
    let open = "https://feeds.example.com/open.xml";
    play(&app, &user, paid, "https://media.example.com/paid-1.mp3").await;
    play(&app, &user, open, "https://media.example.com/open-1.mp3").await;

    let rows = history(&app, &user).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    let row = |feed: &str| {
        rows.iter()
            .find(|r| r["podcast_url"] == feed)
            .unwrap_or_else(|| panic!("no row for {feed}: {rows:?}"))
            .clone()
    };
    assert_eq!(row(paid)["episode_url"], "");
    assert_eq!(
        row(open)["episode_url"],
        "https://media.example.com/open-1.mp3"
    );
}

/// A row as `episode_history` selects it, with only the two URLs that matter.
fn row(podcast_url: &str, episode_url: &str) -> Value {
    let item = history_item((
        "Show".into(),
        podcast_url.into(),
        "Episode".into(),
        episode_url.into(),
        "play".into(),
        "2026-12-06T00:00:00Z".into(),
        None,
        None,
    ));
    serde_json::to_value(item).unwrap()
}

/// Own URLs are token-free once canonical: a long id in their path keeps the
/// link, and the token they were stored with is dropped.
#[tokio::test]
async fn history_keeps_own_urls_with_long_ids() {
    let _app = TestApp::new().await; // sets the process-wide feed base
    let base = FeedBase::new(TEST_BASE_URL).unwrap();
    let id = "0123456789abcdef0123456789abcdef";
    let feed = base.feed_url("fake", id);
    let media = base.media_url("fake", id, id);
    let r = row(&format!("{feed}?token=abc"), &format!("{media}?token=abc"));
    assert_eq!(r["podcast_url"], feed.as_str());
    assert_eq!(r["episode_url"], media.as_str());
}

/// A third-party episode URL loses its link only for a token-like query
/// parameter, not for the long ids media hosts put in their paths.
#[tokio::test]
async fn history_checks_only_the_query_of_third_party_episode_urls() {
    let _app = TestApp::new().await;
    let feed = "https://feeds.example.com/show.xml";
    let uuid_path = "https://cdn.example.com/7057/c0abbff3-ae98-4e23-a389-5ee0fd824f51/ep.mp3";
    assert_eq!(row(feed, uuid_path)["episode_url"], uuid_path);
    let tokened = "https://cdn.example.com/ep.mp3?token=0123456789abcdef";
    assert_eq!(row(feed, tokened)["episode_url"], "");
}
