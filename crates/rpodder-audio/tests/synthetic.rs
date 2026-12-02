//! Synthetic-audio tests (feature `testkit`): time mapping, decoding, matching, segment rules and
//! the in-memory pipeline over `podcast_a()` and the two `spot2_podcast`s.

use std::collections::HashMap;
use std::sync::OnceLock;

use rpodder_audio::testkit::{
    CatalogEpisode, FixtureEpisode, derive_catalog, fingerprint_wav, podcast_a, programme,
    spot2_podcast, steady_tone, wav_bytes,
};
use rpodder_audio::{
    AlgoParams, DerivedSegment, EpisodeInput, Evidence, Fingerprinted, Kind, Pipeline, Run,
    cross_candidates, decode_fingerprint, derive_segments, encode_fingerprint, hop_ms,
    item_center_hop, item_count, items_for_ms, key, match_pair, run_end_ms, run_start_ms,
    sample_postings,
};
use uuid::Uuid;

const P: AlgoParams = AlgoParams::V1;

/// Fixture audio and its analysis, computed once per test binary.
struct Fixtures {
    a: Vec<FixtureEpisode>,
    a_fp: Vec<Fingerprinted>,
    b: FixtureEpisode,
    b_fp: Fingerprinted,
    c: FixtureEpisode,
    c_fp: Fingerprinted,
}

fn fixtures() -> &'static Fixtures {
    static FIXTURES: OnceLock<Fixtures> = OnceLock::new();
    FIXTURES.get_or_init(|| {
        let a = podcast_a();
        let a_fp = a.iter().map(|e| analyse(&e.wav)).collect();
        let b = spot2_podcast(2001);
        let c = spot2_podcast(2002);
        let (b_fp, c_fp) = (analyse(&b.wav), analyse(&c.wav));
        Fixtures {
            a,
            a_fp,
            b,
            b_fp,
            c,
            c_fp,
        }
    })
}

fn analyse(wav: &[u8]) -> Fingerprinted {
    fingerprint_wav(wav).expect("fixture decodes")
}

fn ms(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}

#[test]
fn item_count_formula() {
    assert_eq!(item_count(30_030), 0);
    assert_eq!(item_count(30_031), 1);
    assert_eq!(item_count(992_250), 705);
    assert_eq!(items_for_ms(5000), 20);
    assert_eq!(items_for_ms(10000), 60);
}

#[test]
fn fingerprint_stream_wav_length() {
    let fp = &fixtures().a_fp[0];
    let samples = (150.0_f64 * 11_025.0).round() as u64;
    assert!(
        fp.fingerprint.len().abs_diff(item_count(samples)) <= 2,
        "items {}",
        fp.fingerprint.len()
    );
    assert!(
        (fp.duration_ms - 150_000).abs() <= 50,
        "duration {}",
        fp.duration_ms
    );
    assert!(
        fp.energy.len().abs_diff((samples / 1365) as usize) <= 1,
        "energy {}",
        fp.energy.len()
    );
    assert_eq!(fp.decode_errors, 0);
}

#[test]
fn pipeline_handles_rate_change() {
    let mut pipeline = Pipeline::new();
    let low = programme(7, 60.0); // 8 kHz
    let high = programme(8, 120.0); // 120 s of 8 kHz samples played as 60 s at 16 kHz
    let to_f32 = |s: &[i16]| {
        s.iter()
            .map(|&v| f32::from(v) / 32_768.0)
            .collect::<Vec<_>>()
    };
    for chunk in to_f32(&low).chunks(1152) {
        pipeline.push(chunk, 8_000, 1);
    }
    for chunk in to_f32(&high).chunks(1152) {
        pipeline.push(chunk, 16_000, 1);
    }
    let result = pipeline.finish();
    assert!(
        (result.duration_ms - 120_000).abs() <= 50,
        "duration {}",
        result.duration_ms
    );
    let expected = item_count(120 * 11_025);
    assert!(
        result.fingerprint.len().abs_diff(expected) <= 2,
        "items {} vs {expected}",
        result.fingerprint.len()
    );
}

