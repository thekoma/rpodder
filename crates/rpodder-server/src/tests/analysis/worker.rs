//! Worker runs over synthetic audio served by loopback HTTP servers: the
//! whole path from the queue to stored segments, the transient and prune
//! paths, failures, the daily cap, private feeds and purges mid-job.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{Router, body::Bytes, routing::get};
use chrono::{Duration, Utc};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use rpodder_audio::testkit::{FixtureEpisode, podcast_a, spot2_podcast, steady_tone, wav_bytes};
use rpodder_core::repo::{AnalysisRepo, EpisodeRepo, PodcastRepo, SegmentRepo};
use rpodder_core::types::{
    EpisodeSegment, JobStatus, PRIORITY_BACKFILL, PRIORITY_LOW, PRIORITY_NEW, PRIORITY_PLAYING,
    Podcast, SegmentKind,
};
use rpodder_core::url::normalize_url;
use rpodder_db::Db;
use rpodder_feed::{FeedFetcher, MediaFetcher};

use super::super::{TestApp, TestUser};
use crate::analysis::copy_queue::CopyQueue;
use crate::analysis::{AnalysisSettings, scheduler, thread::AnalysisThread, worker::Worker};
use crate::state::AppState;

const TOKEN_QUERY: &str = "?token=0123456789abcdef0123456789abcdef";
/// Detected edges must be this close to the fixture's clip edges.
const EDGE_TOLERANCE_S: f64 = 1.5;

type Hook = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// One show on the test site: feed `/feed/{slug}.xml`, episode n (1-based,
/// ep1 the oldest) at `/media/{slug}-ep{n}.wav`.
pub(super) struct Show {
    pub(super) slug: &'static str,
    pub(super) wavs: Vec<Vec<u8>>,
}

pub(super) fn show(slug: &'static str, episodes: &[FixtureEpisode]) -> Show {
    Show {
        slug,
        wavs: episodes.iter().map(|e| e.wav.clone()).collect(),
    }
}

pub(super) fn media_path(slug: &str, n: usize) -> String {
    format!("/media/{slug}-ep{n}.wav")
}

pub(super) fn rss(base: &str, slug: &str, count: usize) -> String {
    let first = Utc::now() - Duration::days(2);
    let items: String = (1..=count)
        .map(|n| {
            let date = (first + Duration::hours(n as i64)).to_rfc2822();
            format!(
                "<item><title>{slug} episode {n}</title><guid>{slug}-{n}</guid>\
                 <pubDate>{date}</pubDate>\
                 <enclosure url=\"{base}{}\" type=\"audio/wav\" length=\"1\"/></item>",
                media_path(slug, n)
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>Show {slug}</title>\
         <description>Synthetic audio</description><link>http://{slug}.example</link>\
         {items}</channel></rss>"
    )
}

/// Serve the shows; a media path in `hooks` runs its hook before answering.
async fn serve_site(shows: &[Show], hooks: HashMap<String, Hook>) -> String {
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
            let path = media_path(s.slug, i + 1);
            let bytes = Bytes::from(wav.clone());
            let hook = hooks.get(&path).cloned();
            router = router.route(
                &path,
                get(move || {
                    let bytes = bytes.clone();
                    let hook = hook.clone();
                    async move {
                        if let Some(hook) = hook {
                            hook().await;
                        }
                        ([("content-type", "audio/wav")], bytes)
                    }
                }),
            );
        }
    }
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    base
}

