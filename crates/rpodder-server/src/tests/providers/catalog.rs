//! The providers page as tessere (docs/specs/providers-tessere.md,
//! "Verification criteria → rpodder route tests"): the cards of
//! `/api/2/me/providers`, the pages of `/api/2/me/providers/{id}/podcasts`,
//! the plugin icon, and the `provider` of a podcast whose plugin is gone.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::*;

const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn png_uri() -> String {
    format!("data:image/png;base64,{PNG_B64}")
}

fn podcasts_uri(id: &str, query: &str) -> String {
    format!("/api/2/me/providers/{id}/podcasts{query}")
}

/// The podcast `provider_id`/`external_id`, created and mapped as the sync
/// does it.
async fn mapped_podcast(app: &TestApp, provider_id: &str, external_id: &str) -> Podcast {
    let repo = app.repo();
    repo.ensure_provider(provider_id, Utc::now()).await.unwrap();
    let url = base().feed_url(provider_id, external_id);
    let (p, _) = PodcastRepo::get_or_create_for_url(&repo, &url)
        .await
        .unwrap();
    repo.map_podcast(provider_id, external_id, p.id, false)
        .await
        .unwrap();
    p
}

/// `p` with a title, a description (so a read never fetches it), an author
/// and a cover.
async fn titled(
    app: &TestApp,
    mut p: Podcast,
    title: &str,
    author: Option<&str>,
    logo: bool,
) -> Podcast {
    p.title = title.to_owned();
    p.description = "about it".to_owned();
    p.author = author.map(str::to_owned);
    p.logo_url = logo.then(|| format!("https://img.test/{}.jpg", p.id));
    PodcastRepo::update(&app.repo(), &p).await.unwrap();
    p
}

struct Fx {
    app: TestApp,
    /// Subscribes to Alpha, Élan and Moon 03.
    u: TestUser,
    /// The fake's podcasts in catalogue order.
    order: Vec<Podcast>,
}

/// "fake" (icon, sources) with 30 podcasts, "fakemedia" (media, sources, no
/// icon) with one, and "ghost" (not registered) with one, all enabled for
/// everyone; the app has no episode cache.
async fn fixture() -> Fx {
    let app = TestApp::new().await;
    app.register(Arc::new(
        FakeProvider::default()
            .with_icon(&png_uri())
            .with_sources(&["example.org"]),
    ))
    .await;
    enable(&app, json!({"token": "t"})).await;

    let mut made = Vec::new();
    for (ext, title, author, logo) in [
        ("x01", "99 Problemi", Some("Radio Uno"), true),
        ("x02", "(Untitled)", None, false),
        ("x03", "Alpha", Some("Mara Neri"), true),
        ("x04", "The Beta Show", None, true),
        ("x05", "Élan", None, true),
        ("x06", "Echo", Some("ÉLAN STUDIO"), false),
        ("x07", "Same Title", None, false),
        ("x08", "Same Title", None, false),
    ] {
        let p = mapped_podcast(&app, "fake", ext).await;
        made.push(titled(&app, p, title, author, logo).await);
    }
    for i in 0..22 {
        let p = mapped_podcast(&app, "fake", &format!("g{i:02}")).await;
        made.push(titled(&app, p, &format!("Moon {i:02}"), None, true).await);
    }
    let by_title = |t: &str| {
        made.iter()
            .filter(|p| p.title == t)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut order = Vec::new();
    for t in [
        "(Untitled)",
        "99 Problemi",
        "Alpha",
        "The Beta Show",
        "Echo",
        "Élan",
    ] {
        order.extend(by_title(t));
    }
    for i in 0..22 {
        order.extend(by_title(&format!("Moon {i:02}")));
    }
    order.extend(by_title("Same Title"));

    app.register(Arc::new(
        FakeProvider::default()
            .with_id("fakemedia")
            .with_file_media(b"x")
            .with_sources(&["media.example"]),
    ))
    .await;
    let m1 = mapped_podcast(&app, "fakemedia", "m1").await;
    titled(&app, m1, "Media One", None, false).await;
    settings_of(
        &app,
        "fakemedia",
        true,
        ProviderAccess::All,
        vec![],
        json!({"token": "t"}),
    )
    .await;

    let h1 = mapped_podcast(&app, "ghost", "h1").await;
    titled(&app, h1, "Ghost One", None, false).await;
    settings_of(&app, "ghost", true, ProviderAccess::All, vec![], json!({})).await;

    let u = app.create_user("u").await;
    let dev = device(&app, u.user.id, "dev").await;
    for (t, ext) in [("Élan", "x05"), ("Alpha", "x03"), ("Moon 03", "g03")] {
        let p = &by_title(t)[0];
        let url = base().feed_url("fake", ext);
        SubscriptionRepo::subscribe(&app.repo(), u.user.id, dev, p.id, &url)
            .await
            .unwrap();
    }
    Fx { app, u, order }
}

fn titles(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap())
        .collect()
}

