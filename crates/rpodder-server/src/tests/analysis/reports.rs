//! Shared reports of wrongly marked segments (docs/specs/skip-segments-phase2-3.md,
//! phase 3): `POST`/`DELETE /api/2/me/segments/report`, the report flags in
//! `/me/segments`, the chapters mirror, the admin view and the metric.
#![cfg_attr(not(feature = "audio-analysis"), allow(unused_imports, dead_code))]

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_core::repo::{ChapterRepo, DeviceRepo, PodcastRepo, SegmentRepo, SubscriptionRepo};
use rpodder_core::types::{Episode, EpisodeSegment, SegmentKind};

use super::{
    FEED, PRIVATE_FEED, TestApp, admin, chapter_list, chapters_uri, episode, media_url, podcast,
    segment, segments_uri, subscribe,
};
use crate::state::AppState;

const REPORT: &str = "/api/2/me/segments/report";

async fn send_report(app: &TestApp, cookie: &str, method: &str, body: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(REPORT)
        .header("cookie", cookie)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, json) = app.send_full(req).await;
    (status, json)
}

fn body(segment_id: Uuid) -> String {
    json!({ "segment_id": segment_id }).to_string()
}

async fn report(app: &TestApp, cookie: &str, segment_id: Uuid) -> StatusCode {
    send_report(app, cookie, "POST", &body(segment_id)).await.0
}

/// Store an intro (0–12 s), an ad (40–60 s) and an outro (140–149 s).
async fn three_segments(app: &TestApp, e: &Episode) -> [EpisodeSegment; 3] {
    let now = Utc::now();
    let segs = [
        segment(e.id, SegmentKind::Intro, 0, 12_000, now),
        segment(e.id, SegmentKind::Ad, 40_000, 60_000, now),
        segment(e.id, SegmentKind::Outro, 140_000, 149_000, now),
    ];
    SegmentRepo::replace_for_episode(&app.repo(), e.id, &segs)
        .await
        .unwrap();
    segs
}

async fn report_count(app: &TestApp) -> i64 {
    SegmentRepo::report_count(&app.repo()).await.unwrap()
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segment_report_and_withdraw() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let [_, ad, _] = three_segments(&app, &e).await;

    for _ in 0..2 {
        let (status, json) = send_report(&app, &alice.cookie, "POST", &body(ad.id)).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(json, json!({"reported": true}));
    }
    assert_eq!(report_count(&app).await, 1);
    for _ in 0..2 {
        let (status, json) = send_report(&app, &alice.cookie, "DELETE", &body(ad.id)).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert_eq!(json, json!({"reported": false}));
    }
    assert_eq!(report_count(&app).await, 0);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segment_report_not_found_cases() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let unknown = body(Uuid::now_v7());
    let (status, _) = send_report(&app, &alice.cookie, "POST", &unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "POST unknown segment");
    // Withdrawing only deletes the caller's own row, so it reveals nothing.
    let (status, json) = send_report(&app, &alice.cookie, "DELETE", &unknown).await;
    assert_eq!(status, StatusCode::OK, "DELETE unknown segment");
    assert_eq!(json, json!({"reported": false}));

    // A private feed, and a podcast with a clean URL and a tokenized alias.
    let paid = podcast(&app, PRIVATE_FEED).await;
    let clean = "http://example.com/aliased.xml";
    let aliased = podcast(&app, clean).await;
    PodcastRepo::add_url(
        &app.repo(),
        aliased.id,
        &format!("{clean}?token=abcdef0123456789abcdef"),
    )
    .await
    .unwrap();
    for (n, (p, url)) in [(&paid, PRIVATE_FEED), (&aliased, clean)]
        .into_iter()
        .enumerate()
    {
        let e = episode(&app, p, n + 1).await;
        let [_, ad, _] = three_segments(&app, &e).await;
        subscribe(&app, &alice, p, url).await;
        let (status, _) = send_report(&app, &bob.cookie, "POST", &body(ad.id)).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "POST as a non-subscriber of {url}"
        );
        assert_eq!(
            report(&app, &alice.cookie, ad.id).await,
            StatusCode::OK,
            "{url}"
        );
    }
    assert_eq!(report_count(&app).await, 2);
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segment_report_bad_body() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    for method in ["POST", "DELETE"] {
        for bad in [
            "nope",
            "",
            "{}",
            "{\"segment_id\": 7}",
            "{\"segment_id\": \"not-a-uuid\"}",
        ] {
            let (status, _) = send_report(&app, &alice.cookie, method, bad).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {bad:?}");
        }
    }
}