/// The mapped extent of one side of a run, in ms.
fn mapped(start: usize, end: usize, fp: &Fingerprinted) -> (i64, i64) {
    let items = fp.fingerprint.len();
    (run_start_ms(start), run_end_ms(end, items, fp.duration_ms))
}

/// A clip both episodes contain: (name, melody in a, melody in b).
type SharedClip = (&'static str, (f64, f64), (f64, f64));

/// Clips both episodes contain.
fn shared_clips(a: &FixtureEpisode, b: &FixtureEpisode) -> Vec<SharedClip> {
    let mut clips = vec![("intro", a.intro, b.intro), ("outro", a.outro, b.outro)];
    if let (Some(x), Some(y)) = (a.ad, b.ad) {
        clips.push(("ad", x, y));
    }
    clips
}

/// Signed distances (positive = inside the melody) of a mapped extent's edges, or `None` for an
/// edge on the file boundary next to a clip that only silence separates from that boundary (the
/// intro opens the file, the outro closes it), which `run_start_ms(0)` / `run_end_ms(items)` map to
/// the boundary by design.
fn edge_deviations(
    name: &str,
    extent: (i64, i64),
    clip: (f64, f64),
    duration_ms: i64,
) -> (Option<i64>, Option<i64>) {
    let start = if extent.0 == 0 && name == "intro" {
        None
    } else {
        Some(extent.0 - ms(clip.0))
    };
    let end = if extent.1 == duration_ms && name == "outro" {
        None
    } else {
        Some(ms(clip.1) - extent.1)
    };
    (start, end)
}

fn covering_run(runs: &[Run], fp: &Fingerprinted, clip: (f64, f64)) -> Option<Run> {
    let (clip_start, clip_end) = (ms(clip.0), ms(clip.1));
    runs.iter().copied().find(|run| {
        let (start, end) = mapped(run.a_start, run.a_end, fp);
        (end.min(clip_end) - start.max(clip_start)) * 2 > clip_end - clip_start
    })
}

#[test]
fn match_pair_finds_shared_regions() {
    let fx = fixtures();
    let mut deviations = Vec::new();
    for i in 0..fx.a.len() {
        for j in i + 1..fx.a.len() {
            let (a, b) = (&fx.a_fp[i], &fx.a_fp[j]);
            let runs = match_pair(&a.fingerprint, &a.energy, &b.fingerprint, &b.energy, &P);
            for (name, clip_a, clip_b) in shared_clips(&fx.a[i], &fx.a[j]) {
                let run = covering_run(&runs, a, clip_a).unwrap_or_else(|| {
                    panic!(
                        "ep{} vs ep{}: no run covers the {name}: {runs:?}",
                        i + 1,
                        j + 1
                    )
                });
                let sides = [
                    (
                        i,
                        edge_deviations(
                            name,
                            mapped(run.a_start, run.a_end, a),
                            clip_a,
                            a.duration_ms,
                        ),
                    ),
                    (
                        j,
                        edge_deviations(
                            name,
                            mapped(run.b_start, run.b_end, b),
                            clip_b,
                            b.duration_ms,
                        ),
                    ),
                ];
                for (episode, (start, end)) in sides {
                    println!(
                        "ep{}+ep{} {name} side ep{}: start {start:?} ms, end {end:?} ms",
                        i + 1,
                        j + 1,
                        episode + 1
                    );
                    deviations.extend(start.into_iter().chain(end));
                }
            }
        }
    }
    let (worst_outside, latest_inside) = (deviations.iter().min(), deviations.iter().max());
    println!(
        "edge deviation (positive = inside): min {worst_outside:?} ms, max {latest_inside:?} ms"
    );
    for d in &deviations {
        assert!(*d >= -100, "an edge lies {} ms outside its clip", -d);
        assert!(*d <= 1_000, "an edge lies {d} ms inside its clip");
    }
}

#[test]
fn match_pair_rejects_duplicate_episode() {
    let fp = &fixtures().a_fp[0];
    let runs = match_pair(&fp.fingerprint, &fp.energy, &fp.fingerprint, &fp.energy, &P);
    assert!(runs.is_empty(), "{runs:?}");
}

#[test]
fn match_pair_ignores_tone_bed() {
    let tone = steady_tone(440.0, 30.0);
    let episode = |seed: u64| {
        let mut samples = programme(seed, 120.0);
        let at = 45 * 8_000;
        samples[at..at + tone.len()].copy_from_slice(&tone);
        analyse(&wav_bytes(&samples, 8_000))
    };
    let (x, y) = (episode(501), episode(502));
    let runs = match_pair(&x.fingerprint, &x.energy, &y.fingerprint, &y.energy, &P);
    assert!(runs.is_empty(), "{runs:?}");
}

// ---- derive_segments rules, on hand-built evidence ----

const ITEMS: usize = 1200;
/// `round(((ITEMS − 1)·1365 + 30031) / 11.025)`.
const DURATION_MS: i64 = 151_171;
const LOUD: u8 = 80;

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// Evidence over `[start, end)` from `episodes` other episodes (same podcast) or, when `cross`,
/// from one episode in each of `episodes` other podcasts.
fn evidence(start: usize, end: usize, episodes: u128, cross: bool) -> Vec<Evidence> {
    (1..=episodes)
        .map(|n| Evidence {
            start,
            end,
            other_episode: uuid(if cross { 1000 + n } else { n }),
            other_podcast: uuid(if cross { 2000 + n } else { 3000 }),
            cross,
            other_start: start,
            other_duration_ms: DURATION_MS,
        })
        .collect()
}

fn loud_energy(items: usize) -> Vec<u8> {
    vec![LOUD; ((items as u64 - 1) * 1365 + 30_031) as usize / 1365]
}

fn derive(
    items: usize,
    duration_ms: i64,
    energy: &[u8],
    evidence: &[Evidence],
    episodes: usize,
) -> Vec<DerivedSegment> {
    let input = EpisodeInput {
        item_count: items,
        duration_ms,
        energy,
        evidence,
        podcast_episode_count: episodes,
    };
    derive_segments(&input, &P)
}

fn derive_one(evidence: &[Evidence]) -> Vec<DerivedSegment> {
    derive(ITEMS, DURATION_MS, &loud_energy(ITEMS), evidence, 4)
}

/// Edges with no silent hop nearby: the window-extent edges moved inward by 500 ms.
fn plain_edges(s: usize, e: usize) -> (i64, i64) {
    (
        run_start_ms(s) + P.inward_ms,
        run_end_ms(e, ITEMS, DURATION_MS) - P.inward_ms,
    )
}

fn assert_single(segments: &[DerivedSegment], kind: Kind, edges: (i64, i64), confidence: f32) {
    assert_eq!(segments.len(), 1, "{segments:?}");
    let segment = &segments[0];
    assert_eq!(segment.kind, kind, "{segment:?}");
    assert_eq!((segment.start_ms, segment.end_ms), edges, "{segment:?}");
    assert!(
        (segment.confidence - confidence).abs() < 1e-6,
        "{segment:?}"
    );
}

fn check_gate() {
    let ev = evidence(0, 100, 3, false);
    assert!(derive(ITEMS, DURATION_MS, &loud_energy(ITEMS), &ev, 2).is_empty());
}

fn check_jingles() {
    // Intro: opens the file, so the start stays at 0 (no snap, no inward move).
    let intro = derive_one(&evidence(0, 100, 3, false));
    assert_single(&intro, Kind::Intro, (0, plain_edges(0, 100).1), 0.875);
    // Outro: closes the file, so the end stays at the duration.
    let outro = derive_one(&evidence(1100, ITEMS, 3, false));
    assert_single(
        &outro,
        Kind::Outro,
        (plain_edges(1100, ITEMS).0, DURATION_MS),
        0.875,
    );
}

fn check_ads_and_unknown() {
    // Same-podcast ad: share 2/3 is a jingle share, but the region is outside both zones.
    let ad = derive_one(&evidence(400, 600, 2, false));
    assert_single(&ad, Kind::Ad, plain_edges(400, 600), 0.75);
    // Cross ad: 10 s <= length < 15 s, two other podcasts.
    let (s, e) = (700, 800);
    let len = run_end_ms(e, ITEMS, DURATION_MS) - run_start_ms(s);
    assert!(
        (P.cross_ad_min_ms..P.ad_min_ms).contains(&len),
        "cross region length {len}"
    );
    let cross = derive_one(&evidence(s, e, 2, true));
    assert_single(&cross, Kind::Ad, plain_edges(s, e), 0.75);
    // One other podcast is enough (`cross_podcasts_min` = 1), at a lower confidence.
    let single = derive_one(&evidence(s, e, 1, true));
    assert_single(&single, Kind::Ad, plain_edges(s, e), 0.5);
    // The same region seen in the same podcast is too short for an ad: unknown.
    let unknown = derive_one(&evidence(s, e, 2, false));
    assert_single(&unknown, Kind::Unknown, plain_edges(s, e), 0.75);
}

fn check_confidence() {
    let many = derive_one(&evidence(400, 600, 10, false));
    assert!((many[0].confidence - 0.99).abs() < 1e-6, "{many:?}");
    let mut mixed = evidence(400, 600, 2, false);
    mixed.extend(evidence(400, 600, 2, true));
    let mixed = derive_one(&mixed);
    assert!((mixed[0].confidence - 0.9375).abs() < 1e-6, "{mixed:?}");
}

fn check_bounds() {
    for len in [20, 30, 40, 50, 60, 80] {
        let (start, end) = plain_edges(500, 500 + len);
        let expect_kept = (P.min_segment_ms..=P.max_segment_ms).contains(&(end - start));
        let segments = derive_one(&evidence(500, 500 + len, 2, false));
        assert_eq!(
            !segments.is_empty(),
            expect_kept,
            "{len} items: {segments:?}"
        );
    }
    // Over 180 s: dropped, on an episode long enough for the cap not to interfere.
    let items = 6000;
    let duration = (((items as u64 - 1) * 1365 + 30_031) as f64 / 11.025).round() as i64;
    let (s, e) = (1000, 2600);
    assert!(run_end_ms(e, items, duration) - run_start_ms(s) - 1000 > P.max_segment_ms);
    assert!(
        derive(
            items,
            duration,
            &loud_energy(items),
            &evidence(s, e, 2, false),
            4
        )
        .is_empty()
    );
}

fn check_cap() {
    // About 34 + 34 + 40 s in a 151 s episode: over the 90 s cap floor (the 30% share is 45 s).
    let mut ev = evidence(100, 400, 3, false); // confidence 0.875
    ev.extend(evidence(450, 750, 2, false)); // 0.75
    ev.extend(evidence(800, 1150, 2, false)); // 0.75, longer: removed first
    let segments = derive_one(&ev);
    let starts: Vec<i64> = segments.iter().map(|s| s.start_ms).collect();
    assert_eq!(
        starts,
        vec![plain_edges(100, 400).0, plain_edges(450, 750).0],
        "{segments:?}"
    );
}

fn check_snapping() {
    let (s, e) = (400, 600);
    let (start_edge, end_edge) = (run_start_ms(s), run_end_ms(e, ITEMS, DURATION_MS));
    let mut energy = loud_energy(ITEMS);
    let hop_near = |ms: i64| (ms as f64 * 11.025 / 1365.0) as usize;
    // Two silent hops before the start edge (the nearer wins) and one after the end edge.
    let (near, far) = (hop_near(start_edge) - 3, hop_near(start_edge) - 8);
    let after_end = hop_near(end_edge) + 4;
    for j in [near, far, after_end] {
        energy[j] = 10;
    }
    assert!(
        (start_edge - hop_ms(near)).abs() <= P.snap_ms
            && (hop_ms(after_end) - end_edge).abs() <= P.snap_ms
    );
    let segments = derive(ITEMS, DURATION_MS, &energy, &evidence(s, e, 2, false), 4);
    assert_single(
        &segments,
        Kind::Ad,
        (hop_ms(near) + 500, hop_ms(after_end) - 500),
        0.75,
    );
}

#[test]
fn derive_segments_rules() {
    check_gate();
    check_jingles();
    check_ads_and_unknown();
    check_confidence();
    check_bounds();
    check_cap();
    check_snapping();
    // Snap ties (earlier hop for a start, later for an end) are covered at unit level in
    // `segments::tests::snap_prefers_nearest_then_tie_rule`: exact ties cannot be produced through
    // `run_start_ms` here because every edge sits at a fixed sub-hop phase.
}

// ---- postings and cross candidates ----

fn eligible_items(fp: &Fingerprinted) -> usize {
    let silent = |k: usize| {
        fp.energy
            .get(item_center_hop(k))
            .is_none_or(|&e| e <= P.silence_energy)
    };
    (0..fp.fingerprint.len())
        .filter(|&i| !silent(i) && (i == 0 || key(fp.fingerprint[i]) != key(fp.fingerprint[i - 1])))
        .count()
}

#[test]
fn postings_sampling_ratio() {
    let fp = &fixtures().a_fp[0];
    let postings = sample_postings(&fp.fingerprint, &fp.energy, &P).len();
    let eligible = eligible_items(fp);
    let r = 2f64.powi(-(32 - P.sample_mask_shift as i32));
    let ratio = postings as f64 / eligible as f64;
    println!("postings {postings} / eligible {eligible} = {ratio:.3} (r = {r})");
    assert!(ratio >= 0.6 * r && ratio <= 1.4 * r, "ratio {ratio}");
}

/// Hits of `count` keys starting at `first_key`, all at `offset`, for one fingerprint.
fn hits_at(
    fp: i64,
    podcast: Uuid,
    first_key: u32,
    count: u32,
    offset: u32,
) -> Vec<(u32, i64, u32, Uuid)> {
    (first_key..first_key + count)
        .map(|k| (k, fp, k + offset, podcast))
        .collect()
}

#[test]
fn cross_candidates_round_robin() {
    let own: Vec<(u32, u32)> = (0..400).map(|k| (k, k)).collect();
    let (p1, p2, p3) = (uuid(1), uuid(2), uuid(3));
    let mut hits = hits_at(1, p1, 0, 30, 50);
    hits.extend(hits_at(1, p1, 30, 20, 500));
    hits.extend(hits_at(1, p1, 50, 10, 900)); // third offset of fp 1: over the per-fp limit
    hits.extend(hits_at(2, p1, 60, 15, 20));
    hits.extend(hits_at(3, p2, 80, 8, 100));
    hits.extend(hits_at(4, p2, 90, 6, 300));
    for fp in 5..11 {
        hits.extend(hits_at(
            fp,
            p3,
            100 + 10 * fp as u32,
            5,
            1000 + 50 * fp as u32,
        ));
    }
    let candidates = cross_candidates(&own, &hits, &P);
    println!("{candidates:?}");
    assert!(candidates.len() <= P.cross_candidates);
    assert_eq!(candidates.len(), P.cross_candidates);
    // Round 1: each podcast's best, strongest podcast first.
    assert_eq!(&candidates[..3], &[(1, 50), (3, 100), (5, 1250)]);
    let mut per_fp: HashMap<i64, usize> = HashMap::new();
    for (fp, _) in &candidates {
        *per_fp.entry(*fp).or_default() += 1;
    }
    assert!(per_fp.values().all(|&n| n <= 2), "{per_fp:?}");
    assert!(!candidates.contains(&(1, 900)));
}

#[test]
fn cross_candidates_finds_spot2() {
    let fx = fixtures();
    let episodes = [
        ("a/ep4", &fx.a_fp[3], uuid(10), fx.a[3].spot2),
        ("b", &fx.b_fp, uuid(20), fx.b.spot2),
        ("c", &fx.c_fp, uuid(30), fx.c.spot2),
    ];
    let other_fp_id = 7;
    for (own_name, own_fp, _, own_spot) in &episodes {
        for (other_name, other_fp, other_podcast, other_spot) in &episodes {
            if own_name == other_name {
                continue;
            }
            let own = sample_postings(&own_fp.fingerprint, &own_fp.energy, &P);
            let own_keys: HashMap<u32, Vec<u32>> =
                own.iter().fold(HashMap::new(), |mut m, &(k, i)| {
                    m.entry(k).or_default().push(i);
                    m
                });
            let hits: Vec<_> = sample_postings(&other_fp.fingerprint, &other_fp.energy, &P)
                .into_iter()
                .filter(|(k, _)| own_keys.contains_key(k))
                .map(|(k, item)| (k, other_fp_id, item, *other_podcast))
                .collect();
            let shift = other_spot.expect("spot2").0 - own_spot.expect("spot2").0;
            let truth = (shift * 11_025.0 / 1365.0).round() as i64;
            let merged = hits
                .iter()
                .flat_map(|(k, _, item, _)| {
                    own_keys[k]
                        .iter()
                        .map(move |&o| i64::from(*item) - i64::from(o))
                })
                .filter(|offset| (offset - truth).abs() <= 1)
                .count();
            let candidates = cross_candidates(&own, &hits, &P);
            println!(
                "{own_name} -> {other_name}: true offset {truth}, merged hits {merged}, candidates {candidates:?}"
            );
            assert!(
                candidates
                    .iter()
                    .any(|&(fp, offset)| fp == other_fp_id && (offset - truth).abs() <= 2),
                "{own_name} -> {other_name}: spot2 alignment not found"
            );
        }
    }
}

// ---- end to end ----

fn catalog() -> Vec<CatalogEpisode> {
    let fx = fixtures();
    let mut catalog: Vec<CatalogEpisode> = fx
        .a_fp
        .iter()
        .enumerate()
        .map(|(i, fp)| CatalogEpisode {
            podcast: uuid(10),
            episode: uuid(100 + i as u128),
            analysis: fp.clone(),
        })
        .collect();
    catalog.push(CatalogEpisode {
        podcast: uuid(20),
        episode: uuid(200),
        analysis: fx.b_fp.clone(),
    });
    catalog.push(CatalogEpisode {
        podcast: uuid(30),
        episode: uuid(300),
        analysis: fx.c_fp.clone(),
    });
    catalog
}

fn assert_found(segments: &[DerivedSegment], kind: Kind, clip: (f64, f64), label: &str) {
    let tolerance = 1_500;
    let found = segments.iter().any(|s| {
        s.kind == kind
            && (s.start_ms - ms(clip.0)).abs() <= tolerance
            && (s.end_ms - ms(clip.1)).abs() <= tolerance
    });
    assert!(
        found,
        "{label}: no {kind:?} within 1.5 s of {clip:?}: {segments:?}"
    );
}

#[test]
fn end_to_end_podcast_a() {
    let fx = fixtures();
    let segments = derive_catalog(&catalog(), &P);
    for (i, s) in segments.iter().enumerate() {
        println!("episode {i}: {s:?}");
    }
    let ep4 = &fx.a[3];
    assert_found(&segments[3], Kind::Intro, ep4.intro, "ep4");
    assert_found(&segments[3], Kind::Outro, ep4.outro, "ep4");
    assert_found(&segments[3], Kind::Ad, ep4.spot2.expect("spot2"), "ep4");
    let ep1 = &fx.a[0];
    assert_found(&segments[0], Kind::Intro, ep1.intro, "ep1");
    assert_found(&segments[0], Kind::Outro, ep1.outro, "ep1");
    assert_found(&segments[0], Kind::Ad, ep1.ad.expect("ad"), "ep1");
}

#[test]
fn blob_roundtrip() {
    let values = vec![0, 1, 0xDEAD_BEEF, u32::MAX];
    let bytes = encode_fingerprint(&values);
    assert_eq!(bytes.len(), 16);
    assert_eq!(&bytes[8..12], &[0xEF, 0xBE, 0xAD, 0xDE]);
    assert_eq!(decode_fingerprint(&bytes), Some(values));
    assert_eq!(decode_fingerprint(&bytes[..15]), None);
}