/// Subscribe through the API, read the feed, and return the podcast with its
/// episode ids (index 0 = ep1).
pub(super) async fn publish(
    app: &TestApp,
    user: &TestUser,
    base: &str,
    show: &Show,
    query: &str,
) -> (Podcast, Vec<Uuid>) {
    let feed = normalize_url(&format!("{base}/feed/{}.xml{query}", show.slug));
    let uri = format!("/api/2/subscriptions/{}/phone.json", user.user.username);
    let (status, body) = app
        .post_json(&user.cookie, &uri, json!({"add": [feed], "remove": []}))
        .await;
    assert_eq!(status, 200, "{body}");
    crate::feed_updater::update_podcast_feed_forced(&app.db, &FeedFetcher::new(), &feed)
        .await
        .expect("feed read");
    let repo = app.repo();
    let podcast = PodcastRepo::find_by_url(&repo, &feed)
        .await
        .unwrap()
        .unwrap();
    let mut ids = Vec::new();
    for n in 1..=show.wavs.len() {
        let url = normalize_url(&format!("{base}{}", media_path(show.slug, n)));
        let episode = EpisodeRepo::find_by_url(&repo, podcast.id, &url)
            .await
            .unwrap()
            .expect("episode stored");
        ids.push(episode.id);
    }
    (podcast, ids)
}

pub(super) fn settings(keep: i64, backfill: i64) -> AnalysisSettings {
    AnalysisSettings {
        workers: 1,
        backfill,
        keep,
        daily_cap_bytes: None,
        max_rate_bytes: None,
        max_episode_bytes: 64 * 1024 * 1024,
        start_delay_max: std::time::Duration::ZERO,
    }
}

pub(super) fn worker(db: &Arc<Db>, s: AnalysisSettings, copies: Arc<CopyQueue>) -> Worker {
    Worker::new(
        db.clone(),
        Arc::new(s),
        MediaFetcher::with_private("rpodder-test", true),
        AnalysisThread::spawn("test-analysis").unwrap(),
        tokio::time::Instant::now(),
        copies,
    )
}

/// Run jobs until the queue is empty; returns how many ran.
pub(super) async fn drain(w: &Worker) -> usize {
    let mut n = 0;
    while w.run_once(Utc::now()).await.unwrap() {
        n += 1;
        assert!(n < 50, "the queue never empties");
    }
    n
}

async fn enqueue(app: &TestApp, podcast: &Podcast, episode_id: Uuid, priority: i16) {
    let inserted =
        AnalysisRepo::enqueue(&app.repo(), episode_id, podcast.id, priority, 0, Utc::now())
            .await
            .unwrap();
    assert!(inserted);
}

pub(super) async fn segments(app: &TestApp, episode_id: Uuid) -> Vec<EpisodeSegment> {
    SegmentRepo::list_for_episode(&app.repo(), episode_id)
        .await
        .unwrap()
}

pub(super) fn near(ms: i64, seconds: f64) -> bool {
    (ms as f64 / 1000.0 - seconds).abs() <= EDGE_TOLERANCE_S
}

pub(super) fn has(segs: &[EpisodeSegment], kind: SegmentKind, clip: (f64, f64)) -> bool {
    segs.iter()
        .any(|s| s.kind == kind && near(s.start_ms, clip.0) && near(s.end_ms, clip.1))
}

