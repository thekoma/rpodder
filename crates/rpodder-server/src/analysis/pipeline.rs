//! Enclosure downloads. With `audio-analysis`, [`download_and_fingerprint`]
//! fingerprints while it streams: the async side reads the response and
//! hands the bytes through a small channel to the decoder on the analysis
//! thread, so at most about 512 KB is in memory; it can also keep the bytes
//! in a file for the episode cache. [`download_to_file`] (built without
//! `audio-analysis` too) only stores the body, for the cache's own downloads.

use std::io;
use std::path::Path;
#[cfg(feature = "audio-analysis")]
use std::path::PathBuf;
#[cfg(feature = "audio-analysis")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "audio-analysis")]
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(feature = "audio-analysis")]
use std::time::Duration;

#[cfg(feature = "audio-analysis")]
use bytes::Bytes;
use reqwest::header;
use tokio::io::AsyncWriteExt;
#[cfg(feature = "audio-analysis")]
use tokio::sync::mpsc;
#[cfg(feature = "audio-analysis")]
use tracing::warn;

#[cfg(feature = "audio-analysis")]
use rpodder_audio::decode::{DecodeLimits, fingerprint_stream};
#[cfg(feature = "audio-analysis")]
use rpodder_audio::{AnalyzeError, Fingerprinted};
use rpodder_feed::{FetchError, MediaFetcher};

#[cfg(feature = "audio-analysis")]
use super::AnalysisSettings;
#[cfg(feature = "audio-analysis")]
use super::metrics;
#[cfg(feature = "audio-analysis")]
use super::thread::AnalysisThread;

/// Longest audio analysed (6 h).
#[cfg(feature = "audio-analysis")]
const MAX_AUDIO_SECONDS: u64 = 6 * 3600;
/// Wall-clock limit of one download.
#[cfg(feature = "audio-analysis")]
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Pieces handed to the decoder, and how many may wait in the channel.
#[cfg(feature = "audio-analysis")]
const PIECE_BYTES: usize = 64 * 1024;
#[cfg(feature = "audio-analysis")]
const CHANNEL_PIECES: usize = 8;
/// Longest ETag stored (the column is VARCHAR(256)).
const MAX_ETAG_LEN: usize = 256;

/// Why a download or analysis did not produce a result.
#[derive(Debug)]
#[cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]
pub enum PipelineError {
    Http(u16),
    Network,
    Timeout,
    TooLarge,
    Forbidden,
    Truncated,
    /// A local file could not be written ([`download_to_file`]).
    #[allow(dead_code)] // the error is only read through Debug, in logs
    Io(io::Error),
    #[cfg(feature = "audio-analysis")]
    Analyze(AnalyzeError),
    Panic(String),
}

/// What [`download_and_fingerprint`] did.
#[cfg(feature = "audio-analysis")]
pub struct Downloaded {
    pub result: Result<Fingerprinted, PipelineError>,
    /// Bytes received, whatever the outcome (they count against the daily cap).
    pub bytes: i64,
    pub content_length: Option<i64>,
    pub etag: Option<String>,
    /// The response's Content-Type header.
    pub content_type: Option<String>,
    /// The file the body was kept in: `Some` only when `keep` was given, the
    /// whole body arrived and was written, and `result` is `Ok`. Otherwise
    /// the file was removed.
    pub kept: Option<PathBuf>,
    /// CPU time of the analysis thread.
    pub cpu: Duration,
}

#[cfg(feature = "audio-analysis")]
impl Downloaded {
    fn failed(e: PipelineError) -> Self {
        Self {
            result: Err(e),
            bytes: 0,
            content_length: None,
            etag: None,
            content_type: None,
            kept: None,
            cpu: Duration::ZERO,
        }
    }
}

/// What [`download_to_file`] stored.
#[derive(Debug)]
pub struct FileDownload {
    pub bytes: u64,
    pub etag: Option<String>,
    pub content_length: Option<u64>,
    pub content_type: Option<String>,
}

