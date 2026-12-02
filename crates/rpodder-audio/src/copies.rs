//! Aligning two copies of one episode, for hosts that insert ads dynamically.
//!
//! Content keeps its order under dynamic ad insertion, so the runs two copies share form a chain of
//! pieces; what lies between the pieces is an inserted ad (a slot) on one or both copies, unless
//! the two sides hold the same audio the scan missed (silence, a music bed). See
//! `docs/specs/skip-segments-dai-copies.md`.

use crate::matching::{AlgoParams, Run, copy_runs, is_eligible};
use crate::segments::{nearest_silence, skippable_cap_ms};
use crate::time::{items_to_ms, run_end_ms, run_start_ms};

/// Offsets scanned (each slot of a new length adds one).
const COPY_OFFSETS: usize = 16;
/// Pieces must cover this share of the shorter copy.
const MIN_SHARED_SHARE: f64 = 0.5;
/// Offsets, gap lengths or overlaps within this many items count as equal.
const SAME_OFFSET_ITEMS: usize = 2;
/// A same-offset gap with fewer eligible items than this share is silence, not a slot.
const MIN_ELIGIBLE_SHARE: f64 = 0.3;
/// A same-offset gap where this share of eligible items match is the same audio.
const MAX_MATCH_SHARE: f64 = 0.5;
/// Inward move of a slot edge with no silence to snap to, ms.
const SLOT_EDGE_SLACK_MS: i64 = 1_000;

/// One copy of an episode: its fingerprint, energy track and duration.
pub struct CopyInput<'a> {
    /// Chromaprint items.
    pub fingerprint: &'a [u32],
    /// Energy track (one byte per hop).
    pub energy: &'a [u8],
    /// Duration, ms.
    pub duration_ms: i64,
}

/// A stretch both copies share: analysed `[start_ms, end_ms)` plays at copy time `t + offset_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Start in the analysed copy, ms.
    pub start_ms: i64,
    /// End in the analysed copy, ms.
    pub end_ms: i64,
    /// Copy time minus analysed time, ms.
    pub offset_ms: i64,
}

/// How a copy lines up with the analysed copy.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyAlignment {
    /// Shared stretches, in analysed-copy time, sorted.
    pub pieces: Vec<Piece>,
    /// Inserted ads of the analysed copy, in analysed-copy time, sorted.
    pub primary_slots: Vec<(i64, i64)>,
    /// Inserted ads of the copy, in copy time, sorted.
    pub copy_slots: Vec<(i64, i64)>,
}

impl CopyAlignment {
    /// One piece with `|offset_ms| ≤ items_to_ms(SAME_OFFSET_ITEMS)` and no slots: the same file.
    pub fn is_identity(&self) -> bool {
        let limit = items_to_ms(SAME_OFFSET_ITEMS as i64);
        self.primary_slots.is_empty()
            && self.copy_slots.is_empty()
            && matches!(self.pieces.as_slice(), [piece] if piece.offset_ms.abs() <= limit)
    }
}

/// Aligns `copy` to `primary`. `None` when the pieces cover less than `MIN_SHARED_SHARE` of the
/// shorter copy.
pub fn align_copies(
    primary: &CopyInput,
    copy: &CopyInput,
    p: &AlgoParams,
) -> Option<CopyAlignment> {
    let runs = copy_runs(
        primary.fingerprint,
        primary.energy,
        copy.fingerprint,
        copy.energy,
        p,
        COPY_OFFSETS,
    );
    let chain = chain_runs(&runs);
    let pieces: Vec<Piece> = chain.iter().map(|run| piece(run, primary)).collect();
    let covered: i64 = pieces.iter().map(|x| x.end_ms - x.start_ms).sum();
    let shorter = primary.duration_ms.min(copy.duration_ms);
    if pieces.is_empty() || (covered as f64) < MIN_SHARED_SHARE * shorter as f64 {
        return None;
    }
    let mut primary_slots = Vec::new();
    let mut copy_slots = Vec::new();
    for gap in gaps(&chain, &pieces, primary, copy) {
        let (in_primary, in_copy) = gap_slots(&gap, primary, copy, p);
        primary_slots.extend(in_primary.map(|slot| adjust_slot(slot, primary, p)));
        copy_slots.extend(in_copy.map(|slot| adjust_slot(slot, copy, p)));
    }
    Some(CopyAlignment {
        pieces,
        primary_slots: limit_slots(primary_slots, primary.duration_ms, p),
        copy_slots: limit_slots(copy_slots, copy.duration_ms, p),
    })
}

