//! `RPODDER_PUBLIC_DIRECTORY` (issue #38): the directory and search routes are
//! public by default, as on gpodder.net; with the option off they answer only
//! a logged-in caller, because they reveal what the server's users subscribe to.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use serde_json::json;

use super::TestApp;

const FEED: &str = "https%3A%2F%2Ffeeds.example.com%2Fshow.xml";

/// Every route of the directory group in `api_router`.
fn directory_routes() -> Vec<String> {
    vec![
        "/search.json?q=show".into(),
        "/api/2/search/all?q=show".into(),
        "/api/2/search/external?q=show".into(),
        "/api/2/trending".into(),
        "/toplist/10.json".into(),
        format!("/api/2/data/podcast.json?url={FEED}"),
        format!("/api/2/data/episode.json?podcast={FEED}&url={FEED}"),
        format!("/api/2/data/podcast/episodes.json?url={FEED}"),
        "/api/2/tags/10.json".into(),
        "/api/2/tag/news/10.json".into(),
    ]
}

/// Encoded at run time, so no credential literal sits in the source for secret scanners.
fn basic_auth(user: &str, pass: &str) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
    format!("Basic {encoded}")
}

async fn anonymous_status(app: &TestApp, uri: &str) -> StatusCode {
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    app.send_full(req).await.0
}