fn map_fetch_error(e: FetchError) -> PipelineError {
    match e {
        FetchError::Status(code) => PipelineError::Http(code),
        FetchError::Forbidden(_) => PipelineError::Forbidden,
        FetchError::Http(e) if e.is_timeout() => PipelineError::Timeout,
        _ => PipelineError::Network,
    }
}

/// A body read error: a timeout, a connection closed before the declared
/// length (`Truncated`), or another network failure.
fn body_error(e: &reqwest::Error, declared: Option<u64>) -> PipelineError {
    if e.is_timeout() {
        PipelineError::Timeout
    } else if declared.is_some() && closed_early(e) {
        PipelineError::Truncated
    } else {
        PipelineError::Network
    }
}

/// The response's ETag (when short enough to store) and Content-Type.
fn etag_and_type(response: &reqwest::Response) -> (Option<String>, Option<String>) {
    let text = |name: header::HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let etag = text(header::ETAG).filter(|v| v.len() <= MAX_ETAG_LEN);
    (etag, text(header::CONTENT_TYPE))
}

/// The lowercase extension of the URL path's last segment, if it looks like one.
pub(crate) fn url_extension(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let last = parsed.path_segments()?.next_back()?;
    let (_, ext) = last.rsplit_once('.')?;
    let ok = (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| ext.to_ascii_lowercase())
}

/// GET `url` and stream the whole body into a new file at `sink`, calling
/// `progress(received, total)` after each chunk. `TooLarge` above
/// `max_bytes` (declared or received), `Truncated` when fewer bytes than the
/// Content-Length arrive. No rate limit and no overall timeout (the caller
/// sets one). On any error the file is removed.
pub async fn download_to_file(
    fetcher: &MediaFetcher,
    url: &str,
    max_bytes: u64,
    sink: &Path,
    progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
) -> Result<FileDownload, PipelineError> {
    let result = stream_to_file(fetcher, url, max_bytes, sink, progress).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(sink).await;
    }
    result
}

async fn stream_to_file(
    fetcher: &MediaFetcher,
    url: &str,
    max_bytes: u64,
    sink: &Path,
    progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
) -> Result<FileDownload, PipelineError> {
    let mut response = fetcher.get(url).await.map_err(map_fetch_error)?;
    let declared = response.content_length();
    if declared.is_some_and(|n| n > max_bytes) {
        return Err(PipelineError::TooLarge);
    }
    let (etag, content_type) = etag_and_type(&response);
    let mut file = tokio::fs::File::create(sink)
        .await
        .map_err(PipelineError::Io)?;
    let mut received = 0u64;
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => return Err(body_error(&e, declared)),
        };
        received = received.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if received > max_bytes {
            return Err(PipelineError::TooLarge);
        }
        file.write_all(&chunk).await.map_err(PipelineError::Io)?;
        progress(received, declared);
    }
    file.flush().await.map_err(PipelineError::Io)?;
    if declared.is_some_and(|n| received < n) {
        return Err(PipelineError::Truncated);
    }
    Ok(FileDownload {
        bytes: received,
        etag,
        content_length: declared,
        content_type,
    })
}

/// Decode `reader` on `thread` and fingerprint it. The work is handed to the
/// thread at once, so the caller can feed the reader meanwhile; `cancel`
/// stops the decoder. Returns the result and the thread CPU time.
#[cfg(feature = "audio-analysis")]
fn fingerprint_reader<R: io::Read + Send + Sync + 'static>(
    thread: &AnalysisThread,
    reader: R,
    mime: Option<&str>,
    ext: Option<&str>,
    cancel: Arc<AtomicBool>,
) -> impl Future<Output = (Result<Fingerprinted, PipelineError>, Duration)> + Send + 'static {
    let mime = mime.map(str::to_string);
    let ext = ext.map(str::to_string);
    let decoding = thread.run(move || {
        let limits = DecodeLimits {
            max_seconds: MAX_AUDIO_SECONDS,
        };
        fingerprint_stream(reader, mime.as_deref(), ext.as_deref(), &limits, &cancel)
    });
    async move {
        match decoding.await {
            Ok((result, cpu)) => (result.map_err(PipelineError::Analyze), cpu),
            Err(panic) => (Err(PipelineError::Panic(panic)), Duration::ZERO),
        }
    }
}

