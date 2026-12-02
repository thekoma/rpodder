//! From match evidence to labelled time segments of one episode.

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::matching::AlgoParams;
use crate::time::{HOP, SAMPLE_RATE, hop_ms, items_to_ms, run_end_ms, run_start_ms, samples_to_ms};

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
    /// First item of the run in the other episode (`MatchView::other_start`). With `start` it
    /// gives the run's offset, `other_start − start`.
    pub other_start: usize,
    /// Analysed duration of the other episode, ms (`MatchView::other_duration_ms`).
    pub other_duration_ms: i64,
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
    let evidence = without_shared_programmes(input.evidence, p);
    let within = distinct_coverage(&evidence, input.item_count, false);
    let cross = distinct_coverage(&evidence, input.item_count, true);
    let cross = without_long_cross_only_runs(input, &within, &cross, p);
    let mut segments: Vec<DerivedSegment> = qualifying_regions(&within, &cross, p)
        .into_iter()
        .filter(|&(s, e)| !is_long_cross_only(input, &within[s..e], s, e, p))
        .map(|(s, e)| classify_region(input, &within[s..e], &cross[s..e], &evidence, s, e, p))
        .map(|segment| adjust_edges(segment, input, p))
        .filter(|segment| (p.min_segment_ms..=p.max_segment_ms).contains(&segment.len_ms()))
        .collect();
    apply_cap(&mut segments, input.duration_ms, p);
    segments.sort_by_key(|segment| segment.start_ms);
    segments
}

/// Offsets within this tolerance of a cluster's first offset lie on one diagonal, ms.
const SAME_PROGRAMME_TOLERANCE_MS: i64 = 2_000;
/// [`SAME_PROGRAMME_TOLERANCE_MS`] in items (16).
const SAME_PROGRAMME_OFFSET_ITEMS: i64 =
    SAME_PROGRAMME_TOLERANCE_MS * SAMPLE_RATE as i64 / 1000 / HOP as i64;

/// `evidence` without the cross runs that show one programme published in two feeds.
///
/// Cross runs are grouped by other episode and clustered by offset (`other_start − start`, within
/// [`SAME_PROGRAMME_OFFSET_ITEMS`] of the cluster's first offset, sorted ascending). A cluster whose
/// shared audio adds up to more than `cross_only_max_ms` is the same programme in both feeds, cut
/// into pieces by the matcher's run limits: every run of it is dropped. A spot the two episodes
/// share at another offset is its own cluster and stays. Same-podcast evidence is untouched.
fn without_shared_programmes(evidence: &[Evidence], p: &AlgoParams) -> Vec<Evidence> {
    let mut by_episode: BTreeMap<Uuid, Vec<usize>> = BTreeMap::new();
    for (index, ev) in evidence.iter().enumerate().filter(|(_, ev)| ev.cross) {
        by_episode.entry(ev.other_episode).or_default().push(index);
    }
    let offset = |i: usize| evidence[i].other_start as i64 - evidence[i].start as i64;
    let mut dropped = vec![false; evidence.len()];
    for indices in by_episode.values_mut() {
        indices.sort_by_key(|&i| (offset(i), evidence[i].start));
        let mut first = 0;
        while first < indices.len() {
            let anchor = offset(indices[first]);
            let end = first
                + indices[first..]
                    .iter()
                    .take_while(|&&i| offset(i) - anchor <= SAME_PROGRAMME_OFFSET_ITEMS)
                    .count();
            let cluster = &indices[first..end];
            if shared_ms(evidence, cluster) > p.cross_only_max_ms {
                cluster.iter().for_each(|&i| dropped[i] = true);
            }
            first = end;
        }
    }
    evidence
        .iter()
        .zip(dropped)
        .filter(|(_, dropped)| !dropped)
        .map(|(ev, _)| *ev)
        .collect()
}

/// Audio the runs `cluster` (indices into `evidence`) cover on this episode, ms (overlaps once).
fn shared_ms(evidence: &[Evidence], cluster: &[usize]) -> i64 {
    let mut spans: Vec<(usize, usize)> = cluster
        .iter()
        .map(|&i| (evidence[i].start, evidence[i].end))
        .collect();
    let items: usize = merge_intervals(&mut spans)
        .iter()
        .map(|(s, e)| e.saturating_sub(*s))
        .sum();
    samples_to_ms(items as u64 * u64::from(HOP))
}

