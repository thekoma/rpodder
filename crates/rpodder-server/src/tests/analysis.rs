//! Audio analysis: `/me/segments`, `has_segments` in the episode list, the
//! chapters mirror, the admin endpoints, request spans and the scheduler.
//! Worker runs over real audio are in `analysis/worker.rs`.
//! Without the `audio-analysis` feature analysis is always off, so the
//! tests that need it on are left out.
#![cfg_attr(not(feature = "audio-analysis"), allow(unused_imports, dead_code))]

#[cfg(feature = "audio-analysis")]
mod copies;
#[cfg(feature = "audio-analysis")]
mod podcast_cuts;
mod reports;
mod requests;
mod up_next;
#[cfg(feature = "audio-analysis")]
mod worker;

use std::sync::{Arc, Mutex};

use axum::{body::Body, http::Request};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::repo::{
    AnalysisRepo, ChapterRepo, DeviceRepo, EpisodeRepo, PodcastRepo, SegmentRepo, SubscriptionRepo,
    UserRepo,
};
use rpodder_core::types::{
    AnalysisJob, Device, DeviceType, Episode, EpisodeSegment, JobOrigin, JobOutcome, JobStatus,
    NewFingerprint, PRIORITY_BACKFILL, PRIORITY_LOW, PRIORITY_PLAYING, Podcast, SegmentKind,
};

use super::{TestApp, TestUser};
use crate::analysis::{AnalysisSettings, scheduler};

const FEED: &str = "http://example.com/analysis.xml";
const PRIVATE_FEED: &str = "http://example.com/paid.xml?token=0123456789abcdef0123456789abcdef";

fn media_url(n: usize) -> String {
    format!("http://media.example/ep{n}.mp3")
}

/// A podcast whose feed counts as read (title, description, a recent check),
/// so no handler fetches it.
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

/// Episode `n` of the podcast, released `n` hours after the first one.
async fn episode(app: &TestApp, podcast: &Podcast, n: usize) -> Episode {
    let repo = app.repo();
    let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, &media_url(n))
        .await
        .unwrap();
    e.title = format!("Episode {n}");
    e.mimetype = Some("audio/mpeg".to_string());
    e.released = Some(Utc::now() - Duration::days(30) + Duration::hours(n as i64));
    EpisodeRepo::update(&repo, &e).await.unwrap();
    e
}

async fn episodes(app: &TestApp, podcast: &Podcast, count: usize) -> Vec<Episode> {
    let mut out = Vec::new();
    for n in 1..=count {
        out.push(episode(app, podcast, n).await);
    }
    out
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

fn segments_uri(feed: &str, episode: &str) -> String {
    format!(
        "/api/2/me/segments?podcast={}&episode={}",
        urlencoding::encode(feed),
        urlencoding::encode(episode)
    )
}

async fn job(app: &TestApp, episode_id: Uuid) -> Option<AnalysisJob> {
    AnalysisRepo::job_for_episode(&app.repo(), episode_id)
        .await
        .unwrap()
}

fn segment(
    episode_id: Uuid,
    kind: SegmentKind,
    start_ms: i64,
    end_ms: i64,
    created_at: DateTime<Utc>,
) -> EpisodeSegment {
    EpisodeSegment {
        id: Uuid::now_v7(),
        episode_id,
        start_ms,
        end_ms,
        kind,
        confidence: 0.9,
        algo_version: 1,
        created_at,
    }
}

async fn admin(app: &TestApp, name: &str) -> TestUser {
    let user = app.create_user(name).await;
    UserRepo::set_admin(&app.repo(), user.user.id, true)
        .await
        .unwrap();
    user
}

fn settings() -> AnalysisSettings {
    let config: crate::config::AppConfig = serde_json::from_value(json!({})).unwrap();
    AnalysisSettings::from(&config)
}

/// Claim the next job and end it with `status`.
async fn claim_and_finish(app: &TestApp, status: JobStatus, reason: &str) -> AnalysisJob {
    let repo = app.repo();
    let now = Utc::now();
    let job = AnalysisRepo::claim_next(&repo, now, now + Duration::minutes(45), PRIORITY_LOW, &[])
        .await
        .unwrap()
        .expect("a queued job");
    let outcome = JobOutcome {
        status,
        reason: Some(reason.to_string()),
        not_before: None,
        analysed_duration_ms: None,
    };
    assert!(
        AnalysisRepo::finish_job(&repo, job.episode_id, job.attempts, &outcome, now)
            .await
            .unwrap()
    );
    job
}

// ---------------------------------------------------------------------------
// /api/2/me/segments
// ---------------------------------------------------------------------------

#[tokio::test]
async fn segments_disabled_by_config() {
    let app = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = app.create_user("alice").await;
    let (status, body) = app
        .get(&alice.cookie, &segments_uri(FEED, &media_url(1)))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"status": "disabled", "reason": null, "analysed_duration_ms": null,
               "algo_version": null, "segments": [], "copy": null})
    );
}

