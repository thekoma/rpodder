//! Streaming decode of an (unseekable) enclosure into a fingerprint and an energy track.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::common::Limit;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::TimeBase;

use crate::signal::Pipeline;
use crate::time::{SAMPLE_RATE, items_for_ms};

/// Lowest accepted decoded sample rate (also keeps rubato's buffers sane).
const MIN_RATE: u32 = 4_000;
/// Highest accepted decoded sample rate.
const MAX_RATE: u32 = 192_000;
/// Most accepted decoded channels.
const MAX_CHANNELS: usize = 8;
/// More than 1 corrupt packet in this many is fatal (5%).
const CORRUPT_PACKET_RATIO: u64 = 20;
/// Shortest audio accepted, as window extent in ms.
const MIN_AUDIO_MS: i64 = 5_000;
/// Demuxer errors in a row after which the stream is considered unreadable.
const MAX_CONSECUTIVE_READ_ERRORS: u32 = 1_000;

/// Limits applied while decoding.
#[derive(Clone, Copy, Debug)]
pub struct DecodeLimits {
    /// Longest accepted audio, in seconds (6 h in production).
    pub max_seconds: u64,
}

/// The analysis of one episode.
#[derive(Clone, Debug)]
pub struct Fingerprinted {
    /// Chromaprint items (`Configuration::default()`, i.e. `preset_test2`), one per [`crate::time::HOP`].
    pub fingerprint: Vec<u32>,
    /// One byte per full hop: RMS dBFS + 96, clamped to 0..=96. `len = samples / HOP`.
    pub energy: Vec<u8>,
    /// `round(samples / 11.025)`.
    pub duration_ms: i64,
    /// Packets that failed to demux or decode (each became silence of its duration).
    pub decode_errors: u32,
}

/// Why an enclosure could not be analysed.
#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    /// The container was not recognised, has no usable audio track, or its parameters are out of range.
    #[error("unsupported format")]
    UnsupportedFormat,
    /// No decoder for the track's codec.
    #[error("unsupported codec")]
    UnsupportedCodec,
    /// More audio than [`DecodeLimits::max_seconds`].
    #[error("too long")]
    TooLong,
    /// Fewer items than `items_for_ms(5000)` (about 5.1 s of audio).
    #[error("empty audio")]
    Empty,
    /// The cancel flag was set.
    #[error("cancelled")]
    Cancelled,
    /// The reader failed.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// A fatal decode error, or more than 5% corrupt packets.
    #[error("decode: {0}")]
    Decode(String),
}

/// Decodes `reader` as a stream (never seeking) and fingerprints it.
///
/// `mime` and `ext` are probe hints. `cancel` is checked after every packet.
pub fn fingerprint_stream<R: Read + Send + Sync + 'static>(
    reader: R,
    mime: Option<&str>,
    ext: Option<&str>,
    limits: &DecodeLimits,
    cancel: &AtomicBool,
) -> Result<Fingerprinted, AnalyzeError> {
    let mut format = open_format(reader, mime, ext)?;
    let mut track = ActiveTrack::open(format.as_ref())?;
    let mut state = DecodeState::new(limits);
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                track = ActiveTrack::open(format.as_ref())?;
                continue;
            }
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::IoError(e)) => return Err(AnalyzeError::Io(e)),
            Err(SymphoniaError::DecodeError(_)) => {
                state.record_read_error()?;
                state.check_limits(cancel)?;
                continue;
            }
            Err(SymphoniaError::Unsupported(_)) => return Err(AnalyzeError::UnsupportedFormat),
            Err(e) => return Err(AnalyzeError::Decode(e.to_string())),
        };
        state.consecutive_read_errors = 0;
        if packet.track_id != track.track_id {
            continue;
        }
        state.decode_packet(&mut track, &packet)?;
        state.check_limits(cancel)?;
    }
    state.finish()
}

fn open_format<R: Read + Send + Sync + 'static>(
    reader: R,
    mime: Option<&str>,
    ext: Option<&str>,
) -> Result<Box<dyn FormatReader>, AnalyzeError> {
    let source = MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default());
    let mut hint = Hint::new();
    if let Some(mime) = mime {
        hint.mime_type(mime);
    }
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }
    // The smallest visual limit the API offers: artwork is never needed here. (symphonia 0.6.1's
    // readers do not consult it yet; ID3v2 tags are skipped by the registered Id3v2Reader.)
    let metadata = MetadataOptions::default().limit_visual_bytes(Limit::Maximum(0));
    symphonia::default::get_probe()
        .probe(&hint, source, FormatOptions::default(), metadata)
        .map_err(|_| AnalyzeError::UnsupportedFormat)
}

/// The selected audio track and its decoder.
struct ActiveTrack {
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
}

