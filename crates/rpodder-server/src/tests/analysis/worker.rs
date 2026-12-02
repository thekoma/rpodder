//! Worker runs over synthetic audio served by loopback HTTP servers: the
//! whole path from the queue to stored segments, the transient and prune
//! paths, failures, the daily cap, private feeds and purges mid-job.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{Router, body::Bytes, routing::get};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use rpodder_audio::testkit::{FixtureEpisode, podcast_a, spot2_podcast, steady_tone, wav_bytes};
use rpodder_audio::time::{ALGO_VERSION, HOP, item_count};
use rpodder_core::repo::{AnalysisRepo, EpisodeRepo, PodcastRepo, SegmentRepo, UserRepo};
use rpodder_core::types::{
    AnalysisJob, EpisodeSegment, FingerprintMatch, JobOrigin, JobOutcome, JobStatus,
    NewFingerprint, PRIORITY_BACKFILL, PRIORITY_LOW, PRIORITY_NEW, PRIORITY_PLAYING, PRIORITY_SOON,
    Podcast, REQUEST_RANK, SegmentKind,
};
use rpodder_core::url::normalize_url;
use rpodder_db::Db;
use rpodder_feed::{FeedFetcher, MediaFetcher};

use super::super::{TestApp, TestUser};
use crate::analysis::copy_queue::CopyQueue;
use crate::analysis::{
    AnalysisSettings, budget, scheduler, thread::AnalysisThread, worker::Worker,
};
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
        user_cap_bytes: None,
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

/// The origin a job of `priority` would usually have.
fn origin_for(priority: i16) -> JobOrigin {
    match priority {
        PRIORITY_PLAYING => JobOrigin::Playing,
        PRIORITY_SOON => JobOrigin::Request,
        PRIORITY_NEW => JobOrigin::New,
        PRIORITY_BACKFILL => JobOrigin::Backfill,
        _ => JobOrigin::Requeue,
    }
}

async fn enqueue(app: &TestApp, podcast: &Podcast, episode_id: Uuid, priority: i16) {
    let origin = origin_for(priority);
    let inserted = AnalysisRepo::enqueue(
        &app.repo(),
        episode_id,
        podcast.id,
        priority,
        0,
        origin,
        None,
        Utc::now(),
    )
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
    let done_backfill = "rpodder_analysis_episodes_total{result=\"done\",origin=\"backfill\"}";
    assert!(metric(&text, done_backfill) >= 4.0);
    assert!(metric(&text, "rpodder_analysis_jobs{status=\"done\"}") >= 4.0);
    assert!(metric(&text, "rpodder_analysis_bytes_total{origin=\"backfill\"}") > 0.0);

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

/// An episode older than the newest `keep` is stored like any other (there
/// is no transient path any more), matched against its nearest peers.
#[tokio::test]
async fn old_episode_is_stored_not_transient() {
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
        4
    );
    let retained = AnalysisRepo::fingerprints_for_podcast(&repo, podcast.id)
        .await
        .unwrap();
    assert!(retained.iter().any(|m| m.episode_id == ids[0]));
    let ep1 = segments(&app, ids[0]).await;
    assert_has(&ep1, SegmentKind::Intro, eps[0].intro, "old ep1");
    assert_has(&ep1, SegmentKind::Ad, eps[0].ad.unwrap(), "old ep1");
    let job = AnalysisRepo::job_for_episode(&repo, ids[0])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.status, JobStatus::Done);
}

