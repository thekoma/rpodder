//! Downmix, resampling to 11,025 Hz, Chromaprint and the energy track.
//!
//! The timeline counts output samples. Every input frame at rate `r` becomes `11025 / r` output
//! samples in total: a rate change flushes the current resampler and truncates (or pads) its output
//! to `round(frames_in · 11025 / r)`, so the timeline never drifts.

use rubato::{FftFixedIn, Resampler};
use rusty_chromaprint::{Configuration, Fingerprinter};

use crate::decode::Fingerprinted;
use crate::time::{HOP, SAMPLE_RATE, samples_to_ms};

/// Input frames per resampler call.
const RESAMPLER_CHUNK: usize = 1024;
/// Sub-chunks rubato splits each call into.
const RESAMPLER_SUB_CHUNKS: usize = 2;
/// Upper bound on the zero chunks fed to drain a resampler (enough for any rate up to 192 kHz).
const MAX_FLUSH_ROUNDS: usize = 4096;
/// Block size for writing silence.
const SILENCE_BLOCK: usize = 4096;
/// Energy bytes are dBFS + this offset, clamped to `0..=ENERGY_OFFSET_DB`.
const ENERGY_OFFSET_DB: f64 = 96.0;
/// Full scale of a 16-bit sample.
const FULL_SCALE: f32 = 32_768.0;

/// Streaming analysis of decoded audio: downmix, resample, fingerprint, energy.
pub struct Pipeline {
    converter: Converter,
    current_rate: Option<u32>,
    output: OutputStage,
    mono: Vec<f32>,
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Pipeline {
    /// Creates a pipeline with Chromaprint's default configuration (`preset_test2`) at 11,025 Hz mono.
    pub fn new() -> Self {
        Self {
            converter: Converter::PassThrough,
            current_rate: None,
            output: OutputStage::new(),
            mono: Vec::new(),
        }
    }

    /// Output samples (at 11,025 Hz) produced so far.
    pub fn samples(&self) -> u64 {
        self.output.samples
    }

    /// Feeds interleaved `f32` samples (full scale ±1.0) at `rate` with `channels` channels.
    /// Input with a zero rate or zero channels is ignored.
    pub fn push(&mut self, interleaved: &[f32], rate: u32, channels: usize) {
        if rate == 0 || channels == 0 {
            return;
        }
        self.ensure_rate(rate);
        downmix(interleaved, channels, &mut self.mono);
        match &mut self.converter {
            Converter::PassThrough => self.output.write(&self.mono),
            Converter::Resample(converter) => converter.process(&self.mono, &mut self.output),
        }
    }

    /// Feeds `frames` frames of silence at `rate` (a corrupt packet keeps its duration).
    pub fn push_silence_frames(&mut self, frames: u64, rate: u32) {
        let zeros = [0.0_f32; SILENCE_BLOCK];
        let mut left = frames;
        while left > 0 {
            let block = left.min(SILENCE_BLOCK as u64) as usize;
            self.push(&zeros[..block], rate, 1);
            left -= block as u64;
        }
    }

    /// Flushes the resampler and Chromaprint and returns the result (`decode_errors` is 0; the
    /// decoder fills it in).
    pub fn finish(mut self) -> Fingerprinted {
        self.flush_converter();
        self.output.finish()
    }

    fn ensure_rate(&mut self, rate: u32) {
        if self.current_rate == Some(rate) {
            return;
        }
        self.flush_converter();
        self.converter = if rate == SAMPLE_RATE {
            Converter::PassThrough
        } else {
            Converter::Resample(Box::new(RateConverter::new(rate)))
        };
        self.current_rate = Some(rate);
    }

    fn flush_converter(&mut self) {
        let converter = std::mem::replace(&mut self.converter, Converter::PassThrough);
        if let Converter::Resample(converter) = converter {
            converter.flush(&mut self.output);
        }
    }
}

/// Mean of the channels of each frame.
fn downmix(interleaved: &[f32], channels: usize, mono: &mut Vec<f32>) {
    mono.clear();
    if channels == 1 {
        mono.extend_from_slice(interleaved);
        return;
    }
    let scale = 1.0 / channels as f32;
    mono.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() * scale),
    );
}

