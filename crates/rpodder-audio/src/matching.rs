//! Matching two fingerprints: same-podcast pair matching, cross-podcast candidates from sampled
//! postings, and verification at a known offset.
//!
//! Offsets are always `b_item − a_item` (`other_item − own_item`).
//!
//! # Deviations from the design (`docs/specs/skip-segments-phase1.md`, revision 4)
//!
//! The design's algorithm could not meet `match_pair_finds_shared_regions` with any `EDGE_PAD`:
//! at pad 0 the overshoot of run edges past the shared clip spread from 86 ms to 3.3 s, while the
//! test allows a spread of 1.1 s (100 ms outside to 1000 ms inside). Three causes, three changes,
//! all deterministic and part of ALGO_VERSION 1:
//!
//! 1. **Scan ±1 around each picked pair offset** (`PAIR_OFFSET_NEIGHBOURS`). The design collapses
//!    an offset within ±1 of a better one into it and scans only the winner, so a clip whose true
//!    offset is 0 was scanned at offset 1 when a stronger clip sat at 1 (the outro of ep1/ep3 under
//!    the intro's offset); the misaligned scan gave noisy runs reaching 2.5 s past the clip.
//!    `match_pair` now scans `o−1, o, o+1` for every picked `o` (`verify_at_offset` already scans
//!    `offset ± offset_slack`).
//! 2. **Dedupe keeps the stronger run**, the one with more matching positions, then the longer, then
//!    the earlier. The design kept the longer; between the scans of one clip at neighbouring
//!    offsets the longest is usually the worst aligned, because stray tail matches lengthen it.
//! 3. **Run edges sit on strong matches** (`EDGE_BIT_ERRORS` = 2). Runs are still found with
//!    `max_bit_errors` (6) and `gap_bridge_items` (28); then each end is pulled in to the outermost
//!    position with at most 2 bit errors, and a span with none is dropped. On unrelated audio a
//!    6-bit match happens by chance often enough that the 28-item bridge pulled isolated stray
//!    matches up to 3.5 s outside a clip into its run, and two stray matches 20 items apart formed a
//!    run on their own. Inside a shared clip, positions with 0–2 errors are frequent even at a half-
//!    hop misalignment, so the anchors stay close to the real edges.
//!
//! With these changes the overshoot at pad 0 spreads from 257 to 1338 ms, and
//! [`crate::time::EDGE_PAD`] takes the midpoint of the pads that satisfy the test.

use std::collections::{BTreeMap, HashMap, HashSet};

use uuid::Uuid;

use crate::time::{HOP, ITEM_WINDOW, SAMPLE_RATE, item_center_hop, items_for_ms, samples_to_ms};