/// Per item, the number of distinct other episodes (`cross = false`, same-podcast evidence) or
/// distinct other podcasts (`cross = true`, cross evidence) that cover it, out of `n` items.
fn distinct_coverage(evidence: &[Evidence], n: usize, cross: bool) -> Vec<u32> {
    let mut groups: BTreeMap<Uuid, Vec<(usize, usize)>> = BTreeMap::new();
    for evidence in evidence.iter().filter(|ev| ev.cross == cross) {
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

/// Kind and confidence of the region `[s, e)` (window-extent edges, before snapping); `evidence`
/// is the episode's evidence after [`without_shared_programmes`].
///
/// Cross evidence decides first: a region other podcasts share is an ad even inside the intro or
/// outro zone (a network ident shared by two shows, a sponsor spot at the start). Then a region of
/// at least `ad_min_ms` in a zone that a peer carries out of place (see [`recurs_out_of_place`])
/// is an ad: a campaign spot, not the show's jingle.
fn classify_region(
    input: &EpisodeInput,
    within: &[u32],
    cross: &[u32],
    evidence: &[Evidence],
    s: usize,
    e: usize,
    p: &AlgoParams,
) -> DerivedSegment {
    let start_ms = run_start_ms(s);
    let end_ms = run_end_ms(e, input.item_count, input.duration_ms);
    let w = within.iter().copied().max().unwrap_or(0);
    let c = cross.iter().copied().max().unwrap_or(0);
    let share = f64::from(w) / input.podcast_episode_count.saturating_sub(1).max(1) as f64;
    let zone = zone_ms(input.duration_ms, p);
    let len_ms = end_ms - start_ms;
    let (in_intro_zone, in_outro_zone) = (start_ms < zone, end_ms > input.duration_ms - zone);
    let cross_ad = c as usize >= p.cross_podcasts_min && len_ms >= p.cross_ad_min_ms;
    let moved = len_ms >= p.ad_min_ms && recurs_out_of_place(evidence, (s, e), p);
    let kind = if cross_ad || moved {
        Kind::Ad
    } else if share >= p.jingle_share && in_intro_zone {
        Kind::Intro
    } else if share >= p.jingle_share && in_outro_zone {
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

/// Distinct peer episodes that must carry a region in their middle for [`recurs_out_of_place`].
const OUT_OF_PLACE_PEERS_MIN: usize = 2;
/// Mid-episode copies of a region, counted over all peers, must be at least this share of the
/// peers that carry it at all (rounded up): two recap episodes replaying a daily show's theme once
/// do not outvote twenty regular ones, while a campaign spot plays in several ad breaks.
const OUT_OF_PLACE_COPIES_SHARE: f64 = 0.25;

/// The intro and outro zones of an episode of `duration_ms`: `min(zone_share · duration, zone_max_ms)`.
fn zone_ms(duration_ms: i64, p: &AlgoParams) -> i64 {
    ((p.zone_share * duration_ms as f64).round() as i64).min(p.zone_max_ms)
}

/// True when the region `[s, e)` is heard in the middle of enough peer episodes, after the peer's
/// intro zone and before its outro zone ([`peer_zone_ms`]): in at least
/// [`OUT_OF_PLACE_PEERS_MIN`] distinct peers, with mid-episode copies at least
/// [`OUT_OF_PLACE_COPIES_SHARE`] of the peers that carry it at all. A show's intro or outro sits in
/// a zone in every peer, even when one theme serves as both; a campaign spot also lands
/// mid-episode, though it opens or closes most peers (so no majority over the zoned peers is
/// asked). Copies, not peers, are weighed against the carriers: a campaign that runs for weeks is
/// in the zones of nearly every peer (BSMT: 18 of 19 with `keep` 20) and in the ad breaks of only
/// the long episodes, several times each.
///
/// Only same-podcast runs that cover at least `ad_min_ms` and at least half of the region count
/// (see [`covers_region`]), and the position is the region's start mapped into the peer. Runs of
/// one peer that map within half the region of each other are one copy.
fn recurs_out_of_place(evidence: &[Evidence], (s, e): (usize, usize), p: &AlgoParams) -> bool {
    let mut carrying: BTreeSet<Uuid> = BTreeSet::new();
    // Mapped starts of the mid-episode runs, per peer.
    let mut middle: BTreeMap<Uuid, Vec<usize>> = BTreeMap::new();
    for ev in evidence
        .iter()
        .filter(|ev| !ev.cross && covers_region(ev, (s, e), p))
    {
        carrying.insert(ev.other_episode);
        let at = ev.other_start + s.saturating_sub(ev.start);
        let peer_ms = samples_to_ms(at as u64 * u64::from(HOP));
        let zone = peer_zone_ms(ev.other_duration_ms, p);
        if zone <= peer_ms && peer_ms < ev.other_duration_ms - zone {
            middle.entry(ev.other_episode).or_default().push(at);
        }
    }
    if middle.len() < OUT_OF_PLACE_PEERS_MIN {
        return false;
    }
    let half = (e - s) / 2;
    let copies: usize = middle
        .values_mut()
        .map(|ats| {
            ats.sort_unstable();
            1 + ats.windows(2).filter(|w| w[1] - w[0] > half).count()
        })
        .sum();
    copies >= (OUT_OF_PLACE_COPIES_SHARE * carrying.len() as f64).ceil() as usize
}

/// The run overlaps the region by at least `ad_min_ms` and at least half of the region: a short
/// sting of an intro reused elsewhere as a bumper is not the intro.
fn covers_region(ev: &Evidence, (s, e): (usize, usize), p: &AlgoParams) -> bool {
    let overlap = ev.end.min(e).saturating_sub(ev.start.max(s));
    let needed = p.ad_min_ms.max(items_to_ms((e - s) as i64) / 2);
    items_to_ms(overlap as i64) >= needed
}

/// A peer's intro and outro zones for [`recurs_out_of_place`]: [`zone_ms`] raised to at least
/// `cross_only_max_ms` (the pre-roll allowance, as for the learned slot), at most half the peer.
/// A short clip's theme after a 44 s pre-roll is still in its intro zone.
fn peer_zone_ms(duration_ms: i64, p: &AlgoParams) -> i64 {
    zone_ms(duration_ms, p)
        .max(p.cross_only_max_ms)
        .min(duration_ms / 2)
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

/// The cap floor never allows more than this share of an episode.
const CAP_FLOOR_MAX_SHARE: f64 = 0.6;

/// The most an episode may have marked, ms:
/// `max(max_skippable_share · d, min(cap_floor_ms, CAP_FLOOR_MAX_SHARE · d))`. The floor lets a
/// short clip be mostly ads (a 177 s clip with 89 s of them, 50.3%), and is never more than 60%
/// of the episode: it still raises the cap of an 80 s episode, from 24 s to 48 s, but no further.
pub(crate) fn skippable_cap_ms(duration_ms: i64, p: &AlgoParams) -> f64 {
    let duration = duration_ms as f64;
    let floor = (p.cap_floor_ms as f64).min(CAP_FLOOR_MAX_SHARE * duration);
    (p.max_skippable_share * duration).max(floor)
}

/// While the summed length exceeds [`skippable_cap_ms`], drops the lowest-confidence segment (the
/// longer one on a tie, then the later one).
fn apply_cap(segments: &mut Vec<DerivedSegment>, duration_ms: i64, p: &AlgoParams) {
    let cap = skippable_cap_ms(duration_ms, p);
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
        // Over the cap, the lowest confidence goes first (cap = 0.3 × 400 s = 120 s, above the
        // 90 s floor).
        let derived = vec![seg(0, 110_000, Kind::Intro, 0.5)];
        let out = merge_slots(derived, &[(150_000, 170_000)], 400_000, &p);
        assert_eq!(out, vec![seg(150_000, 170_000, Kind::Ad, SLOT_CONFIDENCE)]);
    }

    // ---- ad detection fixes (docs/specs/ad-detection-fixes.md) ----

    /// Window-extent duration of `items` items, ms (what the decoder would report).
    fn duration_of(items: usize) -> i64 {
        crate::time::samples_to_ms((items as u64 - 1) * u64::from(HOP) + 30_031)
    }

    /// Evidence over `[start, end)` at the same position in the other episode (which lasts as long
    /// as a 1200-item episode): from `episodes` other episodes of the podcast, or (`cross`) from
    /// one episode in each of `episodes` other podcasts.
    fn evidence(start: usize, end: usize, episodes: u128, cross: bool) -> Vec<Evidence> {
        (1..=episodes)
            .map(|n| Evidence {
                start,
                end,
                other_episode: Uuid::from_u128(if cross { 1000 + n } else { n }),
                other_podcast: Uuid::from_u128(if cross { 2000 + n } else { 3000 }),
                cross,
                other_start: start,
                other_duration_ms: duration_of(1200),
            })
            .collect()
    }

    /// A cross run `[start, end)` from episode `other` of podcast `other`, starting at item
    /// `other_start` there.
    fn cross_run(start: usize, end: usize, other: u128, other_start: usize) -> Evidence {
        Evidence {
            start,
            end,
            other_episode: Uuid::from_u128(1000 + other),
            other_podcast: Uuid::from_u128(2000 + other),
            cross: true,
            other_start,
            other_duration_ms: duration_of(1200),
        }
    }

    /// One shared stretch `[start, end)` cut in two halves, each from a different other podcast:
    /// long cross-only coverage that no single other episode supplies.
    fn split_cross(start: usize, end: usize) -> Vec<Evidence> {
        let middle = (start + end) / 2;
        vec![
            cross_run(start, middle, 1, start),
            cross_run(middle, end, 2, middle),
        ]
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
        // Two other podcasts share one half each (each under 120 s): the cross-only stretch is
        // over 120 s, so it goes.
        assert!(derive(items, &split_cross(s, long_end)).is_empty());
        // Under 120 s the same cross-only region stays.
        let short = derive(items, &evidence(s, short_end, 1, true));
        assert_eq!(short.len(), 1, "{short:?}");
        assert_eq!(short[0].kind, Kind::Ad);
        // Over 120 s but also recurring in the podcast: not cross-only, so it stays.
        let mut mixed = split_cross(s, long_end);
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
        // The cap: 110 s already marked in 400 s, so 15 s more would pass 120 s; the pre-roll, the
        // lowest confidence, goes.
        let marked = seg(150_000, 260_000, Kind::Ad, 0.9);
        let mut segments = vec![marked.clone()];
        add_preroll(&mut segments, 15_000, 400_000, &p);
        assert_eq!(segments, vec![marked]);
    }

    #[test]
    fn long_cross_only_run_does_not_swallow_the_intro() {
        let items = 6000;
        let (intro_end, shared_end) = (100, 1700);
        // Merged with the intro, the shared run would make one region over `max_segment_ms`.
        assert!(region_len_ms(0, shared_end, items) > AlgoParams::V1.max_segment_ms);
        let intro_edges = (0, plain_edges(0, intro_end, items).1);
        // The shared stretch comes from two other podcasts, half each, so only the per-item
        // cross-only rule (not the same-programme rule) can remove it.
        // Next to the intro (within the merge gap): the intro keeps its label.
        let mut next_to = evidence(0, intro_end, 3, false);
        next_to.extend(split_cross(intro_end, shared_end));
        let out = derive(items, &next_to);
        assert_eq!(out, vec![seg(0, intro_edges.1, Kind::Intro, 0.875)]);
        // Over the intro: the intro survives; the shared part on it makes it an ad (cross first).
        let mut over = evidence(0, intro_end, 3, false);
        over.extend(split_cross(50, shared_end));
        let out = derive(items, &over);
        assert_eq!(out, vec![seg(0, intro_edges.1, Kind::Ad, 0.9375)]);
        // One long run from one other episode is the same programme: it goes as a whole, and the
        // intro keeps its label even where the run covered it.
        let mut programme = evidence(0, intro_end, 3, false);
        programme.push(cross_run(50, shared_end, 1, 52));
        let out = derive(items, &programme);
        assert_eq!(out, vec![seg(0, intro_edges.1, Kind::Intro, 0.875)]);
    }

    /// Runs of `lengths` items on one diagonal (`other_start = start + 2`, ±1 item of jitter), from
    /// one episode of another podcast, starting at item 100 with 40-item gaps.
    fn diagonal_runs(lengths: &[usize], spread: usize) -> Vec<Evidence> {
        let mut start = 100;
        let mut runs = Vec::new();
        for (k, &len) in lengths.iter().enumerate() {
            let other_start = start + 2 + k % 2 + k * spread;
            runs.push(cross_run(start, start + len, 1, other_start));
            start += len + 40;
        }
        runs
    }

    #[test]
    fn same_programme_in_two_feeds_gives_no_segments() {
        let items = 6000;
        // The corpus shape: 72, 40, 25, 92, 59 and 11 s pieces of one programme, each under 120 s,
        // about 300 s in all, at one constant offset.
        let lengths = [582, 323, 202, 743, 477, 89];
        assert!(
            lengths
                .iter()
                .all(|&n| region_len_ms(0, n, items) < 120_000)
        );
        assert!(derive(items, &diagonal_runs(&lengths, 0)).is_empty());
        // The same pieces at offsets far apart are separate spots: they stay.
        assert!(!derive(items, &diagonal_runs(&lengths, 100)).is_empty());
        // A spot the two episodes share at another offset stays an ad.
        let mut with_spot = diagonal_runs(&lengths, 0);
        with_spot.push(cross_run(4000, 4242, 1, 500));
        let out = derive(items, &with_spot);
        let (start_ms, end_ms) = plain_edges(4000, 4242, items);
        assert_eq!(out, vec![seg(start_ms, end_ms, Kind::Ad, 0.5)]);
    }

    #[test]
    fn shared_spots_at_other_offsets_stay_ads() {
        // A 30 s spot at different positions in the two episodes, and a second shared spot.
        let items = 6000;
        let spots = [cross_run(400, 642, 1, 900), cross_run(1500, 1742, 1, 200)];
        let out = derive(items, &spots);
        let expected: Vec<DerivedSegment> = [(400, 642), (1500, 1742)]
            .iter()
            .map(|&(s, e)| {
                let (start_ms, end_ms) = plain_edges(s, e, items);
                seg(start_ms, end_ms, Kind::Ad, 0.5)
            })
            .collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn shared_preroll_at_offset_zero_stays_an_ad() {
        // A 60 s pre-roll pod both feeds open with (offset about 0): under 120 s, an ad.
        let items = 6000;
        let out = derive(items, &[cross_run(0, 485, 1, 1)]);
        assert_eq!(
            out,
            vec![seg(0, plain_edges(0, 485, items).1, Kind::Ad, 0.5)]
        );
    }

    #[test]
    fn add_preroll_drops_first_at_the_cap() {
        // A real ad from one other podcast (0.5) and a shorter pre-roll pass the 120 s cap of a
        // 400 s episode together. On a confidence tie the cap would drop the longer, the real ad;
        // the pre-roll ranks lower.
        let p = AlgoParams::V1;
        let real = seg(150_000, 260_000, Kind::Ad, 0.5);
        let mut segments = vec![real.clone()];
        add_preroll(&mut segments, 15_000, 400_000, &p);
        assert_eq!(segments, vec![real]);
    }

    // ---- iterations 3 and 3b: out-of-place recurrence and the cap floor ----

    /// A same-podcast run `[start, end)` from peer episode `peer`, which lasts `peer_ms` and
    /// carries the run from `at_ms`.
    fn peer_run(start: usize, end: usize, peer: u128, at_ms: i64, peer_ms: i64) -> Evidence {
        Evidence {
            start,
            end,
            other_episode: Uuid::from_u128(peer),
            other_podcast: Uuid::from_u128(3000),
            cross: false,
            other_start: (at_ms as f64 * f64::from(SAMPLE_RATE) / 1000.0 / f64::from(HOP)) as usize,
            other_duration_ms: peer_ms,
        }
    }

    /// About an hour: an episode long enough for 300 s zones.
    const LONG_ITEMS: usize = 30_000;
    const HOUR_MS: i64 = 3_600_000;

    #[test]
    fn theme_reused_as_a_peer_outro_stays_an_intro() {
        // The Elisa True Crime shape: a 24 s intro at about 100 s in every peer, and in one
        // 62-minute peer also at 3696 s, that peer's outro. Neither position is a peer's middle.
        let (s, e) = (800, 1000);
        assert!(region_len_ms(s, e, LONG_ITEMS) >= AlgoParams::V1.ad_min_ms);
        let ev = [
            peer_run(s, e, 1, 98_000, HOUR_MS),
            peer_run(s, e, 2, 99_000, HOUR_MS),
            peer_run(s, e, 3, 98_000, 3_720_000),
            peer_run(s, e, 3, 3_696_000, 3_720_000),
        ];
        let out = derive(LONG_ITEMS, &ev);
        let edges = plain_edges(s, e, LONG_ITEMS);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Intro, 0.875)]);
    }

    #[test]
    fn spot_in_the_middle_of_two_peers_is_an_ad() {
        // The Tintoria shape: the voucher spot opens two peers and sits mid-episode in two more;
        // here it is the copy at 284 s, inside the intro zone.
        let (s, e) = (2300, 2500);
        let ev = [
            peer_run(s, e, 1, 0, HOUR_MS),
            peer_run(s, e, 2, 0, HOUR_MS),
            peer_run(s, e, 3, 1_503_000, 4_200_000),
            peer_run(s, e, 4, 2_803_000, 4_200_000),
        ];
        let out = derive(LONG_ITEMS, &ev);
        let edges = plain_edges(s, e, LONG_ITEMS);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Ad, 0.9375)]);
        // With only one peer in the middle the position decides: intro.
        let out = derive(LONG_ITEMS, &ev[..3]);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Intro, 0.875)]);
    }

    #[test]
    fn campaign_spot_at_every_start_and_a_quarter_mid_episode_is_an_ad() {
        // The SUPERNOVA and Tintoria shape: the spot opens all 8 peers and recurs mid-episode in
        // 2 of them, a quarter.
        let (s, e) = (2300, 2500);
        let mut ev: Vec<Evidence> = (1..=8).map(|n| peer_run(s, e, n, 0, HOUR_MS)).collect();
        ev.push(peer_run(s, e, 1, 1_503_000, HOUR_MS));
        ev.push(peer_run(s, e, 2, 2_803_000, HOUR_MS));
        let out = derive(LONG_ITEMS, &ev);
        let edges = plain_edges(s, e, LONG_ITEMS);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Ad, 0.99)]);
    }

    #[test]
    fn recap_episodes_do_not_flip_a_daily_intro() {
        // 20 peers carry the intro near their start; 2 recaps also replay it mid-episode. Two of
        // twenty is under a quarter.
        let (s, e) = (800, 1000);
        let mut ev: Vec<Evidence> = (1..=20)
            .map(|n| peer_run(s, e, n, 98_000, HOUR_MS))
            .collect();
        ev.push(peer_run(s, e, 1, 1_500_000, HOUR_MS));
        ev.push(peer_run(s, e, 2, 2_400_000, HOUR_MS));
        let out = derive(LONG_ITEMS, &ev);
        let edges = plain_edges(s, e, LONG_ITEMS);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Intro, 0.99)]);
    }

    #[test]
    fn campaign_in_most_zones_and_several_breaks_is_an_ad() {
        // The BSMT shape with `keep` 20: a campaign opens or closes 18 peers and plays in the ad
        // breaks of the 3 long ones, 8 times in all. 3 peers of 18 is under a quarter; 8 copies
        // is not.
        let (s, e) = (2300, 2500);
        let zoned: Vec<Evidence> = (1..=18).map(|n| peer_run(s, e, n, 0, HOUR_MS)).collect();
        let breaks: [(u128, &[i64]); 3] = [
            (1, &[823_000, 2_059_000]),
            (2, &[919_000, 1_917_000, 3_218_000]),
            (3, &[759_000, 1_603_000, 3_742_000]),
        ];
        let mid = |first_only: bool| {
            breaks.iter().flat_map(move |(peer, ats)| {
                let ats = if first_only { &ats[..1] } else { &ats[..] };
                ats.iter()
                    .map(move |&at| peer_run(s, e, *peer, at, HOUR_MS))
            })
        };
        let edges = plain_edges(s, e, LONG_ITEMS);
        let ev: Vec<Evidence> = zoned.iter().cloned().chain(mid(false)).collect();
        assert_eq!(
            derive(LONG_ITEMS, &ev),
            vec![seg(edges.0, edges.1, Kind::Ad, 0.99)]
        );
        // One copy in each long peer: 3 of 18, so the position decides.
        let ev: Vec<Evidence> = zoned.iter().cloned().chain(mid(true)).collect();
        assert_eq!(
            derive(LONG_ITEMS, &ev),
            vec![seg(edges.0, edges.1, Kind::Intro, 0.99)]
        );
        // A fragment of one copy that starts 70 items into the region (a split match) maps within
        // half the region of it, so it counts once: still 3.
        let mut ev = ev;
        let offset_ms = 8_668; // 70 items
        ev.push(peer_run(s + 70, e, 1, 823_000 + offset_ms, HOUR_MS));
        ev.push(peer_run(s + 70, e, 2, 919_000 + offset_ms, HOUR_MS));
        assert_eq!(
            derive(LONG_ITEMS, &ev),
            vec![seg(edges.0, edges.1, Kind::Intro, 0.99)]
        );
    }

    #[test]
    fn end_roll_in_the_middle_of_two_peers_is_an_ad() {
        let (s, e) = (LONG_ITEMS - 200, LONG_ITEMS);
        let ev = [
            peer_run(s, e, 1, 3_500_000, 3_700_000),
            peer_run(s, e, 2, 1_200_000, HOUR_MS),
            peer_run(s, e, 3, 2_000_000, HOUR_MS),
        ];
        let out = derive(LONG_ITEMS, &ev);
        let start_ms = plain_edges(s, e, LONG_ITEMS).0;
        let end_ms = duration_of(LONG_ITEMS);
        assert_eq!(out, vec![seg(start_ms, end_ms, Kind::Ad, 0.875)]);
    }

    #[test]
    fn outro_matched_to_peer_starts_and_ends_stays_an_outro() {
        // A theme used as both intro and outro: at the start or the end of every peer.
        let (s, e) = (LONG_ITEMS - 200, LONG_ITEMS);
        let ev = [
            peer_run(s, e, 1, 0, HOUR_MS),
            peer_run(s, e, 2, 3_570_000, HOUR_MS),
            peer_run(s, e, 3, 2_000, HOUR_MS),
        ];
        let out = derive(LONG_ITEMS, &ev);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].kind, Kind::Outro);
    }

    #[test]
    fn intro_near_the_start_in_every_peer_stays_an_intro() {
        let items = 1200;
        let (s, e) = (0, 150);
        let peer_ms = duration_of(items);
        let ev = [
            peer_run(s, e, 1, 0, peer_ms),
            peer_run(s, e, 2, 1_000, peer_ms),
            peer_run(s, e, 3, 20_000, peer_ms),
        ];
        let out = derive(items, &ev);
        assert_eq!(
            out,
            vec![seg(0, plain_edges(s, e, items).1, Kind::Intro, 0.875)]
        );
    }

    #[test]
    fn short_separator_that_also_recurs_mid_episode_stays_an_intro() {
        // About 6 s: under `ad_min_ms`, so position still decides even with two middle peers.
        let (s, e) = (0, 40);
        assert!(region_len_ms(s, e, LONG_ITEMS) < AlgoParams::V1.ad_min_ms);
        let ev = [
            peer_run(s, e, 1, 0, HOUR_MS),
            peer_run(s, e, 2, 620_000, HOUR_MS),
            peer_run(s, e, 3, 1_800_000, HOUR_MS),
        ];
        let out = derive(LONG_ITEMS, &ev);
        assert_eq!(
            out,
            vec![seg(0, plain_edges(s, e, LONG_ITEMS).1, Kind::Intro, 0.875)]
        );
    }

    #[test]
    fn cap_floor_keeps_both_ads_of_a_short_clip() {
        // A 177 s clip with the same spot as pre-roll and post-roll (2 × 44.8 s, 50.6%): the 30%
        // cap (53 s) would drop one; the 90 s floor (under 60% of the clip) keeps both.
        let items = 1408;
        let duration = duration_of(items);
        assert!((176_000..178_000).contains(&duration), "{duration}");
        let spot = 355; // about 44.8 s once moved inward
        let ev = [
            cross_run(0, spot, 1, 0),
            cross_run(items - spot, items, 1, 0),
        ];
        let out = derive(items, &ev);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out.iter().all(|s| s.kind == Kind::Ad));
        let total: i64 = out.iter().map(DerivedSegment::len_ms).sum();
        assert!(total as f64 > AlgoParams::V1.max_skippable_share * duration as f64);
        // Over half the clip: a floor bounded at 50% would drop one again.
        assert!(total as f64 > 0.5 * duration as f64, "{total}");
    }

    #[test]
    fn cap_floor_is_bounded_by_a_share_of_the_episode() {
        let p = AlgoParams::V1;
        // 80 s: the floor would allow 90 s, more than the episode; it is held to 60% (48 s).
        let items = 625;
        let duration = duration_of(items);
        assert!((79_000..81_000).contains(&duration), "{duration}");
        let cap = skippable_cap_ms(duration, &p);
        assert!(
            (cap - CAP_FLOOR_MAX_SHARE * duration as f64).abs() < 1e-6,
            "{cap}"
        );
        let (s, e) = (60, 545);
        assert!(region_len_ms(s, e, items) as f64 > cap);
        assert!(derive(items, &[cross_run(s, e, 1, s)]).is_empty());
        // The share still rules long episodes, the floor (90 s) short ones above 180 s.
        assert_eq!(skippable_cap_ms(3_600_000, &p), 1_080_000.0);
        assert_eq!(skippable_cap_ms(200_000, &p), 90_000.0);
    }

    #[test]
    fn short_clip_peers_keep_a_show_intro() {
        // Two 177 s clips carry the theme at 44 s, after their 44 s pre-roll; the regular peers at
        // about 100 s. The clips' intro zone is at least 120 s (at most half the clip, 88.5 s), so
        // 44 s is still their intro zone, not their middle.
        let (s, e) = (800, 1000);
        let clip_ms = 177_000;
        let ev = [
            peer_run(s, e, 1, 98_000, HOUR_MS),
            peer_run(s, e, 2, 101_000, HOUR_MS),
            peer_run(s, e, 3, 44_000, clip_ms),
            peer_run(s, e, 4, 44_000, clip_ms),
        ];
        let out = derive(LONG_ITEMS, &ev);
        let edges = plain_edges(s, e, LONG_ITEMS);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Intro, 0.9375)]);
    }

    #[test]
    fn intro_sting_reused_as_a_bumper_stays_an_intro() {
        // A 24 s intro at about 100 s in both peers, whose first 6 s also recur mid-episode in
        // both as a bumper: the bumper runs cover too little of the region to count.
        let (s, e) = (800, 1000);
        let sting = s + 48; // about 6 s
        let ev = [
            peer_run(s, e, 1, 98_000, HOUR_MS),
            peer_run(s, e, 2, 99_000, HOUR_MS),
            peer_run(s, sting, 1, 1_500_000, HOUR_MS),
            peer_run(s, sting, 2, 2_500_000, HOUR_MS),
        ];
        let out = derive(LONG_ITEMS, &ev);
        let edges = plain_edges(s, e, LONG_ITEMS);
        assert_eq!(out, vec![seg(edges.0, edges.1, Kind::Intro, 0.75)]);
    }

    #[test]
    fn cap_floor_leaves_long_episodes_alone() {
        // 60 minutes: the 30% share (1080 s) is far above the floor, so the cap drops as before.
        let p = AlgoParams::V1;
        let hour = 3_600_000;
        let mut segments = vec![
            seg(0, 400_000, Kind::Ad, 0.9),
            seg(1_000_000, 1_400_000, Kind::Ad, 0.8),
            seg(2_000_000, 2_400_000, Kind::Ad, 0.7),
        ];
        apply_cap(&mut segments, hour, &p);
        assert_eq!(
            segments,
            vec![
                seg(0, 400_000, Kind::Ad, 0.9),
                seg(1_000_000, 1_400_000, Kind::Ad, 0.8)
            ]
        );
    }
}