#[cfg(not(feature = "audio-analysis"))]
#[tokio::test]
async fn segments_disabled_without_feature() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (status, body) = app
        .get(&alice.cookie, &segments_uri(FEED, &media_url(1)))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "disabled");
}

#[tokio::test]
async fn segments_requires_auth() {
    let app = TestApp::new().await;
    let (status, _) = app.get("", &segments_uri(FEED, &media_url(1))).await;
    assert_eq!(status, 401);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_unknown_episode_404() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    episode(&app, &p, 1).await;
    let (status, _) = app
        .get(&alice.cookie, &segments_uri(FEED, &media_url(2)))
        .await;
    assert_eq!(status, 404);
    let other = "http://example.com/unknown.xml";
    let (status, _) = app
        .get(&alice.cookie, &segments_uri(other, &media_url(1)))
        .await;
    assert_eq!(status, 404);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_not_subscribed() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let (status, body) = app
        .get(&alice.cookie, &segments_uri(FEED, &media_url(1)))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "unsupported");
    assert_eq!(body["reason"], "not_subscribed");
    assert!(job(&app, e.id).await.is_none());
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_enqueues_priority_one_and_starts_backfill() {
    // A backfill of 3 (the default is 10), so the oldest episode is outside it.
    let app = TestApp::with_config(json!({"analysis_backfill_episodes": 3})).await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let eps = episodes(&app, &p, 5).await;
    subscribe(&app, &alice, &p, FEED).await;

    // The oldest episode is outside the backfill of the newest three.
    let (status, body) = app
        .get(&alice.cookie, &segments_uri(FEED, &media_url(1)))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "queued");
    assert_eq!(body["segments"], json!([]));

    let first = job(&app, eps[0].id)
        .await
        .expect("job for the played episode");
    assert_eq!(first.priority, PRIORITY_PLAYING);
    assert_eq!(
        (first.origin, first.requested_by),
        (JobOrigin::Playing, None)
    );
    assert_eq!(first.sort_rank, 0);
    assert_eq!(first.status, JobStatus::Queued);
    for e in &eps[2..] {
        let backfill = job(&app, e.id).await.expect("backfill job");
        assert_eq!(backfill.priority, PRIORITY_BACKFILL);
        assert_eq!(backfill.origin, JobOrigin::Backfill);
        assert_eq!(backfill.sort_rank, 1, "sort_rank = subscribers");
    }
    assert!(job(&app, eps[1].id).await.is_none());
    let started = AnalysisRepo::analysis_started_at(&app.repo(), p.id)
        .await
        .unwrap();
    assert!(started.is_some());

    // A backfill job asked for by the player is promoted.
    let (_, body) = app
        .get(&alice.cookie, &segments_uri(FEED, &media_url(5)))
        .await;
    assert_eq!(body["status"], "queued");
    assert_eq!(
        job(&app, eps[4].id).await.unwrap().priority,
        PRIORITY_PLAYING
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_rate_limit_falls_back_to_priority_four() {
    // A backfill of 3 (the default is 10): episodes 1..=11 are outside it.
    let app = TestApp::with_config(json!({"analysis_backfill_episodes": 3})).await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    // 14 episodes: the newest 3 are the backfill, 1..=11 are asked for.
    let eps = episodes(&app, &p, 14).await;
    subscribe(&app, &alice, &p, FEED).await;
    let ask = |n: usize| {
        let app = app.clone();
        let cookie = alice.cookie.clone();
        async move {
            let (status, body) = app.get(&cookie, &segments_uri(FEED, &media_url(n))).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["status"], "queued", "{body}");
        }
    };

    for n in 1..=5 {
        ask(n).await;
    }
    // Polls of jobs already at priority 1 take no token.
    for _ in 0..3 {
        for n in 1..=5 {
            ask(n).await;
        }
    }
    for n in 6..=10 {
        ask(n).await;
    }
    for e in &eps[..10] {
        assert_eq!(job(&app, e.id).await.unwrap().priority, PRIORITY_PLAYING);
    }
    // The 11th new episode within the hour goes in at priority 4, and
    // polling it again does not promote it.
    ask(11).await;
    ask(11).await;
    assert_eq!(job(&app, eps[10].id).await.unwrap().priority, PRIORITY_LOW);
    assert_eq!(job(&app, eps[10].id).await.unwrap().sort_rank, 0);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_private_feed_hidden_from_non_subscriber() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let p = podcast(&app, PRIVATE_FEED).await;
    let e = episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, PRIVATE_FEED).await;
    let (status, _) = app
        .get(&bob.cookie, &segments_uri(PRIVATE_FEED, &media_url(1)))
        .await;
    assert_eq!(status, 404);
    // Bob's request queued nothing for the episode.
    assert!(job(&app, e.id).await.is_none());
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_private_feed_visible_to_subscriber() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, PRIVATE_FEED).await;
    let e = episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, PRIVATE_FEED).await;
    let repo = app.repo();
    let segs = [segment(e.id, SegmentKind::Ad, 40_000, 60_000, Utc::now())];
    SegmentRepo::replace_for_episode(&repo, e.id, &segs)
        .await
        .unwrap();

    let (status, body) = app
        .get(&alice.cookie, &segments_uri(PRIVATE_FEED, &media_url(1)))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["segments"][0]["kind"], "ad");
    assert_eq!(body["segments"][0]["start_ms"], 40_000);
    assert_eq!(body["algo_version"], 1);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_refuses_episode_not_in_feed() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    // Three feed episodes, so the backfill has what it needs.
    episodes(&app, &p, 3).await;
    subscribe(&app, &alice, &p, FEED).await;
    // An episode that only exists because a client reported an action on it.
    let planted = "http://attacker.example/x.mp3";
    let action = json!([{"podcast": FEED, "episode": planted, "action": "download",
                         "timestamp": "2026-11-30T10:00:00"}]);
    let (status, body) = app
        .post_json(&alice.cookie, "/api/2/episodes/alice.json", action)
        .await;
    assert_eq!(status, 200, "{body}");
    let episode = EpisodeRepo::find_by_url(&app.repo(), p.id, planted)
        .await
        .unwrap()
        .expect("created by the upload");

    let (status, body) = app.get(&alice.cookie, &segments_uri(FEED, planted)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "unsupported");
    assert_eq!(body["reason"], "not_in_feed");
    assert!(job(&app, episode.id).await.is_none(), "no download queued");
}

