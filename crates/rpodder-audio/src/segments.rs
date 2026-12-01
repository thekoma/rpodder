//! From match evidence to labelled time segments of one episode.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::matching::AlgoParams;
use crate::time::{HOP, SAMPLE_RATE, hop_ms, run_end_ms, run_start_ms};

/// What a segment probably is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A jingle near the start.
    Intro,
    /// A jingle near the end.
    Outro,
    /// A recurring block in the body, or audio shared with other podcasts.
    Ad,
    /// Recurring, but too short to label.
    Unknown,
}

impl Kind {
    /// Lowercase name, as stored and served.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Intro => "intro",
            Kind::Outro => "outro",
            Kind::Ad => "ad",
            Kind::Unknown => "unknown",
        }
    }
}

/// One matched run seen from this episode: items `[start, end)` also occur in `other_episode`.
#[derive(Clone, Copy, Debug)]
pub struct Evidence {
    /// First item in this episode.
    pub start: usize,
    /// One past the last item in this episode.
    pub end: usize,
    /// The episode it was matched against.
    pub other_episode: Uuid,
    /// That episode's podcast.
    pub other_podcast: Uuid,
    /// True when the other episode belongs to another podcast.
    pub cross: bool,
}

/// Everything [`derive_segments`] needs about one episode.
pub struct EpisodeInput<'a> {
    /// Chromaprint items of the episode.
    pub item_count: usize,
    /// Analysed duration.
    pub duration_ms: i64,
    /// Energy track (one byte per hop).
    pub energy: &'a [u8],
    /// Matched runs against other episodes.
    pub evidence: &'a [Evidence],
    /// Analysed episodes of the podcast, this one included.
    pub podcast_episode_count: usize,
}

/// A labelled segment, in ms.
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedSegment {
    /// Start, ms.
    pub start_ms: i64,
    /// End, ms.
    pub end_ms: i64,
    /// Label.
    pub kind: Kind,
    /// `min(0.99, 1 − 0.5^(w + c))`.
    pub confidence: f32,
}

impl DerivedSegment {
    fn len_ms(&self) -> i64 {
        self.end_ms - self.start_ms
    }
}

/// Highest confidence reported.
const MAX_CONFIDENCE: f64 = 0.99;

/// Derives the segments of one episode from its evidence.
///
/// File edges are kept as they are: a region that starts at 0 or ends at `duration_ms` is neither
/// snapped nor moved inward at that edge (an intro that opens the file starts at 0).
pub fn derive_segments(input: &EpisodeInput, p: &AlgoParams) -> Vec<DerivedSegment> {
    if input.podcast_episode_count < p.min_podcast_episodes || input.item_count == 0 {
        return Vec::new();
    }
    let within = distinct_coverage(input, false);
    let cross = without_long_cross_only_runs(input, &within, &distinct_coverage(input, true), p);
    let mut segments: Vec<DerivedSegment> = qualifying_regions(&within, &cross, p)
        .into_iter()
        .filter(|&(s, e)| !is_long_cross_only(input, &within[s..e], s, e, p))
        .map(|(s, e)| classify_region(input, &within[s..e], &cross[s..e], s, e, p))
        .map(|segment| adjust_edges(segment, input, p))
        .filter(|segment| (p.min_segment_ms..=p.max_segment_ms).contains(&segment.len_ms()))
        .collect();
    apply_cap(&mut segments, input.duration_ms, p);
    segments.sort_by_key(|segment| segment.start_ms);
    segments
}