/// Thresholds of the matcher and of segment derivation. [`AlgoParams::V1`] is ALGO_VERSION 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlgoParams {
    /// Items match when `popcount(a ^ b) <= max_bit_errors`.
    pub max_bit_errors: u32,
    /// Largest mismatch gap, in items, a run tolerates.
    pub gap_bridge_items: usize,
    /// Shortest same-podcast run (window extent, ms).
    pub min_run_ms: i64,
    /// Shortest cross-podcast run (window extent, ms).
    pub cross_min_run_ms: i64,
    /// Longer runs are dropped (and count towards the duplicate check).
    pub max_run_ms: i64,
    /// A run covering this share of the shorter episode marks a rerun: the pair gives no runs.
    pub duplicate_share: f64,
    /// Merged key hits an offset needs before it is scanned.
    pub min_offset_hits: u32,
    /// Offsets scanned per pair.
    pub offsets_per_pair: usize,
    /// Item `k` is silent when `energy[item_center_hop(k)] <= silence_energy`.
    pub silence_energy: u8,
    /// Runs whose distinct keys (side `a`) are under this share of their items are dropped.
    pub min_distinct_share: f64,
    /// A posting is kept when `key.wrapping_mul(0x9E37_79B1) >> sample_mask_shift == 0`.
    pub sample_mask_shift: u32,
    /// Keys with more postings than this from other, non-private podcasts are ignored (SQL side).
    pub common_key_cutoff: i64,
    /// Merged hits a cross `(fp, offset)` needs.
    pub cross_min_hits: u32,
    /// Most `(fp, offset)` pairs verified per episode.
    pub cross_candidates: usize,
    /// Offsets tried on each side of a cross candidate.
    pub offset_slack: i64,
    /// Other same-podcast episodes that must cover an item.
    pub within_episodes_min: usize,
    /// Other podcasts that must cover an item.
    pub cross_podcasts_min: usize,
    /// A region that qualifies only through cross evidence (its max `within` is under
    /// `within_episodes_min`) and is longer than this is dropped, ms. Two feeds carrying the same
    /// episode, or a long shared programme, are not ads. Also the longest learned pre-roll.
    pub cross_only_max_ms: i64,
    /// At or above this share of the podcast's other episodes, a region is a jingle.
    pub jingle_share: f64,
    /// Intro and outro zones: `min(zone_share · duration, zone_max_ms)`.
    pub zone_share: f64,
    /// Upper bound of the intro and outro zones, ms.
    pub zone_max_ms: i64,
    /// Shortest same-podcast ad, ms.
    pub ad_min_ms: i64,
    /// Shortest cross-podcast ad, ms.
    pub cross_ad_min_ms: i64,
    /// Shortest segment, ms.
    pub min_segment_ms: i64,
    /// Longest segment, ms.
    pub max_segment_ms: i64,
    /// Regions closer than this many items merge.
    pub merge_gap_items: usize,
    /// Search radius for a silent hop at each segment edge, ms.
    pub snap_ms: i64,
    /// Inward move after snapping, ms.
    pub inward_ms: i64,
    /// Cap on the summed segment length per episode, as a share of its duration.
    pub max_skippable_share: f64,
    /// The cap never goes below this, ms: a short episode (a 3-minute clip with a pre-roll and a
    /// post-roll) can be mostly ads.
    pub cap_floor_ms: i64,
    /// Podcasts with fewer analysed episodes get no segments.
    pub min_podcast_episodes: usize,
}

impl AlgoParams {
    /// The parameters of ALGO_VERSION 1.
    pub const V1: AlgoParams = AlgoParams {
        max_bit_errors: 6,
        gap_bridge_items: 28,
        min_run_ms: 5_000,
        cross_min_run_ms: 10_000,
        max_run_ms: 180_000,
        duplicate_share: 0.8,
        min_offset_hits: 8,
        offsets_per_pair: 8,
        silence_energy: 46,
        min_distinct_share: 0.3,
        // `sample_mask_shift` and `cross_min_hits` are calibrated by `cross_candidates_finds_spot2`.
        // With 1-in-4 sampling (shift 30), the merged hits at the true spot2 alignment were:
        // a/ep4↔b 18, a/ep4↔c 8, b↔c 7 (the same in both directions), and every alignment was
        // found within ±1 item. The minimum (7) clears 4 with margin, so the starting values stand.
        sample_mask_shift: 30,
        common_key_cutoff: 256,
        cross_min_hits: 4,
        cross_candidates: 10,
        offset_slack: 2,
        within_episodes_min: 2,
        // One other podcast is enough (docs/specs/ad-detection-fixes.md, change 2): a network's
        // pre-roll often recurs in one sister show only. `cross_only_max_ms` bounds what that admits.
        cross_podcasts_min: 1,
        cross_only_max_ms: 120_000,
        jingle_share: 0.6,
        zone_share: 0.15,
        zone_max_ms: 300_000,
        ad_min_ms: 15_000,
        cross_ad_min_ms: 10_000,
        min_segment_ms: 5_000,
        max_segment_ms: 180_000,
        merge_gap_items: 8,
        snap_ms: 1_500,
        inward_ms: 500,
        max_skippable_share: 0.30,
        cap_floor_ms: 90_000,
        min_podcast_episodes: 3,
    };
}