/// A podcast known under a clean URL and a tokenized alias is private
/// whichever address the request uses.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn aliased_private_podcast_hidden_from_non_subscriber() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let repo = app.repo();
    let p = podcast(&app, FEED).await;
    PodcastRepo::add_url(&repo, p.id, PRIVATE_FEED)
        .await
        .unwrap();
    let e = episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, PRIVATE_FEED).await;
    let segs = [segment(e.id, SegmentKind::Ad, 40_000, 60_000, Utc::now())];
    SegmentRepo::replace_for_episode(&repo, e.id, &segs)
        .await
        .unwrap();
    let ep_url = media_url(1);

    // Bob, not subscribed, asks through the clean alias.
    let (status, _) = app.get(&bob.cookie, &segments_uri(FEED, &ep_url)).await;
    assert_eq!(status, 404);
    let (status, body) = app
        .get(&bob.cookie, &chapters_uri("bob", FEED, &ep_url, None))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(chapter_list(&body), vec![]);
    let hidden = vec![("Episode 1".to_string(), false)];
    assert_eq!(has_segments(&app, &bob.cookie, FEED).await, hidden);
    assert_eq!(has_segments(&app, "", FEED).await, hidden);
    assert!(job(&app, e.id).await.is_none());

    // Alice, subscribed, sees them through either address.
    let (status, body) = app.get(&alice.cookie, &segments_uri(FEED, &ep_url)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["segments"][0]["kind"], "ad");
    let (_, body) = app
        .get(&alice.cookie, &chapters_uri("alice", FEED, &ep_url, None))
        .await;
    assert_eq!(chapter_list(&body), vec![(40, 60, "Ad".to_string(), true)]);
    assert_eq!(
        has_segments(&app, &alice.cookie, FEED).await,
        vec![("Episode 1".to_string(), true)]
    );
}