fn describe(segs: &[EpisodeSegment]) -> String {
    segs.iter()
        .map(|s| {
            format!(
                "{:?} {}-{} ({:.3})",
                s.kind, s.start_ms, s.end_ms, s.confidence
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn assert_has(segs: &[EpisodeSegment], kind: SegmentKind, clip: (f64, f64), what: &str) {
    assert!(
        has(segs, kind, clip),
        "{what}: expected {kind:?} at {clip:?}, got [{}]",
        describe(segs)
    );
}

fn metric(text: &str, line_prefix: &str) -> f64 {
    text.lines()
        .find_map(|l| l.strip_prefix(line_prefix))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_else(|| panic!("{line_prefix} missing in:\n{text}"))
}

#[tokio::test]
async fn worker_end_to_end() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let a = show("a", &eps);
    let base = serve_site(std::slice::from_ref(&a), HashMap::new()).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;

    let s = settings(20, 4);
    let queued = scheduler::ensure_jobs_for_podcast(&app.db, &s, podcast.id, Utc::now())
        .await
        .unwrap();
    assert_eq!(queued, 4);
    let w = worker(&app.db, s, Arc::new(CopyQueue::default()));
    assert_eq!(drain(&w).await, 4);

    let ep1 = segments(&app, ids[0]).await;
    let ep4 = segments(&app, ids[3]).await;
    assert_has(&ep4, SegmentKind::Intro, eps[3].intro, "ep4");
    assert_has(&ep4, SegmentKind::Outro, eps[3].outro, "ep4");
    assert_has(&ep1, SegmentKind::Intro, eps[0].intro, "ep1");
    assert_has(&ep1, SegmentKind::Outro, eps[0].outro, "ep1");
    assert_has(&ep1, SegmentKind::Ad, eps[0].ad.unwrap(), "ep1");
    for id in &ids {
        let job = AnalysisRepo::job_for_episode(&app.repo(), *id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(job.status, JobStatus::Done);
        assert!((job.analysed_duration_ms.unwrap() - 150_000).abs() <= 50);
    }

    let state = AppState {
        db: app.db.clone(),
        config: Arc::new(serde_json::from_value(json!({})).unwrap()),
        copies: app.copies.clone(),
    };
    let text = crate::routes::health::metrics(axum::extract::State(state))
        .await
        .unwrap();
    assert!(metric(&text, "rpodder_analysis_episodes_total{result=\"done\"}") >= 4.0);
    assert!(metric(&text, "rpodder_analysis_jobs{status=\"done\"}") >= 4.0);
    assert!(metric(&text, "rpodder_analysis_bytes_total") > 0.0);

    // Re-analysing everything recomputes the same segments with the same ids.
    let mut before: Vec<Vec<Uuid>> = Vec::new();
    for id in &ids {
        before.push(segments(&app, *id).await.iter().map(|s| s.id).collect());
    }
    let requeued = AnalysisRepo::requeue(&app.repo(), Some(podcast.id), Utc::now())
        .await
        .unwrap();
    assert_eq!(requeued, 4);
    assert_eq!(drain(&w).await, 4);
    for (id, old) in ids.iter().zip(before) {
        let new: Vec<Uuid> = segments(&app, *id).await.iter().map(|s| s.id).collect();
        assert_eq!(new, old, "segment ids changed on recompute");
    }
}

#[tokio::test]
async fn worker_transient_old_episode() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let a = show("a", &eps);
    let base = serve_site(std::slice::from_ref(&a), HashMap::new()).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;

    for id in &ids[1..] {
        enqueue(&app, &podcast, *id, PRIORITY_NEW).await;
    }
    enqueue(&app, &podcast, ids[0], PRIORITY_BACKFILL).await;
    let w = worker(&app.db, settings(3, 0), Arc::new(CopyQueue::default()));
    assert_eq!(drain(&w).await, 4);

    let repo = app.repo();
    assert_eq!(
        SegmentRepo::analysed_count(&repo, podcast.id)
            .await
            .unwrap(),
        3
    );
    let retained = AnalysisRepo::fingerprints_for_podcast(&repo, podcast.id)
        .await
        .unwrap();
    assert!(retained.iter().all(|m| m.episode_id != ids[0]));
    let ep1 = segments(&app, ids[0]).await;
    assert_has(&ep1, SegmentKind::Intro, eps[0].intro, "transient ep1");
    assert_has(&ep1, SegmentKind::Ad, eps[0].ad.unwrap(), "transient ep1");
    let job = AnalysisRepo::job_for_episode(&repo, ids[0])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.status, JobStatus::Done);
}

#[tokio::test]
async fn worker_prune_recomputes_partners() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let a = show("a", &eps);
    let base = serve_site(std::slice::from_ref(&a), HashMap::new()).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;
    let w = worker(&app.db, settings(3, 0), Arc::new(CopyQueue::default()));

    enqueue(&app, &podcast, ids[0], PRIORITY_PLAYING).await;
    enqueue(&app, &podcast, ids[1], PRIORITY_NEW).await;
    enqueue(&app, &podcast, ids[2], PRIORITY_BACKFILL).await;
    assert_eq!(drain(&w).await, 3);
    let ep1_before = segments(&app, ids[0]).await;
    let ep2_before = segments(&app, ids[1]).await;
    assert_has(
        &ep1_before,
        SegmentKind::Ad,
        eps[0].ad.unwrap(),
        "ep1 before",
    );
    assert_has(
        &ep2_before,
        SegmentKind::Ad,
        eps[1].ad.unwrap(),
        "ep2 before",
    );

    // ep4 arrives: ep1's fingerprint is pruned (keep 3).
    enqueue(&app, &podcast, ids[3], PRIORITY_LOW).await;
    assert_eq!(drain(&w).await, 1);
    let repo = app.repo();
    let retained = AnalysisRepo::fingerprints_for_podcast(&repo, podcast.id)
        .await
        .unwrap();
    assert_eq!(retained.len(), 3);
    assert!(retained.iter().all(|m| m.episode_id != ids[0]));

    // Its partners lost its evidence: the ad of ep2 and ep3 now recurs in
    // one other retained episode only.
    let ep2 = segments(&app, ids[1]).await;
    let ep3 = segments(&app, ids[2]).await;
    assert!(
        !ep2.iter().any(|s| s.kind == SegmentKind::Ad),
        "ep2: [{}]",
        describe(&ep2)
    );
    assert!(
        !ep3.iter().any(|s| s.kind == SegmentKind::Ad),
        "ep3: [{}]",
        describe(&ep3)
    );
    assert_has(&ep2, SegmentKind::Intro, eps[1].intro, "ep2 after prune");
    // ep1 keeps the segments it had.
    let ep1 = segments(&app, ids[0]).await;
    let key = |s: &EpisodeSegment| (s.id, s.start_ms, s.end_ms);
    assert_eq!(
        ep1.iter().map(key).collect::<Vec<_>>(),
        ep1_before.iter().map(key).collect::<Vec<_>>()
    );
}

// ---------------------------------------------------------------------------
// Failure modes
// ---------------------------------------------------------------------------

/// A raw HTTP server: every request gets `head`, then `body` in 64 KB writes
/// `pause_ms` apart, then the connection closes. Counts the writes that
/// succeeded.
async fn raw_server(
    head: String,
    body: Arc<Vec<u8>>,
    pause_ms: u64,
    written: Arc<AtomicUsize>,
) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let (head, body, written) = (head.clone(), body.clone(), written.clone());
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                if sock.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in body.chunks(64 * 1024) {
                    if sock.write_all(chunk).await.is_err() || sock.flush().await.is_err() {
                        return;
                    }
                    written.fetch_add(1, Ordering::SeqCst);
                    if pause_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(pause_ms)).await;
                    }
                }
            });
        }
    });
    format!("http://{addr}/episode.mp3")
}