fn ids(list: &Value) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn the_cards_carry_counts_followed_rows_and_a_strip() {
    let fx = fixture().await;
    let (status, body) = fx.app.get(&fx.u.cookie, "/api/2/me/providers").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), ["fake", "fakemedia", "ghost"]);

    let fake = &body[0];
    assert_eq!(fake["name"], "Fake");
    assert_eq!(fake["total"], 30);
    assert_eq!(fake["adds_pages"], true);
    assert!(fake.get("podcasts").is_none(), "{fake}");
    let icon = fake["icon_url"].as_str().unwrap();
    let version = icon
        .strip_prefix("/api/2/me/providers/fake/icon?v=")
        .unwrap();
    assert_eq!(version.len(), 16);
    assert!(version.bytes().all(|b| b.is_ascii_hexdigit()));

    let followed = &fake["followed"];
    assert_eq!(titles(followed), ["Alpha", "Élan", "Moon 03"]);
    assert_eq!(followed[0]["author"], "Mara Neri");
    assert_eq!(followed[0]["description"], "about it");
    assert_eq!(followed[0]["subscribed"], true);
    let token = feed_token(&fx.app, &fx.u).await;
    let alpha = base().feed_url("fake", "x03");
    assert_eq!(followed[0]["url"], alpha.as_str());
    assert_eq!(followed[0]["feed_url"], format!("{alpha}?token={token}"));

    // The first 7 covers in catalogue order, skipping podcasts without one.
    let strip: Vec<String> = fx
        .order
        .iter()
        .filter_map(|p| p.logo_url.clone())
        .take(7)
        .collect();
    assert_eq!(fake["strip"], json!(strip));
    assert!(
        strip[0].contains(&fx.order[1].id.to_string()),
        "(Untitled) has none"
    );

    let media = &body[1];
    assert_eq!(media["total"], 1);
    assert_eq!(media["adds_pages"], false, "media plugins need the cache");
    assert_eq!(media["icon_url"], Value::Null);
    assert_eq!(media["followed"], json!([]));

    let ghost = &body[2];
    assert_eq!(ghost["name"], "ghost");
    assert_eq!(ghost["icon_url"], Value::Null);
    assert_eq!(ghost["adds_pages"], false);

    // Waiting for new credentials still offers the form.
    fx.app
        .repo()
        .set_health("fake", "auth", Some("x"), Utc::now(), None)
        .await
        .unwrap();
    let (_, body) = fx.app.get(&fx.u.cookie, "/api/2/me/providers").await;
    assert_eq!(body[0]["adds_pages"], true);

    settings_of(
        &fx.app,
        "fake",
        false,
        ProviderAccess::All,
        vec![],
        json!({"token": "t"}),
    )
    .await;
    let (_, body) = fx.app.get(&fx.u.cookie, "/api/2/me/providers").await;
    assert_eq!(ids(&body), ["fakemedia", "ghost"]);
}