// ---------------------------------------------------------------------------
// has_segments in episodes.json
// ---------------------------------------------------------------------------

async fn has_segments(app: &TestApp, cookie: &str, feed: &str) -> Vec<(String, bool)> {
    let uri = format!(
        "/api/2/data/podcast/episodes.json?url={}",
        urlencoding::encode(feed)
    );
    let (status, body) = app.get(cookie, &uri).await;
    assert_eq!(status, 200, "{body}");
    let mut out: Vec<(String, bool)> = body["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let flag = e["has_segments"].as_bool().expect("always serialized");
            (e["title"].as_str().unwrap().to_string(), flag)
        })
        .collect();
    out.sort();
    out
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn episodes_json_has_segments() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let repo = app.repo();

    let public = podcast(&app, FEED).await;
    let eps = episodes(&app, &public, 2).await;
    let segs = [segment(
        eps[0].id,
        SegmentKind::Intro,
        0,
        12_000,
        Utc::now(),
    )];
    SegmentRepo::replace_for_episode(&repo, eps[0].id, &segs)
        .await
        .unwrap();
    let expected = vec![
        ("Episode 1".to_string(), true),
        ("Episode 2".to_string(), false),
    ];
    assert_eq!(has_segments(&app, &alice.cookie, FEED).await, expected);
    assert_eq!(has_segments(&app, "", FEED).await, expected);

    // A private-looking feed: only a logged-in subscriber learns of them.
    let paid = podcast(&app, PRIVATE_FEED).await;
    let (mut e, _) =
        EpisodeRepo::get_or_create_for_url(&repo, paid.id, "http://media.example/paid.mp3")
            .await
            .unwrap();
    e.title = "Paid".to_string();
    EpisodeRepo::update(&repo, &e).await.unwrap();
    let segs = [segment(e.id, SegmentKind::Ad, 40_000, 60_000, Utc::now())];
    SegmentRepo::replace_for_episode(&repo, e.id, &segs)
        .await
        .unwrap();
    subscribe(&app, &alice, &paid, PRIVATE_FEED).await;
    let hidden = vec![("Paid".to_string(), false)];
    assert_eq!(has_segments(&app, "", PRIVATE_FEED).await, hidden);
    assert_eq!(has_segments(&app, &bob.cookie, PRIVATE_FEED).await, hidden);
    assert_eq!(
        has_segments(&app, &alice.cookie, PRIVATE_FEED).await,
        vec![("Paid".to_string(), true)]
    );
}