async fn status_server(code: u16) -> String {
    let head = format!("HTTP/1.1 {code} Status\r\ncontent-length: 0\r\n\r\n");
    raw_server(head, Arc::new(Vec::new()), 0, Arc::default()).await
}

/// A subscribed podcast holding one episode per URL (audio/mpeg).
async fn podcast_with(app: &TestApp, user: &TestUser, urls: &[String]) -> (Podcast, Vec<Uuid>) {
    let repo = app.repo();
    let feed = format!("http://failures.example/{}.xml", Uuid::now_v7());
    let uri = format!("/api/2/subscriptions/{}/phone.json", user.user.username);
    let (status, body) = app
        .post_json(&user.cookie, &uri, json!({"add": [feed], "remove": []}))
        .await;
    assert_eq!(status, 200, "{body}");
    let mut podcast = PodcastRepo::find_by_url(&repo, &feed)
        .await
        .unwrap()
        .unwrap();
    podcast.last_update = Some(Utc::now());
    PodcastRepo::update(&repo, &podcast).await.unwrap();
    let mut ids = Vec::new();
    for (n, url) in urls.iter().enumerate() {
        let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, url)
            .await
            .unwrap();
        e.mimetype = Some("audio/mpeg".to_string());
        e.released = Some(Utc::now() - Duration::hours(n as i64));
        EpisodeRepo::update(&repo, &e).await.unwrap();
        ids.push(e.id);
    }
    (podcast, ids)
}