/// Per item, the number of distinct other episodes (`cross = false`, same-podcast evidence) or
/// distinct other podcasts (`cross = true`, cross evidence) that cover it.
fn distinct_coverage(input: &EpisodeInput, cross: bool) -> Vec<u32> {
    let n = input.item_count;
    let mut groups: BTreeMap<Uuid, Vec<(usize, usize)>> = BTreeMap::new();
    for evidence in input.evidence.iter().filter(|ev| ev.cross == cross) {
        let (start, end) = (evidence.start.min(n), evidence.end.min(n));
        if start < end {
            let group = if cross {
                evidence.other_podcast
            } else {
                evidence.other_episode
            };
            groups.entry(group).or_default().push((start, end));
        }
    }
    let mut diff = vec![0i64; n + 1];
    for intervals in groups.values_mut() {
        for (start, end) in merge_intervals(intervals) {
            diff[start] += 1;
            diff[end] -= 1;
        }
    }
    let mut running = 0i64;
    diff[..n]
        .iter()
        .map(|delta| {
            running += delta;
            u32::try_from(running).unwrap_or(0)
        })
        .collect()
}

fn merge_intervals(intervals: &mut [(usize, usize)]) -> Vec<(usize, usize)> {
    intervals.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for &(start, end) in intervals.iter() {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// Maximal runs of qualifying items, merged across gaps shorter than `merge_gap_items`.
fn qualifying_regions(within: &[u32], cross: &[u32], p: &AlgoParams) -> Vec<(usize, usize)> {
    let qualifies = |i: usize| {
        within[i] as usize >= p.within_episodes_min || cross[i] as usize >= p.cross_podcasts_min
    };
    let mut regions: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < within.len() {
        if !qualifies(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i < within.len() && qualifies(i) {
            i += 1;
        }
        match regions.last_mut() {
            Some(last) if start - last.1 < p.merge_gap_items => last.1 = i,
            _ => regions.push((start, i)),
        }
    }
    regions
}

/// `cross` without the long cross-only runs: maximal runs of items that qualify only through cross
/// evidence (`within < within_episodes_min`, `cross >= cross_podcasts_min`) and whose window extent
/// is longer than `cross_only_max_ms` lose their cross count. This runs per item, before regions
/// merge, so a long shared run next to (or over) a jingle cannot drag the jingle into a region that
/// `max_segment_ms` then drops.
fn without_long_cross_only_runs(
    input: &EpisodeInput,
    within: &[u32],
    cross: &[u32],
    p: &AlgoParams,
) -> Vec<u32> {
    let cross_only = |i: usize| {
        (within[i] as usize) < p.within_episodes_min && cross[i] as usize >= p.cross_podcasts_min
    };
    let mut kept = cross.to_vec();
    let mut i = 0;
    while i < cross.len() {
        if !cross_only(i) {
            i += 1;
            continue;
        }
        let start = i;
        while i < cross.len() && cross_only(i) {
            i += 1;
        }
        let len_ms = run_end_ms(i, input.item_count, input.duration_ms) - run_start_ms(start);
        if len_ms > p.cross_only_max_ms {
            kept[start..i].fill(0);
        }
    }
    kept
}

/// True when the region `[s, e)` qualifies only through cross evidence (its max `within` is under
/// `within_episodes_min`) and its window extent is longer than `cross_only_max_ms`. This catches
/// shorter cross-only runs that merged across small gaps into a long region.
fn is_long_cross_only(
    input: &EpisodeInput,
    within: &[u32],
    s: usize,
    e: usize,
    p: &AlgoParams,
) -> bool {
    let w = within.iter().copied().max().unwrap_or(0) as usize;
    let len_ms = run_end_ms(e, input.item_count, input.duration_ms) - run_start_ms(s);
    w < p.within_episodes_min && len_ms > p.cross_only_max_ms
}

/// Kind and confidence of the region `[s, e)` (window-extent edges, before snapping).
///
/// Cross evidence decides first: a region other podcasts share is an ad even inside the intro or
/// outro zone (a network ident shared by two shows, a sponsor spot at the start).
fn classify_region(
    input: &EpisodeInput,
    within: &[u32],
    cross: &[u32],
    s: usize,
    e: usize,
    p: &AlgoParams,
) -> DerivedSegment {
    let start_ms = run_start_ms(s);
    let end_ms = run_end_ms(e, input.item_count, input.duration_ms);
    let w = within.iter().copied().max().unwrap_or(0);
    let c = cross.iter().copied().max().unwrap_or(0);
    let share = f64::from(w) / input.podcast_episode_count.saturating_sub(1).max(1) as f64;
    let zone = ((p.zone_share * input.duration_ms as f64).round() as i64).min(p.zone_max_ms);
    let len_ms = end_ms - start_ms;
    let cross_ad = c as usize >= p.cross_podcasts_min && len_ms >= p.cross_ad_min_ms;
    let kind = if cross_ad {
        Kind::Ad
    } else if share >= p.jingle_share && start_ms < zone {
        Kind::Intro
    } else if share >= p.jingle_share && end_ms > input.duration_ms - zone {
        Kind::Outro
    } else if len_ms >= p.ad_min_ms {
        Kind::Ad
    } else {
        Kind::Unknown
    };
    let confidence = (1.0 - 0.5_f64.powi((w + c) as i32)).min(MAX_CONFIDENCE) as f32;
    DerivedSegment {
        start_ms,
        end_ms,
        kind,
        confidence,
    }
}

/// Snaps each interior edge to the nearest silent hop, then moves it inward.
fn adjust_edges(segment: DerivedSegment, input: &EpisodeInput, p: &AlgoParams) -> DerivedSegment {
    let start_ms = if segment.start_ms == 0 {
        0
    } else {
        snap_edge(segment.start_ms, input.energy, false, p) + p.inward_ms
    };
    let end_ms = if segment.end_ms == input.duration_ms {
        input.duration_ms
    } else {
        snap_edge(segment.end_ms, input.energy, true, p) - p.inward_ms
    };
    DerivedSegment {
        start_ms,
        end_ms,
        ..segment
    }
}

/// The centre of the nearest silent hop within `snap_ms` of `edge_ms`, or `edge_ms` when there is
/// none. On a tie the earlier hop wins for a start and the later hop for an end.
fn snap_edge(edge_ms: i64, energy: &[u8], prefer_later: bool, p: &AlgoParams) -> i64 {
    nearest_silence(edge_ms, energy, prefer_later, p).unwrap_or(edge_ms)
}

/// The centre of the nearest silent hop within `snap_ms` of `edge_ms`, or `None` when no silent
/// hop lies that close. On a tie the earlier hop wins unless `prefer_later`.
pub(crate) fn nearest_silence(
    edge_ms: i64,
    energy: &[u8],
    prefer_later: bool,
    p: &AlgoParams,
) -> Option<i64> {
    if energy.is_empty() {
        return None;
    }
    let hop_of = |ms: i64| ms.max(0) as f64 * f64::from(SAMPLE_RATE) / 1000.0 / f64::from(HOP);
    let first = (hop_of(edge_ms - p.snap_ms).floor() as usize).saturating_sub(1);
    let last = (hop_of(edge_ms + p.snap_ms).ceil() as usize + 1).min(energy.len() - 1);
    let mut best: Option<(i64, i64)> = None; // (distance, hop centre)
    let candidates = energy.iter().enumerate().take(last + 1).skip(first);
    for (j, _) in candidates.filter(|&(_, &e)| e <= p.silence_energy) {
        let centre = hop_ms(j);
        let distance = (centre - edge_ms).abs();
        if distance > p.snap_ms {
            continue;
        }
        let better = match best {
            None => true,
            Some((d, _)) if distance < d => true,
            Some((d, _)) => distance == d && prefer_later,
        };
        if better {
            best = Some((distance, centre));
        }
    }
    best.map(|(_, centre)| centre)
}

/// Confidence of a segment that comes from a slot (a region two copies of an episode do not share).
pub const SLOT_CONFIDENCE: f32 = 0.95;

/// Adds `slots` as `Kind::Ad` with `SLOT_CONFIDENCE`: slots are clamped to `[0, duration_ms]` and
/// merged where they overlap or touch; slots outside `[min_segment_ms, max_segment_ms]` are dropped;
/// each derived segment loses the parts a slot covers (a part shorter than `min_segment_ms` is
/// dropped); then the cap applies, and the result is sorted by start.
pub fn merge_slots(
    derived: Vec<DerivedSegment>,
    slots: &[(i64, i64)],
    duration_ms: i64,
    p: &AlgoParams,
) -> Vec<DerivedSegment> {
    let merged = merged_slots(slots, duration_ms, p);
    let mut out: Vec<DerivedSegment> = derived
        .into_iter()
        .flat_map(|segment| cut_by_slots(segment, &merged, p))
        .collect();
    out.extend(merged.iter().map(|&(start_ms, end_ms)| DerivedSegment {
        start_ms,
        end_ms,
        kind: Kind::Ad,
        confidence: SLOT_CONFIDENCE,
    }));
    apply_cap(&mut out, duration_ms, p);
    out.sort_by_key(|segment| segment.start_ms);
    out
}

/// Slots clamped to the file, merged where they overlap or touch, within the segment limits.
fn merged_slots(slots: &[(i64, i64)], duration_ms: i64, p: &AlgoParams) -> Vec<(i64, i64)> {
    let mut clamped: Vec<(i64, i64)> = slots
        .iter()
        .map(|&(s, e)| (s.clamp(0, duration_ms), e.clamp(0, duration_ms)))
        .filter(|&(s, e)| s < e)
        .collect();
    clamped.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (start, end) in clamped {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged.retain(|&(s, e)| (p.min_segment_ms..=p.max_segment_ms).contains(&(e - s)));
    merged
}

/// The parts of `segment` that no slot covers, each at least `min_segment_ms` long.
fn cut_by_slots(
    segment: DerivedSegment,
    slots: &[(i64, i64)],
    p: &AlgoParams,
) -> Vec<DerivedSegment> {
    let mut parts = Vec::new();
    let mut from = segment.start_ms;
    for &(slot_start, slot_end) in slots {
        if slot_end <= from || slot_start >= segment.end_ms {
            continue;
        }
        if slot_start > from {
            parts.push((from, slot_start));
        }
        from = from.max(slot_end);
    }
    if from < segment.end_ms {
        parts.push((from, segment.end_ms));
    }
    parts
        .into_iter()
        .filter(|&(s, e)| e - s >= p.min_segment_ms)
        .map(|(start_ms, end_ms)| DerivedSegment {
            start_ms,
            end_ms,
            ..segment.clone()
        })
        .collect()
}

/// Confidence of a pre-roll learned from the episode's peers (see [`add_preroll`]). It sits below
/// every evidence-based confidence (the lowest, a spot heard in one other podcast, is 0.5), so the cap
/// drops a learned pre-roll before any segment that recurring audio supports.
pub const PREROLL_CONFIDENCE: f32 = 0.4;

/// Adds a learned pre-roll, `Ad [0, end_ms)` at [`PREROLL_CONFIDENCE`], then applies the cap and
/// sorts by start.
///
/// Nothing changes when the pre-roll (with `end_ms` clamped to `duration_ms`) would be shorter than
/// `min_segment_ms` or longer than `cross_only_max_ms`. `end_ms` is the start of the episode's
/// first segment (its ident), and the caller's hint guarantees no segment before it, so the
/// pre-roll overlaps nothing; this function does not check that again.
pub fn add_preroll(
    segments: &mut Vec<DerivedSegment>,
    end_ms: i64,
    duration_ms: i64,
    p: &AlgoParams,
) {
    let end_ms = end_ms.min(duration_ms);
    if !(p.min_segment_ms..=p.cross_only_max_ms).contains(&end_ms) {
        return;
    }
    segments.push(DerivedSegment {
        start_ms: 0,
        end_ms,
        kind: Kind::Ad,
        confidence: PREROLL_CONFIDENCE,
    });
    apply_cap(segments, duration_ms, p);
    segments.sort_by_key(|segment| segment.start_ms);
}

/// While the summed length exceeds the cap, drops the lowest-confidence segment (the longer one on
/// a tie, then the later one).
fn apply_cap(segments: &mut Vec<DerivedSegment>, duration_ms: i64, p: &AlgoParams) {
    let cap = p.max_skippable_share * duration_ms as f64;
    while (segments.iter().map(DerivedSegment::len_ms).sum::<i64>() as f64) > cap {
        let weakest = segments
            .iter()
            .enumerate()
            .min_by(|(_, x), (_, y)| {
                x.confidence
                    .total_cmp(&y.confidence)
                    .then(y.len_ms().cmp(&x.len_ms()))
                    .then(y.start_ms.cmp(&x.start_ms))
            })
            .map(|(index, _)| index);
        match weakest {
            Some(index) => {
                segments.remove(index);
            }
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_intervals_joins_overlaps() {
        let mut intervals = vec![(5, 10), (0, 3), (8, 12), (12, 14)];
        assert_eq!(merge_intervals(&mut intervals), vec![(0, 3), (5, 14)]);
    }

    #[test]
    fn snap_prefers_nearest_then_tie_rule() {
        let p = AlgoParams::V1;
        let mut energy = vec![80u8; 100];
        energy[10] = 0;
        energy[12] = 0;
        // Exactly between hop 10 and hop 12: hop 11's centre.
        let middle = hop_ms(11);
        assert_eq!(snap_edge(middle, &energy, false, &p), hop_ms(10));
        assert_eq!(snap_edge(middle, &energy, true, &p), hop_ms(12));
        assert_eq!(snap_edge(hop_ms(90), &energy, false, &p), hop_ms(90));
        assert_eq!(nearest_silence(hop_ms(90), &energy, false, &p), None);
    }

    fn seg(start_ms: i64, end_ms: i64, kind: Kind, confidence: f32) -> DerivedSegment {
        DerivedSegment {
            start_ms,
            end_ms,
            kind,
            confidence,
        }
    }

    #[test]
    fn merge_slots_cuts_and_merges() {
        let p = AlgoParams::V1;
        let day = 1_000_000;
        // A slot covers the start of the intro; the 4 s that remain are under the minimum.
        let intro = vec![seg(0, 34_000, Kind::Intro, 0.9)];
        let out = merge_slots(intro, &[(0, 30_000)], day, &p);
        assert_eq!(out, vec![seg(0, 30_000, Kind::Ad, SLOT_CONFIDENCE)]);
        // Overlapping slots merge.
        let out = merge_slots(Vec::new(), &[(10_000, 20_000), (18_000, 30_000)], day, &p);
        assert_eq!(out, vec![seg(10_000, 30_000, Kind::Ad, SLOT_CONFIDENCE)]);
        // A derived segment keeps the parts around a slot that are long enough.
        let wide = vec![seg(0, 60_000, Kind::Ad, 0.9)];
        let out = merge_slots(wide, &[(20_000, 40_000)], day, &p);
        assert_eq!(
            out,
            vec![
                seg(0, 20_000, Kind::Ad, 0.9),
                seg(20_000, 40_000, Kind::Ad, SLOT_CONFIDENCE),
                seg(40_000, 60_000, Kind::Ad, 0.9),
            ]
        );
        // Slots outside the segment limits are dropped.
        let out = merge_slots(Vec::new(), &[(0, 4_000), (50_000, 300_000)], day, &p);
        assert!(out.is_empty());
        // Over the cap, the lowest confidence goes first (cap = 0.3 × 100 s = 30 s).
        let derived = vec![seg(0, 20_000, Kind::Intro, 0.5)];
        let out = merge_slots(derived, &[(50_000, 70_000)], 100_000, &p);
        assert_eq!(out, vec![seg(50_000, 70_000, Kind::Ad, SLOT_CONFIDENCE)]);
    }

    // ---- ad detection fixes (docs/specs/ad-detection-fixes.md) ----

    /// Window-extent duration of `items` items, ms (what the decoder would report).
    fn duration_of(items: usize) -> i64 {
        crate::time::samples_to_ms((items as u64 - 1) * u64::from(HOP) + 30_031)
    }

    /// Evidence over `[start, end)`: from `episodes` other episodes of the podcast, or (`cross`)
    /// from one episode in each of `episodes` other podcasts.
    fn evidence(start: usize, end: usize, episodes: u128, cross: bool) -> Vec<Evidence> {
        (1..=episodes)
            .map(|n| Evidence {
                start,
                end,
                other_episode: Uuid::from_u128(if cross { 1000 + n } else { n }),
                other_podcast: Uuid::from_u128(if cross { 2000 + n } else { 3000 }),
                cross,
            })
            .collect()
    }

    /// Segments of an episode of `items` items with no silence, in a podcast of 4 analysed episodes.
    fn derive(items: usize, evidence: &[Evidence]) -> Vec<DerivedSegment> {
        let energy = vec![80u8; (items - 1) + 30_031 / HOP as usize];
        let input = EpisodeInput {
            item_count: items,
            duration_ms: duration_of(items),
            energy: &energy,
            evidence,
            podcast_episode_count: 4,
        };
        derive_segments(&input, &AlgoParams::V1)
    }

    /// Region edges with no silent hop nearby: the window-extent edges moved inward by 500 ms.
    fn plain_edges(s: usize, e: usize, items: usize) -> (i64, i64) {
        let p = AlgoParams::V1;
        (
            run_start_ms(s) + p.inward_ms,
            run_end_ms(e, items, duration_of(items)) - p.inward_ms,
        )
    }

    fn region_len_ms(s: usize, e: usize, items: usize) -> i64 {
        run_end_ms(e, items, duration_of(items)) - run_start_ms(s)
    }

    #[test]
    fn cross_one_podcast_is_an_ad() {
        let items = 1200;
        let (s, e) = (700, 800);
        let len = region_len_ms(s, e, items);
        assert!((AlgoParams::V1.cross_ad_min_ms..AlgoParams::V1.ad_min_ms).contains(&len));
        let out = derive(items, &evidence(s, e, 1, true));
        let (start_ms, end_ms) = plain_edges(s, e, items);
        // w + c = 1: confidence 1 − 0.5¹.
        assert_eq!(out, vec![seg(start_ms, end_ms, Kind::Ad, 0.5)]);
    }

    #[test]
    fn cross_only_region_over_120_s_is_dropped() {
        // A long episode, so neither the 180 s bound nor the 30% cap gets in the way.
        let items = 6000;
        let (s, long_end, short_end) = (1000, 2000, 1900);
        assert!(region_len_ms(s, long_end, items) > AlgoParams::V1.cross_only_max_ms);
        assert!(region_len_ms(s, short_end, items) <= AlgoParams::V1.cross_only_max_ms);
        assert!(derive(items, &evidence(s, long_end, 1, true)).is_empty());
        // Under 120 s the same cross-only region stays.
        let short = derive(items, &evidence(s, short_end, 1, true));
        assert_eq!(short.len(), 1, "{short:?}");
        assert_eq!(short[0].kind, Kind::Ad);
        // Over 120 s but also recurring in the podcast: not cross-only, so it stays.
        let mut mixed = evidence(s, long_end, 1, true);
        mixed.extend(evidence(s, long_end, 2, false));
        let mixed = derive(items, &mixed);
        assert_eq!(mixed.len(), 1, "{mixed:?}");
        assert_eq!(
            (mixed[0].start_ms, mixed[0].end_ms),
            plain_edges(s, long_end, items)
        );
    }

    #[test]
    fn cross_evidence_wins_over_intro_zone() {
        let items = 1200;
        // A jingle in every other episode (share 1.0), at the start: alone, an intro.
        let intro = derive(items, &evidence(0, 100, 3, false));
        assert_eq!(intro[0].kind, Kind::Intro, "{intro:?}");
        // The same region also heard in one other podcast: an ad, starting at 0 all the same.
        let mut shared = evidence(0, 100, 3, false);
        shared.extend(evidence(0, 100, 1, true));
        let out = derive(items, &shared);
        let end_ms = plain_edges(0, 100, items).1;
        assert_eq!(out, vec![seg(0, end_ms, Kind::Ad, 0.9375)]);
        // Same at the end: the outro zone yields too.
        let mut closing = evidence(1100, items, 3, false);
        closing.extend(evidence(1100, items, 1, true));
        let out = derive(items, &closing);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].kind, Kind::Ad);
        assert_eq!(out[0].end_ms, duration_of(items));
    }

    #[test]
    fn add_preroll_pushes_leading_ad() {
        let p = AlgoParams::V1;
        let day = 1_000_000;
        let ident = seg(30_000, 42_000, Kind::Intro, 0.9);
        let mut segments = vec![ident.clone()];
        add_preroll(&mut segments, 30_000, day, &p);
        assert_eq!(
            segments,
            vec![seg(0, 30_000, Kind::Ad, PREROLL_CONFIDENCE), ident.clone()]
        );
        // Bounds: 5 s and 120 s are allowed, 4 s and 121 s are not.
        for (end_ms, pushed) in [
            (5_000, true),
            (120_000, true),
            (4_000, false),
            (121_000, false),
        ] {
            let mut segments = Vec::new();
            add_preroll(&mut segments, end_ms, day, &p);
            assert_eq!(!segments.is_empty(), pushed, "end {end_ms}");
        }
        // The cap: 20 s already marked in 100 s, so 15 s more would pass 30 s; the pre-roll, the
        // lowest confidence, goes.
        let mut segments = vec![seg(50_000, 70_000, Kind::Ad, 0.9)];
        add_preroll(&mut segments, 15_000, 100_000, &p);
        assert_eq!(segments, vec![seg(50_000, 70_000, Kind::Ad, 0.9)]);
    }

    #[test]
    fn long_cross_only_run_does_not_swallow_the_intro() {
        let items = 6000;
        let (intro_end, shared_end) = (100, 1700);
        // Merged with the intro, the shared run would make one region over `max_segment_ms`.
        assert!(region_len_ms(0, shared_end, items) > AlgoParams::V1.max_segment_ms);
        let intro_edges = (0, plain_edges(0, intro_end, items).1);
        // Next to the intro (within the merge gap): the intro keeps its label.
        let mut next_to = evidence(0, intro_end, 3, false);
        next_to.extend(evidence(intro_end, shared_end, 1, true));
        let out = derive(items, &next_to);
        assert_eq!(out, vec![seg(0, intro_edges.1, Kind::Intro, 0.875)]);
        // Over the intro: the intro survives; the shared part on it makes it an ad (cross first).
        let mut over = evidence(0, intro_end, 3, false);
        over.extend(evidence(50, shared_end, 1, true));
        let out = derive(items, &over);
        assert_eq!(out, vec![seg(0, intro_edges.1, Kind::Ad, 0.9375)]);
    }

    #[test]
    fn add_preroll_drops_first_at_the_cap() {
        // A real ad from one other podcast (0.5) and a shorter pre-roll pass the 30 s cap together.
        // On a confidence tie the cap would drop the longer, the real ad; the pre-roll ranks lower.
        let p = AlgoParams::V1;
        let real = seg(50_000, 70_000, Kind::Ad, 0.5);
        let mut segments = vec![real.clone()];
        add_preroll(&mut segments, 15_000, 100_000, &p);
        assert_eq!(segments, vec![real]);
    }
}