#[tokio::test]
async fn episodes_json_has_segments_false_when_disabled() {
    let app = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let segs = [segment(e.id, SegmentKind::Intro, 0, 12_000, Utc::now())];
    SegmentRepo::replace_for_episode(&app.repo(), e.id, &segs)
        .await
        .unwrap();
    assert_eq!(
        has_segments(&app, &alice.cookie, FEED).await,
        vec![("Episode 1".to_string(), false)]
    );
}

// ---------------------------------------------------------------------------
// Chapters mirror
// ---------------------------------------------------------------------------

fn chapters_uri(user: &str, feed: &str, episode: &str, since: Option<i64>) -> String {
    let mut uri = format!(
        "/api/2/chapters/{user}.json?podcast={}&episode={}",
        urlencoding::encode(feed),
        urlencoding::encode(episode)
    );
    if let Some(since) = since {
        uri.push_str(&format!("&since={since}"));
    }
    uri
}

fn chapter_list(body: &Value) -> Vec<(i64, i64, String, bool)> {
    body["chapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["start"].as_i64().unwrap(),
                c["end"].as_i64().unwrap(),
                c["label"].as_str().unwrap().to_string(),
                c["advertisement"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn chapters_mirror_segments() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let ep_url = media_url(1);
    let now = Utc::now();
    let segs = [
        segment(
            e.id,
            SegmentKind::Intro,
            800,
            12_000,
            now - Duration::hours(2),
        ),
        segment(e.id, SegmentKind::Unknown, 70_000, 80_000, now),
        segment(e.id, SegmentKind::Ad, 40_000, 60_500, now),
    ];
    SegmentRepo::replace_for_episode(&app.repo(), e.id, &segs)
        .await
        .unwrap();

    let post = |add: Value| {
        let app = app.clone();
        let cookie = alice.cookie.clone();
        async move {
            let (status, body) = app
                .post_json(
                    &cookie,
                    "/api/2/chapters/alice.json",
                    json!({ "add": [add] }),
                )
                .await;
            assert_eq!(status, 200, "{body}");
        }
    };
    post(json!({"podcast": FEED, "episode": ep_url, "start": 100, "end": 120, "label": "Mine"}))
        .await;

    let (status, body) = app
        .get(&alice.cookie, &chapters_uri("alice", FEED, &ep_url, None))
        .await;
    assert_eq!(status, 200, "{body}");
    let all = vec![
        (100, 120, "Mine".to_string(), false),
        (0, 12, "Intro".to_string(), false),
        (40, 61, "Ad".to_string(), true),
    ];
    assert_eq!(chapter_list(&body), all);

    // `since` filters mirrored segments by when they were found.
    let since = (now - Duration::hours(1)).timestamp();
    let (_, body) = app
        .get(
            &alice.cookie,
            &chapters_uri("alice", FEED, &ep_url, Some(since)),
        )
        .await;
    assert_eq!(
        chapter_list(&body),
        vec![
            (100, 120, "Mine".to_string(), false),
            (40, 61, "Ad".to_string(), true)
        ]
    );

    // Writing back a mirrored entry creates no user chapter.
    post(
        json!({"podcast": FEED, "episode": ep_url, "start": 40, "end": 61, "label": "Ad",
                "advertisement": true}),
    )
    .await;
    let own = ChapterRepo::list_for_episode(&app.repo(), alice.user.id, e.id, None)
        .await
        .unwrap();
    assert_eq!(own.len(), 1, "only the user's own chapter is stored");
    let (_, body) = app
        .get(&alice.cookie, &chapters_uri("alice", FEED, &ep_url, None))
        .await;
    assert_eq!(chapter_list(&body), all);

    // Another user's chapters path is still refused.
    let (status, _) = app
        .get(&alice.cookie, &chapters_uri("bob", FEED, &ep_url, None))
        .await;
    assert_eq!(status, 403);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn chapters_mirror_hidden_for_private_non_subscriber() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let p = podcast(&app, PRIVATE_FEED).await;
    let e = episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, PRIVATE_FEED).await;
    let segs = [segment(e.id, SegmentKind::Ad, 40_000, 60_000, Utc::now())];
    SegmentRepo::replace_for_episode(&app.repo(), e.id, &segs)
        .await
        .unwrap();
    let ep_url = media_url(1);

    let (status, body) = app
        .get(
            &bob.cookie,
            &chapters_uri("bob", PRIVATE_FEED, &ep_url, None),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(chapter_list(&body), vec![]);

    let (_, body) = app
        .get(
            &alice.cookie,
            &chapters_uri("alice", PRIVATE_FEED, &ep_url, None),
        )
        .await;
    assert_eq!(chapter_list(&body), vec![(40, 60, "Ad".to_string(), true)]);
}

// ---------------------------------------------------------------------------
// Admin
// ---------------------------------------------------------------------------

#[tokio::test]
async fn admin_analysis_requires_admin() {
    let app = TestApp::new().await;
    let bob = app.create_user("bob").await;
    let root = admin(&app, "root").await;
    for (method, uri) in [
        ("GET", "/api/admin/analysis"),
        ("POST", "/api/admin/analysis/reanalyse"),
        ("POST", "/api/admin/analysis/purge"),
    ] {
        for (cookie, expected) in [("", 401), (bob.cookie.as_str(), 403)] {
            let req = Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap();
            let (status, _, _) = app.send_full(req).await;
            assert_eq!(status, expected, "{method} {uri} as {cookie:?}");
        }
    }
    let (status, body) = app.get(&root.cookie, "/api/admin/analysis").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["enabled"], cfg!(feature = "audio-analysis"));
    assert_eq!(body["workers"], 1);
    assert_eq!(body["daily_cap_bytes"], Value::Null);
    assert_eq!(body["queued"], 0);
    assert_eq!(body["bytes_today"], 0);
    assert_eq!(body["recent_errors"], json!([]));
}

async fn admin_post(app: &TestApp, admin: &TestUser, uri: &str) -> (u16, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("cookie", &admin.cookie)
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = app.send_full(req).await;
    (status.as_u16(), body)
}

#[tokio::test]
async fn admin_reanalyse_and_purge() {
    let app = TestApp::new().await;
    let root = admin(&app, "root").await;
    let repo = app.repo();
    let p = podcast(&app, FEED).await;
    let eps = episodes(&app, &p, 3).await;
    let now = Utc::now();
    for e in &eps[..2] {
        AnalysisRepo::enqueue(
            &repo,
            e.id,
            p.id,
            PRIORITY_BACKFILL,
            0,
            JobOrigin::Backfill,
            None,
            now,
        )
        .await
        .unwrap();
    }
    claim_and_finish(&app, JobStatus::Failed, "http_404").await;
    claim_and_finish(&app, JobStatus::Unsupported, "not_audio").await;

    let (_, body) = app.get(&root.cookie, "/api/admin/analysis").await;
    assert_eq!(body["failed"], 1);
    assert_eq!(body["unsupported"], 1);
    let errors = body["recent_errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    assert!(
        errors
            .iter()
            .all(|e| e["podcast_title"] == p.title.as_str())
    );

    let feed = urlencoding::encode(FEED);
    let (status, body) = admin_post(
        &app,
        &root,
        &format!("/api/admin/analysis/reanalyse?podcast={feed}"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"requeued": 2}));
    let requeued = job(&app, eps[0].id).await.unwrap();
    assert_eq!(requeued.status, JobStatus::Queued);
    assert_eq!(requeued.attempts, 0);
    assert_eq!(requeued.reason, None);

    // An unknown podcast is 404, never "all".
    let unknown = urlencoding::encode("http://example.com/nope.xml");
    for action in ["reanalyse", "purge"] {
        let uri = format!("/api/admin/analysis/{action}?podcast={unknown}");
        assert_eq!(admin_post(&app, &root, &uri).await.0, 404, "{action}");
        let uri = format!("/api/admin/analysis/{action}?podcast=");
        assert_eq!(admin_post(&app, &root, &uri).await.0, 404, "{action} empty");
    }
    assert!(job(&app, eps[0].id).await.is_some());

    let segs = [segment(eps[2].id, SegmentKind::Ad, 40_000, 60_000, now)];
    SegmentRepo::replace_for_episode(&repo, eps[2].id, &segs)
        .await
        .unwrap();
    let (status, body) = admin_post(
        &app,
        &root,
        &format!("/api/admin/analysis/purge?podcast={feed}"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["purged"].as_u64().unwrap() >= 3, "{body}");
    assert!(job(&app, eps[0].id).await.is_none());
    let left = SegmentRepo::list_for_episode(&repo, eps[2].id)
        .await
        .unwrap();
    assert!(left.is_empty());

    let (status, body) = admin_post(&app, &root, "/api/admin/analysis/reanalyse").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"requeued": 0}));
}