/// Total length on side `a` of a chain, and its run indices.
type Chain = (usize, Vec<usize>);

/// The runs, increasing on both sides, with the largest total length on side `a`; ties go to the
/// lexicographically smallest list of indices. Runs that overlap the previous one lose the overlap
/// at their start.
fn chain_runs(runs: &[Run]) -> Vec<Run> {
    let len = |r: &Run| r.a_end - r.a_start;
    let follows = |prev: &Run, r: &Run| {
        r.a_start + SAME_OFFSET_ITEMS >= prev.a_end && r.b_start + SAME_OFFSET_ITEMS >= prev.b_end
    };
    let better = |x: &Chain, y: &Chain| x.0 > y.0 || (x.0 == y.0 && x.1 < y.1);
    let mut best: Vec<Chain> = Vec::with_capacity(runs.len());
    for (i, run) in runs.iter().enumerate() {
        let mut candidate = (len(run), vec![i]);
        for (j, prev) in runs.iter().enumerate().take(i) {
            if !follows(prev, run) {
                continue;
            }
            let mut indices = best[j].1.clone();
            indices.push(i);
            let extended = (best[j].0 + len(run), indices);
            if better(&extended, &candidate) {
                candidate = extended;
            }
        }
        best.push(candidate);
    }
    let mut winner: Option<&Chain> = None;
    for candidate in &best {
        if winner.is_none_or(|w| better(candidate, w)) {
            winner = Some(candidate);
        }
    }
    let mut chain: Vec<Run> = Vec::new();
    for &index in winner.map_or(&[][..], |w| w.1.as_slice()) {
        let mut run = runs[index];
        if let Some(prev) = chain.last() {
            let shift = prev
                .a_end
                .saturating_sub(run.a_start)
                .max(prev.b_end.saturating_sub(run.b_start));
            run.a_start += shift;
            run.b_start += shift;
        }
        if run.a_start < run.a_end && run.b_start < run.b_end {
            chain.push(run);
        }
    }
    chain
}

fn piece(run: &Run, primary: &CopyInput) -> Piece {
    Piece {
        start_ms: run_start_ms(run.a_start),
        end_ms: run_end_ms(run.a_end, primary.fingerprint.len(), primary.duration_ms),
        offset_ms: items_to_ms(run.b_start as i64 - run.a_start as i64),
    }
}

/// What lies between (or around) the pieces, on both sides.
struct Gap {
    /// Analysed side, ms.
    a: (i64, i64),
    /// Copy side, ms.
    b: (i64, i64),
    /// Set when both sides start at the same place (same item offset): the analysed items to
    /// compare and the item offset.
    same: Option<(std::ops::Range<usize>, i64)>,
}

fn gaps(chain: &[Run], pieces: &[Piece], primary: &CopyInput, copy: &CopyInput) -> Vec<Gap> {
    let (Some(first), Some(last)) = (chain.first(), chain.last()) else {
        return Vec::new();
    };
    let (p0, pn) = (&pieces[0], &pieces[pieces.len() - 1]);
    let tolerance = SAME_OFFSET_ITEMS as i64;
    let offset_of = |r: &Run| r.b_start as i64 - r.a_start as i64;
    let mut out = vec![Gap {
        a: (0, p0.start_ms),
        b: (0, p0.start_ms + p0.offset_ms),
        same: (offset_of(first).abs() <= tolerance).then(|| (0..first.a_start, offset_of(first))),
    }];
    for (pair, runs) in pieces.windows(2).zip(chain.windows(2)) {
        let (x, y) = (&pair[0], &pair[1]);
        let o = offset_of(&runs[0]);
        out.push(Gap {
            a: (x.end_ms, y.start_ms),
            b: (x.end_ms + x.offset_ms, y.start_ms + y.offset_ms),
            same: ((offset_of(&runs[1]) - o).abs() <= tolerance)
                .then(|| (runs[0].a_end..runs[1].a_start, o)),
        });
    }
    let tail_a = primary.fingerprint.len() as i64 - last.a_end as i64;
    let tail_b = copy.fingerprint.len() as i64 - last.b_end as i64;
    out.push(Gap {
        a: (pn.end_ms, primary.duration_ms),
        b: (pn.end_ms + pn.offset_ms, copy.duration_ms),
        same: ((tail_a - tail_b).abs() <= tolerance)
            .then(|| (last.a_end..primary.fingerprint.len(), offset_of(last))),
    });
    out
}

