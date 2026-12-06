//! Copy requests (docs/specs/skip-segments-dai-copies.md): the player's copy
//! of an episode is fetched, aligned to the analysed one and served with the
//! analysed copy's segments moved onto it. The "CDN" below is a loopback
//! server whose files the tests replace to play the host that changes its ads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::{Router, body::Bytes, routing::get};
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use rpodder_audio::testkit::{FixtureEpisode, insert_clip, melody, podcast_a};
use rpodder_core::repo::{AnalysisRepo, CopyRepo};
use rpodder_core::types::{
    COPY_QUEUE_MAX, JobOrigin, JobOutcome, JobStatus, PRIORITY_LOW, PRIORITY_PLAYING, SegmentKind,
};
use rpodder_core::url::normalize_url;

use super::worker::{
    Show, age_fingerprint, assert_has, drain, last_used, media_path, near, publish, rss, segments,
    settings, show, worker,
};
use super::{episode, podcast, subscribe};
use crate::analysis::copy_queue::{CopyRequest, Pushed};
use crate::analysis::{limiter, scheduler, worker::Worker};
use crate::tests::{TestApp, TestUser};

type Files = Arc<Mutex<HashMap<String, Bytes>>>;

/// Like `serve_site`, but every `/media/{slug}-ep{n}.wav` answers `302` to
/// `/cdn/{slug}/ep{n}/a.wav`, and any other path is served from `files` (read
/// at request time) or is a 404. `files` starts with each episode's published
/// bytes at `/cdn/{slug}/ep{n}/a.wav`.
async fn serve_cdn(shows: &[Show], files: Files) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut router = Router::new();
    for s in shows {
        let feed = rss(&base, s.slug, s.wavs.len());
        router = router.route(
            &format!("/feed/{}.xml", s.slug),
            get(move || {
                let feed = feed.clone();
                async move { ([("content-type", "application/rss+xml")], feed) }
            }),
        );
        for (i, wav) in s.wavs.iter().enumerate() {
            let n = i + 1;
            let target = format!("{base}/cdn/{}/ep{n}/a.wav", s.slug);
            files.lock().unwrap().insert(
                format!("/cdn/{}/ep{n}/a.wav", s.slug),
                Bytes::from(wav.clone()),
            );
            router = router.route(
                &media_path(s.slug, n),
                get(move || {
                    let target = target.clone();
                    async move {
                        (
                            StatusCode::FOUND,
                            [(header::LOCATION, HeaderValue::from_str(&target).unwrap())],
                        )
                    }
                }),
            );
        }
    }
    router = router.fallback(move |uri: Uri| {
        let files = files.clone();
        async move {
            let found = files.lock().unwrap().get(uri.path()).cloned();
            match found {
                Some(bytes) => ([("content-type", "audio/wav")], bytes).into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    base
}

/// Podcast A analysed (4 episodes), served through the CDN.
struct Fixture {
    app: TestApp,
    alice: TestUser,
    base: String,
    files: Files,
    worker: Worker,
    eps: Vec<FixtureEpisode>,
    feed: String,
    ep4_url: String,
    ep4_id: Uuid,
}

/// `ep4` replaces the bytes episode 4 is published (and analysed) with.
async fn analysed(ep4: Option<Vec<u8>>) -> Fixture {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let mut a = show("a", &eps);
    if let Some(wav) = ep4 {
        a.wavs[3] = wav;
    }
    let files: Files = Arc::default();
    let base = serve_cdn(std::slice::from_ref(&a), files.clone()).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;
    let s = settings(20, 4);
    let queued = scheduler::ensure_jobs_for_podcast(&app.db, &s, podcast.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(queued, 4);
    let w = worker(&app.db, s, app.copies.clone());
    assert_eq!(drain(&w).await, 4);
    Fixture {
        feed: normalize_url(&format!("{base}/feed/a.xml")),
        ep4_url: normalize_url(&format!("{base}{}", media_path("a", 4))),
        ep4_id: ids[3],
        app,
        alice,
        base,
        files,
        worker: w,
        eps,
    }
}

impl Fixture {
    fn put(&self, path: &str, wav: Vec<u8>) {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_string(), Bytes::from(wav));
    }

    async fn get(&self, extra: &str) -> Value {
        let uri = format!(
            "/api/2/me/segments?podcast={}&episode={}{extra}",
            urlencoding::encode(&self.feed),
            urlencoding::encode(&self.ep4_url)
        );
        let (status, body) = self.app.get(&self.alice.cookie, &uri).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// The 175 s variant of episode 4: 25 s of melody inserted at 60 s.
    fn with_ad(&self, seed: u64, seconds: f64) -> Vec<u8> {
        insert_clip(&self.eps[3].wav, 60.0, &melody(seed, seconds))
    }
}

fn copy_of(body: &Value) -> (&str, Option<&str>) {
    (
        body["copy"]["status"].as_str().expect("copy status"),
        body["copy"]["reason"].as_str(),
    )
}

fn find<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("segment {id} missing in {body}"))
}

fn close(value: &Value, ms: i64, tolerance_ms: i64) -> bool {
    (value.as_i64().unwrap() - ms).abs() <= tolerance_ms
}

fn kind_at(body: &Value, kind: &str, start_s: f64, end_s: f64, reportable: bool) -> bool {
    body["segments"].as_array().unwrap().iter().any(|s| {
        s["kind"] == kind
            && s["reportable"] == reportable
            && near(s["start_ms"].as_i64().unwrap(), start_s)
            && near(s["end_ms"].as_i64().unwrap(), end_s)
    })
}

#[tokio::test]
async fn copy_realigns_inserted_ad() {
    let fx = analysed(None).await;
    let before = segments(&fx.app, fx.ep4_id).await;
    let intro = before
        .iter()
        .find(|s| s.kind == SegmentKind::Intro)
        .expect("analysed intro");
    let outro = before
        .iter()
        .find(|s| s.kind == SegmentKind::Outro)
        .expect("analysed outro");
    fx.put("/cdn/a/ep4/b.wav", fx.with_ad(3001, 25.0));
    let extra = format!(
        "&duration_ms=175000&copy_url={}",
        urlencoding::encode(&format!("{}/cdn/a/ep4/b.wav", fx.base))
    );

    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);

    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("matched", None), "{body}");
    assert_eq!(body["analysed_duration_ms"], 175_000, "{body}");
    let moved_intro = find(&body, &intro.id.to_string());
    assert!(
        close(&moved_intro["start_ms"], intro.start_ms, 150),
        "{body}"
    );
    assert!(close(&moved_intro["end_ms"], intro.end_ms, 150), "{body}");
    assert_eq!(moved_intro["reportable"], true);
    let moved_outro = find(&body, &outro.id.to_string());
    assert!(
        close(&moved_outro["start_ms"], outro.start_ms + 25_000, 1_500),
        "{body}"
    );
    assert!(
        close(&moved_outro["end_ms"], outro.end_ms + 25_000, 1_500),
        "{body}"
    );
    assert!(kind_at(&body, "ad", 60.0, 85.0, false), "{body}");

    // The URL was the player's: the analysed copy's segments are unchanged.
    let after = segments(&fx.app, fx.ep4_id).await;
    let key = |segs: &[rpodder_core::types::EpisodeSegment]| {
        segs.iter()
            .map(|s| (s.id, s.start_ms, s.end_ms))
            .collect::<Vec<_>>()
    };
    assert_eq!(key(&after), key(&before));
    let plain = fx.get("").await;
    assert_eq!(plain["copy"], Value::Null);
    assert_eq!(plain["analysed_duration_ms"], 150_000);
}

