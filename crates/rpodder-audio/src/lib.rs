//! Audio analysis for rpodder: decode an enclosure as a stream, fingerprint it with Chromaprint,
//! match fingerprints within and across podcasts, and derive recurring segments (intro, outro, ad).
//!
//! Every public item is also re-exported at the crate root.

pub mod blob;
pub mod copies;
pub mod decode;
pub mod matching;
pub mod segments;
pub mod signal;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod time;

pub use blob::{decode_fingerprint, encode_fingerprint};
pub use decode::{AnalyzeError, DecodeLimits, Fingerprinted, fingerprint_stream};
pub use matching::{
    AlgoParams, Run, cross_candidates, key, match_pair, sample_postings, verify_at_offset,
};
pub use segments::{
    DerivedSegment, EpisodeInput, Evidence, Kind, PREROLL_CONFIDENCE, add_preroll, derive_segments,
};
pub use signal::Pipeline;
pub use time::{
    ALGO_VERSION, EDGE_PAD, HOP, ITEM_WINDOW, SAMPLE_RATE, hop_ms, item_center_hop, item_count,
    items_for_ms, run_end_ms, run_start_ms,
};
