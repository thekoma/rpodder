//! Synthetic podcast audio and an in-memory analysis pipeline, for tests.
//!
//! Episodes are 150 s of 8 kHz mono 16-bit WAV. The programme is a sequence of xorshift-seeded
//! random tones (200–2000 Hz, a new tone every 250 ms, light noise), one seed per episode. Shared
//! clips are fixed melodies of 300 ms notes, each surrounded by 0.4 s of digital silence. The
//! `(start, end)` pairs of [`FixtureEpisode`] are the audible melody, in seconds, without the pads.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

use uuid::Uuid;

use crate::decode::{AnalyzeError, DecodeLimits, Fingerprinted, fingerprint_stream};
use crate::matching::{
    AlgoParams, cross_candidates, match_pair, sample_postings, verify_at_offset,
};
use crate::segments::{DerivedSegment, EpisodeInput, Evidence, derive_segments};
use crate::time::items_for_ms;

/// Sample rate of the fixtures.
pub const FIXTURE_RATE: u32 = 8_000;
/// Length of every fixture episode, seconds.
pub const EPISODE_SECONDS: f64 = 150.0;
/// Digital silence before and after every clip, seconds.
pub const CLIP_PAD_SECONDS: f64 = 0.4;

/// Size of the WAV header [`wav_bytes`] writes.
const WAV_HEADER_BYTES: usize = 44;

const PROGRAMME_STEP_SECONDS: f64 = 0.25;
const NOTE_SECONDS: f64 = 0.3;
const PROGRAMME_AMPLITUDE: f64 = 7_000.0;
const PROGRAMME_NOISE: f64 = 300.0;
const MELODY_AMPLITUDE: f64 = 9_000.0;
const MIN_TONE_HZ: f64 = 200.0;
const MAX_TONE_HZ: f64 = 2_000.0;

const INTRO_SEED: u64 = 1001;
const OUTRO_SEED: u64 = 1002;
const AD_SEED: u64 = 1003;
const SPOT2_SEED: u64 = 1004;
const INTRO_SECONDS: f64 = 12.0;
const OUTRO_SECONDS: f64 = 10.0;
const AD_SECONDS: f64 = 20.0;
const SPOT2_SECONDS: f64 = 16.0;
/// The outro melody ends here, followed by its 0.4 s pad up to the end of the file.
const OUTRO_END_SECONDS: f64 = 149.6;
/// Ad start in episodes 1–3 of `podcast_a()`.
const AD_STARTS: [f64; 3] = [40.0, 52.0, 31.0];
const SPOT2_IN_EPISODE_4: f64 = 80.0;
const PROGRAMME_SEED_BASE: u64 = 100;

/// One synthetic episode and where its shared clips are (audible melody, seconds).
pub struct FixtureEpisode {
    /// The episode as a WAV file.
    pub wav: Vec<u8>,
    /// Length, seconds.
    pub duration_s: f64,
    /// Intro melody.
    pub intro: (f64, f64),
    /// Outro melody.
    pub outro: (f64, f64),
    /// The podcast's own ad, if any.
    pub ad: Option<(f64, f64)>,
    /// The cross-podcast spot, if any.
    pub spot2: Option<(f64, f64)>,
}

/// Podcast A: 4 episodes (index 0 = ep1, the oldest).
///
/// Episode k (1..=4): `0.1 + 0.1·k` s of leading silence, then the intro (12 s); the outro (10 s)
/// ends at 149.6 s, followed by 0.4 s of silence; the ad (20 s) starts at 40, 52 and 31 s in
/// episodes 1–3; spot2 (16 s) starts at 80 s in episode 4.
pub fn podcast_a() -> Vec<FixtureEpisode> {
    let intro = melody(INTRO_SEED, INTRO_SECONDS);
    let outro = melody(OUTRO_SEED, OUTRO_SECONDS);
    let ad = melody(AD_SEED, AD_SECONDS);
    let spot2 = melody(SPOT2_SEED, SPOT2_SECONDS);
    (1..=4u64)
        .map(|k| {
            let mut episode =
                EpisodeBuilder::new(programme(PROGRAMME_SEED_BASE + k, EPISODE_SECONDS));
            let lead = 0.1 + 0.1 * k as f64;
            episode.silence(0.0, lead);
            let intro_at = episode.place(lead + CLIP_PAD_SECONDS, &intro);
            let outro_at = episode.place(OUTRO_END_SECONDS - OUTRO_SECONDS, &outro);
            let ad_at = AD_STARTS
                .get(k as usize - 1)
                .map(|&start| episode.place(start, &ad));
            let spot2_at = (k == 4).then(|| episode.place(SPOT2_IN_EPISODE_4, &spot2));
            episode.finish(intro_at, outro_at, ad_at, spot2_at)
        })
        .collect()
}