/// With `keep = 2`, ep1 is outside the newest two once ep3 is stored; unused
/// for 20 days, it is pruned when ep4 arrives (ep4's peers are ep3 and ep2,
/// so ep1 is not touched), and its partners are recomputed without it.
#[tokio::test]
async fn worker_prune_recomputes_partners() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let a = show("a", &eps);
    let base = serve_site(std::slice::from_ref(&a), HashMap::new()).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;
    let w = worker(&app.db, settings(2, 0), Arc::new(CopyQueue::default()));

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

    // ep1 has not been used for a month; ep4 arrives.
    age_fingerprint(&app, ids[0], 30).await;
    enqueue(&app, &podcast, ids[3], PRIORITY_LOW).await;
    assert_eq!(drain(&w).await, 1);
    let repo = app.repo();
    let retained = AnalysisRepo::fingerprints_for_podcast(&repo, podcast.id)
        .await
        .unwrap();
    assert_eq!(retained.len(), 3);
    assert!(retained.iter().all(|m| m.episode_id != ids[0]));

    // Its partners lost its evidence: the ad of ep2 and ep3 now recurs in
    // one peer only.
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

/// With `keep = 2`, ep4 is compared with ep3 and ep2, but ep2's two nearest
/// are ep1 and ep3. Re-analysing ep2 drops the matches of its old
/// fingerprint, ep4's among them: ep4 is recomputed with ep3 alone, and its
/// intro, now heard in one peer, goes (the case of the other feed of the
/// same programme, left with segments from deleted matches).
#[tokio::test]
async fn reanalysis_recomputes_partners_of_the_old_fingerprint() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let eps = podcast_a();
    let a = show("a", &eps);
    let base = serve_site(std::slice::from_ref(&a), HashMap::new()).await;
    let (podcast, ids) = publish(&app, &alice, &base, &a, "").await;
    let w = worker(&app.db, settings(2, 0), Arc::new(CopyQueue::default()));
    let order = [
        PRIORITY_PLAYING,
        PRIORITY_NEW,
        PRIORITY_BACKFILL,
        PRIORITY_LOW,
    ];
    for (id, priority) in ids.iter().zip(order) {
        enqueue(&app, &podcast, *id, priority).await;
    }
    assert_eq!(drain(&w).await, 4);
    assert_has(
        &segments(&app, ids[3]).await,
        SegmentKind::Intro,
        eps[3].intro,
        "ep4 before",
    );

    sqlx::query("UPDATE analysis_jobs SET status = 'queued', attempts = 0 WHERE episode_id = ?")
        .bind(ids[1].to_string())
        .execute(&sqlite_pool(&app))
        .await
        .unwrap();
    assert_eq!(drain(&w).await, 1);
    let ep4 = segments(&app, ids[3]).await;
    assert!(
        !ep4.iter().any(|s| s.kind == SegmentKind::Intro),
        "ep4 still derived from ep2's old matches: [{}]",
        describe(&ep4)
    );
}

/// The SQLite pool of a test app (fixture setup the repo traits don't cover).
fn sqlite_pool(app: &TestApp) -> sqlx::SqlitePool {
    match &*app.db {
        Db::Sqlite(pool) => pool.clone(),
        _ => panic!("expected sqlite"),
    }
}

/// Set the episode's fingerprint as last used `days` ago.
pub(super) async fn age_fingerprint(app: &TestApp, episode_id: Uuid, days: i64) {
    let at = (Utc::now() - Duration::days(days)).to_rfc3339_opts(SecondsFormat::Micros, true);
    sqlx::query("UPDATE episode_fingerprints SET last_used_at = ? WHERE episode_id = ?")
        .bind(at)
        .bind(episode_id.to_string())
        .execute(&sqlite_pool(app))
        .await
        .unwrap();
}