enum Converter {
    PassThrough,
    Resample(Box<RateConverter>),
}

/// One resampler segment at a fixed input rate.
struct RateConverter {
    /// `None` only if rubato refused the rate; the segment then becomes silence of the same length.
    resampler: Option<FftFixedIn<f32>>,
    rate: u32,
    pending: Vec<f32>,
    scratch: Vec<f32>,
    frames_in: u64,
    frames_out: u64,
    delay_left: usize,
}

impl RateConverter {
    fn new(rate: u32) -> Self {
        let resampler = FftFixedIn::<f32>::new(
            rate as usize,
            SAMPLE_RATE as usize,
            RESAMPLER_CHUNK,
            RESAMPLER_SUB_CHUNKS,
            1,
        )
        .ok();
        let (scratch_len, delay) = resampler
            .as_ref()
            .map_or((0, 0), |r| (r.output_frames_max(), r.output_delay()));
        Self {
            resampler,
            rate,
            pending: Vec::with_capacity(RESAMPLER_CHUNK),
            scratch: vec![0.0; scratch_len],
            frames_in: 0,
            frames_out: 0,
            delay_left: delay,
        }
    }

    fn process(&mut self, mono: &[f32], sink: &mut OutputStage) {
        self.frames_in += mono.len() as u64;
        if self.resampler.is_none() {
            return;
        }
        let mut pending = std::mem::take(&mut self.pending);
        pending.extend_from_slice(mono);
        let mut consumed = 0;
        while pending.len() - consumed >= RESAMPLER_CHUNK {
            self.run_chunk(
                Some(&pending[consumed..consumed + RESAMPLER_CHUNK]),
                None,
                sink,
            );
            consumed += RESAMPLER_CHUNK;
        }
        pending.drain(..consumed);
        self.pending = pending;
    }

    /// Drains the resampler and makes the segment exactly `round(frames_in · 11025 / rate)` long.
    fn flush(mut self, sink: &mut OutputStage) {
        let target = expected_output(self.frames_in, self.rate);
        if self.resampler.is_some() {
            let pending = std::mem::take(&mut self.pending);
            if !pending.is_empty() {
                self.run_chunk(Some(&pending), Some(target), sink);
            }
            let mut rounds = 0;
            while self.frames_out < target && rounds < MAX_FLUSH_ROUNDS {
                self.run_chunk(None, Some(target), sink);
                rounds += 1;
            }
        }
        if self.frames_out < target {
            sink.write_silence(target - self.frames_out);
        }
    }

    /// Resamples one chunk (`None` = a chunk of zeros; a short chunk is zero-padded) and writes the
    /// output after the resampler delay, up to `limit` output samples for this segment.
    fn run_chunk(&mut self, input: Option<&[f32]>, limit: Option<u64>, sink: &mut OutputStage) {
        let Some(resampler) = self.resampler.as_mut() else {
            return;
        };
        let mut outputs = [&mut self.scratch[..]];
        let result = match input {
            Some(chunk) if chunk.len() == RESAMPLER_CHUNK => {
                resampler.process_into_buffer(&[chunk], &mut outputs, None)
            }
            Some(chunk) => {
                resampler.process_partial_into_buffer(Some(&[chunk]), &mut outputs, None)
            }
            None => resampler.process_partial_into_buffer(None::<&[&[f32]]>, &mut outputs, None),
        };
        // Sizes are fixed by construction, so an error cannot happen; if it ever did, the chunk is
        // lost and the final padding in `flush` keeps the timeline exact.
        let Ok((_, written)) = result else {
            return;
        };
        let mut produced = &self.scratch[..written];
        let dropped = self.delay_left.min(produced.len());
        self.delay_left -= dropped;
        produced = &produced[dropped..];
        if let Some(limit) = limit {
            let room = limit.saturating_sub(self.frames_out);
            produced = &produced[..produced
                .len()
                .min(usize::try_from(room).unwrap_or(usize::MAX))];
        }
        self.frames_out += produced.len() as u64;
        sink.write(produced);
    }
}