#[tokio::test]
async fn a_plugin_without_sources_adds_no_pages_and_feeds_off_list_nothing() {
    let app = TestApp::new().await;
    app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;
    provider_podcast(&app, "p1").await;
    let u = app.create_user("u").await;
    let (_, body) = app.get(&u.cookie, "/api/2/me/providers").await;
    assert_eq!(body[0]["adds_pages"], false);

    let app = TestApp::with_config(json!({"base_url": ""})).await;
    app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;
    provider_podcast(&app, "p1").await;
    let u = app.create_user("u").await;
    assert_eq!(app.get(&u.cookie, "/api/2/me/providers").await.1, json!([]));
    assert_eq!(app.get(&u.cookie, "/api/2/me").await.1["providers"], false);
    let (status, _) = app.get(&u.cookie, &podcasts_uri("fake", "")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn catalogue_pages_follow_the_catalogue_order() {
    let fx = fixture().await;
    let app = &fx.app;
    let cookie = fx.u.cookie.as_str();
    let all: Vec<&str> = fx.order.iter().map(|p| p.title.as_str()).collect();

    let (status, page) = app.get(cookie, &podcasts_uri("fake", "")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        (page["total"].clone(), page["matched"].clone()),
        (json!(30), json!(30))
    );
    assert_eq!(
        (page["offset"].clone(), page["limit"].clone()),
        (json!(0), json!(20))
    );
    assert_eq!(titles(&page["podcasts"]), all[..20]);
    assert_eq!(
        page["letters"],
        json!([
            {"letter": "#", "offset": 0},
            {"letter": "A", "offset": 2},
            {"letter": "B", "offset": 3},
            {"letter": "E", "offset": 4},
            {"letter": "M", "offset": 6},
            {"letter": "S", "offset": 28},
        ])
    );
    let rows = page["podcasts"].as_array().unwrap();
    assert_eq!(rows[0]["letter"], "#");
    assert_eq!(rows[5]["letter"], "E", "Élan files under E");
    assert_eq!(rows[2]["subscribed"], true, "Alpha");
    assert_eq!(rows[3]["subscribed"], false);
    assert_eq!(rows[2]["author"], "Mara Neri");
    let token = feed_token(app, &fx.u).await;
    let alpha = base().feed_url("fake", "x03");
    assert_eq!(rows[2]["url"], alpha.as_str());
    assert_eq!(rows[2]["feed_url"], format!("{alpha}?token={token}"));

    let (_, page) = app.get(cookie, &podcasts_uri("fake", "?offset=20")).await;
    assert_eq!(titles(&page["podcasts"]), all[20..]);
    // Equal titles keep the order of their canonical urls.
    let last: Vec<&str> = page["podcasts"].as_array().unwrap()[8..]
        .iter()
        .map(|r| r["url"].as_str().unwrap())
        .collect();
    assert_eq!(
        last,
        [
            base().feed_url("fake", "x07"),
            base().feed_url("fake", "x08")
        ]
    );

    let (_, page) = app.get(cookie, &podcasts_uri("fake", "?limit=0")).await;
    assert_eq!(
        (
            page["limit"].clone(),
            page["podcasts"].as_array().unwrap().len()
        ),
        (json!(1), 1)
    );
    let (_, page) = app.get(cookie, &podcasts_uri("fake", "?limit=500")).await;
    assert_eq!(
        (
            page["limit"].clone(),
            page["podcasts"].as_array().unwrap().len()
        ),
        (json!(100), 30)
    );
    let (_, page) = app.get(cookie, &podcasts_uri("fake", "?offset=99")).await;
    assert_eq!(
        (page["podcasts"].clone(), page["matched"].clone()),
        (json!([]), json!(30))
    );
    let (status, _) = app.get(cookie, &podcasts_uri("fake", "?offset=abc")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The filter matches the title or the author, ignoring case.
    let (_, page) = app
        .get(cookie, &podcasts_uri("fake", "?q=%20moon%200"))
        .await;
    assert_eq!(page["matched"], 10);
    assert_eq!(page["total"], 30);
    let (_, page) = app.get(cookie, &podcasts_uri("fake", "?q=%C3%A9LAN")).await;
    assert_eq!(titles(&page["podcasts"]), ["Echo", "Élan"]);
    assert_eq!(page["letters"], json!([{"letter": "E", "offset": 0}]));
    let long = "a".repeat(201);
    let (status, page) = app
        .get(cookie, &podcasts_uri("fake", &format!("?q={long}")))
        .await;
    assert_eq!(
        (status, page["matched"].clone()),
        (StatusCode::OK, json!(0))
    );

    let (status, page) = app.get(cookie, &podcasts_uri("ghost", "")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(titles(&page["podcasts"]), ["Ghost One"]);
}

#[tokio::test]
async fn catalogue_pages_hide_providers_the_user_cannot_read() {
    let fx = fixture().await;
    let app = &fx.app;
    let secret = mapped_podcast(app, "secret", "s1").await;
    titled(app, secret, "Secret", None, false).await;
    settings_of(
        app,
        "secret",
        true,
        ProviderAccess::Users,
        vec![],
        json!({}),
    )
    .await;

    let unknown = app.get_text(&fx.u.cookie, &podcasts_uri("nope", "")).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let hidden = app
        .get_text(&fx.u.cookie, &podcasts_uri("secret", ""))
        .await;
    assert_eq!(
        (hidden.0, hidden.2.as_str()),
        (unknown.0, unknown.2.as_str())
    );
    let (status, _) = app.get("", &podcasts_uri("fake", "")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The first read creates the reader's feed token.
    let y = app.create_user("y").await;
    let (_, page) = app.get(&y.cookie, &podcasts_uri("fake", "?limit=1")).await;
    let token = feed_token(app, &y).await;
    assert!(
        page["podcasts"][0]["feed_url"]
            .as_str()
            .unwrap()
            .ends_with(&format!("?token={token}"))
    );

    settings_of(
        app,
        "fake",
        false,
        ProviderAccess::All,
        vec![],
        json!({"token": "t"}),
    )
    .await;
    let off = app.get_text(&fx.u.cookie, &podcasts_uri("fake", "")).await;
    assert_eq!((off.0, off.2.as_str()), (unknown.0, unknown.2.as_str()));
}

/// The raw answer of a GET: status, headers and bytes.
async fn raw(app: &TestApp, cookie: &str, uri: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let req = Request::builder()
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

#[tokio::test]
async fn the_icon_is_served_to_readers_only() {
    let fx = fixture().await;
    let app = &fx.app;
    let cookie = fx.u.cookie.as_str();
    for uri in [
        "/api/2/me/providers/fake/icon",
        "/api/2/me/providers/fake/icon?v=anything",
    ] {
        let (status, headers, bytes) = raw(app, cookie, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(headers[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            headers[header::CACHE_CONTROL],
            "private, max-age=31536000, immutable"
        );
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(bytes, STANDARD.decode(PNG_B64).unwrap());
    }

    app.register(Arc::new(
        FakeProvider::default()
            .with_id("badicon")
            .with_icon("data:image/png;base64,!!!"),
    ))
    .await;
    mapped_podcast(app, "badicon", "b1").await;
    settings_of(app, "badicon", true, ProviderAccess::All, vec![], json!({})).await;
    assert!(
        app.state.providers.entry("badicon").await.is_some(),
        "still registered"
    );
    let secret = mapped_podcast(app, "secret", "s1").await;
    titled(app, secret, "Secret", None, false).await;
    settings_of(
        app,
        "secret",
        true,
        ProviderAccess::Users,
        vec![],
        json!({}),
    )
    .await;

    for id in ["fakemedia", "ghost", "badicon", "secret", "nope"] {
        let (status, _, bytes) = raw(app, cookie, &format!("/api/2/me/providers/{id}/icon")).await;
        assert_eq!((status, bytes.len()), (StatusCode::NOT_FOUND, 0), "{id}");
    }
    let (status, _, _) = raw(app, "", "/api/2/me/providers/fake/icon").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    settings_of(
        app,
        "fake",
        false,
        ProviderAccess::All,
        vec![],
        json!({"token": "t"}),
    )
    .await;
    let (status, _, _) = raw(app, cookie, "/api/2/me/providers/fake/icon").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_podcast_of_an_unregistered_plugin_names_its_id() {
    let fx = fixture().await;
    let url = base().feed_url("ghost", "h1");
    let uri = format!("/api/2/data/podcast.json?url={}", urlencoding::encode(&url));
    let (status, body) = fx.app.get(&fx.u.cookie, &uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["provider"],
        json!({"id": "ghost", "name": "ghost", "icon_url": null})
    );

    let url = base().feed_url("fake", "x03");
    let uri = format!("/api/2/data/podcast.json?url={}", urlencoding::encode(&url));
    let (_, body) = fx.app.get(&fx.u.cookie, &uri).await;
    assert_eq!(body["provider"]["name"], "Fake");
    assert!(
        body["provider"]["icon_url"]
            .as_str()
            .unwrap()
            .starts_with("/api/2/me/providers/fake/icon?v=")
    );
}