#[tokio::test]
async fn segment_report_requires_auth() {
    let app = TestApp::new().await;
    for method in ["POST", "DELETE"] {
        let (status, _) = send_report(&app, "", method, &body(Uuid::now_v7())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method}");
    }
}

#[tokio::test]
async fn segment_report_disabled() {
    let app = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let [_, ad, _] = three_segments(&app, &e).await;
    let (status, _) = send_report(&app, &alice.cookie, "POST", &body(ad.id)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "POST");
    // A report made before analysis was switched off can still be withdrawn.
    let (status, json) = send_report(&app, &alice.cookie, "DELETE", &body(ad.id)).await;
    assert_eq!(status, StatusCode::OK, "DELETE");
    assert_eq!(json, json!({"reported": false}));
    assert_eq!(report_count(&app).await, 0);
}

/// A user who unsubscribed from a private feed can still withdraw the report
/// they made while subscribed, so it stops counting towards suppression.
#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segment_report_withdraw_after_unsubscribe() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let paid = podcast(&app, PRIVATE_FEED).await;
    let e = episode(&app, &paid, 1).await;
    let [_, ad, _] = three_segments(&app, &e).await;
    subscribe(&app, &alice, &paid, PRIVATE_FEED).await;
    assert_eq!(report(&app, &alice.cookie, ad.id).await, StatusCode::OK);
    assert_eq!(report_count(&app).await, 1);

    let repo = app.repo();
    let device = DeviceRepo::find_by_uid(&repo, alice.user.id, "phone")
        .await
        .unwrap()
        .expect("device created by subscribe");
    SubscriptionRepo::unsubscribe(&repo, alice.user.id, device.id, paid.id)
        .await
        .unwrap();
    assert_eq!(
        report(&app, &alice.cookie, ad.id).await,
        StatusCode::NOT_FOUND
    );

    let (status, json) = send_report(&app, &alice.cookie, "DELETE", &body(ad.id)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json, json!({"reported": false}));
    assert_eq!(report_count(&app).await, 0);
}

/// (reported_by_me, suppressed) of each segment in the user's `/me/segments`.
async fn flags(app: &TestApp, cookie: &str) -> Vec<(String, bool, bool)> {
    let (status, json) = app.get(cookie, &segments_uri(FEED, &media_url(1))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["kind"].as_str().unwrap().to_string(),
                s["reported_by_me"].as_bool().expect("always present"),
                s["suppressed"].as_bool().expect("always present"),
            )
        })
        .collect()
}