/// Fingerprint the file at `path` on `thread`. `mime` and `ext` are probe
/// hints. The thread's CPU time goes to the analysis CPU metric.
#[cfg(feature = "audio-analysis")]
pub async fn fingerprint_file(
    thread: &AnalysisThread,
    path: &Path,
    mime: Option<&str>,
    ext: Option<&str>,
) -> Result<Fingerprinted, PipelineError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| PipelineError::Analyze(AnalyzeError::Io(e)))?
        .into_std()
        .await;
    let cancel = Arc::new(AtomicBool::new(false));
    let (result, cpu) = fingerprint_reader(thread, file, mime, ext, cancel).await;
    metrics::add_cpu(cpu);
    result
}

/// Download `url` and fingerprint it on `thread`. Never fails as a whole:
/// the outcome and the bytes spent are in the returned [`Downloaded`].
///
/// With `keep`, each chunk is also written to a new file at that path
/// before it goes to the decoder. A create or write error drops that copy
/// (logged) and the analysis carries on. See [`Downloaded::kept`].
#[cfg(feature = "audio-analysis")]
pub async fn download_and_fingerprint(
    fetcher: &MediaFetcher,
    thread: &AnalysisThread,
    url: &str,
    mime: Option<&str>,
    s: &AnalysisSettings,
    keep: Option<&Path>,
) -> Downloaded {
    let response = match fetcher.get(url).await {
        Ok(r) => r,
        Err(e) => return Downloaded::failed(map_fetch_error(e)),
    };
    let declared = response.content_length();
    let content_length = declared.and_then(|n| i64::try_from(n).ok());
    let (etag, content_type) = etag_and_type(&response);
    if declared.is_some_and(|n| n > s.max_episode_bytes) {
        return Downloaded {
            content_length,
            etag,
            content_type,
            ..Downloaded::failed(PipelineError::TooLarge)
        };
    }

    let mut sink = match keep {
        Some(path) => open_sink(path).await,
        None => None,
    };
    let (tx, rx) = mpsc::channel::<io::Result<Bytes>>(CHANNEL_PIECES);
    let cancel = Arc::new(AtomicBool::new(false));
    let reader = ChannelReader {
        rx: Mutex::new(rx),
        cur: Bytes::new(),
    };
    let ext = url_extension(url);
    let decoding = fingerprint_reader(thread, reader, mime, ext.as_deref(), cancel.clone());

    let mut bytes = 0i64;
    let pumped = tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        pump(response, tx, &mut bytes, &cancel, s, declared, &mut sink),
    )
    .await;
    let (async_reason, complete) = match pumped {
        Ok(p) => (p.reason, p.complete),
        Err(_) => {
            cancel.store(true, Ordering::SeqCst);
            (Some(PipelineError::Timeout), false)
        }
    };

    let (decoded, cpu) = decoding.await;
    // A reason seen on the download side wins over the decoder's result.
    let result = match async_reason {
        Some(reason) => Err(reason),
        None => decoded,
    };
    let kept = match keep {
        Some(path) => close_sink(path, sink, complete && result.is_ok()).await,
        None => None,
    };
    Downloaded {
        result,
        bytes,
        content_length,
        etag,
        content_type,
        kept,
        cpu,
    }
}

/// The kept copy's file, or `None` (logged) when it cannot be created.
#[cfg(feature = "audio-analysis")]
async fn open_sink(path: &Path) -> Option<tokio::fs::File> {
    match tokio::fs::File::create(path).await {
        Ok(file) => Some(file),
        Err(e) => {
            warn!(error = %e, "analysis: cannot keep the download");
            None
        }
    }
}