/// A podcast with spot2 and no jingles (`intro` and `outro` are `(0.0, 0.0)`): spot2 starts at
/// 30 s (seed 2001) or 50 s (any other seed, 2002 in the tests). The programme uses `seed`.
pub fn spot2_podcast(seed: u64) -> FixtureEpisode {
    let mut episode = EpisodeBuilder::new(programme(seed, EPISODE_SECONDS));
    let start = if seed == 2001 { 30.0 } else { 50.0 };
    let spot2_at = episode.place(start, &melody(SPOT2_SEED, SPOT2_SECONDS));
    episode.finish((0.0, 0.0), (0.0, 0.0), None, Some(spot2_at))
}

/// A 16-bit PCM mono WAV file.
pub fn wav_bytes(samples: &[i16], rate: u32) -> Vec<u8> {
    let data_len = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// Programme audio: random tones every 250 ms with light noise, at [`FIXTURE_RATE`].
pub fn programme(seed: u64, seconds: f64) -> Vec<i16> {
    tones(
        seed,
        seconds,
        PROGRAMME_STEP_SECONDS,
        PROGRAMME_AMPLITUDE,
        PROGRAMME_NOISE,
    )
}

/// A melody of 300 ms notes, at [`FIXTURE_RATE`]. The same seed always gives the same samples.
pub fn melody(seed: u64, seconds: f64) -> Vec<i16> {
    tones(seed, seconds, NOTE_SECONDS, MELODY_AMPLITUDE, 0.0)
}

/// A steady sine tone, at [`FIXTURE_RATE`].
pub fn steady_tone(frequency: f64, seconds: f64) -> Vec<i16> {
    let step = 2.0 * std::f64::consts::PI * frequency / f64::from(FIXTURE_RATE);
    (0..seconds_to_samples(seconds))
        .map(|n| to_sample(MELODY_AMPLITUDE * (step * n as f64).sin()))
        .collect()
}

/// Digital silence (all zero samples), at [`FIXTURE_RATE`].
pub fn digital_silence(seconds: f64) -> Vec<i16> {
    vec![0; seconds_to_samples(seconds)]
}

/// Splices `clip` into a WAV written by [`wav_bytes`] at `at_s` seconds (clamped to the end) and
/// writes the result back with [`wav_bytes`] at [`FIXTURE_RATE`].
pub fn insert_clip(wav: &[u8], at_s: f64, clip: &[i16]) -> Vec<u8> {
    let mut samples: Vec<i16> = wav
        .get(WAV_HEADER_BYTES..)
        .unwrap_or_default()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect();
    let at = seconds_to_samples(at_s).min(samples.len());
    samples.splice(at..at, clip.iter().copied());
    wav_bytes(&samples, FIXTURE_RATE)
}

/// Sample index of `seconds` at [`FIXTURE_RATE`].
pub fn seconds_to_samples(seconds: f64) -> usize {
    (seconds * f64::from(FIXTURE_RATE)).round().max(0.0) as usize
}

/// Fingerprints a WAV file through [`fingerprint_stream`] (6 h limit, never cancelled).
pub fn fingerprint_wav(wav: &[u8]) -> Result<Fingerprinted, AnalyzeError> {
    let limits = DecodeLimits {
        max_seconds: 21_600,
    };
    fingerprint_stream(
        Cursor::new(wav.to_vec()),
        Some("audio/wav"),
        Some("wav"),
        &limits,
        &AtomicBool::new(false),
    )
}

fn tones(seed: u64, seconds: f64, step_seconds: f64, amplitude: f64, noise: f64) -> Vec<i16> {
    let total = seconds_to_samples(seconds);
    let step = seconds_to_samples(step_seconds).max(1);
    let mut rng = XorShift::new(seed);
    let mut frequency = MIN_TONE_HZ;
    let mut phase = 0.0_f64;
    let mut out = Vec::with_capacity(total);
    for n in 0..total {
        if n % step == 0 {
            frequency = rng.range(MIN_TONE_HZ, MAX_TONE_HZ);
        }
        phase = (phase + 2.0 * std::f64::consts::PI * frequency / f64::from(FIXTURE_RATE))
            % (2.0 * std::f64::consts::PI);
        let jitter = if noise > 0.0 {
            noise * (2.0 * rng.unit() - 1.0)
        } else {
            0.0
        };
        out.push(to_sample(amplitude * phase.sin() + jitter));
    }
    out
}

fn to_sample(value: f64) -> i16 {
    value
        .round()
        .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

/// xorshift64.
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }
}

/// Lays clips over programme audio.
struct EpisodeBuilder {
    samples: Vec<i16>,
}

impl EpisodeBuilder {
    fn new(samples: Vec<i16>) -> Self {
        Self { samples }
    }

    fn silence(&mut self, from_s: f64, to_s: f64) {
        let end = seconds_to_samples(to_s).min(self.samples.len());
        let start = seconds_to_samples(from_s).min(end);
        self.samples[start..end].fill(0);
    }

    /// Writes `clip` starting at `start_s`, with a silent pad on each side. Returns the melody span.
    fn place(&mut self, start_s: f64, clip: &[i16]) -> (f64, f64) {
        let end_s = start_s + clip.len() as f64 / f64::from(FIXTURE_RATE);
        self.silence(start_s - CLIP_PAD_SECONDS, start_s);
        self.silence(end_s, end_s + CLIP_PAD_SECONDS);
        let start = seconds_to_samples(start_s);
        let end = (start + clip.len()).min(self.samples.len());
        self.samples[start..end].copy_from_slice(&clip[..end - start]);
        (start_s, end_s)
    }