#[tokio::test]
async fn directory_is_public_by_default() {
    let app = TestApp::new().await;
    for uri in directory_routes() {
        assert_ne!(
            anonymous_status(&app, &uri).await,
            StatusCode::UNAUTHORIZED,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn private_directory_refuses_anonymous_callers() {
    let app = TestApp::with_config(json!({ "public_directory": false })).await;
    for uri in directory_routes() {
        assert_eq!(
            anonymous_status(&app, &uri).await,
            StatusCode::UNAUTHORIZED,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn private_directory_answers_a_session_or_basic_auth() {
    let app = TestApp::with_config(json!({ "public_directory": false })).await;
    let alice = app.create_user("alice").await;

    assert_eq!(
        app.get(&alice.cookie, "/toplist/10.json").await.0,
        StatusCode::OK
    );
    assert_eq!(
        app.get(&alice.cookie, "/search.json?q=show").await.0,
        StatusCode::OK
    );

    let req = Request::builder()
        .uri("/toplist/10.json")
        .header(header::AUTHORIZATION, basic_auth("alice", "pass"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send_full(req).await.0, StatusCode::OK);
}

#[tokio::test]
async fn private_directory_refuses_bad_credentials() {
    let app = TestApp::with_config(json!({ "public_directory": false })).await;
    app.create_user("alice").await;

    let (status, _) = app.get("sessionid=not-a-session", "/toplist/10.json").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let req = Request::builder()
        .uri("/toplist/10.json")
        .header(header::AUTHORIZATION, basic_auth("alice", "wrong"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send_full(req).await.0, StatusCode::UNAUTHORIZED);
}

/// The web UI reads the setting here to send logged-out visitors to /login.
#[tokio::test]
async fn server_info_reports_whether_the_directory_is_public() {
    let public = TestApp::new().await;
    let (_, info) = public.get("", "/auth/sso/info").await;
    assert_eq!(info["public_directory"], json!(true));

    let private = TestApp::with_config(json!({ "public_directory": false })).await;
    let (_, info) = private.get("", "/auth/sso/info").await;
    assert_eq!(info["public_directory"], json!(false));
}

/// `data/episode.json` tries the URLs as given, then normalised: a podcast
/// and an episode stored as the feed updater stores them are found with a
/// trailing slash or an upper-case host, the exact URLs still match, and an
/// unrelated URL is still 404.
#[tokio::test]
async fn episode_data_falls_back_to_normalised_urls() {
    use rpodder_core::repo::{EpisodeRepo, PodcastRepo};
    use rpodder_core::url::normalize_url;

    let app = TestApp::new().await;
    let feed = normalize_url("https://feeds.example.com/fallback.xml");
    let media = normalize_url("https://media.example.com/fallback-1.mp3");
    let repo = app.repo();
    let (mut p, _) = PodcastRepo::get_or_create_for_url(&repo, &feed)
        .await
        .unwrap();
    p.title = "Fallback show".to_string();
    p.description = "A podcast".to_string();
    p.last_update = Some(chrono::Utc::now());
    PodcastRepo::update(&repo, &p).await.unwrap();
    let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, p.id, &media)
        .await
        .unwrap();
    e.title = "Fallback episode".to_string();
    EpisodeRepo::update(&repo, &e).await.unwrap();

    let get = |podcast: &str, url: &str| {
        let uri = format!(
            "/api/2/data/episode.json?podcast={}&url={}",
            urlencoding::encode(podcast),
            urlencoding::encode(url)
        );
        let app = app.clone();
        async move {
            let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
            let (status, _, json) = app.send_full(req).await;
            (status, json)
        }
    };
    for (podcast, url) in [
        (feed.clone(), media.clone()),
        (format!("{feed}/"), format!("{media}/")),
        (
            "https://FEEDS.EXAMPLE.COM/fallback.xml".to_string(),
            "https://MEDIA.example.com/fallback-1.mp3".to_string(),
        ),
    ] {
        let (status, json) = get(&podcast, &url).await;
        assert_eq!(status, StatusCode::OK, "{podcast} {url}: {json}");
        assert_eq!(json["title"], "Fallback episode");
        // The stored URL, and the podcast URL as the caller sent it.
        assert_eq!(json["url"], media.as_str());
        assert_eq!(json["podcast_url"], podcast.as_str());
    }
    let (status, _) = get(&feed, "https://media.example.com/other.mp3").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get("https://feeds.example.com/other.xml", &media).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A row of `episode_urls` beyond the first: the URL an episode had before
/// its feed moved it, or a second spelling.
pub(super) async fn add_secondary_url(app: &TestApp, episode: uuid::Uuid, url: &str) {
    let rpodder_db::Db::Sqlite(pool) = &*app.db else {
        panic!("expected sqlite")
    };
    sqlx::query("INSERT INTO episode_urls (id, episode_id, url, \"order\") VALUES (?, ?, ?, 1)")
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(episode.to_string())
        .bind(url)
        .execute(pool)
        .await
        .unwrap();
}

/// `data/episode.json` answers with the episode's primary URL and says
/// whether it is media (the rule of the episode list), computed on that
/// primary URL whichever URL the caller sent; `link` is the item's page.
#[tokio::test]
async fn episode_data_reports_media_and_link() {
    use rpodder_core::repo::{EpisodeRepo, PodcastRepo};

    let app = TestApp::new().await;
    let repo = app.repo();
    let feed = "https://feeds.example.com/media.xml";
    let (mut p, _) = PodcastRepo::get_or_create_for_url(&repo, feed)
        .await
        .unwrap();
    p.title = "Media show".to_string();
    p.last_update = Some(chrono::Utc::now());
    PodcastRepo::update(&repo, &p).await.unwrap();

    let episode =
        |url: &'static str, mimetype: Option<&'static str>, link: Option<&'static str>| {
            let repo = repo.clone();
            async move {
                let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, p.id, url)
                    .await
                    .unwrap();
                e.title = url.to_string();
                e.mimetype = mimetype.map(str::to_string);
                e.link = link.map(str::to_string);
                EpisodeRepo::update(&repo, &e).await.unwrap();
                e
            }
        };
    episode(
        "https://media.example.com/a.mp3",
        Some("audio/mpeg"),
        Some("https://example.com/a"),
    )
    .await;
    episode(
        "https://example.com/b",
        None,
        Some("https://EXAMPLE.com/b/"),
    )
    .await;
    let c = episode("https://example.com/c", None, Some("https://example.com/c")).await;
    add_secondary_url(&app, c.id, "https://media.example.com/c-old.mp3").await;
    episode("https://media.example.com/d.mp3", Some("audio/mpeg"), None).await;

    let get = |url: &str| {
        let uri = format!(
            "/api/2/data/episode.json?podcast={}&url={}",
            urlencoding::encode(feed),
            urlencoding::encode(url)
        );
        let app = app.clone();
        async move {
            let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
            let (status, _, json) = app.send_full(req).await;
            assert_eq!(status, StatusCode::OK, "{json}");
            json
        }
    };

    let a = get("https://media.example.com/a.mp3").await;
    assert_eq!(a["media"], true);
    assert_eq!(a["link"], "https://example.com/a");
    assert_eq!(a["url"], "https://media.example.com/a.mp3");

    // Stored under its link, which differs only before normalisation.
    let b = get("https://example.com/b").await;
    assert_eq!(b["media"], false, "{b}");
    assert_eq!(b["link"], "https://EXAMPLE.com/b/");

    // Found through its second URL: named by the primary, and not media
    // because the primary is its page.
    let c = get("https://media.example.com/c-old.mp3").await;
    assert_eq!(c["url"], "https://example.com/c");
    assert_eq!(c["media"], false, "{c}");

    let d = get("https://media.example.com/d.mp3").await;
    assert_eq!(d["media"], true);
    assert!(d.get("link").is_none(), "{d}");
}
