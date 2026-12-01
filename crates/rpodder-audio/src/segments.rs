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
    let cross = distinct_coverage(input, true);
    let mut segments: Vec<DerivedSegment> = qualifying_regions(&within, &cross, p)
        .into_iter()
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

/// Kind and confidence of the region `[s, e)` (window-extent edges, before snapping).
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
    let kind = if share >= p.jingle_share && start_ms < zone {
        Kind::Intro
    } else if share >= p.jingle_share && end_ms > input.duration_ms - zone {
        Kind::Outro
    } else if cross_ad || len_ms >= p.ad_min_ms {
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
}