/// Finish the kept copy: `Some(path)` when `keep_it` and every write
/// succeeded, else the file is removed.
#[cfg(feature = "audio-analysis")]
async fn close_sink(path: &Path, sink: Option<tokio::fs::File>, keep_it: bool) -> Option<PathBuf> {
    if let (true, Some(mut file)) = (keep_it, sink) {
        match file.flush().await {
            Ok(()) => return Some(path.to_path_buf()),
            Err(e) => warn!(error = %e, "analysis: cannot keep the download"),
        }
    }
    let _ = tokio::fs::remove_file(path).await;
    None
}

/// How [`pump`] ended.
#[cfg(feature = "audio-analysis")]
struct Pumped {
    /// A download-side failure, if any.
    reason: Option<PipelineError>,
    /// The body ended normally (and was not short of its Content-Length).
    complete: bool,
}

/// Copy the response body into the decoder's channel (and the kept copy,
/// first), counting bytes and throttling. A closed channel means the decoder
/// already finished (it rejected the stream, for instance): the download
/// stops there and the decoder's result stands, but the body is incomplete.
#[cfg(feature = "audio-analysis")]
async fn pump(
    mut response: reqwest::Response,
    tx: mpsc::Sender<io::Result<Bytes>>,
    bytes: &mut i64,
    cancel: &AtomicBool,
    s: &AnalysisSettings,
    declared: Option<u64>,
    sink: &mut Option<tokio::fs::File>,
) -> Pumped {
    let failed = |reason| Pumped {
        reason: Some(reason),
        complete: false,
    };
    let started = tokio::time::Instant::now();
    loop {
        let mut chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => {
                let _ = tx.send(Err(io::Error::other("network"))).await;
                return failed(body_error(&e, declared));
            }
        };
        *bytes = bytes.saturating_add(i64::try_from(chunk.len()).unwrap_or(i64::MAX));
        if u64::try_from(*bytes).unwrap_or(u64::MAX) > s.max_episode_bytes {
            cancel.store(true, Ordering::SeqCst);
            return failed(PipelineError::TooLarge);
        }
        if let Some(file) = sink.as_mut()
            && let Err(e) = file.write_all(&chunk).await
        {
            warn!(error = %e, "analysis: cannot keep the download");
            *sink = None;
        }
        while !chunk.is_empty() {
            let piece = chunk.split_to(chunk.len().min(PIECE_BYTES));
            if tx.send(Ok(piece)).await.is_err() {
                return Pumped {
                    reason: None,
                    complete: false,
                };
            }
        }
        throttle(started, *bytes, s.max_rate_bytes).await;
    }
    let received = u64::try_from(*bytes).unwrap_or(0);
    if declared.is_some_and(|n| received < n) {
        let _ = tx.send(Err(io::Error::other("truncated"))).await;
        return failed(PipelineError::Truncated);
    }
    Pumped {
        reason: None,
        complete: true,
    }
}

/// The server closed the connection before the declared Content-Length was
/// reached (hyper reports it as an unexpected end of file), as opposed to a
/// reset or another network failure.
fn closed_early(e: &reqwest::Error) -> bool {
    let mut source = std::error::Error::source(e);
    while let Some(err) = source {
        let eof = err
            .downcast_ref::<io::Error>()
            .is_some_and(|io| io.kind() == io::ErrorKind::UnexpectedEof);
        if eof {
            return true;
        }
        source = err.source();
    }
    false
}

/// Sleep until `bytes` at `rate` bytes per second would have taken as long.
#[cfg(feature = "audio-analysis")]
async fn throttle(started: tokio::time::Instant, bytes: i64, rate: Option<u64>) {
    let Some(rate) = rate.filter(|r| *r > 0) else {
        return;
    };
    let due = Duration::from_secs_f64(bytes.max(0) as f64 / rate as f64);
    let elapsed = started.elapsed();
    if due > elapsed {
        tokio::time::sleep(due - elapsed).await;
    }
}

/// Blocking `Read` over the channel the download side fills. A closed
/// channel is the end of the stream; an `Err` item is a read error. The
/// `Mutex` only makes it `Sync` (it is never contended).
#[cfg(feature = "audio-analysis")]
struct ChannelReader {
    rx: Mutex<mpsc::Receiver<io::Result<Bytes>>>,
    cur: Bytes,
}