#[tokio::test]
async fn copy_from_own_url_adds_primary_slot() {
    // Episode 4 is published (and analysed) with a 20 s ad no other episode has.
    let eps = podcast_a();
    let published = insert_clip(&eps[3].wav, 60.0, &melody(3002, 20.0));
    let fx = analysed(Some(published)).await;
    let before = segments(&fx.app, fx.ep4_id).await;
    assert!(
        !before
            .iter()
            .any(|s| s.start_ms < 80_000 && s.end_ms > 60_000),
        "no segment overlaps 60-80 s before the copy"
    );

    // The host changed its ads: the same URL now serves the base episode.
    let own = format!("{}/cdn/a/ep4/a.wav", fx.base);
    fx.put("/cdn/a/ep4/a.wav", fx.eps[3].wav.clone());
    let extra = format!("&duration_ms=150000&copy_url={}", urlencoding::encode(&own));
    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);

    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("matched", None), "{body}");
    assert_eq!(body["analysed_duration_ms"], 150_000, "{body}");
    assert!(
        !body["segments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["kind"] == "ad" && near(s["start_ms"].as_i64().unwrap(), 60.0)),
        "the ad is not in this copy: {body}"
    );

    // The analysed copy gained the ad, reportable, for every listener.
    let after = segments(&fx.app, fx.ep4_id).await;
    assert_has(&after, SegmentKind::Ad, (60.0, 80.0), "analysed copy");
    let plain = fx.get("").await;
    assert!(kind_at(&plain, "ad", 60.0, 80.0, true), "{plain}");
}