/// When the episode's fingerprint was last used.
pub(super) async fn last_used(app: &TestApp, episode_id: Uuid) -> Option<DateTime<Utc>> {
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT last_used_at FROM episode_fingerprints WHERE episode_id = ?")
            .bind(episode_id.to_string())
            .fetch_optional(&sqlite_pool(app))
            .await
            .unwrap();
    row.and_then(|(at,)| at)
        .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
        .map(|at| at.with_timezone(&Utc))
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

    // Before the start delay, only priorities 1 and 2.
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
    // Its clips are shared with public podcast a, so they read as ads
    // (cross evidence wins, docs/specs/ad-detection-fixes.md): it still gets
    // segments of its own.
    let private = private.unwrap();
    assert!(
        private.iter().all(|segs| !segs.is_empty()),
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

// ---------------------------------------------------------------------------
// Analysis on request (docs/specs/analysis-requests-phase1.md)
// ---------------------------------------------------------------------------

/// Enqueue a job with an explicit origin and requester.
async fn enqueue_as(
    app: &TestApp,
    podcast: &Podcast,
    episode_id: Uuid,
    (priority, origin): (i16, JobOrigin),
    requested_by: Option<Uuid>,
) {
    let inserted = AnalysisRepo::enqueue(
        &app.repo(),
        episode_id,
        podcast.id,
        priority,
        REQUEST_RANK,
        origin,
        requested_by,
        Utc::now(),
    )
    .await
    .unwrap();
    assert!(inserted);
}

async fn job_of(app: &TestApp, episode_id: Uuid) -> AnalysisJob {
    AnalysisRepo::job_for_episode(&app.repo(), episode_id)
        .await
        .unwrap()
        .expect("job kept")
}

fn early_worker(app: &TestApp, s: AnalysisSettings) -> Worker {
    Worker::new(
        app.db.clone(),
        Arc::new(s),
        MediaFetcher::with_private("rpodder-test", true),
        AnalysisThread::spawn("test-analysis").unwrap(),
        tokio::time::Instant::now() + std::time::Duration::from_secs(3600),
        Arc::new(CopyQueue::default()),
    )
}

#[tokio::test]
async fn soon_job_claimed_before_start_delay() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let urls = vec![status_server(404).await, status_server(404).await];
    let (podcast, ids) = podcast_with(&app, &alice, &urls).await;
    let request = (PRIORITY_SOON, JobOrigin::Request);
    enqueue_as(&app, &podcast, ids[0], request, Some(alice.user.id)).await;
    enqueue_as(&app, &podcast, ids[1], (PRIORITY_NEW, JobOrigin::New), None).await;

    let early = early_worker(&app, settings(20, 0));
    assert!(early.run_once(Utc::now()).await.unwrap());
    assert!(
        !early.run_once(Utc::now()).await.unwrap(),
        "a new episode waits for the start delay"
    );
    assert_job(&job_of(&app, ids[0]).await, JobStatus::Failed, "http_404");
    assert_eq!(job_of(&app, ids[1]).await.status, JobStatus::Queued);
}

#[tokio::test]
async fn capped_user_jobs_not_claimed_others_are() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let mut urls = Vec::new();
    for _ in 0..3 {
        urls.push(status_server(404).await);
    }
    let (podcast, ids) = podcast_with(&app, &alice, &urls).await;
    budget::add(alice.user.id, Utc::now().date_naive(), 5_000);
    let request = (PRIORITY_SOON, JobOrigin::Request);
    enqueue_as(&app, &podcast, ids[0], request, Some(alice.user.id)).await;
    enqueue_as(&app, &podcast, ids[1], request, Some(bob.user.id)).await;
    let backfill = (PRIORITY_BACKFILL, JobOrigin::Backfill);
    enqueue_as(&app, &podcast, ids[2], backfill, None).await;

    let mut capped = settings(20, 0);
    capped.user_cap_bytes = Some(1_000);
    let w = worker(&app.db, capped, Arc::new(CopyQueue::default()));
    assert!(w.run_once(Utc::now()).await.unwrap());
    assert!(w.run_once(Utc::now()).await.unwrap());
    assert!(
        !w.run_once(Utc::now()).await.unwrap(),
        "alice's request waits for the next day"
    );
    assert_eq!(job_of(&app, ids[0]).await.status, JobStatus::Queued);
    assert_eq!(job_of(&app, ids[1]).await.status, JobStatus::Failed);
    assert_eq!(job_of(&app, ids[2]).await.status, JobStatus::Failed);

    // Played by someone, it is promoted and runs despite the cap.
    assert!(
        AnalysisRepo::promote(&app.repo(), ids[0], PRIORITY_PLAYING)
            .await
            .unwrap()
    );
    assert!(w.run_once(Utc::now()).await.unwrap());
    assert_eq!(job_of(&app, ids[0]).await.status, JobStatus::Failed);
}