/// A shared region: half-open item ranges on both sides, `b = a + offset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// First item on side `a`.
    pub a_start: usize,
    /// One past the last item on side `a`.
    pub a_end: usize,
    /// First item on side `b`.
    pub b_start: usize,
    /// One past the last item on side `b`.
    pub b_end: usize,
}

impl Run {
    fn len(&self) -> usize {
        self.a_end - self.a_start
    }
}

/// Hash multiplier of the posting sampler.
const SAMPLE_HASH: u32 = 0x9E37_79B1;
/// A run edge must sit on a position with at most this many bit errors (see the module notes).
const EDGE_BIT_ERRORS: u32 = 2;
/// Offsets scanned on each side of every picked pair offset (see the module notes).
const PAIR_OFFSET_NEIGHBOURS: i64 = 1;
/// Cross candidates kept per fingerprint.
const CANDIDATES_PER_FP: usize = 2;
/// In [`match_pair`], overlapping runs whose offsets differ by at most this much are one match
/// seen by neighbouring scans, ms.
const NEAR_DUPLICATE_TOLERANCE_MS: i64 = 2_000;
/// [`NEAR_DUPLICATE_TOLERANCE_MS`] in items (16).
const NEAR_DUPLICATE_OFFSET_ITEMS: i64 =
    NEAR_DUPLICATE_TOLERANCE_MS * SAMPLE_RATE as i64 / 1000 / HOP as i64;

/// The posting key of an item: its top 28 bits, as AcoustID masks values.
pub fn key(v: u32) -> u32 {
    v >> 4
}

fn is_silent(energy: &[u8], k: usize, p: &AlgoParams) -> bool {
    energy
        .get(item_center_hop(k))
        .is_none_or(|&e| e <= p.silence_energy)
}

/// Not silent, and its key differs from the previous item's.
pub(crate) fn is_eligible(fp: &[u32], energy: &[u8], i: usize, p: &AlgoParams) -> bool {
    !is_silent(energy, i, p) && (i == 0 || key(fp[i]) != key(fp[i - 1]))
}

/// Window extent of `len` consecutive items, in ms.
fn extent_ms(len: usize) -> i64 {
    if len == 0 {
        return 0;
    }
    samples_to_ms((len as u64 - 1) * u64::from(HOP) + u64::from(ITEM_WINDOW))
}

/// Finds the regions `a` and `b` (two episodes of one podcast) share.
///
/// Returns `[]` when the pair looks like a rerun (a run covers `duplicate_share` of the shorter one).
pub fn match_pair(
    a: &[u32],
    a_energy: &[u8],
    b: &[u32],
    b_energy: &[u8],
    p: &AlgoParams,
) -> Vec<Run> {
    let min_items = items_for_ms(p.min_run_ms);
    let mut kept = Vec::new();
    let mut too_long = Vec::new();
    for picked in pair_offsets(a, a_energy, b, b_energy, p, p.offsets_per_pair) {
        for offset in picked - PAIR_OFFSET_NEIGHBOURS..=picked + PAIR_OFFSET_NEIGHBOURS {
            let (k, t) = scan_offset(a, a_energy, b, b_energy, offset, min_items, p);
            kept.extend(k);
            too_long.extend(t);
        }
    }
    finalize(dedupe_per_offset(kept), &too_long, a.len().min(b.len()), p)
}

/// Runs shared by two copies of one episode: the best `max_offsets` offsets, each scanned at
/// ±[`PAIR_OFFSET_NEIGHBOURS`] with no upper run length, deduplicated. No rerun rejection.
pub(crate) fn copy_runs(
    a: &[u32],
    a_energy: &[u8],
    b: &[u32],
    b_energy: &[u8],
    p: &AlgoParams,
    max_offsets: usize,
) -> Vec<Run> {
    let q = AlgoParams {
        max_run_ms: i64::MAX,
        ..*p
    };
    let min_items = items_for_ms(q.min_run_ms);
    let mut kept = Vec::new();
    for picked in pair_offsets(a, a_energy, b, b_energy, &q, max_offsets) {
        for offset in picked - PAIR_OFFSET_NEIGHBOURS..=picked + PAIR_OFFSET_NEIGHBOURS {
            let (k, _) = scan_offset(a, a_energy, b, b_energy, offset, min_items, &q);
            kept.extend(k);
        }
    }
    dedupe(kept)
}