#[tokio::test]
async fn copy_url_outside_directory_is_rejected() {
    let fx = analysed(None).await;
    fx.put("/cdn/other/b.wav", fx.with_ad(3003, 25.0));
    let extra = format!(
        "&duration_ms=175000&copy_url={}",
        urlencoding::encode(&format!("{}/cdn/other/b.wav", fx.base))
    );
    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);

    // The server downloaded its own copy, not the one it was pointed at.
    let body = fx.get(&extra).await;
    assert_eq!(
        copy_of(&body),
        ("unavailable", Some("rejected_url")),
        "{body}"
    );
    // Remembered for that URL: the same URL and length queue nothing.
    let again = fx.get(&extra).await;
    assert_eq!(
        copy_of(&again),
        ("unavailable", Some("rejected_url")),
        "{again}"
    );
    assert_eq!(fx.app.copies.len(), 0);

    // Another valid URL of the same length is a new request.
    let own = format!("{}/cdn/a/ep4/a.wav", fx.base);
    let other = format!("&duration_ms=175000&copy_url={}", urlencoding::encode(&own));
    let body = fx.get(&other).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
}

#[tokio::test]
async fn copy_same_bytes_is_same_copy() {
    let fx = analysed(None).await;
    let length = CopyRepo::analysed_content_length(&fx.app.repo(), fx.ep4_id)
        .await
        .unwrap()
        .expect("the analysed copy has a content length");
    let body = fx
        .get(&format!("&duration_ms=175000&copy_bytes={length}"))
        .await;
    assert_eq!(copy_of(&body), ("unavailable", Some("same_copy")), "{body}");
    assert_eq!(fx.app.copies.len(), 0);
}

/// A copy request uses the analysed fingerprint, so it counts as used and is
/// kept from the 20-day cleanup.
#[tokio::test]
async fn copy_request_touches_analysed_fingerprint() {
    let fx = analysed(None).await;
    age_fingerprint(&fx.app, fx.ep4_id, 30).await;
    let before = Utc::now() - Duration::seconds(1);
    fx.put("/cdn/a/ep4/b.wav", fx.with_ad(3001, 25.0));
    let extra = format!(
        "&duration_ms=175000&copy_url={}",
        urlencoding::encode(&format!("{}/cdn/a/ep4/b.wav", fx.base))
    );
    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);
    let used = last_used(&fx.app, fx.ep4_id).await.expect("last used");
    assert!(used >= before, "last used {used}, request at {before}");
}

/// A subscribed podcast with episode 1 analysed at 150 s (no fingerprint, no segments).
async fn done_episode(app: &TestApp, alice: &TestUser) -> (String, String, Uuid) {
    let feed = "http://example.com/copies.xml";
    let p = podcast(app, feed).await;
    let e = episode(app, &p, 1).await;
    subscribe(app, alice, &p, feed).await;
    let repo = app.repo();
    let now = Utc::now();
    assert!(
        AnalysisRepo::enqueue(
            &repo,
            e.id,
            p.id,
            PRIORITY_PLAYING,
            0,
            JobOrigin::Playing,
            None,
            now
        )
        .await
        .unwrap()
    );
    let job = AnalysisRepo::claim_next(&repo, now, now + Duration::minutes(45), PRIORITY_LOW, &[])
        .await
        .unwrap()
        .expect("a queued job");
    let outcome = JobOutcome {
        status: JobStatus::Done,
        reason: None,
        not_before: None,
        analysed_duration_ms: Some(150_000),
    };
    assert!(
        AnalysisRepo::finish_job(&repo, job.episode_id, job.attempts, &outcome, now)
            .await
            .unwrap()
    );
    (feed.to_string(), super::media_url(1), e.id)
}