#[tokio::test]
async fn charged_bytes_counted_uncharged_not() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let bob = app.create_user("bob").await;
    let wav = wav_bytes(&steady_tone(440.0, 10.0), 8_000);
    let len = i64::try_from(wav.len()).unwrap();
    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", wav.len());
    let body = Arc::new(wav);
    let mut urls = Vec::new();
    for _ in 0..3 {
        urls.push(raw_server(head.clone(), body.clone(), 0, Arc::default()).await);
    }
    let (podcast, ids) = podcast_with(&app, &alice, &urls).await;
    let request = (PRIORITY_SOON, JobOrigin::Request);
    enqueue_as(&app, &podcast, ids[0], request, Some(alice.user.id)).await;
    let backfill = (PRIORITY_BACKFILL, JobOrigin::Backfill);
    enqueue_as(&app, &podcast, ids[1], backfill, None).await;
    // A requester on a job whose origin is not charged: not counted.
    let playing = (PRIORITY_PLAYING, JobOrigin::Playing);
    enqueue_as(&app, &podcast, ids[2], playing, Some(bob.user.id)).await;

    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    assert_eq!(drain(&w).await, 3);
    let today = Utc::now().date_naive();
    assert_eq!(budget::used(alice.user.id, today), len);
    assert_eq!(budget::used(bob.user.id, today), 0);
    let usage = AnalysisRepo::usage_for(&app.repo(), today).await.unwrap();
    assert_eq!(usage, 3 * len, "the instance counts every download");
    // The requester is cleared when the job ends.
    assert_eq!(job_of(&app, ids[0]).await.requested_by, None);
}

/// Seed `n` fingerprints of one podcast, released a day apart (index 0 the
/// oldest), each stored through a claimed job as the worker does. 150 s of
/// loud audio: no silent hop, so segment edges are not snapped.
async fn seed_fingerprints(
    app: &TestApp,
    user: &TestUser,
    n: usize,
) -> (Podcast, Vec<(Uuid, i64)>) {
    let (podcast, _) = podcast_with(app, user, &[]).await;
    let repo = app.repo();
    let samples = 150 * 11_025u64;
    let items = item_count(samples);
    let hops = usize::try_from(samples / u64::from(HOP)).unwrap();
    let first = Utc::now() - Duration::days(1000);
    let done = JobOutcome {
        status: JobStatus::Done,
        reason: None,
        not_before: None,
        analysed_duration_ms: Some(150_000),
    };
    let mut out = Vec::new();
    for i in 0..n {
        let url = format!("http://seed.example/{}/{i}.mp3", podcast.id);
        let (mut e, _) = EpisodeRepo::get_or_create_for_url(&repo, podcast.id, &url)
            .await
            .unwrap();
        e.mimetype = Some("audio/mpeg".to_string());
        e.guid = Some(format!("seed-{i}"));
        e.released = Some(first + Duration::days(i64::try_from(i).unwrap()));
        EpisodeRepo::update(&repo, &e).await.unwrap();
        let backfill = (PRIORITY_BACKFILL, JobOrigin::Backfill);
        enqueue_as(app, &podcast, e.id, backfill, None).await;
        // After the enqueue: the job is claimable from its `not_before`.
        let now = Utc::now();
        let job =
            AnalysisRepo::claim_next(&repo, now, now + Duration::minutes(45), PRIORITY_LOW, &[])
                .await
                .unwrap()
                .expect("the job just queued");
        assert_eq!(job.episode_id, e.id);
        let fp = NewFingerprint {
            episode_id: e.id,
            podcast_id: podcast.id,
            private: false,
            algo_version: ALGO_VERSION,
            duration_ms: 150_000,
            content_length: None,
            etag: None,
            fingerprint: vec![0; items * 4],
            energy: vec![80; hops],
        };
        let fp_id = AnalysisRepo::store_fingerprint(&repo, &fp, &[], job.attempts, now)
            .await
            .unwrap()
            .expect("stored")
            .id;
        AnalysisRepo::finish_job(&repo, e.id, job.attempts, &done, now)
            .await
            .unwrap();
        out.push((e.id, fp_id));
    }
    (podcast, out)
}