/// A region `(start_ms, end_ms)` of one copy.
type Slot = (i64, i64);

/// The slots of a gap: `(in the analysed copy, in the copy)`.
fn gap_slots(
    gap: &Gap,
    primary: &CopyInput,
    copy: &CopyInput,
    p: &AlgoParams,
) -> (Option<Slot>, Option<Slot>) {
    if let Some((items, offset)) = &gap.same
        && holds_same_audio(items, *offset, primary, copy, p)
    {
        return (None, None);
    }
    let non_empty = |side: (i64, i64)| (side.1 > side.0).then_some(side);
    (non_empty(gap.a), non_empty(gap.b))
}

/// True when the analysed `items`, at item `offset`, are silence or match the copy's audio.
fn holds_same_audio(
    items: &std::ops::Range<usize>,
    offset: i64,
    primary: &CopyInput,
    copy: &CopyInput,
    p: &AlgoParams,
) -> bool {
    let mut eligible = 0usize;
    let mut matching = 0usize;
    for i in items.clone() {
        let Some(&other) = usize::try_from(i as i64 + offset)
            .ok()
            .and_then(|j| copy.fingerprint.get(j))
        else {
            continue;
        };
        if is_eligible(primary.fingerprint, primary.energy, i, p) {
            eligible += 1;
            if (primary.fingerprint[i] ^ other).count_ones() <= p.max_bit_errors {
                matching += 1;
            }
        }
    }
    (eligible as f64) < MIN_ELIGIBLE_SHARE * items.len() as f64
        || (matching as f64) >= MAX_MATCH_SHARE * eligible as f64
}

/// Moves each interior edge of a slot to the nearest silence, then inward.
fn adjust_slot((start, end): (i64, i64), side: &CopyInput, p: &AlgoParams) -> (i64, i64) {
    let start = if start == 0 {
        0
    } else {
        nearest_silence(start, side.energy, false, p)
            .map_or(start + SLOT_EDGE_SLACK_MS, |c| c + p.inward_ms)
    };
    let end = if end >= side.duration_ms {
        end
    } else {
        nearest_silence(end, side.energy, true, p)
            .map_or(end - SLOT_EDGE_SLACK_MS, |c| c - p.inward_ms)
    };
    (start, end)
}

/// Drops slots outside the segment limits; drops all of them when they sum to too much.
fn limit_slots(slots: Vec<(i64, i64)>, duration_ms: i64, p: &AlgoParams) -> Vec<(i64, i64)> {
    let kept: Vec<(i64, i64)> = slots
        .into_iter()
        .filter(|&(s, e)| (p.min_segment_ms..=p.max_segment_ms).contains(&(e - s)))
        .collect();
    let total: i64 = kept.iter().map(|&(s, e)| e - s).sum();
    if (total as f64) > skippable_cap_ms(duration_ms, p) {
        Vec::new()
    } else {
        kept
    }
}

#[cfg(all(test, feature = "testkit"))]
mod tests {
    use super::*;
    use crate::decode::Fingerprinted;
    use crate::testkit::{
        FIXTURE_RATE, digital_silence, fingerprint_wav, melody, programme, wav_bytes,
    };

    const P: AlgoParams = AlgoParams::V1;

    fn secs(samples: &[i16], from: f64, to: f64) -> Vec<i16> {
        let rate = f64::from(FIXTURE_RATE);
        samples[(from * rate) as usize..(to * rate) as usize].to_vec()
    }

    fn analyse(parts: &[Vec<i16>]) -> Fingerprinted {
        let wav = wav_bytes(&parts.concat(), FIXTURE_RATE);
        fingerprint_wav(&wav).expect("fixture decodes")
    }