async fn get_with(app: &TestApp, user: &TestUser, feed: &str, ep: &str, extra: &str) -> Value {
    let uri = format!(
        "/api/2/me/segments?podcast={}&episode={}{extra}",
        urlencoding::encode(feed),
        urlencoding::encode(ep)
    );
    let (status, body) = app.get(&user.cookie, &uri).await;
    assert_eq!(status, 200, "{body}");
    body
}

#[tokio::test]
async fn copy_null_without_duration() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (feed, ep, _) = done_episode(&app, &alice).await;
    let body = get_with(&app, &alice, &feed, &ep, "").await;
    assert_eq!(body["status"], "learning", "{body}");
    assert_eq!(body["copy"], Value::Null);
    assert_eq!(app.copies.len(), 0);
}

#[tokio::test]
async fn copy_null_within_tolerance() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (feed, ep, _) = done_episode(&app, &alice).await;
    for d in [150_000, 148_000, 152_000] {
        let body = get_with(&app, &alice, &feed, &ep, &format!("&duration_ms={d}")).await;
        assert_eq!(body["copy"], Value::Null, "{d}: {body}");
    }
    assert_eq!(app.copies.len(), 0);
}

#[tokio::test]
async fn copy_null_when_job_not_done() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let feed = "http://example.com/copies.xml";
    let p = podcast(&app, feed).await;
    episode(&app, &p, 1).await;
    subscribe(&app, &alice, &p, feed).await;
    let body = get_with(
        &app,
        &alice,
        feed,
        &super::media_url(1),
        "&duration_ms=175000",
    )
    .await;
    assert_eq!(body["status"], "queued", "{body}");
    assert_eq!(body["copy"], Value::Null);
    assert_eq!(app.copies.len(), 0);
}

#[tokio::test]
async fn copy_params_lenient() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (feed, ep, _) = done_episode(&app, &alice).await;
    for d in ["abc", "0", "-5", "30000000", ""] {
        let extra = format!("&duration_ms={d}&copy_bytes=x&copy_url=%00");
        let body = get_with(&app, &alice, &feed, &ep, &extra).await;
        assert_eq!(body["copy"], Value::Null, "{d}: {body}");
    }
    // A valid duration with junk bytes and a junk URL is a request without them.
    let body = get_with(
        &app,
        &alice,
        &feed,
        &ep,
        "&duration_ms=175000&copy_bytes=x&copy_url=",
    )
    .await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
}

#[tokio::test]
async fn copy_busy_when_limiter_exhausted() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (feed, ep, _) = done_episode(&app, &alice).await;
    let now = Instant::now();
    for _ in 0..limiter::PROMOTIONS_PER_HOUR {
        limiter::PROMOTIONS.try_take(alice.user.id, now);
    }
    let body = get_with(&app, &alice, &feed, &ep, "&duration_ms=175000").await;
    assert_eq!(copy_of(&body), ("unavailable", Some("busy")), "{body}");
    assert_eq!(app.copies.len(), 0);
}

#[tokio::test]
async fn copy_busy_when_queue_full() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (feed, ep, _) = done_episode(&app, &alice).await;
    for _ in 0..COPY_QUEUE_MAX {
        assert_eq!(
            app.copies.push(CopyRequest {
                episode_id: Uuid::now_v7(),
                podcast_id: Uuid::now_v7(),
                mime: None,
                duration_ms: 175_000,
                copy_url: None,
            }),
            Pushed::Queued
        );
    }
    let body = get_with(&app, &alice, &feed, &ep, "&duration_ms=175000").await;
    assert_eq!(copy_of(&body), ("unavailable", Some("busy")), "{body}");
    assert_eq!(app.copies.len(), COPY_QUEUE_MAX);
}