/// `n` fingerprints; the newest matches the next `keep - 1` newest over the
/// same intro range (items 0..100), so the intro recurs only among the
/// newest `keep`. Compared with every other fingerprint the share is
/// (keep − 1)/(n − 1): no intro. Compared with its `keep` peers it is
/// (keep − 1)/keep: an intro.
async fn peer_count_case(n: usize, keep: usize) {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, fps) = seed_fingerprints(&app, &alice, n).await;
    let (newest_episode, newest_fp) = fps[n - 1];
    let matches: Vec<FingerprintMatch> = fps[n - keep..n - 1]
        .iter()
        .map(|(_, fp)| FingerprintMatch {
            fp_a: newest_fp,
            fp_b: *fp,
            a_start: 0,
            a_end: 100,
            b_start: 0,
            b_end: 100,
        })
        .collect();
    AnalysisRepo::replace_matches(&app.repo(), newest_fp, &matches)
        .await
        .unwrap();
    let has_intro = |segs: Vec<EpisodeSegment>| segs.iter().any(|s| s.kind == SegmentKind::Intro);
    let target = std::collections::BTreeSet::from([newest_fp]);

    let global = settings(i64::try_from(n - 1).unwrap(), 0);
    let w = worker(&app.db, global, Arc::new(CopyQueue::default()));
    w.recompute_now(&target).await.unwrap();
    assert!(
        !has_intro(segments(&app, newest_episode).await),
        "{n} fingerprints: an intro shared by {keep} is no jingle over all of them"
    );

    let peers = settings(i64::try_from(keep).unwrap(), 0);
    let w = worker(&app.db, peers, Arc::new(CopyQueue::default()));
    w.recompute_now(&target).await.unwrap();
    let segs = segments(&app, newest_episode).await;
    assert!(
        segs.iter().any(|s| s.kind == SegmentKind::Intro),
        "{n} fingerprints, keep {keep}: [{}]",
        describe(&segs)
    );
}

#[tokio::test]
async fn recompute_uses_peer_count() {
    peer_count_case(25, 5).await;
}

#[tokio::test]
async fn recompute_uses_peer_count_with_200_fingerprints() {
    peer_count_case(200, 20).await;
}

#[tokio::test]
async fn full_pass_cleanup_prunes_unused_old_fingerprints() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (podcast, fps) = seed_fingerprints(&app, &alice, 6).await;
    // Outside the newest 3: the two oldest unused for a month, the third
    // used yesterday.
    age_fingerprint(&app, fps[0].0, 30).await;
    age_fingerprint(&app, fps[1].0, 30).await;
    age_fingerprint(&app, fps[2].0, 1).await;
    // The newest 3 stay however long ago they were used.
    age_fingerprint(&app, fps[5].0, 30).await;

    scheduler::full_pass(&app.db, &settings(3, 0), Utc::now())
        .await
        .unwrap();
    let left: std::collections::HashSet<Uuid> =
        AnalysisRepo::fingerprints_for_podcast(&app.repo(), podcast.id)
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.episode_id)
            .collect();
    let expected: std::collections::HashSet<Uuid> = fps[2..].iter().map(|(e, _)| *e).collect();
    assert_eq!(left, expected);
}