    fn finish(
        self,
        intro: (f64, f64),
        outro: (f64, f64),
        ad: Option<(f64, f64)>,
        spot2: Option<(f64, f64)>,
    ) -> FixtureEpisode {
        FixtureEpisode {
            duration_s: self.samples.len() as f64 / f64::from(FIXTURE_RATE),
            wav: wav_bytes(&self.samples, FIXTURE_RATE),
            intro,
            outro,
            ad,
            spot2,
        }
    }
}

/// One analysed episode of an in-memory catalog.
#[derive(Clone, Debug)]
pub struct CatalogEpisode {
    /// Podcast id.
    pub podcast: Uuid,
    /// Episode id.
    pub episode: Uuid,
    /// The analysis.
    pub analysis: Fingerprinted,
}

/// The evidence the worker would gather for `catalog[target]`: `match_pair` against every other
/// episode of its podcast, and verified cross candidates from every other podcast's postings (all
/// fingerprints retained, none private).
pub fn catalog_evidence(
    catalog: &[CatalogEpisode],
    target: usize,
    p: &AlgoParams,
) -> Vec<Evidence> {
    let Some(own) = catalog.get(target) else {
        return Vec::new();
    };
    let mut evidence = Vec::new();
    for other in catalog
        .iter()
        .filter(|o| o.podcast == own.podcast && o.episode != own.episode)
    {
        let runs = match_pair(
            &own.analysis.fingerprint,
            &own.analysis.energy,
            &other.analysis.fingerprint,
            &other.analysis.energy,
            p,
        );
        evidence.extend(runs.iter().map(|run| Evidence {
            start: run.a_start,
            end: run.a_end,
            other_episode: other.episode,
            other_podcast: other.podcast,
            cross: false,
            other_start: run.b_start,
            other_duration_ms: other.analysis.duration_ms,
        }));
    }
    evidence.extend(cross_evidence(catalog, own, p));
    evidence
}

fn cross_evidence(
    catalog: &[CatalogEpisode],
    own: &CatalogEpisode,
    p: &AlgoParams,
) -> Vec<Evidence> {
    let own_postings = sample_postings(&own.analysis.fingerprint, &own.analysis.energy, p);
    let own_keys: HashSet<u32> = own_postings.iter().map(|&(k, _)| k).collect();
    let mut others = Vec::new();
    for (index, other) in catalog
        .iter()
        .enumerate()
        .filter(|(_, o)| o.podcast != own.podcast)
    {
        for (k, item) in sample_postings(&other.analysis.fingerprint, &other.analysis.energy, p) {
            others.push((k, index as i64, item, other.podcast));
        }
    }
    let mut frequency: HashMap<u32, i64> = HashMap::new();
    for &(k, ..) in &others {
        *frequency.entry(k).or_default() += 1;
    }
    let hits: Vec<_> = others
        .into_iter()
        .filter(|(k, ..)| own_keys.contains(k) && frequency[k] <= p.common_key_cutoff)
        .collect();
    let min_items = items_for_ms(p.cross_min_run_ms);
    let mut evidence = Vec::new();
    for (fp, offset) in cross_candidates(&own_postings, &hits, p) {
        let Some(other) = usize::try_from(fp).ok().and_then(|i| catalog.get(i)) else {
            continue;
        };
        let runs = verify_at_offset(
            &own.analysis.fingerprint,
            &own.analysis.energy,
            &other.analysis.fingerprint,
            &other.analysis.energy,
            offset,
            min_items,
            p,
        );
        evidence.extend(runs.iter().map(|run| Evidence {
            start: run.a_start,
            end: run.a_end,
            other_episode: other.episode,
            other_podcast: other.podcast,
            cross: true,
            other_start: run.b_start,
            other_duration_ms: other.analysis.duration_ms,
        }));
    }
    evidence
}

/// Runs [`catalog_evidence`] and [`derive_segments`] for every episode of the catalog.
pub fn derive_catalog(catalog: &[CatalogEpisode], p: &AlgoParams) -> Vec<Vec<DerivedSegment>> {
    (0..catalog.len())
        .map(|target| {
            let own = &catalog[target];
            let evidence = catalog_evidence(catalog, target, p);
            let podcast_episode_count = catalog.iter().filter(|o| o.podcast == own.podcast).count();
            let input = EpisodeInput {
                item_count: own.analysis.fingerprint.len(),
                duration_ms: own.analysis.duration_ms,
                energy: &own.analysis.energy,
                evidence: &evidence,
                podcast_episode_count,
            };
            derive_segments(&input, p)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_clip_splices_samples() {
        let wav = wav_bytes(&[1, 2, 3, 4], 8_000);
        let clip = [9, 9];
        let out = insert_clip(&wav, 2.0 / 8_000.0, &clip);
        assert_eq!(out, wav_bytes(&[1, 2, 9, 9, 3, 4], 8_000));
        assert_eq!(digital_silence(0.001), vec![0; 8]);
    }
}