/// The best `max` offsets of a pair, from a histogram of exact key hits.
fn pair_offsets(
    a: &[u32],
    a_energy: &[u8],
    b: &[u32],
    b_energy: &[u8],
    p: &AlgoParams,
    max: usize,
) -> Vec<i64> {
    let mut positions: HashMap<u32, Vec<usize>> = HashMap::new();
    for j in (0..b.len()).filter(|&j| is_eligible(b, b_energy, j, p)) {
        positions.entry(key(b[j])).or_default().push(j);
    }
    let mut histogram: HashMap<i64, u32> = HashMap::new();
    for i in (0..a.len()).filter(|&i| is_eligible(a, a_energy, i, p)) {
        if let Some(js) = positions.get(&key(a[i])) {
            for &j in js {
                *histogram.entry(j as i64 - i as i64).or_default() += 1;
            }
        }
    }
    pick_offsets(&histogram, p.min_offset_hits, max)
        .into_iter()
        .map(|(offset, _)| offset)
        .collect()
}

/// Merges each offset with its ±1 neighbours and picks up to `max` peaks with at least `min_hits`;
/// an offset within ±1 of a better one collapses into it. Returns `(offset, merged hits)`, best first.
fn pick_offsets(histogram: &HashMap<i64, u32>, min_hits: u32, max: usize) -> Vec<(i64, u32)> {
    let count = |o: i64| histogram.get(&o).copied().unwrap_or(0);
    let mut merged: Vec<(i64, u32)> = histogram
        .keys()
        .map(|&o| (o, count(o - 1) + count(o) + count(o + 1)))
        .collect();
    merged.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let mut picked: Vec<(i64, u32)> = Vec::new();
    for (offset, hits) in merged {
        if hits < min_hits || picked.len() >= max {
            break;
        }
        if picked.iter().all(|&(q, _)| (q - offset).abs() > 1) {
            picked.push((offset, hits));
        }
    }
    picked
}

/// A run and the number of matching positions inside it (its strength in [`dedupe`]).
#[derive(Clone, Copy, Debug)]
struct Scored {
    run: Run,
    matches: usize,
}

/// One aligned comparison of `a` against `b` at `offset` (`b index = a index + offset`).
struct Alignment<'f> {
    a: &'f [u32],
    a_energy: &'f [u8],
    b: &'f [u32],
    b_energy: &'f [u8],
    offset: i64,
}

impl Alignment<'_> {
    /// Bit errors at `a` position `i`, or `None` when the position cannot match (out of the
    /// overlap, silent on either side, or a repeated key on side `a`).
    fn errors(&self, i: usize, p: &AlgoParams) -> Option<u32> {
        let j = usize::try_from(i as i64 + self.offset).ok()?;
        let (x, y) = (*self.a.get(i)?, *self.b.get(j)?);
        let eligible = !is_silent(self.a_energy, i, p)
            && !is_silent(self.b_energy, j, p)
            && (i == 0 || key(x) != key(self.a[i - 1]));
        eligible.then(|| (x ^ y).count_ones())
    }

    fn matches(&self, i: usize, p: &AlgoParams) -> bool {
        self.errors(i, p).is_some_and(|e| e <= p.max_bit_errors)
    }

    fn is_anchor(&self, i: usize, p: &AlgoParams) -> bool {
        self.errors(i, p)
            .is_some_and(|e| e <= EDGE_BIT_ERRORS.min(p.max_bit_errors))
    }

    /// The overlap, as `a` positions.
    fn overlap(&self) -> std::ops::Range<usize> {
        let start = usize::try_from(-self.offset).unwrap_or(0);
        let end = (self.a.len() as i64).min(self.b.len() as i64 - self.offset);
        start..usize::try_from(end).unwrap_or(0).max(start)
    }

    /// Spans of matching positions that bridge gaps of up to `gap_bridge_items`, as `(first, last)`.
    fn bridged_spans(&self, p: &AlgoParams) -> Vec<(usize, usize)> {
        let mut spans = Vec::new();
        let mut current: Option<(usize, usize)> = None;
        for i in self.overlap().filter(|&i| self.matches(i, p)) {
            current = match current {
                Some((first, last)) if i - last - 1 <= p.gap_bridge_items => Some((first, i)),
                Some(done) => {
                    spans.push(done);
                    Some((i, i))
                }
                None => Some((i, i)),
            };
        }
        spans.extend(current);
        spans
    }

    /// Pulls both ends of a span in to its outermost anchors (strong matches). `None` if it has none.
    fn anchored(&self, (first, last): (usize, usize), p: &AlgoParams) -> Option<Scored> {
        let start = (first..=last).find(|&i| self.is_anchor(i, p))?;
        let end = (start..=last).rev().find(|&i| self.is_anchor(i, p))? + 1;
        let matches = (start..end).filter(|&i| self.matches(i, p)).count();
        let run = Run {
            a_start: start,
            a_end: end,
            b_start: (start as i64 + self.offset) as usize,
            b_end: (end as i64 + self.offset) as usize,
        };
        Some(Scored { run, matches })
    }
}