// ---------------------------------------------------------------------------
// Learned pre-roll (docs/specs/ad-detection-fixes.md, change 4)
// ---------------------------------------------------------------------------

/// Episodes 1 and 2 start with an ad that ends at their ident; episode 3's
/// pre-roll matches nothing, but its ident matches theirs, so it learns the
/// slot: `ad [0, x0)`, with x0 its ident's start.
#[tokio::test]
async fn preroll_learned_from_peers() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, fps) = seed_fingerprints(&app, &alice, 3).await;
    let (ep3, fp3) = fps[2];
    let item = |ms: i64| i32::try_from(ms * 11_025 / 1000 / i64::from(HOP)).unwrap();
    // Episode 3's ident (15–27 s) matches episodes 1 and 2's (13–25 s).
    let matches: Vec<FingerprintMatch> = fps[..2]
        .iter()
        .map(|(_, fp)| FingerprintMatch {
            fp_a: fp3,
            fp_b: *fp,
            a_start: item(15_000),
            a_end: item(27_000),
            b_start: item(13_000),
            b_end: item(25_000),
        })
        .collect();
    AnalysisRepo::replace_matches(&app.repo(), fp3, &matches)
        .await
        .unwrap();
    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    let target = std::collections::BTreeSet::from([fp3]);

    // While the peers have no pre-roll, nothing is learned.
    w.recompute_now(&target).await.unwrap();
    let before = segments(&app, ep3).await;
    let ident = before
        .iter()
        .find(|s| s.kind == SegmentKind::Intro)
        .unwrap_or_else(|| panic!("ident: [{}]", describe(&before)))
        .clone();
    assert!(
        !before.iter().any(|s| s.kind == SegmentKind::Ad),
        "[{}]",
        describe(&before)
    );

    // Episodes 1 and 2 (outside the batch: their stored segments) start
    // with an ad ending at their ident.
    for (episode, _) in &fps[..2] {
        let now = Utc::now();
        let segs = [
            super::segment(*episode, SegmentKind::Ad, 0, 12_500, now),
            super::segment(*episode, SegmentKind::Intro, 13_000, 25_000, now),
        ];
        SegmentRepo::replace_for_episode(&app.repo(), *episode, &segs)
            .await
            .unwrap();
    }
    w.recompute_now(&target).await.unwrap();
    let after = segments(&app, ep3).await;
    let ad = after
        .iter()
        .find(|s| s.kind == SegmentKind::Ad)
        .unwrap_or_else(|| panic!("no learned pre-roll: [{}]", describe(&after)));
    assert_eq!((ad.start_ms, ad.end_ms), (0, ident.start_ms));
    assert!(
        after
            .iter()
            .any(|s| s.kind == SegmentKind::Intro && s.start_ms == ident.start_ms),
        "the ident stays: [{}]",
        describe(&after)
    );
}

