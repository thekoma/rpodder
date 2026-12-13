//! The route helpers at every call site (docs/specs/provider-plugins.md,
//! "Call sites"): server tests 4, 5, 6, 9 (the uploads) and 16 (the reads).

use super::*;

/// `fake`'s canonical feed URL for `external_id`.
pub(super) fn canon(external_id: &str) -> String {
    base().feed_url("fake", external_id)
}

/// The same with a user's token, as podcast apps hold it.
pub(super) fn tokened(external_id: &str, token: &str) -> String {
    format!("{}?token={token}", canon(external_id))
}

pub(super) fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

pub(super) const CANONICAL: (&str, &str) = (CANONICAL_FEEDS_HEADER, "1");
const E1: &str = "https://media.test/p1/e1.mp3";
const OTHER: &str = "https://feeds.test/other.xml";

/// Any request: `cookie` (may be empty), extra `headers`, and a body sent
/// as JSON when it is an object or array, as text when it is a string.
pub(super) async fn call(
    app: &TestApp,
    method: &str,
    cookie: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut req = Request::builder().method(method).uri(uri);
    if !cookie.is_empty() {
        req = req.header(header::COOKIE, cookie);
    }
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let body = match body {
        None => Body::empty(),
        Some(Value::String(text)) => Body::from(text),
        Some(json) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
    };
    let resp = app
        .router
        .clone()
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) async fn get_json(
    app: &TestApp,
    user: &TestUser,
    uri: &str,
    headers: &[(&str, &str)],
) -> Value {
    let (status, body) = call(app, "GET", &user.cookie, uri, headers, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    serde_json::from_str(&body).unwrap()
}

async fn get_text(app: &TestApp, user: &TestUser, uri: &str, headers: &[(&str, &str)]) -> String {
    let (status, body) = call(app, "GET", &user.cookie, uri, headers, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// `POST /api/2/subscriptions/{user}/{device}.json`; returns the response.
pub(super) async fn upload(
    app: &TestApp,
    user: &TestUser,
    device: &str,
    add: &[&str],
    remove: &[&str],
    headers: &[(&str, &str)],
) -> Value {
    let uri = format!("/api/2/subscriptions/{}/{device}.json", user.user.username);
    let body = json!({"add": add, "remove": remove});
    let (status, text) = call(app, "POST", &user.cookie, &uri, headers, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str(&text).unwrap()
}

/// The `add` list of `GET /api/2/subscriptions/{user}/{device}.json?since=`.
async fn changes(
    app: &TestApp,
    user: &TestUser,
    device: &str,
    since: i64,
    headers: &[(&str, &str)],
) -> Value {
    let uri = format!(
        "/api/2/subscriptions/{}/{device}.json?since={since}",
        user.user.username
    );
    get_json(app, user, &uri, headers).await
}

/// `(device uid, ref_url)` of every subscription of `user`, sorted.
async fn subscriptions(app: &TestApp, user: &TestUser) -> Vec<(String, String)> {
    let repo = app.repo();
    let mut subs = Vec::new();
    for device in DeviceRepo::list_for_user(&repo, user.user.id)
        .await
        .unwrap()
    {
        for s in SubscriptionRepo::list_for_device(&repo, user.user.id, device.id)
            .await
            .unwrap()
        {
            subs.push((device.device_id.clone(), s.ref_url));
        }
    }
    subs.sort();
    subs
}

/// u and v may read `fake`, w may not; the fake is synced.
async fn three_users() -> (TestApp, TestUser, TestUser, TestUser) {
    let app = TestApp::new().await;
    synced_fake(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let v = app.create_user("v").await;
    let w = app.create_user("w").await;
    settings(
        &app,
        ProviderAccess::Users,
        vec![u.user.id, v.user.id],
        json!({"token": "t"}),
    )
    .await;
    (app, u, v, w)
}

/// `POST /api/2/me/feed-token`: the user's new token.
async fn reset(app: &TestApp, user: &TestUser) -> String {
    let (status, body) = app
        .post_json(&user.cookie, "/api/2/me/feed-token", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["token"].as_str().unwrap().to_string()
}

async fn podcast_rows_like(app: &TestApp, pattern: &str) -> i64 {
    count(
        app,
        format!("SELECT COUNT(*) FROM podcast_urls WHERE url LIKE '{pattern}'"),
    )
    .await
}

// ---------------------------------------------------------------------------
// 4. Subscriptions
// ---------------------------------------------------------------------------

/// Test 4: a tokened upload is stored under the canonical URL and comes back
/// with each user's own token; w, without access, stores nothing.
#[tokio::test]
async fn subscriptions_store_canonical_and_return_tokened_links() {
    let (app, u, v, w) = three_users().await;
    let tu = feed_token(&app, &u).await;
    let link = tokened("p1", &tu);

    let resp = upload(&app, &u, "dev", &[&link], &[], &[]).await;
    assert_eq!(resp["update_urls"], json!([]));
    assert_eq!(podcast_rows_like(&app, "%/feeds/fake/p1.xml%").await, 1);
    assert!(
        PodcastRepo::find_by_url(&app.repo(), &canon("p1"))
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        subscriptions(&app, &u).await,
        vec![("dev".to_string(), canon("p1"))]
    );

    assert_eq!(changes(&app, &u, "dev", 0, &[]).await["add"], json!([link]));
    let opml = get_text(&app, &u, "/subscriptions/u/dev.opml", &[]).await;
    assert!(opml.contains(&link), "{opml}");

    // v, also subscribed, sees v's token.
    let tv = feed_token(&app, &v).await;
    upload(&app, &v, "dev", &[&tokened("p1", &tv)], &[], &[]).await;
    assert_eq!(
        changes(&app, &v, "dev", 0, &[]).await["add"],
        json!([tokened("p1", &tv)])
    );

    // w, without access: 200, and nothing stored.
    let tw = feed_token(&app, &w).await;
    upload(&app, &w, "dev", &[&tokened("p1", &tw)], &[], &[]).await;
    assert!(subscriptions(&app, &w).await.is_empty());

    // An unknown own feed URL creates no podcast.
    upload(&app, &u, "dev", &[&tokened("nope", &tu)], &[], &[]).await;
    assert_eq!(podcast_rows_like(&app, "%/feeds/fake/nope.xml%").await, 0);

    // The web UI's header keeps every output canonical.
    assert_eq!(
        changes(&app, &u, "dev", 0, &[CANONICAL]).await["add"],
        json!([canon("p1")])
    );
    let device = get_json(&app, &u, "/subscriptions/u/dev.json", &[CANONICAL]).await;
    assert_eq!(device, json!([canon("p1")]));
    let device = get_json(&app, &u, "/subscriptions/u/dev.json", &[]).await;
    assert_eq!(device, json!([link]));

    // get_user_subscriptions, in every format.
    assert_eq!(
        get_json(&app, &u, "/subscriptions/u.json", &[]).await,
        json!([link])
    );
    for format in ["opml", "txt"] {
        let body = get_text(&app, &u, &format!("/subscriptions/u.{format}"), &[]).await;
        assert!(body.contains(&link), "{format}: {body}");
    }
    assert_eq!(
        get_json(&app, &u, "/subscriptions/u.json", &[CANONICAL]).await,
        json!([canon("p1")])
    );
}

/// Test 4: a user with ordinary feeds only never gets a feed token row.
#[tokio::test]
async fn ordinary_subscriptions_create_no_feed_token() {
    let (app, _, _, _) = three_users().await;
    let x = app.create_user("x").await;
    upload(&app, &x, "dev", &[OTHER], &[], &[]).await;
    get_json(&app, &x, "/subscriptions/x/dev.json", &[]).await;
    get_json(&app, &x, "/subscriptions/x.json", &[]).await;
    changes(&app, &x, "dev", 0, &[]).await;
    let tokens = count(
        &app,
        format!(
            "SELECT COUNT(*) FROM feed_tokens WHERE user_id = '{}'",
            x.user.id
        ),
    )
    .await;
    assert_eq!(tokens, 0);
}

/// Test 4: a sync group stores the canonical URL on every device, and a
/// remove of the tokened link removes it from every device.
#[tokio::test]
async fn sync_groups_store_the_canonical_url() {
    let (app, u, _, _) = three_users().await;
    device(&app, u.user.id, "sg1").await;
    device(&app, u.user.id, "sg2").await;
    let (status, body) = app
        .post_json(
            &u.cookie,
            "/api/2/sync-devices/u.json",
            json!({"synchronize": [["sg1", "sg2"]]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let link = tokened("p1", &feed_token(&app, &u).await);

    upload(&app, &u, "sg1", &[&link], &[], &[]).await;
    assert_eq!(
        subscriptions(&app, &u).await,
        vec![
            ("sg1".to_string(), canon("p1")),
            ("sg2".to_string(), canon("p1"))
        ]
    );
    upload(&app, &u, "sg1", &[], &[&link], &[]).await;
    assert!(subscriptions(&app, &u).await.is_empty());
}

/// Test 4: after a reset the re-add of the new link and the remove of the
/// old one, in either request layout, keep the subscription.
#[tokio::test]
async fn a_token_reset_keeps_the_subscription() {
    let (app, u, _, _) = three_users().await;
    device(&app, u.user.id, "sg1").await;
    device(&app, u.user.id, "sg2").await;
    app.post_json(
        &u.cookie,
        "/api/2/sync-devices/u.json",
        json!({"synchronize": [["sg1", "sg2"]]}),
    )
    .await;
    let old = tokened("p1", &feed_token(&app, &u).await);
    upload(&app, &u, "sg1", &[&old], &[], &[]).await;
    let both = vec![
        ("sg1".to_string(), canon("p1")),
        ("sg2".to_string(), canon("p1")),
    ];

    // Two requests.
    let new = tokened("p1", &reset(&app, &u).await);
    upload(&app, &u, "sg1", &[&new], &[], &[]).await;
    let resp = upload(&app, &u, "sg1", &[], &[&old], &[]).await;
    assert_eq!(resp["update_urls"], json!([]));
    assert_eq!(subscriptions(&app, &u).await, both);

    // One request with both lists.
    let newer = tokened("p1", &reset(&app, &u).await);
    upload(&app, &u, "sg1", &[&newer], &[&new], &[]).await;
    assert_eq!(subscriptions(&app, &u).await, both);

    // The current link removes it everywhere.
    upload(&app, &u, "sg1", &[], &[&newer], &[]).await;
    assert!(subscriptions(&app, &u).await.is_empty());
}

/// Test 4: a remove of an old link alone is skipped (the accepted case);
/// the web UI's canonical remove still works.
#[tokio::test]
async fn a_remove_of_an_old_link_alone_is_skipped() {
    let (app, u, _, _) = three_users().await;
    let old = tokened("p1", &feed_token(&app, &u).await);
    upload(&app, &u, "dev", &[&old], &[], &[]).await;
    reset(&app, &u).await;
    // Earlier changes out of the window the next `since` covers.
    sqlx::query("UPDATE subscription_changes SET timestamp = '2000-01-01T00:00:00.000Z'")
        .execute(&app.repo().pool)
        .await
        .unwrap();

    let resp = upload(&app, &u, "dev", &[], &[&old], &[]).await;
    assert_eq!(resp["update_urls"], json!([]));
    assert_eq!(
        subscriptions(&app, &u).await,
        vec![("dev".to_string(), canon("p1"))]
    );
    let since = resp["timestamp"].as_i64().unwrap();
    let after = changes(&app, &u, "dev", since, &[]).await;
    assert_eq!((&after["add"], &after["remove"]), (&json!([]), &json!([])));

    upload(&app, &u, "dev", &[], &[&canon("p1")], &[CANONICAL]).await;
    assert!(subscriptions(&app, &u).await.is_empty());
}

/// Test 4: a full-set PUT keeps a subscription the user lost access to, as
/// long as the set holds it.
#[tokio::test]
async fn a_full_set_put_keeps_a_subscription_after_access_is_lost() {
    let (app, u, v, _) = three_users().await;
    let link = tokened("p1", &feed_token(&app, &u).await);
    let put = |body: Value| {
        let app = &app;
        let cookie = u.cookie.clone();
        async move {
            call(
                app,
                "PUT",
                &cookie,
                "/subscriptions/u/dev.json",
                &[],
                Some(Value::String(body.to_string())),
            )
            .await
        }
    };
    assert_eq!(put(json!([link])).await.0, StatusCode::OK);
    assert_eq!(subscriptions(&app, &u).await.len(), 1);

    settings(
        &app,
        ProviderAccess::Users,
        vec![v.user.id],
        json!({"token": "t"}),
    )
    .await;
    assert_eq!(put(json!([link, OTHER])).await.0, StatusCode::OK);
    assert_eq!(
        subscriptions(&app, &u).await,
        vec![
            ("dev".to_string(), canon("p1")),
            ("dev".to_string(), OTHER.to_string()),
        ]
    );
    assert_eq!(put(json!([OTHER])).await.0, StatusCode::OK);
    assert_eq!(
        subscriptions(&app, &u).await,
        vec![("dev".to_string(), OTHER.to_string())]
    );
}

// ---------------------------------------------------------------------------
// 5. Episode actions and chapters
// ---------------------------------------------------------------------------

pub(super) fn play(podcast: &str, episode: &str) -> Value {
    json!({
        "podcast": podcast,
        "episode": episode,
        "device": "dev",
        "action": "play",
        "position": 30,
        "total": 600,
        "timestamp": "2026-01-01T00:00:00"
    })
}

pub(super) async fn upload_actions(app: &TestApp, user: &TestUser, actions: Value) {
    let uri = format!("/api/2/episodes/{}.json", user.user.username);
    let (status, body) = app.post_json(&user.cookie, &uri, actions).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

pub(super) async fn actions_of(app: &TestApp, user: &TestUser) -> Vec<EpisodeAction> {
    EpisodeActionRepo::list(&app.repo(), user.user.id, None, None, None, None)
        .await
        .unwrap()
}

async fn upload_chapter(app: &TestApp, user: &TestUser, podcast: &str, episode: &str) {
    let uri = format!("/api/2/chapters/{}.json", user.user.username);
    let body = json!({"add": [{"podcast": podcast, "episode": episode, "start": 0, "end": 10, "label": "x"}]});
    let (status, text) = app.post_json(&user.cookie, &uri, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

async fn chapters(app: &TestApp) -> i64 {
    count(app, "SELECT COUNT(*) FROM chapters".into()).await
}

fn chapters_uri(user: &TestUser, podcast: &str, episode: &str) -> String {
    format!(
        "/api/2/chapters/{}.json?podcast={}&episode={}",
        user.user.username,
        enc(podcast),
        enc(episode)
    )
}

/// Test 5: actions and chapters under a provider podcast need access, by the
/// podcast the episode belongs to, and never create an episode there.
#[tokio::test]
async fn episode_actions_and_chapters_follow_access() {
    let (app, u, _, w) = three_users().await;
    let p1 = stored_podcast(&app, "p1").await;
    let tu = feed_token(&app, &u).await;

    // A tokened podcast URL: stored against the canonical podcast, and
    // returned with the uploader's token.
    upload_actions(&app, &u, json!([play(&tokened("p1", &tu), E1)])).await;
    let stored = actions_of(&app, &u).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].podcast_ref_url.as_deref(),
        Some(canon("p1").as_str())
    );
    assert_eq!(episode(&app, stored[0].episode_id).await.podcast_id, p1.id);
    let down = get_json(&app, &u, "/api/2/episodes/u.json?since=0", &[]).await;
    assert_eq!(down["actions"][0]["podcast"], json!(tokened("p1", &tu)));

    // w, without access: the same upload is dropped.
    let tw = feed_token(&app, &w).await;
    upload_actions(&app, &w, json!([play(&tokened("p1", &tw), E1)])).await;
    assert!(actions_of(&app, &w).await.is_empty());

    // w names an ordinary podcast URL with p1's episode: dropped too.
    upload_actions(&app, &w, json!([play(OTHER, E1)])).await;
    assert!(actions_of(&app, &w).await.is_empty());
    let in_progress = get_json(&app, &w, "/api/2/me/in-progress", &[]).await;
    assert_eq!(in_progress, json!([]));
    upload_chapter(&app, &w, OTHER, E1).await;
    assert_eq!(chapters(&app).await, 0);
    let (status, _) = call(
        &app,
        "GET",
        &w.cookie,
        &chapters_uri(&w, OTHER, E1),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // u, with access, the same: stored on p1's episode (a later timestamp,
    // so it is not a duplicate of the first action).
    let mut later = play(OTHER, E1);
    later["timestamp"] = json!("2026-01-02T00:00:00");
    upload_actions(&app, &u, json!([later])).await;
    let stored = actions_of(&app, &u).await;
    assert_eq!(stored.len(), 2);
    assert!(stored.iter().all(|a| a.episode_id == stored[0].episode_id));
    upload_chapter(&app, &u, OTHER, E1).await;
    assert_eq!(chapters(&app).await, 1);
    let (status, _) = call(
        &app,
        "GET",
        &u.cookie,
        &chapters_uri(&u, OTHER, E1),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // An episode p1 does not have: nothing stored, nothing created.
    let new = "https://media.test/p1/new.mp3";
    upload_actions(&app, &u, json!([play(&tokened("p1", &tu), new)])).await;
    upload_chapter(&app, &u, &tokened("p1", &tu), new).await;
    assert_eq!(actions_of(&app, &u).await.len(), 2);
    assert_eq!(chapters(&app).await, 1);
    let created = count(
        &app,
        format!("SELECT COUNT(*) FROM episode_urls WHERE url = '{new}'"),
    )
    .await;
    assert_eq!(created, 0);
    let (status, _) = call(
        &app,
        "GET",
        &u.cookie,
        &chapters_uri(&u, &tokened("p1", &tu), new),
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Test 5: `combined_updates` puts the caller's token on the added podcast
/// and on the podcast of its new episodes, unless the web UI's header asks
/// for canonical.
#[tokio::test]
async fn combined_updates_link_feeds_and_episodes() {
    let (app, u, _, _) = three_users().await;
    let link = tokened("p1", &feed_token(&app, &u).await);
    upload(&app, &u, "dev", &[&link], &[], &[]).await;

    let uri = "/api/2/updates/u/dev.json?since=0";
    let updates = get_json(&app, &u, uri, &[]).await;
    assert_eq!(updates["add"][0]["url"], json!(link));
    let episodes = updates["updates"].as_array().unwrap();
    assert!(!episodes.is_empty(), "p1's episodes are in updates");
    assert!(episodes.iter().all(|e| e["podcast_url"] == json!(link)));
    let updates = get_json(&app, &u, uri, &[CANONICAL]).await;
    assert_eq!(updates["add"][0]["url"], json!(canon("p1")));
    let episodes = updates["updates"].as_array().unwrap();
    assert!(
        episodes
            .iter()
            .all(|e| e["podcast_url"] == json!(canon("p1")))
    );
}

// ---------------------------------------------------------------------------
// 6. Directory and access
// ---------------------------------------------------------------------------

fn podcast_uri(url: &str) -> String {
    format!("/api/2/data/podcast.json?url={}", enc(url))
}

fn episodes_uri(url: &str) -> String {
    format!("/api/2/data/podcast/episodes.json?url={}", enc(url))
}

fn episode_uri(podcast: &str, episode: &str) -> String {
    format!(
        "/api/2/data/episode.json?podcast={}&url={}",
        enc(podcast),
        enc(episode)
    )
}

async fn status_of(app: &TestApp, cookie: &str, uri: &str) -> StatusCode {
    call(app, "GET", cookie, uri, &[], None).await.0
}

/// Test 6: public lists leave provider podcasts out, and every read by URL
/// is checked by the podcast's id.
#[tokio::test]
async fn directory_reads_need_access() {
    let (app, u, _, w) = three_users().await;
    let feed = canon("p1");

    let (_, search) = app.get("", "/search.json?q=Fake").await;
    let (_, top) = app.get("", "/toplist/50.json").await;
    for list in [&search, &top] {
        let urls: Vec<&str> = list
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["url"].as_str())
            .collect();
        assert!(
            urls.iter()
                .all(|url| !url.starts_with("http://rpodder.test/")),
            "{urls:?}"
        );
    }

    for cookie in ["", w.cookie.as_str()] {
        for uri in [
            podcast_uri(&feed),
            episodes_uri(&feed),
            episode_uri(&feed, E1),
        ] {
            assert_eq!(
                status_of(&app, cookie, &uri).await,
                StatusCode::NOT_FOUND,
                "{uri}"
            );
        }
    }
    for uri in [
        podcast_uri(&feed),
        episodes_uri(&feed),
        episode_uri(&feed, E1),
    ] {
        assert_eq!(
            status_of(&app, &u.cookie, &uri).await,
            StatusCode::OK,
            "{uri}"
        );
    }

    // A tokened input is echoed canonical, without the token, and names the
    // plugin (docs/specs/providers-tessere.md); the fake has no icon.
    let link = tokened("p1", &feed_token(&app, &u).await);
    let body = get_json(&app, &u, &podcast_uri(&link), &[]).await;
    assert_eq!(body["url"], json!(feed));
    assert_eq!(
        body["provider"],
        json!({"id": "fake", "name": "Fake", "icon_url": null})
    );
    let body = get_json(&app, &u, &episodes_uri(&link), &[]).await;
    assert_eq!(body["podcast"]["url"], json!(feed));
    assert_eq!(body["podcast"]["provider"]["id"], "fake");
    let body = get_json(&app, &u, &podcast_uri(&feed), &[]).await;
    assert_eq!(body["provider"]["id"], "fake");
    let (status, _) = app.get("", &podcast_uri(&link)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the token is not a login");
    let body = get_json(&app, &u, &episode_uri(&link, E1), &[]).await;
    assert_eq!(body["podcast_url"], json!(feed));
    assert!(!body.to_string().contains("token="));

    // An ordinary podcast echoes exactly what the client sent.
    let other = podcast(&app, OTHER).await;
    stub(&app, &other, "https://feeds.test/o1.mp3").await;
    let asked = "https://FEEDS.test/other.xml";
    let (status, body) = app.get("", &podcast_uri(asked)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["url"], json!(asked));
    assert!(body.get("provider").is_none(), "{body}");
    let (_, body) = app.get("", &episodes_uri(asked)).await;
    assert_eq!(body["podcast"]["url"], json!(asked));
    assert!(body["podcast"].get("provider").is_none(), "{body}");
    let (_, body) = app
        .get("", &episode_uri(asked, "https://feeds.test/o1.mp3"))
        .await;
    assert_eq!(body["podcast_url"], json!(asked));

    // An unknown own feed URL: 404, and no podcast row.
    let nope = tokened("nope", &feed_token(&app, &u).await);
    assert_eq!(
        status_of(&app, &u.cookie, &podcast_uri(&nope)).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(podcast_rows_like(&app, "%/feeds/fake/nope.xml%").await, 0);
}

/// Test 6: a subscriber who loses access gets 404 on reads, and still finds
/// the tokened URL in their own subscriptions.
#[tokio::test]
async fn a_user_who_loses_access_keeps_the_subscription_only() {
    let (app, u, v, _) = three_users().await;
    let link = tokened("p1", &feed_token(&app, &u).await);
    upload(&app, &u, "dev", &[&link], &[], &[]).await;
    settings(
        &app,
        ProviderAccess::Users,
        vec![v.user.id],
        json!({"token": "t"}),
    )
    .await;
    assert_eq!(
        status_of(&app, &u.cookie, &podcast_uri(&canon("p1"))).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_json(&app, &u, "/subscriptions/u/dev.json", &[]).await,
        json!([link])
    );
}

/// Test 6: segments and the cache answer 404 without access, and 200 once a
/// user with access is also subscribed, as for any private feed.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_and_the_cache_need_access_and_a_subscription() {
    let (app, u, _, w) = three_users().await;
    let feed = canon("p1");
    let segments = format!(
        "/api/2/me/segments?podcast={}&episode={}",
        enc(&feed),
        enc(E1)
    );
    let prepare = |user: &TestUser| {
        let cookie = user.cookie.clone();
        let app = &app;
        let feed = feed.clone();
        async move {
            app.post_json(
                &cookie,
                "/api/2/me/cache",
                json!({"podcast": feed, "episode": E1}),
            )
            .await
            .0
        }
    };

    upload(&app, &w, "dev", &[OTHER], &[], &[]).await;
    SubscriptionRepo::subscribe(
        &app.repo(),
        w.user.id,
        device(&app, w.user.id, "repo").await,
        stored_podcast(&app, "p1").await.id,
        &feed,
    )
    .await
    .unwrap();
    assert_eq!(
        status_of(&app, &w.cookie, &segments).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(prepare(&w).await, StatusCode::NOT_FOUND);

    assert_eq!(
        status_of(&app, &u.cookie, &segments).await,
        StatusCode::NOT_FOUND
    );
    upload(&app, &u, "dev", &[&feed], &[], &[]).await;
    assert_eq!(status_of(&app, &u.cookie, &segments).await, StatusCode::OK);
    assert_eq!(prepare(&u).await, StatusCode::OK);
}

/// Test 6: a segment report needs access to the segment's podcast.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segment_reports_need_access() {
    use rpodder_core::repo::SegmentRepo;
    use rpodder_core::types::{EpisodeSegment, SegmentKind};

    let (app, u, _, w) = three_users().await;
    let p1 = stored_podcast(&app, "p1").await;
    let e1 = EpisodeRepo::find_by_url(&app.repo(), p1.id, E1)
        .await
        .unwrap()
        .unwrap();
    let segment = |kind, start_ms, end_ms| EpisodeSegment {
        id: Uuid::now_v7(),
        episode_id: e1.id,
        start_ms,
        end_ms,
        kind,
        confidence: 0.9,
        algo_version: 1,
        created_at: Utc::now(),
    };
    let segs = [
        segment(SegmentKind::Intro, 0, 12_000),
        segment(SegmentKind::Ad, 40_000, 60_000),
        segment(SegmentKind::Outro, 140_000, 149_000),
    ];
    SegmentRepo::replace_for_episode(&app.repo(), e1.id, &segs)
        .await
        .unwrap();
    for user in [&u, &w] {
        SubscriptionRepo::subscribe(
            &app.repo(),
            user.user.id,
            device(&app, user.user.id, "dev").await,
            p1.id,
            &canon("p1"),
        )
        .await
        .unwrap();
    }
    let report = json!({"segment_id": segs[1].id});
    let (status, _) = app
        .post_json(&w.cookie, "/api/2/me/segments/report", report.clone())
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = app
        .post_json(&u.cookie, "/api/2/me/segments/report", report)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Test 6: public lists drop own feed URLs.
#[tokio::test]
async fn lists_drop_provider_podcasts() {
    let (app, u, _, _) = three_users().await;
    let link = tokened("p1", &feed_token(&app, &u).await);
    let (status, _) = app
        .post_json(
            &u.cookie,
            "/api/2/lists/u/create.json",
            json!({"title": "l"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = call(
        &app,
        "PUT",
        &u.cookie,
        "/api/2/lists/u/list/l.json",
        &[],
        Some(json!({"podcasts": [link, OTHER]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = get_json(&app, &u, "/api/2/lists/u/list/l.json", &[]).await;
    let titles: Vec<&str> = list["podcasts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec![OTHER]);
}

/// Test 6: the filters on the user's own data take the tokened feed URL like
/// the canonical one.
#[tokio::test]
async fn own_data_filters_take_the_tokened_url() {
    let (app, u, _, _) = three_users().await;
    let link = tokened("p1", &feed_token(&app, &u).await);
    upload(&app, &u, "dev", &[&link], &[], &[]).await;
    upload_actions(&app, &u, json!([play(&link, E1)])).await;
    let q = enc(&link);

    let actions = get_json(
        &app,
        &u,
        &format!("/api/2/episodes/u.json?since=0&podcast={q}"),
        &[],
    )
    .await;
    assert_eq!(actions["actions"].as_array().unwrap().len(), 1);
    let positions = get_json(&app, &u, &format!("/api/2/me/positions?podcast={q}"), &[]).await;
    assert_eq!(positions[0]["position"], json!(30));
    let holdings = get_json(&app, &u, &format!("/api/2/me/holdings?podcast={q}"), &[]).await;
    assert_eq!(holdings[0]["devices"], json!(["dev"]));
    assert!(!holdings.to_string().contains("token="), "{holdings}");
}

// ---------------------------------------------------------------------------
// 9. Episodes that belong to another podcast, through the upload routes
// ---------------------------------------------------------------------------

/// Test 9: stubs that action uploads create are adopted only when old; an
/// action under the old private URL keeps that URL and is found by the
/// provider feed URL too.
#[tokio::test]
async fn uploaded_stubs_and_old_urls_after_an_adoption() {
    let app = TestApp::new().await;
    let entry = app.register(Arc::new(FakeProvider::default())).await;
    enable(&app, json!({"token": "t"})).await;
    let u = app.create_user("u").await;
    let private = "https://feeds.test/x.xml?token=abc";
    let public = "https://feeds.test/pub.xml";
    let private_podcast = podcast(&app, private).await;
    let e1 = feed_episode(&app, &private_podcast, E1, "Private").await;

    upload_actions(
        &app,
        &u,
        json!([
            play(public, "https://media.test/p2/e1.mp3"),
            play(public, "https://media.test/p1/e3.mp3")
        ]),
    )
    .await;
    let public_podcast = PodcastRepo::find_by_url(&app.repo(), public)
        .await
        .unwrap()
        .unwrap();
    let old = EpisodeRepo::find_by_url(
        &app.repo(),
        public_podcast.id,
        "https://media.test/p2/e1.mp3",
    )
    .await
    .unwrap()
    .unwrap();
    let young = EpisodeRepo::find_by_url(
        &app.repo(),
        public_podcast.id,
        "https://media.test/p1/e3.mp3",
    )
    .await
    .unwrap()
    .unwrap();
    sqlx::query("UPDATE episodes SET created_at = ? WHERE id = ?")
        .bind((Utc::now() - Duration::minutes(10)).to_rfc3339())
        .bind(old.id.to_string())
        .execute(&app.repo().pool)
        .await
        .unwrap();

    let report = sync_now(&app, &entry, false).await.unwrap();
    assert_eq!(report.episodes_adopted, 2, "{report:?}");
    let p1 = stored_podcast(&app, "p1").await;
    let p2 = stored_podcast(&app, "p2").await;
    assert_eq!(episode(&app, e1.id).await.podcast_id, p1.id);
    assert_eq!(episode(&app, old.id).await.podcast_id, p2.id);
    assert_eq!(episode(&app, young.id).await.podcast_id, public_podcast.id);
    assert!(report.episodes_skipped_foreign >= 1, "{report:?}");
    let token = feed_token(&app, &u).await;
    let (_, _, body) = feed(&app, "p2", &token).await;
    assert!(body.contains("https://media.test/p2/e1.mp3"), "{body}");

    // An action for the adopted e1 under its old private URL.
    upload_actions(&app, &u, json!([play(private, E1)])).await;
    let down = get_json(&app, &u, "/api/2/episodes/u.json?since=0", &[]).await;
    let podcasts: Vec<&str> = down["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["episode"] == json!(E1))
        .map(|a| a["podcast"].as_str().unwrap())
        .collect();
    assert_eq!(podcasts, vec![private]);
    let filtered = get_json(
        &app,
        &u,
        &format!(
            "/api/2/episodes/u.json?since=0&podcast={}",
            enc(&canon("p1"))
        ),
        &[],
    )
    .await;
    assert_eq!(filtered["actions"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["actions"][0]["podcast"], json!(private));
}

// ---------------------------------------------------------------------------
// 16. Aliases
// ---------------------------------------------------------------------------

/// Test 16: another URL of a provider podcast is checked by the podcast's id
/// and never accepted for an upload; public podcasts need no auth.
#[tokio::test]
async fn aliases_are_checked_by_the_podcast() {
    let (app, u, _, w) = three_users().await;
    let p1 = stored_podcast(&app, "p1").await;
    let alias = "https://feeds.test/alias.xml";
    PodcastRepo::add_url(&app.repo(), p1.id, alias)
        .await
        .unwrap();

    for uri in [
        podcast_uri(alias),
        episodes_uri(alias),
        episode_uri(alias, E1),
    ] {
        assert_eq!(
            status_of(&app, &w.cookie, &uri).await,
            StatusCode::NOT_FOUND,
            "{uri}"
        );
    }
    assert_eq!(
        status_of(&app, &u.cookie, &podcast_uri(alias)).await,
        StatusCode::OK
    );
    for user in [&u, &w] {
        upload(&app, user, "dev", &[alias], &[], &[]).await;
        assert!(subscriptions(&app, user).await.is_empty());
    }

    // No auth for a public podcast, even with a wrong password.
    podcast(&app, OTHER).await;
    let (status, _, body) = fetch(
        &app,
        &podcast_uri(OTHER),
        &[(header::AUTHORIZATION, basic("u", "wrong").as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
