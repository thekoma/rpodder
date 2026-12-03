//! Podcast page cuts (docs/specs/player-phase-b.md): `cut_summary` and
//! `cut_map` in `episodes.json`, and the podcast id in `/me/segments`.

use axum::{body::Body, http::Request};
use chrono::Utc;
use serde_json::{Value, json};

use rpodder_core::repo::SegmentRepo;
use rpodder_core::types::{JobStatus, SegmentKind};

use super::requests::{basic, cookie, finished, page_at, page_of};
use super::{FEED, TestApp, episodes, media_url, podcast, segment, segments_uri, subscribe};

/// The episode titled `title` on the page.
fn titled<'a>(page: &'a Value, title: &str) -> &'a Value {
    page["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["title"] == title)
        .unwrap_or_else(|| panic!("no {title} in {page}"))
}

fn cut(start_ms: i64, end_ms: i64, kind: &str, reported_by_me: bool) -> Value {
    json!({
        "start_ms": start_ms,
        "end_ms": end_ms,
        "kind": kind,
        "reported_by_me": reported_by_me,
        "suppressed": false,
    })
}

#[tokio::test]
async fn episodes_json_has_cut_summary_and_maps() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    let eps = episodes(&app, &p, 3).await;
    subscribe(&app, &alice, &p, FEED).await;
    finished(&app, &p, eps[0].id, JobStatus::Done, None).await;
    finished(&app, &p, eps[1].id, JobStatus::Done, None).await;

    let repo = app.repo();
    let now = Utc::now();
    let (e1, e2) = (eps[0].id, eps[1].id);
    SegmentRepo::replace_for_episode(
        &repo,
        e1,
        &[
            segment(e1, SegmentKind::Intro, 0, 5_000, now),
            segment(e1, SegmentKind::Ad, 30_000, 60_000, now),
        ],
    )
    .await
    .unwrap();
    let mine = segment(e2, SegmentKind::Ad, 120_000, 125_000, now);
    SegmentRepo::replace_for_episode(
        &repo,
        e2,
        &[
            segment(e2, SegmentKind::Ad, 70_000, 100_000, now),
            segment(e2, SegmentKind::Outro, 140_000, 150_000, now),
            mine.clone(),
        ],
    )
    .await
    .unwrap();
    assert!(
        SegmentRepo::add_report(&repo, mine.id, alice.user.id, now)
            .await
            .unwrap()
    );

    let summary = json!({
        "podcast_id": p.id.to_string(),
        "episodes": 3,
        "analysed": 2,
        "analysed_ms": 300_000,
        "ad_ms": 60_000,
        "intros": 1,
        "outros": 1,
    });
    let page = page_of(&app, &cookie(&alice)).await;
    assert_eq!(page["cut_summary"], summary, "{page}");
    assert_eq!(
        titled(&page, "Episode 1")["cut_map"],
        json!({
            "duration_ms": 150_000,
            "cuts": [cut(0, 5_000, "intro", false), cut(30_000, 60_000, "ad", false)],
        })
    );
    assert_eq!(
        titled(&page, "Episode 2")["cut_map"]["cuts"],
        json!([
            cut(70_000, 100_000, "ad", false),
            cut(120_000, 125_000, "ad", true),
            cut(140_000, 150_000, "outro", false),
        ])
    );
    assert!(
        titled(&page, "Episode 3").get("cut_map").is_none(),
        "{page}"
    );

    // Past the end: the summary is still there, for the page's Prev / Next.
    let past = page_at(&app, &cookie(&alice), 5).await;
    assert_eq!(past["cut_summary"], summary, "{past}");
    assert_eq!(past["episodes"], json!([]));
}

async fn segments_with_basic(app: &TestApp) -> Value {
    let mut req = Request::builder().uri(segments_uri(FEED, &media_url(1)));
    for (name, value) in basic("alice") {
        req = req.header(name, value);
    }
    let (status, _, body) = app.send_full(req.body(Body::empty()).unwrap()).await;
    assert_eq!(status, 200, "{body}");
    body
}

#[tokio::test]
async fn segments_carry_the_podcast_id() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let p = podcast(&app, FEED).await;
    episodes(&app, &p, 1).await;
    subscribe(&app, &alice, &p, FEED).await;
    let body = segments_with_basic(&app).await;
    assert_eq!(body["podcast_id"], p.id.to_string(), "{body}");

    let off = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = off.create_user("alice").await;
    let p = podcast(&off, FEED).await;
    episodes(&off, &p, 1).await;
    subscribe(&off, &alice, &p, FEED).await;
    let body = segments_with_basic(&off).await;
    assert_eq!(body["status"], "disabled", "{body}");
    assert!(body.get("podcast_id").is_none(), "{body}");
}