/// The same, with the peers derived in the batch of the episode that learns.
/// Their leading ad comes from audio evidence (a spot shared with one other
/// podcast) and is read from memory: the learner has the lowest fingerprint
/// id, so it is derived and written before the peers' segments are stored,
/// and only the batch can show their pre-roll.
#[tokio::test]
async fn preroll_learned_from_peers_in_the_same_batch() {
    use rpodder_audio::segments::PREROLL_CONFIDENCE;

    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (_, fps) = seed_fingerprints(&app, &alice, 3).await;
    let (_, other) = seed_fingerprints(&app, &alice, 1).await;
    let ((learner, fp_l), (peer1, fp_1), (peer2, fp_2)) = (fps[0], fps[1], fps[2]);
    let fp_q = other[0].1;
    assert!(
        fp_l < fp_1 && fp_l < fp_2,
        "the learner comes first in the batch"
    );
    let item = |ms: i64| i32::try_from(ms * 11_025 / 1000 / i64::from(HOP)).unwrap();
    let pair = |fp_a: i64, fp_b: i64, a: (i64, i64), b: (i64, i64)| FingerprintMatch {
        fp_a,
        fp_b,
        a_start: item(a.0),
        a_end: item(a.1),
        b_start: item(b.0),
        b_end: item(b.1),
    };
    let ident = (20_000, 32_000); // in the peers
    let learner_ident = (18_000, 30_000);
    let spot = (0, 17_000); // the peers' pre-roll, ending shortly before their ident...
    let mid_roll = (60_000, 77_000); // ...is a mid-roll of the other podcast
    // `replace_matches` clears both sides: each row goes in with the later of
    // its two fingerprints.
    let repo = app.repo();
    let rows = [
        (fp_1, vec![pair(fp_1, fp_q, spot, mid_roll)]),
        (
            fp_2,
            vec![
                pair(fp_2, fp_q, spot, mid_roll),
                pair(fp_2, fp_1, ident, ident),
            ],
        ),
        (
            fp_l,
            vec![
                pair(fp_l, fp_1, learner_ident, ident),
                pair(fp_l, fp_2, learner_ident, ident),
            ],
        ),
    ];
    for (fp, matches) in rows {
        AnalysisRepo::replace_matches(&repo, fp, &matches)
            .await
            .unwrap();
    }
    for peer in [peer1, peer2] {
        assert!(segments(&app, peer).await.is_empty());
    }

    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    let batch = std::collections::BTreeSet::from([fp_l, fp_1, fp_2]);
    w.recompute_now(&batch).await.unwrap();

    for peer in [peer1, peer2] {
        let segs = segments(&app, peer).await;
        assert!(
            segs.iter().any(|s| s.kind == SegmentKind::Ad
                && s.start_ms == 0
                && s.confidence > PREROLL_CONFIDENCE),
            "the peer's pre-roll from evidence: [{}]",
            describe(&segs)
        );
    }
    let segs = segments(&app, learner).await;
    let anchor = segs
        .iter()
        .find(|s| s.kind == SegmentKind::Intro)
        .unwrap_or_else(|| panic!("ident: [{}]", describe(&segs)));
    let ad = segs
        .iter()
        .find(|s| s.kind == SegmentKind::Ad)
        .unwrap_or_else(|| panic!("no learned pre-roll: [{}]", describe(&segs)));
    assert_eq!((ad.start_ms, ad.end_ms), (0, anchor.start_ms));
    assert_eq!(ad.confidence, PREROLL_CONFIDENCE, "learned, not found");
}

/// `rpodder analysis recompute`: segments re-derived from stored matches,
/// one batch per podcast, without downloading anything.
#[tokio::test]
async fn recompute_scope_rederives_segments_without_download() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let (podcast, fps) = seed_fingerprints(&app, &alice, 3).await;
    // The three share an intro (items 0..100). `replace_matches` clears both
    // sides: each row goes in with the later of its two fingerprints.
    let row = |fp_a: i64, fp_b: i64| FingerprintMatch {
        fp_a,
        fp_b,
        a_start: 0,
        a_end: 100,
        b_start: 0,
        b_end: 100,
    };
    let repo = app.repo();
    let [(_, fp0), (_, fp1), (_, fp2)] = [fps[0], fps[1], fps[2]];
    AnalysisRepo::replace_matches(&repo, fp1, &[row(fp1, fp0)])
        .await
        .unwrap();
    AnalysisRepo::replace_matches(&repo, fp2, &[row(fp2, fp0), row(fp2, fp1)])
        .await
        .unwrap();
    for (episode, _) in &fps {
        assert!(segments(&app, *episode).await.is_empty());
    }

    let s = Arc::new(settings(20, 0));
    let counts = crate::analysis::recompute_scope(app.db.clone(), s.clone(), Some(podcast.id))
        .await
        .unwrap();
    assert_eq!(counts, (1, 3));
    for (episode, _) in &fps {
        let segs = segments(&app, *episode).await;
        assert!(
            segs.iter().any(|s| s.kind == SegmentKind::Intro),
            "[{}]",
            describe(&segs)
        );
    }
    let today = Utc::now().date_naive();
    assert_eq!(
        AnalysisRepo::usage_for(&repo, today).await.unwrap(),
        0,
        "nothing downloaded"
    );
    // Every podcast with fingerprints, subscribed or not: add one nobody
    // subscribes to any more.
    let (orphan, _) = seed_fingerprints(&app, &alice, 2).await;
    sqlx::query("UPDATE podcasts SET subscribers = 0 WHERE id = ?")
        .bind(orphan.id.to_string())
        .execute(&sqlite_pool(&app))
        .await
        .unwrap();
    let subscribed = AnalysisRepo::subscribed_podcasts(&repo).await.unwrap();
    assert!(subscribed.iter().all(|(id, _)| *id != orphan.id));
    let all = crate::analysis::recompute_scope(app.db.clone(), s, None)
        .await
        .unwrap();
    assert_eq!(all, (2, 5));
}

