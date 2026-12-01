//! Chromaprint items, the 11,025 Hz timeline and the conversions between them.
//!
//! Chromaprint item `k` depends on output samples `[k·HOP, k·HOP + ITEM_WINDOW)`: 20 FFT frames of
//! 4096 samples with a hop of 1365, because the 5-tap chroma filter and the 16-row classifiers each
//! need their full history before the first item comes out.

/// Sample rate of the analysis timeline (Chromaprint's native rate).
pub const SAMPLE_RATE: u32 = 11_025;
/// Samples between two consecutive Chromaprint items (and between two energy bytes).
pub const HOP: u32 = 1_365;
/// Samples one Chromaprint item depends on (about 2.72 s).
pub const ITEM_WINDOW: u32 = 30_031;
/// Version of the whole analysis (decoder settings, fingerprint layout, matcher and segment rules).
pub const ALGO_VERSION: i16 = 1;
/// Samples each run edge is pulled inward from the window extent `[s·HOP, (e−1)·HOP + ITEM_WINDOW)`.
///
/// Calibrated on the testkit fixture by `match_pair_finds_shared_regions` (`tests/synthetic.rs`),
/// over the 6 `podcast_a()` pairs, both sides of each run, 32 interior edges (edges on the file
/// boundary are excluded: `run_start_ms(0)` and `run_end_ms(items)` map to it by design). With a pad
/// of 0, every edge overshoots its melody: starts by 257 to 810 ms (the 0.4 s of shared silence
/// around each clip, plus a partial window), ends by 876 to 1338 ms (more, because every
/// Chromaprint classifier reads the start of the window but only 5 of 16 read its end, so a window
/// whose tail has left the shared audio still matches). The overshoot spread is 1081 ms, so the
/// pad must lie in [1238, 1257] ms; 13,755 samples (1247.6 ms) is the midpoint. Measured result:
/// the worst edge sits 91 ms outside its melody, the latest 990 ms inside (limits: 100 and 1000).
/// These numbers are after the matcher changes documented at the top of `matching.rs`. The value
/// is part of ALGO_VERSION 1.
pub const EDGE_PAD: u32 = 13_755;

/// Centre hop offset of an item: `(ITEM_WINDOW / 2) / HOP`, rounded.
const ITEM_CENTER_OFFSET: usize = 11;

/// Integer division rounded half up, for non-negative operands.
fn round_div(numerator: u128, denominator: u128) -> u128 {
    (2 * numerator + denominator) / (2 * denominator)
}

/// Milliseconds spanned by `samples` at 11,025 Hz, rounded.
pub(crate) fn samples_to_ms(samples: u64) -> i64 {
    let ms = round_div(u128::from(samples) * 1000, u128::from(SAMPLE_RATE));
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// Milliseconds spanned by `delta` items (a difference of item positions), signed, rounded half
/// away from zero.
pub fn items_to_ms(delta: i64) -> i64 {
    let ms = round_div(
        u128::from(delta.unsigned_abs()) * u128::from(HOP) * 1000,
        u128::from(SAMPLE_RATE),
    );
    let ms = i64::try_from(ms).unwrap_or(i64::MAX);
    if delta < 0 { -ms } else { ms }
}

/// Number of whole Chromaprint items in `samples` output samples.
pub fn item_count(samples: u64) -> usize {
    let window = u64::from(ITEM_WINDOW);
    if samples < window {
        return 0;
    }
    usize::try_from((samples - window) / u64::from(HOP) + 1).unwrap_or(usize::MAX)
}

/// Start, in ms, of a run that begins at item `s`: the window start pulled inward by [`EDGE_PAD`].
/// A run that begins at the first item starts at 0.
pub fn run_start_ms(s: usize) -> i64 {
    if s == 0 {
        return 0;
    }
    samples_to_ms(s as u64 * u64::from(HOP) + u64::from(EDGE_PAD))
}

/// End, in ms, of a run that ends before item `e` (exclusive): `duration_ms` if `e >= items`, else
/// `min(duration_ms, round(((e−1)·HOP + ITEM_WINDOW − EDGE_PAD) / 11.025))`.
pub fn run_end_ms(e: usize, items: usize, duration_ms: i64) -> i64 {
    if e >= items {
        return duration_ms;
    }
    if e == 0 {
        return 0;
    }
    let extent_end = (e as u64 - 1) * u64::from(HOP) + u64::from(ITEM_WINDOW);
    duration_ms.min(samples_to_ms(
        extent_end.saturating_sub(u64::from(EDGE_PAD)),
    ))
}

/// The fewest items whose window extent spans `ms` of audio:
/// `max(1, ceil((ms·11.025 − ITEM_WINDOW) / HOP) + 1)`.
pub fn items_for_ms(ms: i64) -> usize {
    // Work in thousandths of a sample so the arithmetic stays exact.
    let needed = i128::from(ms) * i128::from(SAMPLE_RATE) - i128::from(ITEM_WINDOW) * 1000;
    if needed <= 0 {
        return 1;
    }
    let hop = i128::from(HOP) * 1000;
    let items = (needed + hop - 1) / hop + 1;
    usize::try_from(items).unwrap_or(usize::MAX)
}

/// Centre of energy hop `j`, which covers samples `[j·HOP, (j+1)·HOP)`, in ms.
pub fn hop_ms(j: usize) -> i64 {
    let half_samples = (2 * j as u128 + 1) * u128::from(HOP);
    let ms = round_div(half_samples * 1000, 2 * u128::from(SAMPLE_RATE));
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// The energy hop at the centre of item `k`'s window.
pub fn item_center_hop(k: usize) -> usize {
    k + ITEM_CENTER_OFFSET
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(samples_to_ms(11_025), 1000);
        assert_eq!(hop_ms(0), 62);
        assert_eq!(run_start_ms(0), 0);
        assert_eq!(run_end_ms(10, 10, 5000), 5000);
        assert_eq!(run_end_ms(0, 10, 5000), 0);
        assert_eq!(items_for_ms(0), 1);
        assert_eq!(items_for_ms(-5), 1);
        assert_eq!(item_center_hop(3), 14);
    }

    #[test]
    fn items_to_ms_is_signed() {
        assert_eq!(items_to_ms(0), 0);
        assert_eq!(items_to_ms(1), 124);
        assert_eq!(items_to_ms(-1), -124);
        assert_eq!(items_to_ms(-121), -items_to_ms(121));
        assert_eq!(items_to_ms(81), 10_029);
    }
}