// ---------------------------------------------------------------------------
// Request logging
// ---------------------------------------------------------------------------

/// Records the fields of every new span.
#[derive(Clone, Default)]
struct SpanFields(Arc<Mutex<String>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for SpanFields {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct Visitor<'a>(&'a mut String);
        impl tracing::field::Visit for Visitor<'_> {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!("{}={:?};", field.name(), value));
            }
        }
        let mut out = self.0.lock().unwrap();
        attrs.record(&mut Visitor(&mut out));
    }
}

#[test]
fn trace_span_has_no_query() {
    use tracing_subscriber::layer::SubscriberExt;
    let fields = SpanFields::default();
    let subscriber = tracing_subscriber::registry().with(fields.clone());
    let req = Request::builder()
        .uri("/api/2/me/segments?podcast=http%3A%2F%2Fx%2Ffeed%3Ftoken%3Dsecret&episode=e")
        .body(Body::empty())
        .unwrap();
    tracing::subscriber::with_default(subscriber, || {
        let _span = crate::request_span(&req);
    });
    let recorded = fields.0.lock().unwrap().clone();
    assert!(recorded.contains("path=/api/2/me/segments;"), "{recorded}");
    assert!(recorded.contains("method=GET;"), "{recorded}");
    assert!(!recorded.contains("secret"), "{recorded}");
    assert!(!recorded.contains('?'), "{recorded}");
}

