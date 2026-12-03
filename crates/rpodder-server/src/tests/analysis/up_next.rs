//! Up next (docs/specs/player-phase-c.md): `/api/2/me/up-next` through the
//! real router, and the analysis of the head of the list (FR-21).
#![cfg_attr(not(feature = "audio-analysis"), allow(unused_imports, dead_code))]

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use base64::Engine as _;
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, DeviceRepo, EpisodeRepo, SubscriptionRepo, UpNextRepo};
use rpodder_core::types::{
    Device, DeviceType, Episode, JobOrigin, JobStatus, PRIORITY_BACKFILL, PRIORITY_LOW,
    PRIORITY_SOON, Podcast, REQUEST_RANK, UP_NEXT_MAX, UpNextAt,
};

use super::{
    FEED, PRIVATE_FEED, TestApp, TestUser, claim_and_finish, episode, episodes, job, media_url,
    podcast,
};

const UP_NEXT: &str = "/api/2/me/up-next";
const OTHER_FEED: &str = "http://example.com/other.xml";
const OTHER_EPISODE: &str = "http://media.example/other1.mp3";

async fn send(
    app: &TestApp,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Option<String>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    if body.is_some() {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    let req = req.body(body.map_or_else(Body::empty, Body::from)).unwrap();
    let (status, _, json) = app.send_full(req).await;
    (status, json)
}

async fn add_url(
    app: &TestApp,
    user: &TestUser,
    feed: &str,
    episode: &str,
    at: &str,
) -> (StatusCode, Value) {
    let body = json!({"podcast": feed, "episode": episode, "at": at});
    send(app, &user.cookie, "POST", UP_NEXT, Some(body.to_string())).await
}

async fn add(app: &TestApp, user: &TestUser, n: usize, at: &str) -> (StatusCode, Value) {
    add_url(app, user, FEED, &media_url(n), at).await
}

async fn reorder(app: &TestApp, user: &TestUser, ids: &[Uuid]) -> (StatusCode, Value) {
    let body = json!({ "episode_ids": ids });
    send(app, &user.cookie, "PUT", UP_NEXT, Some(body.to_string())).await
}

async fn remove(app: &TestApp, user: &TestUser, id: &str) -> (StatusCode, Value) {
    let uri = format!("{UP_NEXT}/{id}");
    send(app, &user.cookie, "DELETE", &uri, None).await
}

async fn list(app: &TestApp, user: &TestUser) -> Vec<Uuid> {
    let (status, body) = send(app, &user.cookie, "GET", UP_NEXT, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ids(&body)
}

/// The list's episode ids, in order.
fn ids(body: &Value) -> Vec<Uuid> {
    body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| i["episode_id"].as_str().unwrap().parse().unwrap())
        .collect()
}

/// Follow `podcast` on the user's "up-next" device; returns the device id.
async fn follow(app: &TestApp, user: &TestUser, podcast: &Podcast, url: &str) -> Uuid {
    let repo = app.repo();
    let now = Utc::now();
    let device = DeviceRepo::upsert(
        &repo,
        &Device {
            id: Uuid::now_v7(),
            user_id: user.user.id,
            device_id: "up-next".to_string(),
            caption: String::new(),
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
    device.id
}

/// The read podcast of `FEED` with `count` audio episodes that `user`
/// follows. With `marked`, its analysis has started, so no backfill gets in
/// the way.
async fn followed(
    app: &TestApp,
    user: &TestUser,
    count: usize,
    marked: bool,
) -> (Podcast, Vec<Episode>) {
    let p = podcast(app, FEED).await;
    let eps = episodes(app, &p, count).await;
    follow(app, user, &p, FEED).await;
    if marked {
        AnalysisRepo::mark_analysis_started(&app.repo(), p.id, Utc::now())
            .await
            .unwrap();
    }
    (p, eps)
}

/// The podcast of `OTHER_FEED` with one audio episode at `OTHER_EPISODE`.
async fn other_podcast(app: &TestApp) -> (Podcast, Episode) {
    let p = podcast(app, OTHER_FEED).await;
    let repo = app.repo();
    let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, p.id, OTHER_EPISODE)
        .await
        .unwrap();
    e.mimetype = Some("audio/mpeg".to_string());
    EpisodeRepo::update(&repo, &e).await.unwrap();
    (p, e)
}

// ---------------------------------------------------------------------------
// Routes, auth and validation (every build)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn up_next_requires_auth_and_accepts_basic_auth() {
    let app = TestApp::new().await;
    let item = format!("{UP_NEXT}/{}", Uuid::now_v7());
    for (method, uri) in [
        ("GET", UP_NEXT),
        ("POST", UP_NEXT),
        ("PUT", UP_NEXT),
        ("DELETE", UP_NEXT),
        ("DELETE", item.as_str()),
    ] {
        let (status, _) = send(&app, "", method, uri, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }

    let alice = app.create_user("alice").await;
    followed(&app, &alice, 1, true).await;
    let (status, by_cookie) = add(&app, &alice, 1, "end").await;
    assert_eq!(status, StatusCode::OK, "{by_cookie}");
    let encoded = base64::engine::general_purpose::STANDARD.encode("alice:pass");
    let req = Request::builder()
        .uri(UP_NEXT)
        .header(header::AUTHORIZATION, format!("Basic {encoded}"))
        .body(Body::empty())
        .unwrap();
    let (status, _, by_basic) = app.send_full(req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&by_basic), ids(&by_cookie));
}

#[tokio::test]
async fn post_validates_and_reports_the_result() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let (p, eps) = followed(&app, &alice, 3, true).await;

    for body in [
        "not json".to_string(),
        json!({"podcast": FEED, "episode": media_url(1)}).to_string(),
        json!({"podcast": FEED, "episode": media_url(1), "at": "top"}).to_string(),
    ] {
        let (status, _) = send(&app, &alice.cookie, "POST", UP_NEXT, Some(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let (status, _) = add(&app, &alice, 9, "end").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown episode");
    let (status, _) = add(&app, &bob, 1, "end").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "not subscribed");

    // A private feed the caller does not follow is unknown to them.
    let paid = podcast(&app, PRIVATE_FEED).await;
    episode(&app, &paid, 7).await;
    follow(&app, &alice, &paid, PRIVATE_FEED).await;
    let (status, _) = add_url(&app, &bob, PRIVATE_FEED, &media_url(7), "end").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "private feed");
    assert!(list(&app, &bob).await.is_empty());

    // A link-only item: its URL is the web page, not media.
    let mut page = eps[2].clone();
    page.mimetype = None;
    page.link = Some(media_url(3));
    EpisodeRepo::update(&app.repo(), &page).await.unwrap();
    let (status, _) = add(&app, &alice, 3, "end").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, body) = add(&app, &alice, 1, "end").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"], "added");
    assert_eq!(body["max"], json!(UP_NEXT_MAX));
    let item = &body["items"][0];
    assert_eq!(item["podcast_id"], json!(p.id));
    assert_eq!(item["podcast_url"], json!(FEED));
    assert_eq!(item["podcast_title"], json!(p.title));
    assert_eq!(item["episode_url"], json!(media_url(1)));
    assert_eq!(item["title"], json!("Episode 1"));
    let (_, body) = add(&app, &alice, 2, "end").await;
    assert_eq!(body["result"], "added");
    let (_, body) = add(&app, &alice, 2, "next").await;
    assert_eq!(body["result"], "moved");
    assert_eq!(ids(&body), vec![eps[1].id, eps[0].id]);
    let (_, body) = add(&app, &alice, 2, "next").await;
    assert_eq!(body["result"], "unchanged");
    let (_, body) = add(&app, &alice, 1, "end").await;
    assert_eq!(body["result"], "unchanged");
}

