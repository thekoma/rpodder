//! Analysis on request (docs/specs/analysis-requests-phase1.md):
//! `POST /api/2/me/analysis/requests` and the `analysis` object of
//! `episodes.json`, through the real router.
#![cfg_attr(not(feature = "audio-analysis"), allow(unused_imports, dead_code))]

use std::collections::HashMap;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use base64::Engine as _;
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::repo::{AnalysisRepo, SegmentRepo};
use rpodder_core::types::{
    JobOrigin, JobOutcome, JobStatus, NewFingerprint, PRIORITY_BACKFILL, PRIORITY_LOW,
    PRIORITY_NEW, PRIORITY_PLAYING, PRIORITY_SOON, Podcast, REQUEST_RANK, SegmentKind,
};

use super::{
    FEED, PRIVATE_FEED, TestApp, TestUser, episode, episodes, job, media_url, podcast, segment,
    subscribe,
};
use crate::analysis::{budget, resumes_at};

const REQUESTS: &str = "/api/2/me/analysis/requests";

async fn post(app: &TestApp, cookie: &str, body: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(REQUESTS)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, json) = app.send_full(req).await;
    (status, json)
}

async fn request(app: &TestApp, user: &TestUser, n: usize, following: u8) -> (StatusCode, Value) {
    let body = json!({"podcast": FEED, "episode": media_url(n), "following": following});
    post(app, &user.cookie, &body.to_string()).await
}

/// A read podcast with `count` episodes the user subscribes to. Its analysis
/// marker is set, so the automatic backfill stays out of the way.
async fn subscribed(app: &TestApp, user: &TestUser, count: usize) -> (Podcast, Vec<Uuid>) {
    let p = podcast(app, FEED).await;
    let ids = episodes(app, &p, count)
        .await
        .into_iter()
        .map(|e| e.id)
        .collect();
    subscribe(app, user, &p, FEED).await;
    AnalysisRepo::mark_analysis_started(&app.repo(), p.id, Utc::now())
        .await
        .unwrap();
    (p, ids)
}

async fn enqueue(
    app: &TestApp,
    p: &Podcast,
    episode_id: Uuid,
    (priority, origin): (i16, JobOrigin),
    requested_by: Option<Uuid>,
) {
    let inserted = AnalysisRepo::enqueue(
        &app.repo(),
        episode_id,
        p.id,
        priority,
        0,
        origin,
        requested_by,
        Utc::now(),
    )
    .await
    .unwrap();
    assert!(inserted);
}

fn queued(n: u64) -> Value {
    json!({"result": "queued", "queued": n, "deferred": null})
}