#[tokio::test]
async fn copy_failure_is_remembered_for_own_url() {
    let fx = analysed(None).await;
    // The host now serves another copy at the episode's own URL.
    fx.put("/cdn/a/ep4/a.wav", fx.with_ad(3004, 25.0));

    // No copy_url, and the length the player has is not the one the server gets.
    let body = fx.get("&duration_ms=160000").await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);
    let body = fx.get("&duration_ms=160000").await;
    assert_eq!(
        copy_of(&body),
        ("unavailable", Some("different_copy")),
        "{body}"
    );

    // The same length again asks nothing new.
    let again = fx.get("&duration_ms=160000").await;
    assert_eq!(copy_of(&again), ("unavailable", Some("different_copy")));
    assert_eq!(fx.app.copies.len(), 0);

    // A length 10 s away is a new request.
    let other = fx.get("&duration_ms=170000").await;
    assert_eq!(copy_of(&other), ("pending", None), "{other}");
    assert_eq!(fx.app.copies.len(), 1);
}

#[tokio::test]
async fn own_copy_identical_without_url_is_different_copy() {
    // The player could not send its URL (a redirect hop without CORS) and its copy is another
    // length; the server's own copy is still the analysed one. That says nothing about the
    // player's file, so the reason is `different_copy`, not `same_copy`.
    let fx = analysed(None).await;
    let body = fx.get("&duration_ms=160000").await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);
    let body = fx.get("&duration_ms=160000").await;
    assert_eq!(
        copy_of(&body),
        ("unavailable", Some("different_copy")),
        "{body}"
    );
}

#[tokio::test]
async fn copy_url_deterministic_failure_is_remembered() {
    let fx = analysed(None).await;
    // Right directory, but the download is not the 160 s the player has.
    fx.put("/cdn/a/ep4/a.wav", fx.with_ad(3005, 25.0));
    let own = format!("{}/cdn/a/ep4/a.wav", fx.base);
    let extra = format!("&duration_ms=160000&copy_url={}", urlencoding::encode(&own));
    let body = fx.get(&extra).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);

    let body = fx.get(&extra).await;
    assert_eq!(
        copy_of(&body),
        ("unavailable", Some("different_copy")),
        "{body}"
    );
    assert_eq!(fx.app.copies.len(), 0);

    // The failure holds for the TTL with the player's URL: reopening the episode does not
    // download the same copy again.
    let body = fx.get(&extra).await;
    assert_eq!(
        copy_of(&body),
        ("unavailable", Some("different_copy")),
        "{body}"
    );
    assert_eq!(fx.app.copies.len(), 0);
}

#[tokio::test]
async fn false_duration_does_not_block_other_urls() {
    let fx = analysed(None).await;
    // A false 160 s with URL A: the download is not that long.
    fx.put("/cdn/a/ep4/a.wav", fx.with_ad(3005, 25.0));
    let a = format!("{}/cdn/a/ep4/a.wav", fx.base);
    let with_a = format!("&duration_ms=160000&copy_url={}", urlencoding::encode(&a));
    let body = fx.get(&with_a).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);
    let body = fx.get(&with_a).await;
    assert_eq!(
        copy_of(&body),
        ("unavailable", Some("different_copy")),
        "{body}"
    );

    // A listener whose copy really is 160 s long, with their own URL B, is not told so.
    let b = format!("{}/cdn/a/ep4/a.wav?b=1", fx.base);
    let with_b = format!("&duration_ms=160000&copy_url={}", urlencoding::encode(&b));
    let body = fx.get(&with_b).await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
    assert_eq!(drain(&fx.worker).await, 1);

    // Nor one without a URL.
    let body = fx.get("&duration_ms=160000").await;
    assert_eq!(copy_of(&body), ("pending", None), "{body}");
}

#[tokio::test]
async fn copy_disabled() {
    let app = TestApp::with_config(json!({"audio_analysis_enabled": false})).await;
    let alice = app.create_user("alice").await;
    let body = get_with(
        &app,
        &alice,
        "http://example.com/copies.xml",
        &super::media_url(1),
        "&duration_ms=175000&copy_url=http%3A%2F%2Fexample.com%2Fa.mp3&copy_bytes=5",
    )
    .await;
    assert_eq!(body["status"], "disabled", "{body}");
    assert_eq!(body["copy"], Value::Null);
    assert_eq!(body["segments"], json!([]));
}