// ---------------------------------------------------------------------------
// Scheduler
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ensure_skips_unread_podcast() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let repo = app.repo();
    let (p, _) = PodcastRepo::get_or_create_for_url(&repo, FEED)
        .await
        .unwrap();
    assert!(p.last_update.is_none());
    episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, FEED).await;

    let n = scheduler::ensure_jobs_for_podcast(&app.db, &settings(), p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 0);
    let started = AnalysisRepo::analysis_started_at(&repo, p.id)
        .await
        .unwrap();
    assert!(started.is_none());
}

#[tokio::test]
async fn ensure_tops_up_failed_backfill() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let repo = app.repo();
    let p = podcast(&app, FEED).await;
    let eps = episodes(&app, &p, 6).await;
    subscribe(&app, &alice, &p, FEED).await;
    // A backfill of 3 (the default is 10), so the top-up has room.
    let s = AnalysisSettings {
        backfill: 3,
        ..settings()
    };

    let n = scheduler::ensure_jobs_for_podcast(&app.db, &s, p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 3, "the newest three");
    // A second pass inserts nothing: the backfill is still queued.
    let n = scheduler::ensure_jobs_for_podcast(&app.db, &s, p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 0);

    // Two backfill jobs end with a fingerprint, one fails.
    let now = Utc::now();
    let mut failed = None;
    for _ in 0..3 {
        let job =
            AnalysisRepo::claim_next(&repo, now, now + Duration::minutes(45), PRIORITY_LOW, &[])
                .await
                .unwrap()
                .unwrap();
        let outcome = if failed.is_none() {
            failed = Some(job.episode_id);
            JobOutcome {
                status: JobStatus::Failed,
                reason: Some("http_404".into()),
                not_before: None,
                analysed_duration_ms: None,
            }
        } else {
            let fp = NewFingerprint {
                episode_id: job.episode_id,
                podcast_id: p.id,
                private: false,
                algo_version: 1,
                duration_ms: 150_000,
                content_length: None,
                etag: None,
                fingerprint: vec![0; 400],
                energy: vec![0; 100],
            };
            let stored = AnalysisRepo::store_fingerprint(&repo, &fp, &[], job.attempts, now)
                .await
                .unwrap();
            assert!(stored.is_some());
            JobOutcome {
                status: JobStatus::Done,
                reason: None,
                not_before: None,
                analysed_duration_ms: Some(150_000),
            }
        };
        AnalysisRepo::finish_job(&repo, job.episode_id, job.attempts, &outcome, now)
            .await
            .unwrap();
    }
    assert_eq!(SegmentRepo::analysed_count(&repo, p.id).await.unwrap(), 2);

    let n = scheduler::ensure_jobs_for_podcast(&app.db, &s, p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 1, "one extra job tops the podcast up to three");
    // The newest episode without a job: episode 3.
    let extra = job(&app, eps[2].id).await.expect("top-up job");
    assert_eq!(extra.priority, PRIORITY_BACKFILL);
    assert_eq!(extra.status, JobStatus::Queued);
    let n = scheduler::ensure_jobs_for_podcast(&app.db, &s, p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 0, "nothing more while the top-up is queued");
}