#[tokio::test]
async fn request_requires_auth() {
    let app = TestApp::new().await;
    let body = json!({"podcast": FEED, "episode": media_url(1)}).to_string();
    let (status, _) = post(&app, "", &body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn request_disabled_404() {
    let app = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = app.create_user("alice").await;
    subscribed(&app, &alice, 1).await;
    let (status, _) = request(&app, &alice, 1, 0).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_unknown_episode_404() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    subscribed(&app, &alice, 1).await;
    let (status, _) = request(&app, &alice, 2, 0).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let body = json!({"podcast": "http://example.com/nope.xml", "episode": media_url(1)});
    let (status, _) = post(&app, &alice.cookie, &body.to_string()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_not_subscribed_403() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let (_, ids) = subscribed(&app, &alice, 1).await;
    let (status, _) = request(&app, &bob, 1, 0).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(job(&app, ids[0]).await.is_none());
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_private_not_subscribed_404() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let p = podcast(&app, PRIVATE_FEED).await;
    let e = episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, PRIVATE_FEED).await;
    let body = json!({"podcast": PRIVATE_FEED, "episode": media_url(1)}).to_string();
    let (status, _) = post(&app, &bob.cookie, &body).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(job(&app, e.id).await.is_none());
    let (status, json) = post(&app, &alice.cookie, &body).await;
    assert_eq!((status, json), (StatusCode::OK, queued(1)));
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_bad_body_400() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    subscribed(&app, &alice, 1).await;
    let ep = media_url(1);
    let bodies = [
        "nope".to_string(),
        String::new(),
        json!({"podcast": FEED}).to_string(),
        json!({"episode": ep}).to_string(),
        json!({"podcast": FEED, "episode": ep, "following": 6}).to_string(),
        json!({"podcast": FEED, "episode": ep, "following": -1}).to_string(),
        json!({"podcast": FEED, "episode": ep, "following": "5"}).to_string(),
        json!({"podcast": FEED, "episode": ep, "following": 1.5}).to_string(),
        format!(r#"{{"podcast": "{FEED}", "episode": "{ep}", "following": 5.0}}"#),
    ];
    for body in bodies {
        let (status, _) = post(&app, &alice.cookie, &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_queues_soon_with_origin_requester_and_rank() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, ids) = subscribed(&app, &alice, 3).await;
    let (status, json) = request(&app, &alice, 1, 0).await;
    assert_eq!((status, json), (StatusCode::OK, queued(1)));
    let j = job(&app, ids[0]).await.expect("queued");
    assert_eq!(j.status, JobStatus::Queued);
    assert_eq!(j.priority, PRIORITY_SOON);
    assert_eq!(j.sort_rank, REQUEST_RANK);
    assert_eq!(j.origin, JobOrigin::Request);
    assert_eq!(j.requested_by, Some(alice.user.id));
    // Nothing else was requested.
    assert!(job(&app, ids[1]).await.is_none());
}

/// Round 4 #2: the request is enqueued before the backfill, so the first
/// request on a podcast gets "soon" and is charged even for its newest
/// episode; the backfill then takes the others. A feed never read gives
/// `unsupported`.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_first_on_podcast_comes_before_backfill() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let ids: Vec<Uuid> = episodes(&app, &p, 4).await.iter().map(|e| e.id).collect();
    subscribe(&app, &alice, &p, FEED).await;

    let (_, json) = request(&app, &alice, 4, 0).await;
    assert_eq!(json, queued(1));
    let newest = job(&app, ids[3]).await.unwrap();
    assert_eq!(
        (newest.priority, newest.origin, newest.requested_by),
        (PRIORITY_SOON, JobOrigin::Request, Some(alice.user.id))
    );
    for id in &ids[1..3] {
        let j = job(&app, *id).await.expect("backfilled");
        assert_eq!(
            (j.priority, j.origin),
            (PRIORITY_BACKFILL, JobOrigin::Backfill)
        );
    }

    let unread = "http://example.com/unread.xml";
    let (q, _) = rpodder_core::repo::PodcastRepo::get_or_create_for_url(&app.repo(), unread)
        .await
        .unwrap();
    episode(&app, &q, 9).await;
    subscribe(&app, &alice, &q, unread).await;
    let body = json!({"podcast": unread, "episode": media_url(9)}).to_string();
    let (_, json) = post(&app, &alice.cookie, &body).await;
    assert_eq!(json["result"], "unsupported", "{json}");
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_again_is_already() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    subscribed(&app, &alice, 2).await;
    assert_eq!(request(&app, &alice, 1, 0).await.1, queued(1));
    let (status, json) = request(&app, &alice, 1, 0).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json,
        json!({"result": "already", "queued": 0, "deferred": null})
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_on_queued_job_is_already_and_not_promoted() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, ids) = subscribed(&app, &alice, 2).await;
    let backfill = (PRIORITY_BACKFILL, JobOrigin::Backfill);
    enqueue(&app, &p, ids[0], backfill, None).await;
    let (_, json) = request(&app, &alice, 1, 0).await;
    assert_eq!(json["result"], "already");
    let j = job(&app, ids[0]).await.unwrap();
    assert_eq!(j.priority, PRIORITY_BACKFILL);
    assert_eq!(j.origin, JobOrigin::Backfill);
    assert_eq!(j.requested_by, None);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_following_queues_next_at_backfill_in_order() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, ids) = subscribed(&app, &alice, 8).await;
    // Episode 4 already has a job: skipped, and it counts toward the 5.
    enqueue(&app, &p, ids[3], (PRIORITY_NEW, JobOrigin::New), None).await;

    let (status, json) = request(&app, &alice, 2, 5).await;
    assert_eq!((status, json), (StatusCode::OK, queued(5)));
    let clicked = job(&app, ids[1]).await.unwrap();
    assert_eq!(
        (clicked.priority, clicked.sort_rank),
        (PRIORITY_SOON, REQUEST_RANK)
    );
    let mut last_rank = REQUEST_RANK;
    for (n, i) in [(3, 0), (5, 2), (6, 3), (7, 4)] {
        let j = job(&app, ids[n - 1])
            .await
            .unwrap_or_else(|| panic!("episode {n}"));
        assert_eq!(j.priority, PRIORITY_BACKFILL, "episode {n}");
        assert_eq!(j.sort_rank, REQUEST_RANK - 1 - i, "episode {n}");
        assert!(j.sort_rank < last_rank, "ranks decrease in podcast order");
        last_rank = j.sort_rank;
        assert_eq!(
            (j.origin, j.requested_by),
            (JobOrigin::Request, Some(alice.user.id))
        );
    }
    let skipped = job(&app, ids[3]).await.unwrap();
    assert_eq!(
        (skipped.priority, skipped.requested_by),
        (PRIORITY_NEW, None)
    );
    assert!(job(&app, ids[7]).await.is_none(), "beyond the next 5");
    assert!(
        job(&app, ids[0]).await.is_none(),
        "older episodes are not touched"
    );

    // From episode 6, the next ones stop at the newest.
    let (_, json) = request(&app, &alice, 6, 5).await;
    assert_eq!(json, queued(1));
    let newest = job(&app, ids[7]).await.unwrap();
    assert_eq!(
        (newest.priority, newest.sort_rank),
        (PRIORITY_BACKFILL, REQUEST_RANK - 2)
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_unsupported_still_queues_following() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, ids) = subscribed(&app, &alice, 7).await;
    // Episode 1 is a video: dated, from the feed, not analysable.
    let repo = app.repo();
    let mut video = rpodder_core::repo::EpisodeRepo::find_by_id(&repo, ids[0])
        .await
        .unwrap()
        .unwrap();
    video.mimetype = Some("video/mp4".to_string());
    rpodder_core::repo::EpisodeRepo::update(&repo, &video)
        .await
        .unwrap();

    let (_, json) = request(&app, &alice, 1, 0).await;
    assert_eq!(
        json,
        json!({"result": "unsupported", "queued": 0, "deferred": null})
    );
    let (_, json) = request(&app, &alice, 1, 5).await;
    assert_eq!(json, queued(5));
    assert!(job(&app, ids[0]).await.is_none());
    for id in &ids[1..6] {
        assert!(job(&app, *id).await.is_some());
    }
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_reports_user_cap_deferral() {
    let app = TestApp::with_config(json!({"analysis_user_daily_mb": 1})).await;
    let alice = app.create_user("alice").await;
    subscribed(&app, &alice, 2).await;
    let today = Utc::now().date_naive();
    budget::add(alice.user.id, today, 2 * 1024 * 1024);
    let (status, json) = request(&app, &alice, 1, 0).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json,
        json!({"result": "queued", "queued": 1,
               "deferred": {"reason": "user_cap", "resumes_at": resumes_at(today)}})
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_reports_instance_cap_deferral() {
    // Both caps reached: the instance's is reported, as in the worker.
    let config = json!({"analysis_daily_mb": 1, "analysis_user_daily_mb": 1});
    let app = TestApp::with_config(config).await;
    let alice = app.create_user("alice").await;
    subscribed(&app, &alice, 2).await;
    let today = Utc::now().date_naive();
    AnalysisRepo::add_usage(&app.repo(), today, 2 * 1024 * 1024)
        .await
        .unwrap();
    budget::add(alice.user.id, today, 2 * 1024 * 1024);
    let (_, json) = request(&app, &alice, 1, 0).await;
    assert_eq!(json["deferred"]["reason"], "instance_cap", "{json}");
    assert_eq!(json["deferred"]["resumes_at"], resumes_at(today).as_str());
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn request_over_queue_limit_429() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (p, ids) = subscribed(&app, &alice, 21).await;
    let request_job = (PRIORITY_BACKFILL, JobOrigin::Request);
    for id in &ids[..20] {
        enqueue(&app, &p, *id, request_job, Some(alice.user.id)).await;
    }
    let (status, _) = request(&app, &alice, 21, 0).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(job(&app, ids[20]).await.is_none());
}

// ---------------------------------------------------------------------------
// The `analysis` object of episodes.json
// ---------------------------------------------------------------------------

/// The whole episodes.json body for `FEED`.
pub(super) async fn page_of(app: &TestApp, headers: &[(header::HeaderName, String)]) -> Value {
    page_at(app, headers, 0).await
}

/// Page `page` of episodes.json for `FEED`.
pub(super) async fn page_at(
    app: &TestApp,
    headers: &[(header::HeaderName, String)],
    page: i64,
) -> Value {
    let uri = format!(
        "/api/2/data/podcast/episodes.json?url={}&page={page}",
        urlencoding::encode(FEED)
    );
    let mut req = Request::builder().uri(uri);
    for (name, value) in headers {
        req = req.header(name, value);
    }
    let (status, _, json) = app.send_full(req.body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json
}

/// The page has no `cut_summary` and no episode with a `cut_map`.
fn assert_no_cuts(page: &Value) {
    assert!(page.get("cut_summary").is_none(), "{page}");
    assert!(
        page["episodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("cut_map").is_none()),
        "{page}"
    );
}

/// Stores an intro 0–5 000 on the episode, so a `cut_map` would exist.
async fn intro_on(app: &TestApp, episode_id: Uuid) {
    let intro = segment(episode_id, SegmentKind::Intro, 0, 5_000, Utc::now());
    SegmentRepo::replace_for_episode(&app.repo(), episode_id, &[intro])
        .await
        .unwrap();
}

/// The `analysis` object of each episode by title (`Null` when absent).
async fn analysis_of(
    app: &TestApp,
    headers: &[(header::HeaderName, String)],
) -> HashMap<String, Value> {
    page_of(app, headers).await["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let title = e["title"].as_str().unwrap().to_string();
            (title, e.get("analysis").cloned().unwrap_or(Value::Null))
        })
        .collect()
}

pub(super) fn cookie(user: &TestUser) -> Vec<(header::HeaderName, String)> {
    vec![(header::COOKIE, user.cookie.clone())]
}

pub(super) fn basic(username: &str) -> Vec<(header::HeaderName, String)> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{username}:pass"));
    vec![(header::AUTHORIZATION, format!("Basic {encoded}"))]
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn episodes_json_analysis_ignores_basic_auth() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, ids) = subscribed(&app, &alice, 1).await;
    let views = analysis_of(&app, &basic("alice")).await;
    assert_eq!(
        views["Episode 1"],
        Value::Null,
        "Basic Auth alone gives no field"
    );
    let views = analysis_of(&app, &cookie(&alice)).await;
    assert_eq!(views["Episode 1"]["state"], "none");
    intro_on(&app, ids[0]).await;
    assert_no_cuts(&page_of(&app, &basic("alice")).await);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn episodes_json_analysis_with_private_directory() {
    let app = TestApp::with_config(json!({"public_directory": false})).await;
    let alice = app.create_user("alice").await;
    let (_, ids) = subscribed(&app, &alice, 1).await;
    let views = analysis_of(&app, &basic("alice")).await;
    assert_eq!(
        views["Episode 1"],
        json!({"state": "none", "analysable": true})
    );
    intro_on(&app, ids[0]).await;
    let page = page_of(&app, &basic("alice")).await;
    assert_eq!(page["cut_summary"]["episodes"], 1, "{page}");
    let first = &page["episodes"][0];
    assert_eq!(first["title"], "Episode 1");
    assert_eq!(
        first["cut_map"]["cuts"].as_array().unwrap().len(),
        1,
        "{page}"
    );
}

/// Claim the job just queued for `episode_id` at priority 1.
async fn claim(app: &TestApp, p: &Podcast, episode_id: Uuid) -> i32 {
    enqueue(
        app,
        p,
        episode_id,
        (PRIORITY_PLAYING, JobOrigin::Playing),
        None,
    )
    .await;
    let now = Utc::now();
    let repo = app.repo();
    let j = AnalysisRepo::claim_next(&repo, now, now + Duration::minutes(45), PRIORITY_LOW, &[])
        .await
        .unwrap()
        .expect("claimable");
    assert_eq!(j.episode_id, episode_id);
    j.attempts
}

/// Run a job for `episode_id` to `status`; a done one stores a fingerprint.
pub(super) async fn finished(
    app: &TestApp,
    p: &Podcast,
    episode_id: Uuid,
    status: JobStatus,
    reason: Option<&str>,
) {
    let attempts = claim(app, p, episode_id).await;
    let repo = app.repo();
    let now = Utc::now();
    if status == JobStatus::Done {
        let fp = NewFingerprint {
            episode_id,
            podcast_id: p.id,
            private: false,
            algo_version: 1,
            duration_ms: 150_000,
            content_length: None,
            etag: None,
            fingerprint: vec![0; 400],
            energy: vec![0; 100],
        };
        AnalysisRepo::store_fingerprint(&repo, &fp, &[], attempts, now)
            .await
            .unwrap()
            .expect("stored");
    }
    let outcome = JobOutcome {
        status,
        reason: reason.map(str::to_string),
        not_before: None,
        analysed_duration_ms: Some(150_000),
    };
    assert!(
        AnalysisRepo::finish_job(&repo, episode_id, attempts, &outcome, now)
            .await
            .unwrap()
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn episodes_json_analysis_states() {
    let app = TestApp::with_config(json!({"analysis_user_daily_mb": 1})).await;
    let alice = app.create_user("alice").await;
    let (p, ids) = subscribed(&app, &alice, 9).await;
    let today = Utc::now().date_naive();
    let view = |state: &str| json!({"state": state, "analysable": true});

    // Claimed ones first (claims take the best queued job).
    claim(&app, &p, ids[3]).await;
    finished(&app, &p, ids[4], JobStatus::Done, None).await;
    finished(&app, &p, ids[5], JobStatus::Done, None).await;
    finished(&app, &p, ids[7], JobStatus::Failed, Some("http_404")).await;
    finished(&app, &p, ids[8], JobStatus::Unsupported, Some("not_audio")).await;
    let now = Utc::now();
    let segs = [
        segment(ids[4], SegmentKind::Intro, 0, 12_000, now),
        segment(ids[4], SegmentKind::Ad, 40_000, 60_000, now),
    ];
    SegmentRepo::replace_for_episode(&app.repo(), ids[4], &segs)
        .await
        .unwrap();
    // Queued: an automatic one, and alice's request while she is over her cap.
    enqueue(&app, &p, ids[1], (PRIORITY_NEW, JobOrigin::New), None).await;
    let request_job = (PRIORITY_SOON, JobOrigin::Request);
    enqueue(&app, &p, ids[2], request_job, Some(alice.user.id)).await;
    budget::add(alice.user.id, today, 2 * 1024 * 1024);

    // Two analysed episodes: the podcast is still learning.
    let views = analysis_of(&app, &cookie(&alice)).await;
    assert_eq!(views["Episode 1"], view("none"));
    assert_eq!(views["Episode 2"], view("queued"));
    assert_eq!(
        views["Episode 3"],
        json!({"state": "waiting", "analysable": true, "reason": "user_cap",
               "resumes_at": resumes_at(today)})
    );
    assert_eq!(views["Episode 4"], view("running"));
    assert_eq!(
        views["Episode 5"],
        json!({"state": "learning", "analysable": true, "segments": 2})
    );
    assert_eq!(
        views["Episode 6"],
        json!({"state": "learning", "analysable": true, "segments": 0})
    );
    assert_eq!(
        views["Episode 8"],
        json!({"state": "failed", "analysable": true, "reason": "http_404"})
    );
    assert_eq!(
        views["Episode 9"],
        json!({"state": "unsupported", "analysable": true, "reason": "not_audio"})
    );

    // A third analysed episode ends the learning.
    finished(&app, &p, ids[6], JobStatus::Done, None).await;
    let views = analysis_of(&app, &cookie(&alice)).await;
    assert_eq!(
        views["Episode 5"],
        json!({"state": "done", "analysable": true, "segments": 2})
    );
    assert_eq!(
        views["Episode 7"],
        json!({"state": "done", "analysable": true, "segments": 0})
    );

    // The instance's cap holds every queued job above priority 1.
    let app = TestApp::with_config(json!({"analysis_daily_mb": 1})).await;
    let alice = app.create_user("alice").await;
    let (p, ids) = subscribed(&app, &alice, 2).await;
    enqueue(&app, &p, ids[0], (PRIORITY_NEW, JobOrigin::New), None).await;
    enqueue(
        &app,
        &p,
        ids[1],
        (PRIORITY_PLAYING, JobOrigin::Playing),
        None,
    )
    .await;
    AnalysisRepo::add_usage(&app.repo(), today, 2 * 1024 * 1024)
        .await
        .unwrap();
    let views = analysis_of(&app, &cookie(&alice)).await;
    assert_eq!(
        views["Episode 1"],
        json!({"state": "waiting", "analysable": true, "reason": "instance_cap",
               "resumes_at": resumes_at(today)})
    );
    assert_eq!(views["Episode 2"], view("queued"));
}

#[tokio::test]
async fn episodes_json_analysis_hidden_for_anonymous_non_subscriber_and_disabled() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let (_, ids) = subscribed(&app, &alice, 1).await;
    assert_eq!(analysis_of(&app, &[]).await["Episode 1"], Value::Null);
    assert_eq!(
        analysis_of(&app, &cookie(&bob)).await["Episode 1"],
        Value::Null
    );
    intro_on(&app, ids[0]).await;
    assert_no_cuts(&page_of(&app, &[]).await);
    assert_no_cuts(&page_of(&app, &cookie(&bob)).await);

    let off = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = off.create_user("alice").await;
    let (_, ids) = subscribed(&off, &alice, 1).await;
    assert_eq!(
        analysis_of(&off, &cookie(&alice)).await["Episode 1"],
        Value::Null
    );
    intro_on(&off, ids[0]).await;
    assert_no_cuts(&page_of(&off, &cookie(&alice)).await);
}
