//! Download an enclosure and fingerprint it while it streams: the async side
//! reads the response and hands the bytes through a small channel to the
//! decoder on the analysis thread, so at most about 512 KB is in memory.

use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use reqwest::header;
use tokio::sync::mpsc;

use rpodder_audio::decode::{DecodeLimits, fingerprint_stream};
use rpodder_audio::{AnalyzeError, Fingerprinted};
use rpodder_feed::{FetchError, MediaFetcher};

use super::AnalysisSettings;
use super::thread::AnalysisThread;

/// Longest audio analysed (6 h).
const MAX_AUDIO_SECONDS: u64 = 6 * 3600;
/// Wall-clock limit of one download.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Pieces handed to the decoder, and how many may wait in the channel.
const PIECE_BYTES: usize = 64 * 1024;
const CHANNEL_PIECES: usize = 8;
/// Longest ETag stored (the column is VARCHAR(256)).
const MAX_ETAG_LEN: usize = 256;

/// Why a download or analysis did not produce a fingerprint.
#[derive(Debug)]
pub enum PipelineError {
    Http(u16),
    Network,
    Timeout,
    TooLarge,
    Forbidden,
    Truncated,
    Analyze(AnalyzeError),
    Panic(String),
}

/// What [`download_and_fingerprint`] did.
pub struct Downloaded {
    pub result: Result<Fingerprinted, PipelineError>,
    /// Bytes received, whatever the outcome (they count against the daily cap).
    pub bytes: i64,
    pub content_length: Option<i64>,
    pub etag: Option<String>,
    /// CPU time of the analysis thread.
    pub cpu: Duration,
}

impl Downloaded {
    fn failed(e: PipelineError) -> Self {
        Self {
            result: Err(e),
            bytes: 0,
            content_length: None,
            etag: None,
            cpu: Duration::ZERO,
        }
    }
}

fn map_fetch_error(e: FetchError) -> PipelineError {
    match e {
        FetchError::Status(code) => PipelineError::Http(code),
        FetchError::Forbidden(_) => PipelineError::Forbidden,
        FetchError::Http(e) if e.is_timeout() => PipelineError::Timeout,
        _ => PipelineError::Network,
    }
}

/// The lowercase extension of the URL path's last segment, if it looks like one.
fn url_extension(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let last = parsed.path_segments()?.next_back()?;
    let (_, ext) = last.rsplit_once('.')?;
    let ok = (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| ext.to_ascii_lowercase())
}

/// Download `url` and fingerprint it on `thread`. Never fails as a whole:
/// the outcome and the bytes spent are in the returned [`Downloaded`].
pub async fn download_and_fingerprint(
    fetcher: &MediaFetcher,
    thread: &AnalysisThread,
    url: &str,
    mime: Option<&str>,
    s: &AnalysisSettings,
) -> Downloaded {
    let response = match fetcher.get(url).await {
        Ok(r) => r,
        Err(e) => return Downloaded::failed(map_fetch_error(e)),
    };
    let declared = response.content_length();
    let content_length = declared.and_then(|n| i64::try_from(n).ok());
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= MAX_ETAG_LEN)
        .map(str::to_string);
    if declared.is_some_and(|n| n > s.max_episode_bytes) {
        return Downloaded {
            content_length,
            etag,
            ..Downloaded::failed(PipelineError::TooLarge)
        };
    }

    let (tx, rx) = mpsc::channel::<io::Result<Bytes>>(CHANNEL_PIECES);
    let cancel = Arc::new(AtomicBool::new(false));
    let decoding = {
        let reader = ChannelReader {
            rx: Mutex::new(rx),
            cur: Bytes::new(),
        };
        let mime = mime.map(str::to_string);
        let ext = url_extension(url);
        let cancel = cancel.clone();
        thread.run(move || {
            let limits = DecodeLimits {
                max_seconds: MAX_AUDIO_SECONDS,
            };
            fingerprint_stream(reader, mime.as_deref(), ext.as_deref(), &limits, &cancel)
        })
    };

    let mut bytes = 0i64;
    let pumped = tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        pump(response, tx, &mut bytes, &cancel, s, declared),
    )
    .await;
    let async_reason = match pumped {
        Ok(reason) => reason,
        Err(_) => {
            cancel.store(true, Ordering::SeqCst);
            Some(PipelineError::Timeout)
        }
    };

    let (decoded, cpu) = match decoding.await {
        Ok((result, cpu)) => (result.map_err(PipelineError::Analyze), cpu),
        Err(panic) => (Err(PipelineError::Panic(panic)), Duration::ZERO),
    };
    // A reason seen on the download side wins over the decoder's result.
    let result = match async_reason {
        Some(reason) => Err(reason),
        None => decoded,
    };
    Downloaded {
        result,
        bytes,
        content_length,
        etag,
        cpu,
    }
}

/// Copy the response body into the decoder's channel, counting bytes and
/// throttling. Returns a download-side failure, if any. A closed channel
/// means the decoder already finished (it rejected the stream, for
/// instance): the download stops there and the decoder's result stands.
async fn pump(
    mut response: reqwest::Response,
    tx: mpsc::Sender<io::Result<Bytes>>,
    bytes: &mut i64,
    cancel: &AtomicBool,
    s: &AnalysisSettings,
    declared: Option<u64>,
) -> Option<PipelineError> {
    let started = tokio::time::Instant::now();
    loop {
        let mut chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => {
                let reason = if e.is_timeout() {
                    PipelineError::Timeout
                } else if declared.is_some() && closed_early(&e) {
                    PipelineError::Truncated
                } else {
                    PipelineError::Network
                };
                let _ = tx.send(Err(io::Error::other("network"))).await;
                return Some(reason);
            }
        };
        *bytes = bytes.saturating_add(i64::try_from(chunk.len()).unwrap_or(i64::MAX));
        if u64::try_from(*bytes).unwrap_or(u64::MAX) > s.max_episode_bytes {
            cancel.store(true, Ordering::SeqCst);
            return Some(PipelineError::TooLarge);
        }
        while !chunk.is_empty() {
            let piece = chunk.split_to(chunk.len().min(PIECE_BYTES));
            if tx.send(Ok(piece)).await.is_err() {
                return None;
            }
        }
        throttle(started, *bytes, s.max_rate_bytes).await;
    }
    let received = u64::try_from(*bytes).unwrap_or(0);
    if declared.is_some_and(|n| received < n) {
        let _ = tx.send(Err(io::Error::other("truncated"))).await;
        return Some(PipelineError::Truncated);
    }
    None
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
struct ChannelReader {
    rx: Mutex<mpsc::Receiver<io::Result<Bytes>>>,
    cur: Bytes,
}

impl Read for ChannelReader {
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

    #[test]
    fn channel_reader_reads_pieces_then_eof() {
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