/// Scans the overlap at one offset. Returns `(kept, too_long)` runs.
///
/// Runs bridge mismatch gaps of up to `gap_bridge_items`, then each end is pulled in to the
/// outermost position with at most [`EDGE_BIT_ERRORS`] bit errors (see the module notes).
fn scan_offset(
    a: &[u32],
    a_energy: &[u8],
    b: &[u32],
    b_energy: &[u8],
    offset: i64,
    min_items: usize,
    p: &AlgoParams,
) -> (Vec<Scored>, Vec<Run>) {
    let alignment = Alignment {
        a,
        a_energy,
        b,
        b_energy,
        offset,
    };
    let mut kept = Vec::new();
    let mut too_long = Vec::new();
    for span in alignment.bridged_spans(p) {
        let Some(scored) = alignment.anchored(span, p) else {
            continue;
        };
        let (s, e) = (scored.run.a_start, scored.run.a_end);
        let len = e - s;
        if len < min_items {
            continue;
        }
        if extent_ms(len) > p.max_run_ms {
            too_long.push(scored.run);
            continue;
        }
        let distinct: HashSet<u32> = a[s..e].iter().map(|&v| key(v)).collect();
        if (distinct.len() as f64) < p.min_distinct_share * len as f64 {
            continue;
        }
        kept.push(scored);
    }
    (kept, too_long)
}

/// The rerun rejection over deduplicated runs.
fn finalize(kept: Vec<Run>, too_long: &[Run], shorter_len: usize, p: &AlgoParams) -> Vec<Run> {
    let limit = p.duplicate_share * shorter_len as f64;
    let duplicate = kept.iter().chain(too_long).any(|r| r.len() as f64 >= limit);
    if duplicate { Vec::new() } else { kept }
}

/// One-to-one dedupe: when two runs overlap on side `a` by more than half of the shorter one,
/// keeps the stronger (more matching positions, then the longer, then the earlier).
fn dedupe(runs: Vec<Scored>) -> Vec<Run> {
    dedupe_where(runs, |_, _| true)
}

/// [`dedupe`] for [`match_pair`]: two runs clash only when they also lie on (nearly) the same
/// offset, within [`NEAR_DUPLICATE_OFFSET_ITEMS`]. Neighbouring scans of one match collapse, while
/// a spot that one episode carries twice (a pre-roll and a mid-roll) keeps a run for each copy.
fn dedupe_per_offset(runs: Vec<Scored>) -> Vec<Run> {
    dedupe_where(runs, |x, y| {
        (offset_of(x) - offset_of(y)).abs() <= NEAR_DUPLICATE_OFFSET_ITEMS
    })
}

fn offset_of(run: &Run) -> i64 {
    run.b_start as i64 - run.a_start as i64
}