/// Run one priority-1 job for `episode_id` and return its job row.
async fn run_one(
    app: &TestApp,
    w: &Worker,
    podcast: &Podcast,
    episode_id: Uuid,
) -> rpodder_core::types::AnalysisJob {
    enqueue(app, podcast, episode_id, PRIORITY_PLAYING).await;
    assert!(w.run_once(Utc::now()).await.unwrap());
    AnalysisRepo::job_for_episode(&app.repo(), episode_id)
        .await
        .unwrap()
        .expect("job kept")
}

fn assert_job(job: &rpodder_core::types::AnalysisJob, status: JobStatus, reason: &str) {
    assert_eq!((job.status, job.reason.as_deref()), (status, Some(reason)));
}

#[tokio::test]
async fn worker_failure_modes() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    const MIB: usize = 1024 * 1024;
    let tone = |seconds: f64| wav_bytes(&steady_tone(440.0, seconds), 8_000);

    let declared = raw_server(
        format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", 10 * MIB),
        Arc::new(Vec::new()),
        0,
        Arc::default(),
    )
    .await;
    // A valid WAV of about 2 MB with no Content-Length (read to close).
    let streamed = raw_server(
        "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n".into(),
        Arc::new(tone(130.0)),
        0,
        Arc::default(),
    )
    .await;
    let truncated = raw_server(
        format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", 900_000),
        Arc::new(tone(10.0)),
        0,
        Arc::default(),
    )
    .await;
    let html = "<html><body>not audio</body></html>\n".repeat(4000);
    let text = raw_server(
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\r\n",
            html.len()
        ),
        Arc::new(html.into_bytes()),
        0,
        Arc::default(),
    )
    .await;
    // 16 MB of non-audio, paced, to see the download stop once the decoder
    // rejects the stream.
    let rejected_written = Arc::new(AtomicUsize::new(0));
    let rejected_body: Vec<u8> = b"<p>this is not an audio stream</p>\n"
        .iter()
        .copied()
        .cycle()
        .take(16 * MIB)
        .collect();
    let rejected = raw_server(
        format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
            rejected_body.len()
        ),
        Arc::new(rejected_body),
        5,
        rejected_written.clone(),
    )
    .await;

    let urls = vec![
        status_server(404).await,
        status_server(503).await,
        declared,
        streamed,
        truncated,
        text,
        rejected,
    ];
    let (podcast, ids) = podcast_with(&app, &alice, &urls).await;
    let mut small = settings(20, 0);
    small.max_episode_bytes = MIB as u64;
    let w = worker(&app.db, small, Arc::new(CopyQueue::default()));
    let big = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));

    assert_job(
        &run_one(&app, &w, &podcast, ids[0]).await,
        JobStatus::Failed,
        "http_404",
    );

    let job = run_one(&app, &w, &podcast, ids[1]).await;
    assert_job(&job, JobStatus::Queued, "http_503");
    let ahead = job.not_before - Utc::now();
    assert!(
        ahead > Duration::minutes(9) && ahead <= Duration::minutes(10),
        "{ahead}"
    );

    assert_job(
        &run_one(&app, &w, &podcast, ids[2]).await,
        JobStatus::Failed,
        "too_large",
    );
    assert_job(
        &run_one(&app, &w, &podcast, ids[3]).await,
        JobStatus::Failed,
        "too_large",
    );
    assert_job(
        &run_one(&app, &big, &podcast, ids[4]).await,
        JobStatus::Queued,
        "truncated",
    );
    assert_job(
        &run_one(&app, &big, &podcast, ids[5]).await,
        JobStatus::Unsupported,
        "unsupported_format",
    );

    let today = Utc::now().date_naive();
    let before = AnalysisRepo::usage_for(&app.repo(), today).await.unwrap();
    assert_job(
        &run_one(&app, &big, &podcast, ids[6]).await,
        JobStatus::Unsupported,
        "unsupported_format",
    );
    let received = AnalysisRepo::usage_for(&app.repo(), today).await.unwrap() - before;
    // Give the server a moment to notice the closed connection.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let written = rejected_written.load(Ordering::SeqCst);
    let received_chunks = (received as usize).div_ceil(64 * 1024);
    assert!(
        written <= received_chunks + 2,
        "server wrote {written} chunks, the worker received {received_chunks}"
    );
    assert!(written < 64, "the download did not stop: {written} chunks");
}

