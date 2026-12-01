//! Precision and recall on a labelled corpus of real episodes (FR-35). Ignored by default, and a
//! no-op unless `RPODDER_CORPUS_DIR` is set:
//!
//! ```text
//! RPODDER_CORPUS_DIR=/path/to/corpus cargo test -p rpodder-audio --features testkit \
//!     --test corpus -- --ignored --nocapture
//! ```
//!
//! `$RPODDER_CORPUS_DIR/labels.json` lists the audio files (paths relative to the directory) and
//! their hand-labelled segments:
//!
//! ```json
//! {"podcasts":[{"id":"…","episodes":[{"file":"…","segments":[{"start_s":0.0,"end_s":0.0,"kind":"intro|outro|ad"}]}]}]}
//! ```
//!
//! Every episode runs through the in-memory pipeline (`testkit::derive_catalog`): all episodes of
//! a podcast are matched with each other, and every podcast serves as cross-podcast evidence for
//! the others. Per kind, precision is the share of predicted time that a label of the same kind
//! covers, and recall the share of labelled time that a prediction of the same kind covers.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use rpodder_audio::testkit::{CatalogEpisode, derive_catalog};
use rpodder_audio::{AlgoParams, DecodeLimits, DerivedSegment, fingerprint_stream};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
struct Labels {
    podcasts: Vec<LabelledPodcast>,
}

#[derive(Deserialize)]
struct LabelledPodcast {
    id: String,
    episodes: Vec<LabelledEpisode>,
}

#[derive(Deserialize)]
struct LabelledEpisode {
    file: String,
    segments: Vec<LabelledSegment>,
}

#[derive(Deserialize)]
struct LabelledSegment {
    start_s: f64,
    end_s: f64,
    kind: String,
}

/// The labelled segments of one episode: (start ms, end ms, kind).
type Labelled = Vec<(i64, i64, String)>;

/// Labelled time, predicted time and their same-kind overlap, in ms.
#[derive(Default)]
struct Tally {
    labelled: i64,
    predicted: i64,
    overlap: i64,
}

fn interval_overlap(a: (i64, i64), b: (i64, i64)) -> i64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0)
}

/// Fingerprints every labelled file; files that fail are reported and skipped.
fn load_catalog(dir: &Path, labels: &Labels) -> (Vec<CatalogEpisode>, Vec<Labelled>) {
    let limits = DecodeLimits {
        max_seconds: 21_600,
    };
    let mut catalog = Vec::new();
    let mut truth = Vec::new();
    for (p, podcast) in labels.podcasts.iter().enumerate() {
        for (e, episode) in podcast.episodes.iter().enumerate() {
            let path = dir.join(&episode.file);
            let ext = path.extension().and_then(|x| x.to_str()).map(str::to_owned);
            let result = File::open(&path)
                .map_err(rpodder_audio::AnalyzeError::from)
                .and_then(|f| {
                    fingerprint_stream(f, None, ext.as_deref(), &limits, &AtomicBool::new(false))
                });
            let analysis = match result {
                Ok(analysis) => analysis,
                Err(error) => {
                    println!("skip {} ({}): {error}", episode.file, podcast.id);
                    continue;
                }
            };
            let podcast_id = Uuid::from_u128(p as u128 + 1);
            let episode_id = Uuid::from_u128(((p as u128 + 1) << 32) | e as u128);
            catalog.push(CatalogEpisode {
                podcast: podcast_id,
                episode: episode_id,
                analysis,
            });
            let segments = episode.segments.iter();
            truth.push(
                segments
                    .map(|s| {
                        (
                            (s.start_s * 1000.0) as i64,
                            (s.end_s * 1000.0) as i64,
                            s.kind.clone(),
                        )
                    })
                    .collect(),
            );
        }
    }
    (catalog, truth)
}

fn tally(predicted: &[Vec<DerivedSegment>], truth: &[Labelled]) -> BTreeMap<String, Tally> {
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    for (segments, labels) in predicted.iter().zip(truth) {
        for (start, end, kind) in labels {
            tallies.entry(kind.clone()).or_default().labelled += end - start;
        }
        for segment in segments {
            let kind = segment.kind.as_str().to_owned();
            let span = (segment.start_ms, segment.end_ms);
            let overlap: i64 = labels
                .iter()
                .filter(|(_, _, k)| *k == kind)
                .map(|&(s, e, _)| interval_overlap(span, (s, e)))
                .sum();
            let entry = tallies.entry(kind).or_default();
            entry.predicted += span.1 - span.0;
            entry.overlap += overlap;
        }
    }
    tallies
}

#[test]
#[ignore = "needs a labelled corpus in RPODDER_CORPUS_DIR"]
fn corpus_precision_recall() {
    let Ok(dir) = std::env::var("RPODDER_CORPUS_DIR") else {
        println!("RPODDER_CORPUS_DIR is not set: nothing to do");
        return;
    };
    let dir = Path::new(&dir);
    let text = std::fs::read_to_string(dir.join("labels.json")).expect("labels.json is readable");
    let labels: Labels = serde_json::from_str(&text).expect("labels.json matches the schema");
    let (catalog, truth) = load_catalog(dir, &labels);
    let predicted = derive_catalog(&catalog, &AlgoParams::V1);
    println!("{} episodes analysed", catalog.len());
    for (kind, t) in tally(&predicted, &truth) {
        let ratio = |num: i64, den: i64| {
            if den > 0 {
                num as f64 / den as f64
            } else {
                f64::NAN
            }
        };
        println!(
            "{kind:8} precision {:.3} recall {:.3} (labelled {} s, predicted {} s)",
            ratio(t.overlap, t.predicted),
            ratio(t.overlap, t.labelled),
            t.labelled / 1000,
            t.predicted / 1000
        );
    }
}
