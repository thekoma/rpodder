//! Fetch, decode, resize, encode and store one cover source
//! (docs/specs/image-cache.md, "Fetch, decode, encode").

use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use rpodder_core::repo::ImageRepo;
use rpodder_feed::FetchError;
use tracing::{info, warn};
use uuid::Uuid;

use super::{ImageCache, LARGE, SMALL, with_repo};
use crate::cache::store::image_key;

/// Downloads at once.
pub(super) const FETCH_PERMITS: usize = 4;
/// From the fetch permit to the last body byte.
const FETCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Larger bodies are `too_large`.
const MAX_BODY: usize = 10 << 20;
/// Larger images are `too_large`, before any pixel is decoded.
const MAX_SIDE: u32 = 4096;
/// The decoder's allocation cap: a 4096×4096 RGBA8 image is 64 MiB.
const MAX_ALLOC: u64 = 96 << 20;
const JPEG_QUALITY: u8 = 80;

/// Why a source could not be cached. [`ImageError::code`] is what the logs
/// and the `error` column hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    TooLarge,
    Unsupported,
    NotImage,
    Forbidden,
    Status(u16),
    Timeout,
    Network,
    Internal,
}

impl ImageError {
    pub fn code(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Unsupported => "unsupported",
            Self::NotImage => "not_image",
            Self::Forbidden => "forbidden",
            Self::Status(429) => "http_429",
            Self::Status(s) if s >= 500 => "http_5xx",
            Self::Status(_) => "http_4xx",
            Self::Timeout => "timeout",
            Self::Network => "network",
            Self::Internal => "internal",
        }
    }

    /// A transient failure is retried sooner than a lasting one.
    fn transient(self) -> bool {
        match self {
            Self::Status(s) => s == 429 || s >= 500,
            Self::Timeout | Self::Network => true,
            _ => false,
        }
    }

    /// How long until attempt `attempt` (1-based) may be retried.
    pub fn backoff(self, attempt: i32) -> chrono::Duration {
        const TRANSIENT_MIN: [i64; 4] = [5, 15, 60, 360];
        const LASTING_MIN: [i64; 3] = [360, 1440, 4320];
        let steps: &[i64] = if self.transient() {
            &TRANSIENT_MIN
        } else {
            &LASTING_MIN
        };
        let i = usize::try_from(attempt.max(1) - 1)
            .unwrap_or(0)
            .min(steps.len() - 1);
        chrono::Duration::minutes(steps[i])
    }
}

impl From<FetchError> for ImageError {
    fn from(e: FetchError) -> Self {
        match e {
            FetchError::Forbidden(_) => Self::Forbidden,
            FetchError::Status(s) => Self::Status(s),
            FetchError::Http(e) if e.is_timeout() => Self::Timeout,
            FetchError::Http(_) => Self::Network,
            FetchError::TooLarge(_) => Self::TooLarge,
            FetchError::NotHtml => Self::Internal,
        }
    }
}

/// Both encoded variants of one source; they share the extension.
#[derive(Debug)]
pub(crate) struct Variants {
    pub ext: &'static str,
    pub small: Vec<u8>,
    pub large: Vec<u8>,
}

impl Variants {
    pub fn mime(&self) -> &'static str {
        mime_of(self.ext)
    }
}

/// `image/png` for `png`, else `image/jpeg`.
pub(crate) fn mime_of(ext: &str) -> &'static str {
    if ext == "png" {
        "image/png"
    } else {
        "image/jpeg"
    }
}

/// Deletes the temp files still present when dropped: on success (S3 keeps
/// its upload source), on error and when the task is dropped.
struct TempFiles(Vec<PathBuf>);