#[tokio::test]
async fn worker_refuses_episode_not_in_feed() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let requests = Arc::new(AtomicUsize::new(0));
    let url = raw_server(
        "HTTP/1.1 200 OK\r\ncontent-length: 1\r\n\r\n".into(),
        Arc::new(vec![0]),
        0,
        requests.clone(),
    )
    .await;
    let (podcast, _) = podcast_with(&app, &alice, &[]).await;
    // Created the way an episode-action upload creates it: URL only.
    let (planted, _) = EpisodeRepo::get_or_create_for_url(&app.repo(), podcast.id, &url)
        .await
        .unwrap();
    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    let job = run_one(&app, &w, &podcast, planted.id).await;
    assert_job(&job, JobStatus::Unsupported, "not_in_feed");
    assert_eq!(requests.load(Ordering::SeqCst), 0, "the URL was fetched");
}

#[tokio::test]
async fn worker_daily_cap_only_priority_one() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let urls = vec![status_server(404).await, status_server(404).await];
    let (podcast, ids) = podcast_with(&app, &alice, &urls).await;
    let repo = app.repo();
    let today = Utc::now().date_naive();
    AnalysisRepo::add_usage(&repo, today, 5_000).await.unwrap();

    let mut capped = settings(20, 0);
    capped.daily_cap_bytes = Some(1_000);
    let w = worker(&app.db, capped, Arc::new(CopyQueue::default()));
    enqueue(&app, &podcast, ids[0], PRIORITY_BACKFILL).await;
    enqueue(&app, &podcast, ids[1], PRIORITY_PLAYING).await;
    assert!(w.run_once(Utc::now()).await.unwrap());
    assert!(
        !w.run_once(Utc::now()).await.unwrap(),
        "only priority 1 runs over the cap"
    );
    let played = AnalysisRepo::job_for_episode(&repo, ids[1])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(played.status, JobStatus::Failed);
    let waiting = AnalysisRepo::job_for_episode(&repo, ids[0])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(waiting.status, JobStatus::Queued);

    // Before the start delay, likewise only priority 1.
    let early = Worker::new(
        app.db.clone(),
        Arc::new(settings(20, 0)),
        MediaFetcher::with_private("rpodder-test", true),
        AnalysisThread::spawn("test-analysis").unwrap(),
        tokio::time::Instant::now() + std::time::Duration::from_secs(3600),
        Arc::new(CopyQueue::default()),
    );
    assert!(!early.run_once(Utc::now()).await.unwrap());
    // With no cap and no delay it runs.
    assert!(
        worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()))
            .run_once(Utc::now())
            .await
            .unwrap()
    );
}

// ---------------------------------------------------------------------------
// Private feeds and purges
// ---------------------------------------------------------------------------

type Snapshot = Vec<(SegmentKind, i64, i64, u32)>;

async fn snapshot(app: &TestApp, ids: &[Uuid]) -> Vec<Snapshot> {
    let mut out = Vec::new();
    for id in ids {
        out.push(
            segments(app, *id)
                .await
                .iter()
                .map(|s| (s.kind, s.start_ms, s.end_ms, s.confidence.to_bits()))
                .collect(),
        );
    }
    out
}