/// A rule change that relabels a segment keeps its identity: an intro an
/// admin suppressed, recomputed into an ad with the same edges (a cross match
/// with another podcast now labels it), is the same segment, still suppressed.
#[tokio::test]
async fn relabelled_segment_keeps_its_reports() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;
    let root = app.create_user("root").await;
    UserRepo::set_admin(&app.repo(), root.user.id, true)
        .await
        .unwrap();
    let (_, fps) = seed_fingerprints(&app, &alice, 3).await;
    let (_, other) = seed_fingerprints(&app, &alice, 1).await;
    let [(_, fp0), (_, fp1), (target, fp2)] = [fps[0], fps[1], fps[2]];
    let fp_q = other[0].1;
    let row = |fp_a: i64, fp_b: i64, b_start: i32| FingerprintMatch {
        fp_a,
        fp_b,
        a_start: 0,
        a_end: 100,
        b_start,
        b_end: b_start + 100,
    };
    let repo = app.repo();
    AnalysisRepo::replace_matches(&repo, fp1, &[row(fp1, fp0, 0)])
        .await
        .unwrap();
    AnalysisRepo::replace_matches(&repo, fp2, &[row(fp2, fp0, 0), row(fp2, fp1, 0)])
        .await
        .unwrap();
    let w = worker(&app.db, settings(20, 0), Arc::new(CopyQueue::default()));
    w.recompute_now(&std::collections::BTreeSet::from([fp0, fp1, fp2]))
        .await
        .unwrap();
    let before = segments(&app, target).await;
    let intro = before
        .iter()
        .find(|s| s.kind == SegmentKind::Intro)
        .unwrap_or_else(|| panic!("intro: [{}]", describe(&before)))
        .clone();
    assert!(
        SegmentRepo::add_report(&repo, intro.id, root.user.id, Utc::now())
            .await
            .unwrap()
    );

    // The same stretch now also matches another podcast: cross evidence
    // labels it an ad.
    let rows = [row(fp2, fp0, 0), row(fp2, fp1, 0), row(fp2, fp_q, 500)];
    AnalysisRepo::replace_matches(&repo, fp2, &rows)
        .await
        .unwrap();
    w.recompute_now(&std::collections::BTreeSet::from([fp2]))
        .await
        .unwrap();
    let after = segments(&app, target).await;
    let relabelled = after
        .iter()
        .find(|s| s.id == intro.id)
        .unwrap_or_else(|| panic!("the segment kept its id: [{}]", describe(&after)));
    assert_eq!(relabelled.kind, SegmentKind::Ad, "[{}]", describe(&after));
    assert_eq!(
        (relabelled.start_ms, relabelled.end_ms),
        (intro.start_ms, intro.end_ms)
    );
    let states = SegmentRepo::report_states(&repo, target, alice.user.id)
        .await
        .unwrap();
    assert!(
        states.contains(&(intro.id, false, true)),
        "still suppressed: {states:?}"
    );
}