#[cfg(feature = "audio-analysis")]
impl io::Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.cur.is_empty() {
            let rx = self.rx.get_mut().unwrap_or_else(PoisonError::into_inner);
            match rx.blocking_recv() {
                Some(Ok(piece)) => self.cur = piece,
                Some(Err(e)) => return Err(e),
                None => return Ok(0),
            }
        }
        let n = buf.len().min(self.cur.len());
        buf[..n].copy_from_slice(&self.cur.split_to(n));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex as StdMutex;

    use tokio::io::AsyncReadExt;

    use super::*;

    #[test]
    fn extension_from_the_path() {
        assert_eq!(
            url_extension("https://x/a/ep.MP3?t=1").as_deref(),
            Some("mp3")
        );
        assert_eq!(
            url_extension("https://x/a/ep.m4a#x").as_deref(),
            Some("m4a")
        );
        assert_eq!(url_extension("https://x/a/episode"), None);
        assert_eq!(url_extension("https://x/a.b/episode"), None);
        assert_eq!(url_extension("not a url"), None);
    }

    /// A fresh directory under the system temp dir, removed on drop.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("rpodder-pipeline-{}", uuid::Uuid::now_v7()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn is_empty(&self) -> bool {
            std::fs::read_dir(&self.0).unwrap().next().is_none()
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Serve every connection with `head`, then `body`, then close. Returns
    /// the URL of `/episode.wav`.
    async fn serve_raw(head: String, body: Vec<u8>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let (head, body) = (head.clone(), body.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let mut seen = Vec::new();
                    while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => seen.extend_from_slice(&buf[..n]),
                        }
                    }
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(&body).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}/episode.wav")
    }

    /// A complete response with a Content-Length.
    async fn serve(body: Vec<u8>, content_type: &str) -> String {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\netag: \"v1\"\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        serve_raw(head, body).await
    }

    /// A response that declares `declared` bytes and sends `body`, shorter.
    async fn serve_truncated(body: Vec<u8>, declared: usize) -> String {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\ncontent-length: {declared}\r\n\
             connection: close\r\n\r\n"
        );
        serve_raw(head, body).await
    }

    /// A response without a Content-Length (the body ends at close).
    async fn serve_undeclared(body: Vec<u8>) -> String {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\nconnection: close\r\n\r\n";
        serve_raw(head.to_string(), body).await
    }

    fn fetcher() -> MediaFetcher {
        MediaFetcher::with_private("rpodder-test", true)
    }

    fn bytes_of(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 253) as u8).collect()
    }

    #[tokio::test]
    async fn download_to_file_stores_the_body_and_reports_progress() {
        let dir = TestDir::new();
        let body = bytes_of(700_000);
        let url = serve(body.clone(), "text/html").await;
        let sink = dir.0.join("dl");
        let calls = StdMutex::new(Vec::new());
        let progress = |received: u64, total: Option<u64>| {
            calls.lock().unwrap().push((received, total));
        };

        let done = download_to_file(&fetcher(), &url, 1 << 20, &sink, &progress)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&sink).unwrap(), body);
        assert_eq!(done.bytes, body.len() as u64);
        assert_eq!(done.content_length, Some(body.len() as u64));
        assert_eq!(done.etag.as_deref(), Some("\"v1\""));
        assert_eq!(done.content_type.as_deref(), Some("text/html"));

        let calls = calls.into_inner().unwrap();
        assert!(!calls.is_empty());
        assert!(calls.windows(2).all(|w| w[0].0 < w[1].0), "{calls:?}");
        assert!(calls.iter().all(|(_, t)| *t == Some(body.len() as u64)));
        assert_eq!(calls.last().unwrap().0, body.len() as u64);
    }

    #[tokio::test]
    async fn download_to_file_refuses_too_large() {
        let dir = TestDir::new();
        let sink = dir.0.join("dl");
        let none = |_: u64, _: Option<u64>| {};

        // Declared above the cap: nothing is fetched into a file.
        let url = serve(bytes_of(5000), "audio/wav").await;
        let result = download_to_file(&fetcher(), &url, 4999, &sink, &none).await;
        assert!(matches!(result, Err(PipelineError::TooLarge)), "{result:?}");
        assert!(!sink.exists());

        // Undeclared, and more arrives than the cap: the partial file goes.
        let url = serve_undeclared(bytes_of(300_000)).await;
        let result = download_to_file(&fetcher(), &url, 100_000, &sink, &none).await;
        assert!(matches!(result, Err(PipelineError::TooLarge)), "{result:?}");
        assert!(!sink.exists());

        // Exactly the cap is fine.
        let url = serve_undeclared(bytes_of(100_000)).await;
        let done = download_to_file(&fetcher(), &url, 100_000, &sink, &none)
            .await
            .unwrap();
        assert_eq!(done.bytes, 100_000);
        assert_eq!(done.content_length, None);
    }

    #[tokio::test]
    async fn download_to_file_detects_truncation() {
        let dir = TestDir::new();
        let sink = dir.0.join("dl");
        let url = serve_truncated(bytes_of(10_000), 50_000).await;
        let result = download_to_file(&fetcher(), &url, 1 << 20, &sink, &|_, _| {}).await;
        assert!(
            matches!(result, Err(PipelineError::Truncated)),
            "{result:?}"
        );
        assert!(!sink.exists());
        assert!(dir.is_empty());

        // An HTTP error status, and a sink that cannot be created.
        let head = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_string();
        let url = serve_raw(head, Vec::new()).await;
        let result = download_to_file(&fetcher(), &url, 1 << 20, &sink, &|_, _| {}).await;
        assert!(
            matches!(result, Err(PipelineError::Http(404))),
            "{result:?}"
        );
        let url = serve(bytes_of(10), "audio/wav").await;
        let nowhere = dir.0.join("missing/dl");
        let result = download_to_file(&fetcher(), &url, 1 << 20, &nowhere, &|_, _| {}).await;
        assert!(matches!(result, Err(PipelineError::Io(_))), "{result:?}");
    }

    #[cfg(feature = "audio-analysis")]
    mod keep {
        use rpodder_audio::testkit::{FIXTURE_RATE, podcast_a, programme, wav_bytes};

        use super::*;

        fn settings() -> AnalysisSettings {
            AnalysisSettings {
                workers: 1,
                backfill: 10,
                keep: 20,
                daily_cap_bytes: None,
                user_cap_bytes: None,
                max_rate_bytes: None,
                max_episode_bytes: 64 * 1024 * 1024,
                start_delay_max: Duration::ZERO,
            }
        }

        async fn run(url: &str, keep: Option<&Path>) -> Downloaded {
            let thread = AnalysisThread::spawn("test-keep").unwrap();
            download_and_fingerprint(&fetcher(), &thread, url, None, &settings(), keep).await
        }

        #[tokio::test]
        async fn a_normal_end_keeps_the_file_byte_for_byte() {
            let dir = TestDir::new();
            let wav = podcast_a().remove(0).wav;
            let url = serve(wav.clone(), "audio/wav").await;
            let keep = dir.0.join("analysis-1");

            let d = run(&url, Some(&keep)).await;
            let fp = d.result.expect("analysed");
            assert!(fp.duration_ms > 100_000);
            assert_eq!(d.kept.as_deref(), Some(keep.as_path()));
            assert_eq!(std::fs::read(&keep).unwrap(), wav);
            assert_eq!(d.bytes, wav.len() as i64);
            assert_eq!(d.content_type.as_deref(), Some("audio/wav"));
            assert_eq!(d.etag.as_deref(), Some("\"v1\""));

            // Without `keep` nothing is written.
            let d = run(&url, None).await;
            assert!(d.result.is_ok());
            assert!(d.kept.is_none());
            assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
        }

        #[tokio::test]
        async fn an_early_decoder_close_keeps_nothing() {
            let dir = TestDir::new();
            // The decoder stops at the end of the WAV data chunk; 2 MB of
            // trailing bytes are still on the wire, past the channel's room.
            let mut body = wav_bytes(&programme(7, 20.0), FIXTURE_RATE);
            body.extend(std::iter::repeat_n(0u8, 2 << 20));
            let url = serve(body, "audio/wav").await;
            let keep = dir.0.join("analysis-2");

            let d = run(&url, Some(&keep)).await;
            assert!(d.result.is_ok(), "the analysis result stands");
            assert!(d.kept.is_none());
            assert!(!keep.exists(), "the partial copy is removed");
        }

        #[tokio::test]
        async fn a_rejected_stream_keeps_nothing() {
            let dir = TestDir::new();
            let url = serve(bytes_of(1 << 20), "audio/wav").await;
            let keep = dir.0.join("analysis-3");

            let d = run(&url, Some(&keep)).await;
            assert!(matches!(d.result, Err(PipelineError::Analyze(_))));
            assert!(d.kept.is_none());
            assert!(dir.is_empty());
        }

        #[tokio::test]
        async fn a_truncated_body_keeps_nothing() {
            let dir = TestDir::new();
            let wav = podcast_a().remove(0).wav;
            let url = serve_truncated(wav[..wav.len() / 2].to_vec(), wav.len()).await;
            let keep = dir.0.join("analysis-4");

            let d = run(&url, Some(&keep)).await;
            assert!(
                matches!(d.result, Err(PipelineError::Truncated)),
                "{:?}",
                d.result.err()
            );
            assert!(d.kept.is_none());
            assert!(dir.is_empty());
        }

        #[tokio::test]
        async fn an_unwritable_keep_does_not_stop_the_analysis() {
            let dir = TestDir::new();
            let wav = podcast_a().remove(0).wav;
            let url = serve(wav, "audio/wav").await;
            let keep = dir.0.join("missing/analysis-5");

            let d = run(&url, Some(&keep)).await;
            assert!(d.result.is_ok());
            assert!(d.kept.is_none());
            assert!(dir.is_empty());
        }

        #[tokio::test]
        async fn fingerprint_file_matches_the_streamed_fingerprint() {
            let dir = TestDir::new();
            let wav = podcast_a().remove(1).wav;
            let path = dir.0.join("ep.wav");
            std::fs::write(&path, &wav).unwrap();
            let url = serve(wav, "audio/wav").await;

            let thread = AnalysisThread::spawn("test-file").unwrap();
            let from_file = fingerprint_file(&thread, &path, None, Some("wav"))
                .await
                .unwrap();
            let streamed = run(&url, None).await.result.unwrap();
            assert_eq!(from_file.fingerprint, streamed.fingerprint);
            assert_eq!(from_file.duration_ms, streamed.duration_ms);

            let missing = fingerprint_file(&thread, &dir.0.join("gone"), None, None).await;
            assert!(matches!(
                missing,
                Err(PipelineError::Analyze(AnalyzeError::Io(_)))
            ));
        }

        #[test]
        fn channel_reader_reads_pieces_then_eof() {
            use std::io::Read;
            let (tx, rx) = mpsc::channel(4);
            tx.try_send(Ok(Bytes::from_static(b"abc"))).unwrap();
            tx.try_send(Ok(Bytes::from_static(b"de"))).unwrap();
            drop(tx);
            let mut reader = ChannelReader {
                rx: Mutex::new(rx),
                cur: Bytes::new(),
            };
            let mut out = Vec::new();
            reader.read_to_end(&mut out).unwrap();
            assert_eq!(out, b"abcde");
        }

        #[test]
        fn channel_reader_passes_errors() {
            use std::io::Read;
            let (tx, rx) = mpsc::channel(4);
            tx.try_send(Err(io::Error::other("network"))).unwrap();
            let mut reader = ChannelReader {
                rx: Mutex::new(rx),
                cur: Bytes::new(),
            };
            let mut buf = [0u8; 8];
            assert!(reader.read(&mut buf).is_err());
        }
    }
}