fn expect(flags: [(bool, bool); 3]) -> Vec<(String, bool, bool)> {
    ["intro", "ad", "outro"]
        .iter()
        .zip(flags)
        .map(|(kind, (mine, suppressed))| (kind.to_string(), mine, suppressed))
        .collect()
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn segments_report_flags_two_users_then_admin() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let root = admin(&app, "root").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let [intro, ad, _] = three_segments(&app, &e).await;
    let none = (false, false);

    assert_eq!(report(&app, &alice.cookie, ad.id).await, StatusCode::OK);
    assert_eq!(
        flags(&app, &alice.cookie).await,
        expect([none, (true, false), none])
    );
    assert_eq!(flags(&app, &bob.cookie).await, expect([none, none, none]));

    // A second user suppresses it; nobody learns who reported.
    assert_eq!(report(&app, &bob.cookie, ad.id).await, StatusCode::OK);
    assert_eq!(
        flags(&app, &alice.cookie).await,
        expect([none, (true, true), none])
    );
    assert_eq!(
        flags(&app, &root.cookie).await,
        expect([none, (false, true), none])
    );

    // One admin is enough.
    assert_eq!(report(&app, &root.cookie, intro.id).await, StatusCode::OK);
    assert_eq!(
        flags(&app, &bob.cookie).await,
        expect([(false, true), (true, true), none])
    );
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn chapters_mirror_skips_reported_and_suppressed() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let root = admin(&app, "root").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let [_, ad, outro] = three_segments(&app, &e).await;
    let ep_url = media_url(1);
    let chapters = |user: &'static str, cookie: String| {
        let app = app.clone();
        let ep_url = ep_url.clone();
        async move {
            let (status, json) = app
                .get(&cookie, &chapters_uri(user, FEED, &ep_url, None))
                .await;
            assert_eq!(status, StatusCode::OK, "{json}");
            chapter_list(&json)
                .into_iter()
                .map(|(_, _, label, _)| label)
                .collect::<Vec<_>>()
        }
    };

    assert_eq!(report(&app, &alice.cookie, ad.id).await, StatusCode::OK);
    assert_eq!(
        chapters("alice", alice.cookie.clone()).await,
        ["Intro", "Outro"]
    );
    assert_eq!(
        chapters("bob", bob.cookie.clone()).await,
        ["Intro", "Ad", "Outro"]
    );

    // Suppressed by an admin: gone for everyone.
    assert_eq!(report(&app, &root.cookie, outro.id).await, StatusCode::OK);
    assert_eq!(chapters("alice", alice.cookie.clone()).await, ["Intro"]);
    assert_eq!(chapters("bob", bob.cookie.clone()).await, ["Intro", "Ad"]);

    // The echo filter still compares against every segment: writing back the
    // ad alice reported creates no chapter.
    let add = json!({"add": [{"podcast": FEED, "episode": ep_url, "start": 40, "end": 60,
                              "label": "Ad", "advertisement": true}]});
    let (status, json) = app
        .post_json(&alice.cookie, "/api/2/chapters/alice.json", add)
        .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let own = ChapterRepo::list_for_episode(&app.repo(), alice.user.id, e.id, None)
        .await
        .unwrap();
    assert!(own.is_empty(), "an echo became a user chapter");
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn admin_recent_reports() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let root = admin(&app, "root").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let [_, ad, _] = three_segments(&app, &e).await;

    let (_, json) = app.get(&root.cookie, "/api/admin/analysis").await;
    assert_eq!(json["recent_reports"], json!([]));
    assert_eq!(report(&app, &alice.cookie, ad.id).await, StatusCode::OK);
    let (status, json) = app.get(&root.cookie, "/api/admin/analysis").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let reports = json["recent_reports"].as_array().unwrap();
    assert_eq!(reports.len(), 1, "{json}");
    let r = &reports[0];
    assert_eq!(r["episode_title"], "Episode 1");
    assert_eq!(r["podcast_title"], p.title.as_str());
    assert_eq!(r["kind"], "ad");
    assert_eq!(
        (r["start_ms"].as_i64(), r["end_ms"].as_i64()),
        (Some(40_000), Some(60_000))
    );
    assert_eq!(r["reports"], 1);
    assert_eq!(r["suppressed"], false);
    assert!(r["last_report_at"].is_string());
    // Who reported is never shown.
    assert!(!json.to_string().contains("alice"), "{json}");
}

#[cfg(feature = "audio-analysis")]
#[tokio::test]
async fn metrics_count_segment_reports() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let p = podcast(&app, FEED).await;
    let e = episode(&app, &p, 1).await;
    let [intro, ad, _] = three_segments(&app, &e).await;
    assert_eq!(report(&app, &alice.cookie, ad.id).await, StatusCode::OK);
    assert_eq!(report(&app, &bob.cookie, ad.id).await, StatusCode::OK);
    assert_eq!(report(&app, &bob.cookie, intro.id).await, StatusCode::OK);

    let state = AppState {
        db: app.db.clone(),
        config: Arc::new(serde_json::from_value(json!({})).unwrap()),
        copies: app.copies.clone(),
    };
    let text = crate::routes::health::metrics(axum::extract::State(state))
        .await
        .unwrap();
    assert!(text.contains("\nrpodder_segment_reports 3\n"), "{text}");
}