/// Keeps runs strongest first; a run is dropped when it overlaps a kept one on side `a` by more
/// than half of the shorter and `same_match` holds for the pair.
fn dedupe_where(mut runs: Vec<Scored>, same_match: impl Fn(&Run, &Run) -> bool) -> Vec<Run> {
    runs.sort_by(|x, y| {
        y.matches
            .cmp(&x.matches)
            .then(y.run.len().cmp(&x.run.len()))
            .then(x.run.a_start.cmp(&y.run.a_start))
            .then(x.run.b_start.cmp(&y.run.b_start))
    });
    let mut kept: Vec<Run> = Vec::new();
    for Scored { run, .. } in runs {
        let clashes = kept.iter().any(|k| {
            let overlap = k
                .a_end
                .min(run.a_end)
                .saturating_sub(k.a_start.max(run.a_start));
            overlap * 2 > k.len().min(run.len()) && same_match(k, &run)
        });
        if !clashes {
            kept.push(run);
        }
    }
    kept.sort_by_key(|r| (r.a_start, r.b_start));
    kept
}

/// Samples postings `(key, item)` of a fingerprint: eligible items whose key hashes into the sample.
pub fn sample_postings(fp: &[u32], energy: &[u8], p: &AlgoParams) -> Vec<(u32, u32)> {
    (0..fp.len())
        .filter(|&i| is_eligible(fp, energy, i, p))
        .filter_map(|i| {
            let k = key(fp[i]);
            let item = u32::try_from(i).ok()?;
            keep_posting(k, p).then_some((k, item))
        })
        .collect()
}

fn keep_posting(k: u32, p: &AlgoParams) -> bool {
    k.wrapping_mul(SAMPLE_HASH)
        .checked_shr(p.sample_mask_shift)
        .unwrap_or(0)
        == 0
}

/// Picks the cross-podcast `(fp_id, offset)` pairs to verify.
///
/// `own` are this episode's postings `(key, item)`; `hits` are other podcasts' postings with the
/// same keys, `(key, fp_id, item, podcast)`. Offsets are `other_item − own_item`. Best first:
/// round-robin across podcasts, at most 2 per fingerprint and `cross_candidates` in total.
pub fn cross_candidates(
    own: &[(u32, u32)],
    hits: &[(u32, i64, u32, Uuid)],
    p: &AlgoParams,
) -> Vec<(i64, i64)> {
    let (histograms, podcast_of) = cross_histograms(own, hits);
    let mut by_podcast: BTreeMap<Uuid, Vec<(u32, i64, i64)>> = BTreeMap::new();
    for (fp, histogram) in &histograms {
        let Some(&podcast) = podcast_of.get(fp) else {
            continue;
        };
        for (offset, merged) in pick_offsets(histogram, p.cross_min_hits, CANDIDATES_PER_FP) {
            by_podcast
                .entry(podcast)
                .or_default()
                .push((merged, *fp, offset));
        }
    }
    let mut queues: Vec<Vec<(u32, i64, i64)>> = by_podcast.into_values().collect();
    for queue in &mut queues {
        queue.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    }
    // Podcasts with the strongest evidence go first in every round (stable for equal strength).
    queues.sort_by(|x, y| y[0].0.cmp(&x[0].0));
    round_robin(&queues, p.cross_candidates)
}

type CrossHistograms = (BTreeMap<i64, HashMap<i64, u32>>, HashMap<i64, Uuid>);

/// Hits per `(fp, offset)`, and the podcast of each fingerprint.
fn cross_histograms(own: &[(u32, u32)], hits: &[(u32, i64, u32, Uuid)]) -> CrossHistograms {
    let mut own_items: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(k, item) in own {
        own_items.entry(k).or_default().push(item);
    }
    let mut histograms: BTreeMap<i64, HashMap<i64, u32>> = BTreeMap::new();
    let mut podcast_of = HashMap::new();
    for &(k, fp, other_item, podcast) in hits {
        let Some(items) = own_items.get(&k) else {
            continue;
        };
        podcast_of.insert(fp, podcast);
        let histogram = histograms.entry(fp).or_default();
        for &own_item in items {
            *histogram
                .entry(i64::from(other_item) - i64::from(own_item))
                .or_default() += 1;
        }
    }
    (histograms, podcast_of)
}