#[tokio::test]
async fn post_409_when_full() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, _) = followed(&app, &alice, 1, true).await;
    let repo = app.repo();
    for n in 0..UP_NEXT_MAX {
        let url = format!("http://media.example/full{n}.mp3");
        let (e, _) = EpisodeRepo::get_or_create_for_url(&repo, p.id, &url)
            .await
            .unwrap();
        let user = alice.user.id;
        UpNextRepo::up_next_add(&repo, user, e.id, UpNextAt::End, UP_NEXT_MAX, Utc::now())
            .await
            .unwrap();
    }
    let (status, _) = add(&app, &alice, 1, "end").await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn get_put_delete_return_the_callers_list() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let (p, eps) = followed(&app, &alice, 4, true).await;
    follow(&app, &bob, &p, FEED).await;
    for n in 1..=3 {
        add(&app, &alice, n, "end").await;
    }
    // Bob's only item is an episode Alice does not have.
    let (_, body) = add(&app, &bob, 4, "end").await;
    let bobs = ids(&body);
    assert_eq!(bobs, vec![eps[3].id]);

    assert_eq!(
        list(&app, &alice).await,
        vec![eps[0].id, eps[1].id, eps[2].id]
    );

    let (status, body) = reorder(&app, &alice, &[eps[2].id, eps[0].id]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&body), vec![eps[2].id, eps[0].id, eps[1].id]);
    let too_many: Vec<Uuid> = (0..=2 * UP_NEXT_MAX).map(|_| Uuid::now_v7()).collect();
    let (status, _) = reorder(&app, &alice, &too_many).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body = json!({"episode_ids": ["not-a-uuid"]}).to_string();
    let (status, _) = send(&app, &alice.cookie, "PUT", UP_NEXT, Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Repeats and another user's id are dropped; Bob's list is untouched.
    let (_, body) = reorder(&app, &alice, &[eps[1].id, bobs[0], eps[1].id]).await;
    assert_eq!(ids(&body), vec![eps[1].id, eps[2].id, eps[0].id]);
    assert_eq!(list(&app, &bob).await, bobs);

    let (status, _) = remove(&app, &alice, "nope").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = remove(&app, &alice, &eps[2].id.to_string()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&body), vec![eps[1].id, eps[0].id]);
    let (status, _) = remove(&app, &alice, &eps[2].id.to_string()).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "an id not in the list is not an error"
    );

    // Alice deleting Bob's item by id leaves it.
    remove(&app, &alice, &bobs[0].to_string()).await;
    assert_eq!(list(&app, &bob).await, bobs);

    let (status, body) = send(&app, &alice.cookie, "DELETE", UP_NEXT, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(ids(&body).is_empty());
    assert_eq!(list(&app, &bob).await, bobs);
}