/// `round(frames_in · 11025 / rate)`.
fn expected_output(frames_in: u64, rate: u32) -> u64 {
    let numerator = u128::from(frames_in) * u128::from(SAMPLE_RATE);
    let rate = u128::from(rate);
    u64::try_from((2 * numerator + rate) / (2 * rate)).unwrap_or(u64::MAX)
}

/// Everything downstream of the resampler: `i16` conversion, Chromaprint and the energy track.
struct OutputStage {
    fingerprinter: Fingerprinter,
    started: bool,
    energy: EnergyTrack,
    samples: u64,
    buffer: Vec<i16>,
}

impl OutputStage {
    fn new() -> Self {
        let mut fingerprinter = Fingerprinter::new(&Configuration::default());
        // 11,025 Hz mono never needs Chromaprint's own resampler, so `start` cannot fail here.
        let started = fingerprinter.start(SAMPLE_RATE, 1).is_ok();
        Self {
            fingerprinter,
            started,
            energy: EnergyTrack::default(),
            samples: 0,
            buffer: Vec::new(),
        }
    }

    fn write(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.buffer.clear();
        self.buffer.extend(samples.iter().map(|&s| to_i16(s)));
        self.consume_buffer();
    }

    fn write_silence(&mut self, mut count: u64) {
        while count > 0 {
            let block = count.min(SILENCE_BLOCK as u64) as usize;
            self.buffer.clear();
            self.buffer.resize(block, 0);
            self.consume_buffer();
            count -= block as u64;
        }
    }

    fn consume_buffer(&mut self) {
        if self.started {
            self.fingerprinter.consume(&self.buffer);
        }
        self.energy.add(&self.buffer);
        self.samples += self.buffer.len() as u64;
    }

    fn finish(mut self) -> Fingerprinted {
        if self.started {
            self.fingerprinter.finish();
        }
        Fingerprinted {
            fingerprint: self.fingerprinter.fingerprint().to_vec(),
            energy: self.energy.bytes,
            duration_ms: samples_to_ms(self.samples),
            decode_errors: 0,
        }
    }
}

/// `f32` full scale ±1.0 to `i16`, saturating.
fn to_i16(sample: f32) -> i16 {
    (sample * FULL_SCALE)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

/// One byte per full hop: RMS in dBFS + 96, clamped to 0..=96.
#[derive(Default)]
struct EnergyTrack {
    bytes: Vec<u8>,
    sum_squares: f64,
    count: u32,
}

impl EnergyTrack {
    fn add(&mut self, samples: &[i16]) {
        for &sample in samples {
            let value = f64::from(sample);
            self.sum_squares += value * value;
            self.count += 1;
            if self.count == HOP {
                self.bytes.push(energy_byte(self.sum_squares, self.count));
                self.sum_squares = 0.0;
                self.count = 0;
            }
        }
    }
}

fn energy_byte(sum_squares: f64, count: u32) -> u8 {
    let rms = (sum_squares / f64::from(count)).sqrt() / f64::from(FULL_SCALE);
    if rms <= 0.0 {
        return 0;
    }
    (20.0 * rms.log10() + ENERGY_OFFSET_DB)
        .round()
        .clamp(0.0, ENERGY_OFFSET_DB) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_byte_bounds() {
        assert_eq!(energy_byte(0.0, 10), 0);
        let full = f64::from(FULL_SCALE) * f64::from(FULL_SCALE) * 10.0;
        assert_eq!(energy_byte(full, 10), 96);
    }

    #[test]
    fn expected_output_rounds() {
        assert_eq!(expected_output(8_000, 8_000), 11_025);
        assert_eq!(expected_output(44_100, 44_100), 11_025);
        assert_eq!(expected_output(1, 44_100), 0);
    }

    #[test]
    fn rate_change_keeps_exact_length() {
        let mut pipeline = Pipeline::new();
        pipeline.push(&vec![0.1; 8_000], 8_000, 1);
        pipeline.push(&vec![0.1; 44_100 * 2], 44_100, 2);
        pipeline.push(&vec![0.1; 11_025], 11_025, 1);
        pipeline.push_silence_frames(48_000, 48_000);
        let result = pipeline.finish();
        assert_eq!(result.duration_ms, 4_000);
        assert_eq!(result.energy.len(), (4 * 11_025) / HOP as usize);
    }
}