impl ActiveTrack {
    fn open(format: &dyn FormatReader) -> Result<Self, AnalyzeError> {
        let track = format
            .default_track(TrackType::Audio)
            .ok_or(AnalyzeError::UnsupportedFormat)?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|params| params.audio())
            .ok_or(AnalyzeError::UnsupportedFormat)?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|_| AnalyzeError::UnsupportedCodec)?;
        Ok(Self {
            decoder,
            track_id: track.id,
            time_base: track.time_base,
        })
    }
}

/// Decode-loop bookkeeping around the [`Pipeline`].
struct DecodeState {
    pipeline: Pipeline,
    scratch: Vec<f32>,
    packets: u64,
    decode_errors: u32,
    consecutive_read_errors: u32,
    last_rate: Option<u32>,
    max_samples: u64,
}

impl DecodeState {
    fn new(limits: &DecodeLimits) -> Self {
        Self {
            pipeline: Pipeline::new(),
            scratch: Vec::new(),
            packets: 0,
            decode_errors: 0,
            consecutive_read_errors: 0,
            last_rate: None,
            max_samples: limits.max_seconds.saturating_mul(u64::from(SAMPLE_RATE)),
        }
    }

    /// A packet the demuxer could not read: counted as a corrupt packet with no known duration.
    fn record_read_error(&mut self) -> Result<(), AnalyzeError> {
        self.packets += 1;
        self.decode_errors = self.decode_errors.saturating_add(1);
        self.consecutive_read_errors += 1;
        if self.consecutive_read_errors > MAX_CONSECUTIVE_READ_ERRORS {
            return Err(AnalyzeError::Decode("too many corrupt packets".into()));
        }
        Ok(())
    }

    fn decode_packet(
        &mut self,
        track: &mut ActiveTrack,
        packet: &Packet,
    ) -> Result<(), AnalyzeError> {
        self.packets += 1;
        match track.decoder.decode(packet) {
            Ok(buffer) => {
                if buffer.frames() == 0 {
                    return Ok(());
                }
                let rate = buffer.spec().rate();
                let channels = buffer.spec().channels().count();
                if !(MIN_RATE..=MAX_RATE).contains(&rate) || !(1..=MAX_CHANNELS).contains(&channels)
                {
                    return Err(AnalyzeError::UnsupportedFormat);
                }
                self.scratch.resize(buffer.samples_interleaved(), 0.0);
                buffer.copy_to_slice_interleaved(&mut self.scratch[..]);
                self.pipeline.push(&self.scratch, rate, channels);
                self.last_rate = Some(rate);
                Ok(())
            }
            Err(SymphoniaError::DecodeError(_)) => {
                self.decode_errors = self.decode_errors.saturating_add(1);
                self.push_packet_silence(packet.dur.get(), track.time_base)
            }
            Err(e) => Err(AnalyzeError::Decode(e.to_string())),
        }
    }

    /// Silence for a corrupt packet: its duration converted with the track's time base, at the
    /// last rate seen (11,025 Hz before any audio).
    fn push_packet_silence(
        &mut self,
        duration: u64,
        time_base: Option<TimeBase>,
    ) -> Result<(), AnalyzeError> {
        let rate = self.last_rate.unwrap_or(SAMPLE_RATE);
        let frames = match time_base {
            Some(tb) => {
                let ticks = u128::from(duration) * u128::from(tb.numer.get()) * u128::from(rate);
                u64::try_from(ticks / u128::from(tb.denom.get())).unwrap_or(u64::MAX)
            }
            None => duration,
        };
        let added = u128::from(frames) * u128::from(SAMPLE_RATE) / u128::from(rate);
        if u128::from(self.pipeline.samples()) + added > u128::from(self.max_samples) {
            return Err(AnalyzeError::TooLong);
        }
        self.pipeline.push_silence_frames(frames, rate);
        Ok(())
    }

    fn check_limits(&self, cancel: &AtomicBool) -> Result<(), AnalyzeError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(AnalyzeError::Cancelled);
        }
        if self.pipeline.samples() > self.max_samples {
            return Err(AnalyzeError::TooLong);
        }
        Ok(())
    }

    fn finish(self) -> Result<Fingerprinted, AnalyzeError> {
        let packets = self.packets;
        let decode_errors = self.decode_errors;
        let mut result = self.pipeline.finish();
        if result.fingerprint.len() < items_for_ms(MIN_AUDIO_MS) {
            return Err(AnalyzeError::Empty);
        }
        if u64::from(decode_errors) * CORRUPT_PACKET_RATIO > packets {
            return Err(AnalyzeError::Decode("too many corrupt packets".into()));
        }
        result.decode_errors = decode_errors;
        Ok(result)
    }
}