#[tokio::test]
async fn hidden_items_stay_stored_until_deleted() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, eps) = followed(&app, &alice, 2, true).await;
    let (other, theirs) = other_podcast(&app).await;
    let device = follow(&app, &alice, &other, OTHER_FEED).await;
    add(&app, &alice, 1, "end").await;
    let (status, body) = add_url(&app, &alice, OTHER_FEED, OTHER_EPISODE, "end").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    add(&app, &alice, 2, "end").await;

    SubscriptionRepo::unsubscribe(&app.repo(), alice.user.id, device, other.id)
        .await
        .unwrap();
    assert_eq!(list(&app, &alice).await, vec![eps[0].id, eps[1].id]);
    // A PUT naming only the visible items keeps the hidden one stored, after them.
    let (_, body) = reorder(&app, &alice, &[eps[1].id, eps[0].id]).await;
    assert_eq!(ids(&body), vec![eps[1].id, eps[0].id]);
    follow(&app, &alice, &other, OTHER_FEED).await;
    assert_eq!(
        list(&app, &alice).await,
        vec![eps[1].id, eps[0].id, theirs.id]
    );

    // Deleting a hidden item works, and it does not come back.
    SubscriptionRepo::unsubscribe(&app.repo(), alice.user.id, device, other.id)
        .await
        .unwrap();
    let (status, _) = remove(&app, &alice, &theirs.id.to_string()).await;
    assert_eq!(status, StatusCode::OK);
    follow(&app, &alice, &other, OTHER_FEED).await;
    assert_eq!(list(&app, &alice).await, vec![eps[1].id, eps[0].id]);
}