    fn input(f: &Fingerprinted) -> CopyInput<'_> {
        CopyInput {
            fingerprint: &f.fingerprint,
            energy: &f.energy,
            duration_ms: f.duration_ms,
        }
    }

    fn align(a: &Fingerprinted, b: &Fingerprinted) -> Option<CopyAlignment> {
        align_copies(&input(a), &input(b), &P)
    }

    fn near(actual: (i64, i64), expected: (i64, i64), tolerance: i64) -> bool {
        (actual.0 - expected.0).abs() <= tolerance && (actual.1 - expected.1).abs() <= tolerance
    }

    #[test]
    fn align_finds_preroll_and_midroll_slots() {
        let prog = programme(7, 150.0);
        let analysed = analyse(&[
            melody(11, 15.0),
            secs(&prog, 0.0, 60.0),
            melody(12, 20.0),
            secs(&prog, 60.0, 150.0),
        ]);
        let copy = analyse(&[
            secs(&prog, 0.0, 60.0),
            melody(13, 30.0),
            secs(&prog, 60.0, 150.0),
        ]);
        let alignment = align(&analysed, &copy).expect("aligned");
        let offsets: Vec<i64> = alignment.pieces.iter().map(|x| x.offset_ms).collect();
        assert_eq!(offsets.len(), 2, "{alignment:?}");
        assert!((offsets[0] + 15_000).abs() <= 150, "{alignment:?}");
        assert!((offsets[1] + 5_000).abs() <= 150, "{alignment:?}");
        assert_eq!(alignment.primary_slots.len(), 2, "{alignment:?}");
        assert!(
            near(alignment.primary_slots[0], (0, 15_000), 1_500),
            "{alignment:?}"
        );
        assert!(
            near(alignment.primary_slots[1], (75_000, 95_000), 1_500),
            "{alignment:?}"
        );
        assert_eq!(alignment.copy_slots.len(), 1, "{alignment:?}");
        assert!(
            near(alignment.copy_slots[0], (60_000, 90_000), 1_500),
            "{alignment:?}"
        );
    }

    #[test]
    fn align_equal_length_ads_are_slots() {
        let prog = programme(7, 150.0);
        let analysed = analyse(&[
            secs(&prog, 0.0, 60.0),
            melody(12, 20.0),
            secs(&prog, 60.0, 150.0),
        ]);
        let copy = analyse(&[
            secs(&prog, 0.0, 60.0),
            melody(13, 20.0),
            secs(&prog, 60.0, 150.0),
        ]);
        let alignment = align(&analysed, &copy).expect("aligned");
        assert_eq!(alignment.primary_slots.len(), 1, "{alignment:?}");
        assert_eq!(alignment.copy_slots.len(), 1, "{alignment:?}");
        assert!(
            near(alignment.primary_slots[0], (60_000, 80_000), 1_500),
            "{alignment:?}"
        );
        assert!(
            near(alignment.copy_slots[0], (60_000, 80_000), 1_500),
            "{alignment:?}"
        );
    }

    #[test]
    fn align_silence_gap_is_not_a_slot() {
        let prog = programme(7, 150.0);
        let parts = [
            secs(&prog, 0.0, 70.0),
            digital_silence(6.0),
            secs(&prog, 70.0, 150.0),
        ];
        let (a, b) = (analyse(&parts), analyse(&parts));
        let alignment = align(&a, &b).expect("aligned");
        assert!(alignment.primary_slots.is_empty(), "{alignment:?}");
        assert!(alignment.copy_slots.is_empty(), "{alignment:?}");
        assert!(
            alignment.pieces.iter().all(|x| x.offset_ms.abs() <= 150),
            "{alignment:?}"
        );
    }

    #[test]
    fn align_identical_copies() {
        let prog = programme(7, 150.0);
        let (a, b) = (analyse(std::slice::from_ref(&prog)), analyse(&[prog]));
        let alignment = align(&a, &b).expect("aligned");
        assert!(alignment.is_identity(), "{alignment:?}");
    }

    #[test]
    fn align_rejects_unrelated_audio() {
        let a = analyse(&[programme(7, 150.0)]);
        let b = analyse(&[programme(8, 150.0)]);
        assert_eq!(align(&a, &b), None);
    }
}