#[tokio::test]
async fn ensure_ignores_episodes_not_in_feed() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let repo = app.repo();
    let p = podcast(&app, FEED).await;
    let dated = episodes(&app, &p, 2).await;
    // A feed item without date or type: still from the feed (it has a guid).
    let (mut undated, _) =
        EpisodeRepo::get_or_create_for_url(&repo, p.id, "http://media.example/undated.mp3")
            .await
            .unwrap();
    undated.guid = Some("undated".to_string());
    EpisodeRepo::update(&repo, &undated).await.unwrap();
    // Episodes created later by episode-action uploads (URL only). Undated
    // and newer, they would fill the backfill window ahead of `undated`.
    let mut planted = Vec::new();
    for n in 0..12 {
        let url = format!("http://attacker.example/{n}.mp3");
        let (e, _) = EpisodeRepo::get_or_create_for_url(&repo, p.id, &url)
            .await
            .unwrap();
        planted.push(e.id);
    }
    subscribe(&app, &alice, &p, FEED).await;
    let s = settings();

    let n = scheduler::ensure_jobs_for_podcast(&app.db, &s, p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 3);
    for e in dated.iter().chain([&undated]) {
        assert!(job(&app, e.id).await.is_some(), "feed episode backfilled");
    }
    for id in &planted {
        assert!(
            job(&app, *id).await.is_none(),
            "action-created episode queued"
        );
    }

    // One more uploaded after the podcast entered analysis: not queued as new.
    let action = json!([{"podcast": FEED, "episode": "http://attacker.example/late.mp3",
                         "action": "download", "timestamp": "2026-11-30T10:00:00"}]);
    let (status, body) = app
        .post_json(&alice.cookie, "/api/2/episodes/alice.json", action)
        .await;
    assert_eq!(status, 200, "{body}");
    let n = scheduler::ensure_jobs_for_podcast(&app.db, &s, p.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(n, 0);
}