impl Drop for TempFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl ImageCache {
    /// The fetch task: fetch, decode and store, then record `ready`, or
    /// `failed` with the next attempt's time. A request that read the row
    /// before another fetch of the source failed can start this task after
    /// that fetch is over: the row is read again, and a source still backing
    /// off is not fetched. (A ready row is fetched again: the route starts a
    /// fetch for a ready row whose object is missing.)
    pub(super) async fn fetch_and_store(&self, hash: &str, source: &str, prev_attempts: i32) {
        if let Ok(Some(row)) = self.row(hash).await
            && super::backing_off(&row, Utc::now())
        {
            return;
        }
        let outcome = match self.fetch(source).await {
            Ok(body) => match self.decode(body).await {
                Ok(variants) => self.save(hash, &variants).await,
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        let now = Utc::now();
        match outcome {
            Ok(()) => info!(%hash, "image cached"),
            Err(e) => self.record_failure(hash, e, prev_attempts, now).await,
        }
    }

    async fn record_failure(&self, hash: &str, e: ImageError, prev: i32, now: DateTime<Utc>) {
        let code = e.code();
        let next = now + e.backoff(prev.saturating_add(1));
        match with_repo!(&*self.db, |repo| ImageRepo::image_failed(
            &repo, hash, code, next, now
        )
        .await)
        {
            Ok(attempts) => warn!(%hash, code, attempts, "image not cached"),
            Err(db) => warn!(%hash, code, error = %db, "image not cached; row not written"),
        }
    }

    /// GET through the SSRF-checked fetcher, the body capped at 10 MiB. The
    /// 20 s timeout starts once a fetch permit is held.
    async fn fetch(&self, source: &str) -> Result<Vec<u8>, ImageError> {
        let _permit = self
            .fetching
            .acquire()
            .await
            .map_err(|_| ImageError::Internal)?;
        tokio::time::timeout(FETCH_TIMEOUT, async {
            let mut response = self.fetcher.get(source).await?;
            if let Some(ct) = response.headers().get(reqwest::header::CONTENT_TYPE)
                && error_page(ct.to_str().unwrap_or_default())
            {
                return Err(ImageError::NotImage);
            }
            if response
                .content_length()
                .is_some_and(|n| n > MAX_BODY as u64)
            {
                return Err(ImageError::TooLarge);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|e| {
                if e.is_timeout() {
                    ImageError::Timeout
                } else {
                    ImageError::Network
                }
            })? {
                if body.len() + chunk.len() > MAX_BODY {
                    return Err(ImageError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(body)
        })
        .await
        .unwrap_or(Err(ImageError::Timeout))
    }

    /// Decode and encode on a blocking thread, one at a time. The permit and
    /// the body move into the closure, so both are released when it ends.
    async fn decode(&self, body: Vec<u8>) -> Result<Variants, ImageError> {
        let permit = self
            .decoding
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ImageError::Internal)?;
        #[cfg(test)]
        let panic = self
            .panic_on_decode
            .load(std::sync::atomic::Ordering::SeqCst);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(test)]
            assert!(!panic, "test hook: decode panics");
            encode_variants(body)
        })
        .await
        .unwrap_or(Err(ImageError::Internal))
    }

    /// Write both variants to temp files, store them, record the row.
    async fn save(&self, hash: &str, variants: &Variants) -> Result<(), ImageError> {
        let mut temps = TempFiles(Vec::new());
        for (width, bytes) in [(SMALL, &variants.small), (LARGE, &variants.large)] {
            let tmp = self.tmp_dir().join(Uuid::now_v7().to_string());
            temps.0.push(tmp.clone());
            if let Err(e) = tokio::fs::write(&tmp, bytes).await {
                warn!(%hash, error = %e, "image cache: temp file not written");
                return Err(ImageError::Internal);
            }
            let key = image_key(hash, width, variants.ext);
            if let Err(e) = self.store.put_file(&key, &tmp, variants.mime()).await {
                warn!(%hash, error = format!("{e:#}"), "image cache: store failed");
                return Err(ImageError::Internal);
            }
        }
        let bytes = i64::try_from(variants.small.len() + variants.large.len()).unwrap_or(i64::MAX);
        let ext = variants.ext;
        with_repo!(&*self.db, |repo| ImageRepo::image_ready(
            &repo,
            hash,
            ext,
            bytes,
            Utc::now()
        )
        .await)
        .map_err(|e| {
            warn!(%hash, error = %e, "image cache: row not written");
            ImageError::Internal
        })
    }
}

/// A Content-Type that announces an error page rather than an image. Any
/// other type, including `application/octet-stream`, goes to the decoder.
fn error_page(content_type: &str) -> bool {
    let ct = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    ct.starts_with("text/")
        || matches!(
            ct.as_str(),
            "application/json" | "application/xml" | "application/xhtml+xml"
        )
}

/// Decode `body` within the limits, downscale to 600 then 160 px (never
/// up), apply the EXIF orientation to the small images, and encode both as
/// PNG when the image has real transparency, else as JPEG.
pub(crate) fn encode_variants(body: Vec<u8>) -> Result<Variants, ImageError> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::new(Cursor::new(body))
        .with_guessed_format()
        .map_err(|_| ImageError::Unsupported)?;
    // `into_decoder` applies the limits as soon as the header is read, so an
    // oversized image fails before any pixel buffer is allocated.
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let orientation = decoder.orientation().map_err(decode_error)?;
    let full = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    let mut large = fit(&full, LARGE);
    drop(full);
    let mut small = fit(&large, SMALL);
    large.apply_orientation(orientation);
    small.apply_orientation(orientation);

    let alpha = large.color().has_alpha() && large.to_rgba8().pixels().any(|p| p.0[3] < u8::MAX);
    let (ext, small, large) = if alpha {
        ("png", encode_png(&small)?, encode_png(&large)?)
    } else {
        ("jpg", encode_jpeg(&small)?, encode_jpeg(&large)?)
    };
    Ok(Variants { ext, small, large })
}

/// The image scaled down to fit a `side`×`side` box, or a copy when it fits.
fn fit(img: &DynamicImage, side: u32) -> DynamicImage {
    if img.width().max(img.height()) <= side {
        img.clone()
    } else {
        img.thumbnail(side, side)
    }
}

fn decode_error(e: image::ImageError) -> ImageError {
    match e {
        image::ImageError::Limits(_) => ImageError::TooLarge,
        _ => ImageError::Unsupported,
    }
}

fn encode_jpeg(img: &DynamicImage) -> Result<Vec<u8>, ImageError> {
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img.to_rgb8())
        .write_with_encoder(JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY))
        .map_err(|_| ImageError::Internal)?;
    Ok(out)
}

fn encode_png(img: &DynamicImage) -> Result<Vec<u8>, ImageError> {
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(img.to_rgba8())
        .write_with_encoder(PngEncoder::new(&mut out))
        .map_err(|_| ImageError::Internal)?;
    Ok(out)
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