/// Podcast a (public) and b (one spot2 episode), optionally with p, a
/// private-looking feed carrying the same episodes as a. Processing order:
/// a, then p, then b. Returns the segments of a's and b's episodes, and
/// whether a stored match pointed at a private fingerprint.
async fn spot_world(with_private: bool) -> (Vec<Snapshot>, Option<Vec<Snapshot>>, bool) {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let shows = [
        show("a", &eps),
        show("b", &[spot2_podcast(2001)]),
        show("p", &eps),
    ];
    let base = serve_site(&shows, HashMap::new()).await;
    let (pa, a_ids) = publish(&app, &alice, &base, &shows[0], "").await;
    let (pb, b_ids) = publish(&app, &alice, &base, &shows[1], "").await;
    for id in &a_ids {
        enqueue(&app, &pa, *id, PRIORITY_PLAYING).await;
    }
    let mut p_ids = Vec::new();
    if with_private {
        let (pp, ids) = publish(&app, &alice, &base, &shows[2], TOKEN_QUERY).await;
        for id in &ids {
            enqueue(&app, &pp, *id, PRIORITY_NEW).await;
        }
        p_ids = ids;
    }
    enqueue(&app, &pb, b_ids[0], PRIORITY_BACKFILL).await;
    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    drain(&w).await;

    let repo = app.repo();
    let mut private_seen = false;
    for meta in AnalysisRepo::fingerprints_for_podcast(&repo, pa.id)
        .await
        .unwrap()
    {
        let views = AnalysisRepo::matches_for(&repo, meta.id).await.unwrap();
        private_seen |= views.iter().any(|v| v.other_private);
    }
    let mut public = snapshot(&app, &a_ids).await;
    public.extend(snapshot(&app, &b_ids).await);
    let private = with_private.then_some(snapshot(&app, &p_ids).await);
    (public, private, private_seen)
}

#[tokio::test]
async fn private_feed_does_not_change_public_segments() {
    let (without, _, _) = spot_world(false).await;
    let (with, private, private_seen) = spot_world(true).await;
    assert!(
        private_seen,
        "the private podcast left no cross matches: the test proves nothing"
    );
    assert_eq!(with, without, "a private feed changed public segments");
    let private = private.unwrap();
    assert!(
        private[0].iter().any(|s| s.0 == SegmentKind::Intro),
        "the private podcast gets its own segments: {private:?}"
    );
}

#[tokio::test]
async fn worker_purge_during_job_writes_nothing() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let a = show("a", &eps);
    // Purges the podcast while ep1 is being downloaded.
    let target: Arc<std::sync::Mutex<Option<Uuid>>> = Arc::default();
    let hook: Hook = {
        let db = app.db.clone();
        let target = target.clone();
        Arc::new(move || {
            let db = db.clone();
            let podcast = *target.lock().unwrap();
            Box::pin(async move {
                if let (Some(podcast), Db::Sqlite(pool)) = (podcast, &*db) {
                    let repo = rpodder_db::sqlite::SqliteRepo::new(pool.clone());
                    AnalysisRepo::purge(&repo, Some(podcast)).await.unwrap();
                }
            })
        })
    };
    let hooks = HashMap::from([(media_path("a", 1), hook)]);
    let base = serve_site(std::slice::from_ref(&a), hooks).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;
    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    for id in &ids[1..] {
        enqueue(&app, &podcast, *id, PRIORITY_NEW).await;
    }
    assert_eq!(drain(&w).await, 3);
    let repo = app.repo();
    assert_eq!(
        SegmentRepo::analysed_count(&repo, podcast.id)
            .await
            .unwrap(),
        3
    );

    *target.lock().unwrap() = Some(podcast.id);
    enqueue(&app, &podcast, ids[0], PRIORITY_PLAYING).await;
    assert!(w.run_once(Utc::now()).await.unwrap());

    assert_eq!(
        SegmentRepo::analysed_count(&repo, podcast.id)
            .await
            .unwrap(),
        0
    );
    assert!(
        AnalysisRepo::job_for_episode(&repo, ids[0])
            .await
            .unwrap()
            .is_none()
    );
    for id in &ids {
        assert!(
            segments(&app, *id).await.is_empty(),
            "segments written after the purge"
        );
    }
}