#[tokio::test]
async fn analysis_off_queues_nothing() {
    let app = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = app.create_user("alice").await;
    let (_, eps) = followed(&app, &alice, 2, false).await;
    let (status, body) = add(&app, &alice, 1, "end").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["items"][0].get("analysis").is_none(), "{body}");
    assert!(job(&app, eps[0].id).await.is_none());
}

// ---------------------------------------------------------------------------
// The head of the list is queued for analysis (needs the analysis feature)
// ---------------------------------------------------------------------------

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn head_items_are_queued_with_origin_queue() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, eps) = followed(&app, &alice, 6, true).await;
    let mut last = Value::Null;
    for n in 1..=4 {
        let (status, body) = add(&app, &alice, n, "end").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        last = body;
    }
    for (i, e) in eps[..3].iter().enumerate() {
        let j = job(&app, e.id).await.expect("head item queued");
        assert_eq!(j.origin, JobOrigin::Queue);
        assert_eq!(j.priority, PRIORITY_SOON);
        assert_eq!(j.requested_by, Some(alice.user.id));
        assert_eq!(j.sort_rank, REQUEST_RANK - i as i64);
        assert_eq!(last["items"][i]["analysis"]["state"], "queued", "{last}");
    }
    assert!(job(&app, eps[3].id).await.is_none(), "4th item not queued");

    // A queued backfill job of a new head item is promoted and keeps its origin.
    AnalysisRepo::enqueue(
        &app.repo(),
        eps[4].id,
        p.id,
        PRIORITY_BACKFILL,
        0,
        JobOrigin::Backfill,
        None,
        Utc::now(),
    )
    .await
    .unwrap();
    add(&app, &alice, 5, "next").await;
    let promoted = job(&app, eps[4].id).await.unwrap();
    assert_eq!(promoted.priority, PRIORITY_SOON);
    assert_eq!(
        (promoted.origin, promoted.requested_by),
        (JobOrigin::Backfill, None)
    );
    // Episode 3 moved down to 4th and keeps its job.
    assert!(job(&app, eps[2].id).await.is_some());
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn done_jobs_are_left_alone() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, eps) = followed(&app, &alice, 1, true).await;
    AnalysisRepo::enqueue(
        &app.repo(),
        eps[0].id,
        p.id,
        PRIORITY_LOW,
        0,
        JobOrigin::New,
        None,
        Utc::now(),
    )
    .await
    .unwrap();
    claim_and_finish(&app, JobStatus::Done, "ok").await;
    add(&app, &alice, 1, "end").await;
    let j = job(&app, eps[0].id).await.unwrap();
    assert_eq!(
        (j.status, j.priority, j.origin),
        (JobStatus::Done, PRIORITY_LOW, JobOrigin::New)
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn nothing_new_is_queued_at_the_request_limit() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, eps) = followed(&app, &alice, 21, true).await;
    for e in &eps[1..] {
        AnalysisRepo::enqueue(
            &app.repo(),
            e.id,
            p.id,
            PRIORITY_BACKFILL,
            0,
            JobOrigin::Request,
            Some(alice.user.id),
            Utc::now(),
        )
        .await
        .unwrap();
    }
    let (status, _) = add(&app, &alice, 1, "end").await;
    assert_eq!(status, StatusCode::OK);
    assert!(job(&app, eps[0].id).await.is_none());
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn first_add_starts_the_podcasts_backfill() {
    let app = TestApp::with_config(json!({"analysis_backfill_episodes": 3})).await;
    let alice = app.create_user("alice").await;
    let (p, eps) = followed(&app, &alice, 5, false).await;
    add(&app, &alice, 1, "end").await;
    let first = job(&app, eps[0].id).await.expect("the added episode");
    assert_eq!(first.origin, JobOrigin::Queue);
    for e in &eps[2..] {
        let backfill = job(&app, e.id).await.expect("backfill job");
        assert_eq!(backfill.origin, JobOrigin::Backfill);
    }
    let started = AnalysisRepo::analysis_started_at(&app.repo(), p.id)
        .await
        .unwrap();
    assert!(started.is_some());
}