/// Each podcast's best candidate first, then each podcast's next best, and so on.
fn round_robin(queues: &[Vec<(u32, i64, i64)>], max: usize) -> Vec<(i64, i64)> {
    let mut picked = Vec::new();
    let longest = queues.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..longest {
        for queue in queues {
            if picked.len() >= max {
                return picked;
            }
            if let Some(&(_, fp, offset)) = queue.get(round) {
                picked.push((fp, offset));
            }
        }
    }
    picked
}

/// Scans `offset ± offset_slack` for runs of at least `min_items`, then dedupes and applies the
/// rerun rejection.
///
/// Used for cross-podcast matches only. When any scan finds a run longer than `max_run_ms`, the
/// whole verification gives nothing: such a run is never stored, and the shorter pieces at that
/// offset (on either side of a mismatch) would otherwise reach the matches table on their own,
/// adding up to less than `cross_only_max_ms` and turning the programme two feeds share into ads.
pub fn verify_at_offset(
    a: &[u32],
    a_energy: &[u8],
    b: &[u32],
    b_energy: &[u8],
    offset: i64,
    min_items: usize,
    p: &AlgoParams,
) -> Vec<Run> {
    let mut kept = Vec::new();
    let mut too_long = Vec::new();
    for candidate in (offset - p.offset_slack)..=(offset + p.offset_slack) {
        let (k, t) = scan_offset(a, a_energy, b, b_energy, candidate, min_items, p);
        kept.extend(k);
        too_long.extend(t);
    }
    if !too_long.is_empty() {
        return Vec::new();
    }
    finalize(dedupe(kept), &too_long, a.len().min(b.len()), p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_masks_low_bits() {
        assert_eq!(key(0xFFFF_FFFF), 0x0FFF_FFFF);
        assert_eq!(key(0x0000_000F), 0);
    }

    #[test]
    fn pick_offsets_collapses_neighbours() {
        let histogram: HashMap<i64, u32> =
            [(10, 5), (11, 4), (12, 1), (40, 9)].into_iter().collect();
        let picked = pick_offsets(&histogram, 8, 8);
        // 11 merges to 5 + 4 + 1 = 10 and absorbs 10 and 12; 40 stands alone.
        assert_eq!(picked, vec![(11, 10), (40, 9)]);
    }

    #[test]
    fn dedupe_keeps_stronger_then_longer() {
        let scored = |run, matches| Scored { run, matches };
        let long = Run {
            a_start: 0,
            a_end: 100,
            b_start: 0,
            b_end: 100,
        };
        let short = Run {
            a_start: 10,
            a_end: 60,
            b_start: 11,
            b_end: 61,
        };
        let apart = Run {
            a_start: 200,
            a_end: 260,
            b_start: 200,
            b_end: 260,
        };
        let picked = dedupe(vec![scored(short, 40), scored(long, 40), scored(apart, 50)]);
        assert_eq!(picked, vec![long, apart]);
        let picked = dedupe(vec![scored(short, 45), scored(long, 40)]);
        assert_eq!(picked, vec![short]);
    }

    /// `len` random items (xorshift64 from `seed`): unrelated audio, about 16 bits from anything.
    fn random_items(seed: u64, len: usize) -> Vec<u32> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u32
            })
            .collect()
    }

    /// An episode of 2000 random items with `spot` copied in at each of `at`, and a loud energy
    /// track (no silent item).
    fn episode(seed: u64, spot: &[u32], at: &[usize]) -> (Vec<u32>, Vec<u8>) {
        episode_of(2000, seed, spot, at)
    }

    /// [`episode`] with `len` items.
    fn episode_of(len: usize, seed: u64, spot: &[u32], at: &[usize]) -> (Vec<u32>, Vec<u8>) {
        let mut items = random_items(seed, len);
        for &start in at {
            items[start..start + spot.len()].copy_from_slice(spot);
        }
        let energy = vec![80u8; items.len() + 22];
        (items, energy)
    }

    fn run(a_start: usize, b_start: usize, len: usize) -> Run {
        Run {
            a_start,
            a_end: a_start + len,
            b_start,
            b_end: b_start + len,
        }
    }

    #[test]
    fn match_pair_keeps_both_copies_on_side_b() {
        let p = AlgoParams::V1;
        let spot = random_items(7, 300);
        let (a, a_energy) = episode(1, &spot, &[100]);
        // B carries the spot twice: a pre-roll and a mid-roll.
        let (b, b_energy) = episode(2, &spot, &[50, 1200]);
        let runs = match_pair(&a, &a_energy, &b, &b_energy, &p);
        assert_eq!(runs, vec![run(100, 50, 300), run(100, 1200, 300)]);
        // Copies still need a single mapping: `copy_runs` keeps one of the two.
        assert_eq!(copy_runs(&a, &a_energy, &b, &b_energy, &p, 8).len(), 1);
    }

    #[test]
    fn match_pair_keeps_both_copies_on_side_a() {
        let p = AlgoParams::V1;
        let spot = random_items(7, 300);
        let (a, a_energy) = episode(1, &spot, &[50, 1200]);
        let (b, b_energy) = episode(2, &spot, &[100]);
        let runs = match_pair(&a, &a_energy, &b, &b_energy, &p);
        assert_eq!(runs, vec![run(50, 100, 300), run(1200, 100, 300)]);
    }

    #[test]
    fn verify_gives_nothing_when_the_shared_stretch_is_too_long() {
        let p = AlgoParams::V1;
        let min_items = items_for_ms(p.cross_min_run_ms);
        // About 10 minutes the two feeds share, with a 5 s mismatch about 70 s before its end: a
        // run of about 9 minutes (over `max_run_ms`), a gap, then a 70 s piece.
        let stretch = random_items(9, 4847);
        let (a, a_energy) = episode_of(12_000, 1, &stretch, &[1000]);
        let (mut b, b_energy) = episode_of(12_000, 2, &stretch, &[3000]);
        let gap = 3000 + stretch.len() - 605;
        b[gap..gap + 40].copy_from_slice(&random_items(11, 40));
        assert!(verify_at_offset(&a, &a_energy, &b, &b_energy, 2000, min_items, &p).is_empty());
        // The 70 s piece alone, at the same offset, still verifies.
        let piece = &stretch[stretch.len() - 565..];
        let (a, a_energy) = episode_of(12_000, 1, piece, &[1000]);
        let (b, b_energy) = episode_of(12_000, 2, piece, &[3000]);
        let runs = verify_at_offset(&a, &a_energy, &b, &b_energy, 2000, min_items, &p);
        assert_eq!(runs, vec![run(1000, 3000, piece.len())]);
    }

    #[test]
    fn near_duplicate_runs_still_collapse() {
        let scored = |run, matches| Scored { run, matches };
        let best = run(0, 0, 100);
        // The neighbouring scan one item over sees the same match, a little weaker.
        let neighbour = run(1, 2, 100);
        // The same `a` items at an offset far away: another copy, kept.
        let elsewhere = run(0, 300, 100);
        let picked = dedupe_per_offset(vec![
            scored(neighbour, 80),
            scored(best, 90),
            scored(elsewhere, 70),
        ]);
        assert_eq!(picked, vec![best, elsewhere]);
        // 16 items (2 s) apart still collapse; 17 do not.
        let near = run(0, 16, 100);
        let far = run(0, 17, 100);
        assert_eq!(
            dedupe_per_offset(vec![scored(best, 90), scored(near, 80)]),
            vec![best]
        );
        assert_eq!(
            dedupe_per_offset(vec![scored(best, 90), scored(far, 80)]),
            vec![best, far]
        );
    }

    #[test]
    fn keep_posting_never_panics_on_large_shift() {
        let mut p = AlgoParams::V1;
        p.sample_mask_shift = 40;
        assert!(keep_posting(12345, &p));
    }
}
