# Design: recurring-segment detection, phase 1 ("see the segments")

Status: design, revision 4 (final: the 3-revision cap was reached; the user's standing instruction for this run was to continue without stopping, so the last critic findings below were fixed without another round). Revision 1 went through the comprehension, critic and readiness goldfish; revision 2 through critic and readiness. The map of their findings to fixes is at the end. This implements Phase 1 of [the PRD](../prds/skip-jingles-ads-chromaprint-2026-11-30.md): §Scope "In, Phase 1"; FR-1 to FR-19, FR-28 (drawing only), FR-30, FR-31, FR-33 to FR-37. The PRD states the intent; this document is the source of truth for the implementation, and its deviations are deliberate.

## Why

Listeners hear the same intro and outro jingles, and the same baked-in sponsor reads, in episode after episode. The PRD (§Problem statement) asks rpodder to find that recurring audio once per instance with Chromaprint fingerprints and to expose the resulting time segments. Phase 1 builds the whole server side and draws the segments on the web player's seek bar. **It skips nothing**, so the detector can be judged on real podcasts before it changes playback. Skipping is Phase 2.

## Scope

**In**

- **Analysis pipeline:**
  - a new `rpodder-audio` crate: decode, downmix and resample, Chromaprint, energy track, matcher, segment derivation, and a synthetic-audio `testkit`;
  - a persistent job queue with renewable leases;
  - a scheduler and N workers on low-priority OS threads;
  - brakes: backfill with top-up, a daily byte cap, a rate limit, a start delay.
- **Storage:** migration `006_audio_analysis` for PG and SQLite. New repo traits `AnalysisRepo` and `SegmentRepo`, plus `EpisodeRepo::find_by_url` and `SubscriptionRepo::is_subscribed`, all for both backends.
- **API:**
  - `GET /api/2/me/segments`;
  - `has_segments` in `GET /api/2/data/podcast/episodes.json`;
  - segments mirrored into `GET /api/2/chapters/{username}.json`;
  - admin `GET /api/admin/analysis`, `POST /api/admin/analysis/reanalyse` and `POST /api/admin/analysis/purge`;
  - CLI `rpodder analysis status|reanalyse|purge`.
- **Shared fetch work:**
  - a dedicated `MediaFetcher` in `rpodder-feed`, which the PWA relay can reuse;
  - the feed User-Agent fix (PRD FR-37 = PWA FR-58);
  - request logs record the path, not the query (privacy).
- **Observability:** Prometheus metrics; logs carry ids only.
- **Web:**
  - segment markers on the mini-player bar and on both seek sliders;
  - a status indicator and live polling while analysis runs;
  - markers hidden when the playing copy's duration differs from the analysed one;
  - an "Audio analysis" card in `/admin`.
- **Config and docs:**
  - eight `RPODDER_*` options and the Cargo feature `audio-analysis` (on by default);
  - `PRODUCT.md`, `docs/specs/web-player.md`, `docs/bot.md`;
  - the configuration docs, the user and admin guides (plus `mkdocs.yml`), the API reference, the architecture doc, and the CLAUDE.md config table.
- **Tests:**
  - unit tests on synthetic audio and on small committed MP3 and AAC fixtures;
  - `MediaFetcher` SSRF tests;
  - repo tests on SQLite, also run against PostgreSQL when `RPODDER_TEST_PG_URL` is set;
  - router tests, including deterministic worker runs (end-to-end, transient, prune, failures, cap) against loopback HTTP servers;
  - a `node --test` suite;
  - Docker E2E `12_segments.sh` with new mock-rss feeds (cross-podcast, reanalyse, purge, on SQLite and PG);
  - an ignored corpus harness (FR-35) with no corpus.

**Out** (Phases 2 and 3, or follow-ups):

- Skipping, toggles, toast, Undo, reports, per-podcast overrides.
- Re-alignment to the listener's DAI copy.
- HE-AAC and Opus.
- A Range-backed source for M4A with a trailing `moov`.
- A separate `analyze-worker` process.
- The OPAWG pull request.
- Recomputing other podcasts' cross segments after an admin purge (X14).

### Deviations from the PRD, decided here

| # | PRD | This design | Why |
|---|---|---|---|
| X1 | Fetch the raw enclosure URL from a new column (Interactions with the PWA PRD) | Fetch the episode's stored primary URL (`episode_urls`, order 0) | The web player plays exactly that URL: `episodes.json` returns it (`routes/directory.rs:365-397`) and `player.svelte.ts:505-512` sets it as `src`. Same bytes, so the duration guard is meaningful. The raw `enclosure_url` column stays with the PWA relay, which renumbers its migration to 007. |
| X2 | Compressed fingerprints, about 130 KB/h | Raw little-endian `u32`, about 365 KB/h on SQLite (116 fingerprint + 29 energy + about 220 postings at 1-in-4 sampling); on PG the postings cost about 700 KB/h with row overhead | rusty-chromaprint exports a compressor but no decompressor. Compression can come later under a new `algo_version`. |
| X3 | Vendor and harden rusty-chromaprint | Pinned dependency `rusty-chromaprint = "=0.3.0"` | Its `todo!()` and `expect()` calls sit only in the internal resampler and `AudioConsumer::reset` (`audio_processor.rs:81,96,104,176`). The resampler is built only when the input rate ≠ 11,025 Hz (`audio_processor.rs:136`). We always call `start(11025, 1)`, feed 11,025 Hz mono, never call `reset`, and run everything inside `catch_unwind`. |
| X4 | A Range request reaches a trailing `moov` | An M4A with a trailing `moov` ends `unsupported` (`unsupported_format`) | AAC is 4.4% of feeds, and only some of those put `moov` last. Follow-up. |
| X5 | Packet timestamps drive the timeline | The timeline counts output samples at 11,025 Hz; a corrupt packet becomes silence of its duration | Deterministic, and it covers the gap case. |
| X6 | `…_DAILY_BYTES`, `…_MAX_RATE`, `…_MAX_EPISODE_BYTES` | `…_DAILY_MB`, `…_MAX_RATE_KB`, `…_MAX_EPISODE_MB` | Readable units. |
| X7 | Reason codes `he_aac`, `opus`, `moov_unreachable` | The generic codes in "Failure modes" | symphonia reports "unsupported codec/format", not the profile. |
| X8 | A cross-podcast ad "recurs in ≥ 2 podcasts" | It must match in **≥ 2 other** podcasts (≥ 3 in total) | The user chose the conservative guardrails. With 2 in total, a network bumper shared by two shows of one publisher would count as an ad. The threshold is the constant `cross_podcasts_min`. **Flagged in the final report for the user to confirm.** |
| X9 | The duration guard (FR-26) is P2 | P1 already hides markers when durations differ | Misplaced markers mislead. One pure function. |
| X10 | Segment identity | On recompute, a segment keeps the `id` and `created_at` of an existing one with the same kind and both edges within ±1 s; any other segment gets a new UUID v7 | Stable ids for the chapters `since` filter and for P3 reports. |
| X11 | `rpodder_segment_reports_total` | Moved to P3 | There are no reports in P1. |
| X12 | Priority 2 round-robin; priority 3 by subscribers and plays | Claim order is `priority ASC, sort_rank DESC, enqueued_at ASC`. Priority 2 (new episodes) uses `sort_rank = 0`, so it is FIFO; the feed updater visits one podcast at a time, which makes it round-robin in practice. Priority 3 uses `sort_rank = subscribers`. | Simpler, same effect for a household. |
| X13 | `/me/segments` statuses | Adds reason `not_subscribed` under `unsupported` | G4 analyses only subscribed podcasts, but the player also plays directory episodes. |
| X14 | Recompute after deletions | Prune and re-analysis recompute the episodes that lost evidence. An admin **purge** does not recompute other podcasts' episodes; their cross-podcast ads stay until those episodes are analysed again. | Purge is rare and deliberate, and recomputing needs the worker, which admin and the CLI don't run. |
| X15 | FR-5: background work starts after the first feed cycle | Background work (priorities 2–4) starts 10 s plus a random 0..=N min after startup. Priority 1 runs at once. | The feed loop already starts its first cycle at +10 s. The random delay spreads upgrades, and N = 0 makes it testable. |
| X16 | Only `audio/*` enclosures | Analysable means: mimetype `audio/*`, **or** no mimetype, `application/octet-stream` or `binary/octet-stream` with a URL path ending in `.mp3 .m4a .mp4a .aac .ogg .oga .opus .flac .wav` | Untyped MP3 enclosures are common, and the 98% coverage target (M3) needs them. |
| X17 | Private feeds analysed like any other | They are analysed, but their fingerprints never serve as cross-podcast evidence for other podcasts: postings of `private` fingerprints are excluded from `lookup_postings` | Otherwise one user's paid subscription would influence what other users' episodes show. |

## Surfaces touched

| Layer | Files |
|---|---|
| Migrations | `migrations/{postgresql,sqlite}/006_audio_analysis.{up,down}.sql`; append `"006_audio_analysis"` to `MIGRATIONS` (`crates/rpodder-db/src/lib.rs:95-101`) |
| Core | `crates/rpodder-core/src/types.rs` (new types, `is_analysable`); `crates/rpodder-core/src/repo.rs` (two traits, plus one method each on `EpisodeRepo` and `SubscriptionRepo`) |
| DB | New `crates/rpodder-db/src/postgres_analysis.rs` and `sqlite_analysis.rs`, declared in `lib.rs`. The private helpers they need become `pub(crate)`: `db_err` (`postgres.rs:22` and its SQLite twin), `uuid_str` (`sqlite.rs:22`), and the row parsers. `EpisodeRepo::find_by_url` goes in `postgres.rs:870` / `sqlite.rs:935`, `SubscriptionRepo::is_subscribed` in `postgres.rs:642` / `sqlite.rs:702`. New `crates/rpodder-db/tests/analysis_repo.rs`. |
| Audio (new crate) | `crates/rpodder-audio/`: `Cargo.toml`; `src/{lib.rs, time.rs, decode.rs, signal.rs, matching.rs, segments.rs, blob.rs, testkit.rs}`; `tests/{synthetic.rs, formats.rs, corpus.rs}`; `tests/fixtures/{tones.mp3, tones_faststart.m4a, tones_moov_end.m4a}`, each under 100 KB and generated once with ffmpeg (command in `tests/fixtures/README.md`). Add it to the workspace members (`Cargo.toml:3-8`) and `[workspace.dependencies]`. |
| Feed | New `crates/rpodder-feed/src/media.rs`. In `fetcher.rs`, `check_target`, `check_url`, `PublicResolver` and `FetchError` become visible crate-wide, and the UA at `:115` changes. Export from `lib.rs`. Workspace `repository` at `Cargo.toml:13`. |
| Server | `crates/rpodder-server/src/analysis/{mod.rs, scheduler.rs, worker.rs, thread.rs, pipeline.rs, limiter.rs}`; `routes/segments.rs`; `routes/analysis_admin.rs`; `routes/chapters.rs` (mirror and echo filter); `routes/directory.rs:275-397` (`has_segments`); `routes/health.rs` (metrics); `routes/mod.rs`; `config.rs`; `feed_updater.rs` (hook in `update_podcast_feed_body` after the `PodcastRepo::update` at `:425-428`); `main.rs` (routes in `api_router` `:283-387` and `:390-431`, `TraceLayer` at `:499`, `Commands::Analysis`, startup in `cmd_serve` after `:147-153`); `Cargo.toml` |
| Tests | `crates/rpodder-server/src/tests/analysis.rs` (plus `mod analysis;`); tests in `media.rs`; `tests/docker/mock-rss.py`; `tests/docker/tests/12_segments.sh`; `docker-compose.yml`; `tests/docker/run-integration.sh` |
| Web | `web/src/lib/api.ts`; new `web/src/lib/segments.ts` and `segments.test.ts`; `web/package.json` (`test`); `web/src/lib/player.svelte.ts`; `web/src/lib/components/MiniPlayer.svelte`; `web/src/routes/admin/+page.svelte`; `web/src/app.css` |
| Docs | `PRODUCT.md:30`; `docs/specs/web-player.md` (note at D1); new `docs/bot.md` (what the bot fetches and how often; publishers opt out by blocking the `rpodder-skipbot` User-Agent, which ends the job `failed http_403` with no retry; contact via https://github.com/thekoma/rpodder/issues); `docs/src/getting-started/configuration.md`; `config/rpodder.example.toml`; `deploy/helm/rpodder/values.yaml`; `docs/src/user-guide/web-ui.md`; new `docs/src/admin-guide/audio-analysis.md` and its `mkdocs.yml` nav entry (Admin Guide, `:79-84`); `docs/API_REFERENCE.md`; `docs/src/api/episodes.md`; `docs/ARCHITECTURE.md`; `CLAUDE.md` |

## Interfaces

### `rpodder-audio`

`Cargo.toml` dependencies:

- `symphonia = { version = "0.6.1", default-features = false, features = ["mp3", "aac", "isomp4", "alac", "flac", "vorbis", "ogg", "wav", "pcm", "id3v1", "id3v2", "ape", "opt-simd"] }`. `id3v2` is needed because the probe skips ID3v2 tags only when `Id3v2Reader` is registered (`lib.rs:298`); without it, artwork larger than 1 MB makes the probe fail.
- `rusty-chromaprint = "=0.3.0"`, `rubato = "0.16"`, `uuid`, `thiserror`.
- Feature `testkit = []`.

#### `time.rs`: items, time, thresholds

Chromaprint item `k` depends on output samples `[k·1365, k·1365 + 30 031)`, about 2.72 s. That window is 20 FFT frames: the 5-tap chroma filter plus the 16-row classifiers (`chroma_filter.rs`, `fingerprint_calculator.rs:47-53`).

A match (≤ 6 bit errors) mostly happens when the whole window lies inside the shared audio, so a run's audio extent is `[s·HOP, (e−1)·HOP + ITEM_WINDOW)`. Partial windows can also match. To stay safe and never extend over content, both edges move inward by a calibrated `EDGE_PAD`.

```rust
pub const SAMPLE_RATE: u32 = 11_025;
pub const HOP: u32 = 1_365;
pub const ITEM_WINDOW: u32 = 30_031;
pub const ALGO_VERSION: i16 = 1;
/// Samples each run edge is pulled inward from the window extent. Calibrated during implementation on the testkit
/// fixture: start at 0; if `match_pair_finds_shared_regions` shows edges outside the shared clip, increase until both
/// edges sit inside it on every fixture pair; write the measured bias in a comment. The value is part of ALGO_VERSION 1.
pub const EDGE_PAD: u32 = /* calibrated */ 0;
pub fn item_count(samples: u64) -> usize;            // 0 if samples < ITEM_WINDOW, else (samples − ITEM_WINDOW) / HOP + 1
pub fn run_start_ms(s: usize) -> i64;                // 0 if s == 0, else round((s·HOP + EDGE_PAD) / 11.025)
/// duration_ms if e >= items, else min(duration_ms, round(((e−1)·HOP + ITEM_WINDOW − EDGE_PAD) / 11.025))
pub fn run_end_ms(e: usize, items: usize, duration_ms: i64) -> i64;
/// The fewest items whose window extent spans `ms` of audio: max(1, ceil((ms·11.025 − ITEM_WINDOW) / HOP) + 1)
pub fn items_for_ms(ms: i64) -> usize;
pub fn hop_ms(j: usize) -> i64;                      // energy hop j covers [j·HOP, (j+1)·HOP); round((j·HOP + HOP/2) / 11.025)
pub fn item_center_hop(k: usize) -> usize;           // k + 11 (≈ (ITEM_WINDOW/2) / HOP)
```

#### `decode.rs`

```rust
pub struct DecodeLimits { pub max_seconds: u64 }          // 6 h in production
pub struct Fingerprinted {
    pub fingerprint: Vec<u32>,   // Configuration::default() (preset_test2)
    pub energy: Vec<u8>,         // per hop: RMS dBFS + 96 clamped 0..=96; len = samples / HOP
    pub duration_ms: i64,        // round(samples / 11.025)
    pub decode_errors: u32,
}
#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    #[error("unsupported format")] UnsupportedFormat,
    #[error("unsupported codec")] UnsupportedCodec,
    #[error("too long")] TooLong,
    #[error("empty audio")] Empty,                  // item_count < items_for_ms(5000), i.e. 20 items, < 5 s of window extent (≈ 5.1 s of audio)
    #[error("cancelled")] Cancelled,
    #[error("io: {0}")] Io(#[from] std::io::Error),
    #[error("decode: {0}")] Decode(String),
}
pub fn fingerprint_stream<R: std::io::Read + Send + Sync + 'static>(
    reader: R, mime: Option<&str>, ext: Option<&str>,
    limits: &DecodeLimits, cancel: &std::sync::atomic::AtomicBool,
) -> Result<Fingerprinted, AnalyzeError>;
```

The decode loop:

1. Wrap the reader: `MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default())`.
2. Probe with `get_probe().probe(&hint, mss, FormatOptions::default(), meta)`, where `meta` is `MetadataOptions::default()` with the smallest visual limit the 0.6 API offers, or the default if it offers none.
   - A probe error is `UnsupportedFormat`.
3. Pick the track and build the decoder.
   - `default_track(TrackType::Audio)` must exist and have `codec_params` and `.audio()`; otherwise `UnsupportedFormat`.
   - A `make_audio_decoder` failure is `UnsupportedCodec`.
4. Read packets with `next_packet()`:

   | Result | Action |
   |---|---|
   | `Ok(None)` | End of stream |
   | `ResetRequired` | Rebuild the decoder, with the same error mapping as step 3 |
   | `IoError` with kind `UnexpectedEof` | End of stream |
   | `IoError`, any other kind | `Io(e)` |
   | `DecodeError` | Count it and continue |
   | `Unsupported` | `UnsupportedFormat` |
   | `LimitError` or any other error | `Decode` |

   Packets of other tracks are skipped.
5. Decode each packet with `decode()`:
   - On `Ok(buf)`, read the rate and channel count from `buf.spec()`. A rate outside 4 000..=192 000 or a channel count outside 1..=8 is `UnsupportedFormat` (this also guards rubato). Otherwise copy the samples interleaved as `f32` (`samples_interleaved`, `copy_to_slice_interleaved`) and call `Pipeline::push`.
   - On `Err(DecodeError)`, push silence for `packet.dur` frames, converted with the track's `time_base` if it has one, otherwise at the last rate seen (11,025 if none yet). Count it as a decode error.
   - Any other error is `Decode`.
   - After each packet, check `cancel` (→ `Cancelled`) and whether `samples > max_seconds · 11 025` (→ `TooLong`).
6. Finish with `Pipeline::finish()`.
   - Too few items is `Empty`.
   - Decode errors on more than 5% of packets is `Decode("too many corrupt packets")`.

#### `signal.rs`

```rust
pub struct Pipeline { /* resampler FftFixedIn<f32> (1 ch) + its input rate (None = pass-through), Fingerprinter, energy accumulator, output sample count */ }
impl Pipeline {
    pub fn new() -> Self;   // Fingerprinter::new(&Configuration::default()); start(11025, 1)
    pub fn push(&mut self, interleaved: &[f32], rate: u32, channels: usize);
    pub fn push_silence_frames(&mut self, frames: u64, rate: u32);
    pub fn finish(self) -> Fingerprinted;
}
```

- **Downmix:** the mean of the channels.
- **Rate change:** flush the current resampler with `process_partial(None)`, truncating its total output to `round(frames_in · 11025 / rate)`. Then build `FftFixedIn::<f32>::new(rate, 11025, 1024, 2, 1)` and drop its first `output_delay()` output samples. The fingerprinter and the sample counter carry on.
- **11,025 Hz input** passes through.
- **Output** is converted to `i16` with saturation and fed to `Fingerprinter::consume`.
- **Energy:** each full 1365-sample hop adds one byte.

#### `blob.rs`

`encode_fingerprint(&[u32]) -> Vec<u8>` writes little-endian. `decode_fingerprint(&[u8]) -> Option<Vec<u32>>` returns `None` when the length is not a multiple of 4.

#### `matching.rs`

```rust
#[derive(Clone, Copy, Debug)] pub struct AlgoParams { /* fields below */ }
impl AlgoParams { pub const V1: AlgoParams = AlgoParams { /* values below */ }; }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run { pub a_start: usize, pub a_end: usize, pub b_start: usize, pub b_end: usize } // half-open item ranges
pub fn key(v: u32) -> u32;   // v >> 4: top 28 bits, as AcoustID masks values
pub fn match_pair(a: &[u32], a_energy: &[u8], b: &[u32], b_energy: &[u8], p: &AlgoParams) -> Vec<Run>;
pub fn sample_postings(fp: &[u32], energy: &[u8], p: &AlgoParams) -> Vec<(u32, u32)>;      // (key, item)
/// hits: (key, other fp_id, other item, other podcast) → (fp_id, offset = other_item − own_item), best first
pub fn cross_candidates(own: &[(u32, u32)], hits: &[(u32, i64, u32, uuid::Uuid)], p: &AlgoParams) -> Vec<(i64, i64)>;
pub fn verify_at_offset(a: &[u32], a_energy: &[u8], b: &[u32], b_energy: &[u8], offset: i64, min_items: usize, p: &AlgoParams) -> Vec<Run>;
```

`AlgoParams::V1`. Durations become items through `items_for_ms` (window extent); gaps and spacing count one hop as 123.8 ms.

| Field | Value | Meaning |
|---|---|---|
| `max_bit_errors` | 6 | Items match when `popcount(a ^ b) ≤ 6` |
| `gap_bridge_items` | 28 (3.5 s) | Largest mismatch gap a run tolerates |
| `min_run_ms` | 5 000 | Shortest same-podcast run (`items_for_ms` = 20 items) |
| `cross_min_run_ms` | 10 000 | Shortest cross-podcast run (60 items) |
| `max_run_ms` | 180 000 | Longer runs are dropped one by one |
| `duplicate_share` | 0.8 | A run covering ≥ 80% of the shorter episode marks the pair as a rerun or re-upload: `match_pair` and `verify_at_offset` return `[]` |
| `min_offset_hits` | 8 | Key hits an offset needs (after merging ±1) before it is scanned |
| `offsets_per_pair` | 8 | Offsets scanned per pair |
| `silence_energy` | 46 (−50 dBFS) | Item `k` is silent when `energy[item_center_hop(k)] ≤ 46`; hops out of range count as silent |
| `min_distinct_share` | 0.3 | A run whose distinct keys on side `a` are under 30% of its items (a tone or repetitive bed) is dropped |
| `sample_mask_shift` | 30 | A posting is kept when `key(v).wrapping_mul(0x9E37_79B1) >> 30 == 0` (1 in 4), the item is not silent, and its key differs from the previous item's. **Calibrated** with `cross_min_hits` by `cross_candidates_finds_spot2` (below) |
| `common_key_cutoff` | 256 | Keys with more than 256 postings from **other, non-private** podcasts are ignored (enforced in SQL) |
| `cross_min_hits` | 4 | Merged hits a cross `(fp, offset)` needs. **Calibrated**: start at 4 with 1-in-4 sampling; if the fixture's 16 s spot2 is not found at every alignment, lower to 3, then sample 1 in 2 (`sample_mask_shift` 31); record the measured hit counts in a comment. Both values are part of ALGO_VERSION 1 |
| `cross_candidates` | 10 | Most `(fp, offset)` pairs verified per episode: at most 2 per fp, picked round-robin across podcasts |
| `offset_slack` | 2 | Offsets tried around each candidate |
| `within_episodes_min` | 2 | Other same-podcast episodes that must cover an item |
| `cross_podcasts_min` | 2 | Other podcasts that must cover an item (X8) |
| `jingle_share` | 0.6 | At or above this share, a region is a jingle |
| `zone_share`, `zone_max_ms` | 0.15, 300 000 | Size of the intro and outro zones |
| `ad_min_ms` | 15 000 | Shortest same-podcast ad |
| `cross_ad_min_ms` | 10 000 | Shortest cross-podcast ad |
| `min_segment_ms`, `max_segment_ms` | 5 000, 180 000 | Segment length bounds |
| `merge_gap_items` | 8 (1 s) | Regions closer than this merge |
| `snap_ms` | 1 500 | Search radius for a silent hop at each edge |
| `inward_ms` | 500 | Inward move after snapping |
| `max_skippable_share` | 0.30 | Cap on the summed segment length per episode |
| `min_podcast_episodes` | 3 | Learning gate |

**`scan_offset(a, b, off, min_items) -> (Vec<Run> kept, Vec<Run> too_long)`** is private, shared by `match_pair` and `verify_at_offset`.

- Over the overlap, position `i` matches when all three hold:
  - `popcount(a[i] ^ b[i+off]) ≤ max_bit_errors`;
  - neither item is silent;
  - `key(a[i]) ≠ key(a[i−1])`.
- Runs bridge mismatch gaps of up to `gap_bridge_items` and start and end on matching positions.
- A run's length is measured as the window extent in ms, `(len−1)·HOP + ITEM_WINDOW` samples.
- Runs shorter than `min_items` are discarded. Runs longer than `max_run_ms` go to `too_long`. Runs whose distinct-key share is below `min_distinct_share` are discarded. Everything else is kept.

**`dedupe(runs)`:** when two runs overlap on side `a` by more than half of the shorter one, keep the longer.

**`match_pair`:**

1. Build a key → positions map over `b`, skipping silent and repeated items.
2. For every non-silent, non-repeated `i` in `a`, add one to `hist[j − i]` for each position `j` of `key(a[i])`.
3. Merge each offset with its ±1 neighbours. Keep the `offsets_per_pair` best offsets with at least `min_offset_hits`; an offset within ±1 of a better one collapses into it.
4. Call `scan_offset` for each kept offset with `items_for_ms(min_run_ms)`, then `dedupe`.
5. If any kept or `too_long` run covers at least `duplicate_share` of `min(a.len(), b.len())`, return `[]`. Otherwise return the kept runs.

**`cross_candidates`:**

1. Group hits by `(fp_id, other_item − own_item)` and merge ±1 neighbours.
2. Keep groups with at least `cross_min_hits`.
3. Pick round-robin by podcast: each podcast's best `(fp, offset)` first, then each podcast's next best, and so on. At most 2 offsets per fp and at most `cross_candidates` in total.

**`verify_at_offset`:** call `scan_offset` for every offset in `offset ± offset_slack` with `min_items`, then `dedupe`, then apply the `duplicate_share` rejection.

#### `segments.rs`

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Kind { Intro, Outro, Ad, Unknown }
#[derive(Clone, Copy, Debug)]
pub struct Evidence { pub start: usize, pub end: usize, pub other_episode: uuid::Uuid, pub other_podcast: uuid::Uuid, pub cross: bool }
pub struct EpisodeInput<'a> { pub item_count: usize, pub duration_ms: i64, pub energy: &'a [u8], pub evidence: &'a [Evidence], pub podcast_episode_count: usize }
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedSegment { pub start_ms: i64, pub end_ms: i64, pub kind: Kind, pub confidence: f32 }
pub fn derive_segments(input: &EpisodeInput, p: &AlgoParams) -> Vec<DerivedSegment>;
```

`derive_segments`:

1. **Learning gate.** If `podcast_episode_count < min_podcast_episodes`, return `[]`.
2. **Coverage.** For each item, `within[i]` counts distinct `other_episode` values among non-cross evidence; `cross[i]` counts distinct `other_podcast` values among cross evidence.
3. **Regions.**
   - An item qualifies when `within ≥ within_episodes_min` or `cross ≥ cross_podcasts_min`.
   - Regions are maximal runs of qualifying items, merged across gaps shorter than `merge_gap_items`.
   - Each region spans `start_ms = run_start_ms(s)` to `end_ms = run_end_ms(e, item_count, duration_ms)`.
4. **Per-region values:**
   - `w` and `c` are the maximum `within` and `cross` over the region;
   - `share = w / max(1, podcast_episode_count − 1)`;
   - `zone = min(0.15·duration_ms, 300 000)`;
   - `len_ms = end_ms − start_ms`.
5. **Kind** (first rule that applies):
   1. `share ≥ 0.6 && start_ms < zone` → Intro
   2. `share ≥ 0.6 && end_ms > duration_ms − zone` → Outro
   3. `c ≥ 2 && len_ms ≥ cross_ad_min_ms` → Ad
   4. `len_ms ≥ ad_min_ms` → Ad
   5. otherwise Unknown
6. **Confidence:** `min(0.99, 1 − 0.5^(w + c))`.
7. **Snap** each edge to the nearest silent hop (energy ≤ 46) within `snap_ms`. Ties go to the earlier hop for a start and the later hop for an end. With no silent hop in range the edge stays.
8. **Inward move:** `start_ms += inward_ms`, unless the original start was 0. `end_ms −= inward_ms`, unless it equals `duration_ms`.
9. **Bounds:** drop segments outside `[min_segment_ms, max_segment_ms]`.
10. **Cap:** while the summed `len_ms` exceeds `0.30·duration_ms`, remove the lowest-confidence segment (on a tie, the longer).
11. Return the rest sorted by `start_ms`.

#### `testkit.rs` (feature `testkit`)

```rust
pub struct FixtureEpisode { pub wav: Vec<u8>, pub duration_s: f64, pub intro: (f64, f64), pub outro: (f64, f64), pub ad: Option<(f64, f64)>, pub spot2: Option<(f64, f64)> }
pub fn podcast_a() -> Vec<FixtureEpisode>;          // 4 episodes, index 0 = ep1 (oldest)
pub fn spot2_podcast(seed: u64) -> FixtureEpisode;   // seeds 2001, 2002
pub fn wav_bytes(samples: &[i16], rate: u32) -> Vec<u8>;
```

- **Format:** 8 kHz mono 16-bit WAV, 150 s.
- **Programme:** xorshift-seeded random tones (200–2000 Hz, a new tone every 250 ms, light noise), one seed per episode.
- **Shared clips:** fixed melodies of 300 ms notes, each with 0.4 s of digital silence before and after:
  - intro, 12 s, seed 1001;
  - outro, 10 s, seed 1002;
  - ad, 20 s, seed 1003;
  - spot2, **16 s**, seed 1004.
- **`podcast_a()`**, episode k = 1..4:
  - leading silence of `0.1 + 0.1·k` s, then the intro;
  - the outro ends at 149.6 s, followed by 0.4 s of silence;
  - the ad starts at 40 s, 52 s and 31 s in episodes 1–3 (none in episode 4);
  - spot2 at 80 s in episode 4.
- **`spot2_podcast`:** spot2 at 30 s (seed 2001) or 50 s (seed 2002), no jingles.
- **Cap check:** ep1 has 42 s and ep4 38 s of shared clips, both within the 45 s cap.

### `rpodder-core` (`types.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]
pub enum JobStatus { Queued, Running, Done, Failed, Unsupported }       // as_str / parse
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]
pub enum SegmentKind { Intro, Outro, Ad, Unknown }                     // as_str / parse
pub const PRIORITY_PLAYING: i16 = 1; pub const PRIORITY_NEW: i16 = 2; pub const PRIORITY_BACKFILL: i16 = 3; pub const PRIORITY_LOW: i16 = 4;
#[derive(Debug, Clone)]
pub struct AnalysisJob { pub episode_id: Uuid, pub podcast_id: Uuid, pub status: JobStatus, pub priority: i16, pub sort_rank: i64,
    pub attempts: i32, pub not_before: DateTime<Utc>, pub lease_until: Option<DateTime<Utc>>, pub reason: Option<String>,
    pub analysed_duration_ms: Option<i64>, pub enqueued_at: DateTime<Utc>, pub updated_at: DateTime<Utc> }
#[derive(Debug, Clone)]
pub struct JobOutcome { pub status: JobStatus, pub reason: Option<String>, pub not_before: Option<DateTime<Utc>>, pub analysed_duration_ms: Option<i64> }
#[derive(Debug, Clone)]
pub struct NewFingerprint { pub episode_id: Uuid, pub podcast_id: Uuid, pub private: bool, pub algo_version: i16, pub duration_ms: i64,
    pub content_length: Option<i64>, pub etag: Option<String>, pub fingerprint: Vec<u8>, pub energy: Vec<u8> }
#[derive(Debug, Clone)]
pub struct FingerprintMeta { pub id: i64, pub episode_id: Uuid, pub podcast_id: Uuid, pub algo_version: i16, pub duration_ms: i64 }
#[derive(Debug, Clone)] pub struct FingerprintData { pub meta: FingerprintMeta, pub fingerprint: Vec<u8>, pub energy: Vec<u8> }
#[derive(Debug, Clone, Copy)] pub struct Posting { pub key: i64, pub fp_id: i64, pub item: i32, pub podcast_id: Uuid }
#[derive(Debug, Clone, Copy)] pub struct FingerprintMatch { pub fp_a: i64, pub fp_b: i64, pub a_start: i32, pub a_end: i32, pub b_start: i32, pub b_end: i32 }
#[derive(Debug, Clone, Copy)] pub struct MatchView { pub start: i32, pub end: i32, pub other_fp: i64, pub other_episode: Uuid, pub other_podcast: Uuid, pub other_private: bool }
#[derive(Debug, Clone)] pub struct EpisodeCandidate { pub id: Uuid, pub mimetype: Option<String>, pub url: Option<String> }
#[derive(Debug, Clone, Serialize)]
pub struct EpisodeSegment { pub id: Uuid, pub episode_id: Uuid, pub start_ms: i64, pub end_ms: i64, pub kind: SegmentKind,
    pub confidence: f32, pub algo_version: i16, pub created_at: DateTime<Utc> }
#[derive(Debug, Clone, Serialize)]
pub struct AnalysisError { pub episode_title: String, pub podcast_title: String, pub status: JobStatus, pub reason: String, pub updated_at: DateTime<Utc> }
#[derive(Debug, Clone, Default, Serialize)]
pub struct AnalysisStats { pub queued: i64, pub running: i64, pub done: i64, pub failed: i64, pub unsupported: i64,
    pub intro: i64, pub outro: i64, pub ad: i64, pub unknown: i64, pub bytes_today: i64, pub recent_errors: Vec<AnalysisError> }
pub fn is_analysable(mimetype: Option<&str>, url: Option<&str>) -> bool;   // X16; extension match on the URL path, case-insensitive, query ignored
```

### Repo traits (`repo.rs`)

Every method uses the existing `fn …(&self, …) -> impl Future<Output = Result<T>> + Send` style, and timestamps are always passed in.

```rust
// EpisodeRepo
fn find_by_url(&self, podcast_id: Uuid, url: &str) -> Result<Option<Episode>>;   // any episode_urls order; never creates
// SubscriptionRepo
fn is_subscribed(&self, user_id: Uuid, podcast_id: Uuid) -> Result<bool>;       // any device

pub trait AnalysisRepo: Send + Sync {
    // queue
    fn enqueue(&self, episode_id: Uuid, podcast_id: Uuid, priority: i16, sort_rank: i64, now: DateTime<Utc>) -> Result<bool>; // ON CONFLICT DO NOTHING
    fn promote(&self, episode_id: Uuid, priority: i16) -> Result<bool>;          // queued jobs with a higher number only
    /// One transaction: (1) `running` with lease_until < now and attempts >= 3 → `failed`/`crashed`; (2) claim the best `queued`
    /// (not_before <= now) or expired `running` job with priority <= max_priority (order priority, sort_rank DESC, enqueued_at);
    /// set running, lease_until, attempts + 1, updated_at.
    fn claim_next(&self, now: DateTime<Utc>, lease_until: DateTime<Utc>, max_priority: i16) -> Result<Option<AnalysisJob>>;
    /// Extends the lease if still running with this attempts token. false = lost.
    fn renew_lease(&self, episode_id: Uuid, claimed_attempts: i32, lease_until: DateTime<Utc>) -> Result<bool>;
    fn job_is_current(&self, episode_id: Uuid, claimed_attempts: i32) -> Result<bool>;
    /// Only if still running with this token; analysed_duration_ms None keeps the stored one (COALESCE). false = stale, ignored.
    fn finish_job(&self, episode_id: Uuid, claimed_attempts: i32, outcome: &JobOutcome, now: DateTime<Utc>) -> Result<bool>;
    fn delete_job(&self, episode_id: Uuid) -> Result<()>;
    fn job_for_episode(&self, episode_id: Uuid) -> Result<Option<AnalysisJob>>;
    fn reset_running(&self, now: DateTime<Utc>) -> Result<u64>;                     // startup (single-process server): running with attempts >= 3 → failed/crashed; other running → queued
    fn requeue_outdated(&self, version: i16, now: DateTime<Utc>) -> Result<u64>;    // done jobs with fingerprint/segments older → queued, priority 4
    fn queued_or_running_for_podcast(&self, podcast_id: Uuid) -> Result<i64>;
    // daily byte ledger
    fn add_usage(&self, day: chrono::NaiveDate, bytes: i64) -> Result<()>;
    fn usage_for(&self, day: chrono::NaiveDate) -> Result<i64>;
    // scheduling
    fn subscribed_podcasts(&self) -> Result<Vec<(Uuid, i64)>>;
    fn analysis_started_at(&self, podcast_id: Uuid) -> Result<Option<DateTime<Utc>>>;
    fn mark_analysis_started(&self, podcast_id: Uuid, now: DateTime<Utc>) -> Result<()>;
    /// Newest first ((released IS NULL), released DESC, created_at DESC) with primary URL; `created_after` via julianday() on SQLite.
    fn episode_candidates(&self, podcast_id: Uuid, created_after: Option<DateTime<Utc>>, without_job: bool, limit: i64) -> Result<Vec<EpisodeCandidate>>;
    /// Deletes queued jobs and analysis_podcasts rows of podcasts with subscribers = 0.
    fn drop_queued_for_unsubscribed(&self) -> Result<u64>;
    // fingerprints
    fn newer_retained_count(&self, podcast_id: Uuid, episode_id: Uuid) -> Result<i64>;
    /// One transaction: abort (Ok(None)) unless the job is running with `claimed_attempts`; delete the episode's fingerprint
    /// (cascades); insert this one (analysed_at = now) and its postings in batches of 500.
    fn store_fingerprint(&self, fp: &NewFingerprint, postings: &[(i64, i32)], claimed_attempts: i32, now: DateTime<Utc>) -> Result<Option<i64>>;
    fn fingerprints_for_podcast(&self, podcast_id: Uuid) -> Result<Vec<FingerprintMeta>>;
    fn load_fingerprint(&self, fp_id: i64) -> Result<Option<FingerprintData>>;
    /// Postings with key in `keys` (batched by 500), of fingerprints that are not private and not of `exclude_podcast`,
    /// for keys with <= cutoff such postings.
    fn lookup_postings(&self, keys: &[i64], exclude_podcast: Uuid, cutoff: i64) -> Result<Vec<Posting>>;
    fn replace_matches(&self, fp_id: i64, matches: &[FingerprintMatch]) -> Result<()>;   // one transaction
    fn matches_for(&self, fp_id: i64) -> Result<Vec<MatchView>>;                         // both orientations
    /// One transaction: partners of the doomed rows, delete all but the newest `keep`. (deleted, surviving partners)
    fn prune_fingerprints(&self, podcast_id: Uuid, keep: i64) -> Result<(Vec<i64>, Vec<i64>)>;
    // admin
    fn stats(&self, day: chrono::NaiveDate, recent_errors: i64) -> Result<AnalysisStats>;
    /// done jobs with a retained fingerprint, plus failed/unsupported jobs → queued, priority 3, attempts 0, reason NULL.
    fn requeue(&self, podcast_id: Option<Uuid>, now: DateTime<Utc>) -> Result<u64>;
    /// Delete segments, fingerprints, jobs and analysis_podcasts rows of the podcast (or all). Returns the number of distinct episodes affected.
    fn purge(&self, podcast_id: Option<Uuid>) -> Result<u64>;
}

pub trait SegmentRepo: Send + Sync {
    fn replace_for_episode(&self, episode_id: Uuid, segments: &[EpisodeSegment]) -> Result<()>;   // one transaction
    fn list_for_episode(&self, episode_id: Uuid) -> Result<Vec<EpisodeSegment>>;
    fn episodes_with_segments(&self, episode_ids: &[Uuid]) -> Result<std::collections::HashSet<Uuid>>;
    fn analysed_count(&self, podcast_id: Uuid) -> Result<i64>;                   // retained fingerprints
}
```

SQL rules:

- **Claiming.** PG claims with `UPDATE … WHERE episode_id = (SELECT … LIMIT 1 FOR UPDATE SKIP LOCKED) RETURNING …`. SQLite uses the same statement without the lock clause; its single connection serialises it.
- **Sums.** PG uses `COALESCE(SUM(x), 0)::BIGINT`, because `SUM(bigint)` returns `numeric`. SQLite uses `COALESCE(SUM(x), 0)`.
- **Timestamps.** Every timestamp written to the new tables is bound from `now`; migration defaults are never relied on. SQLite writes them through one helper, `ts(now) = now.to_rfc3339_opts(SecondsFormat::Micros, true)`. Comparisons against existing tables use `julianday(a) > julianday(?)`.
- **Ordering.** Every "newest" order is `(released IS NULL), released DESC, created_at DESC`.
- **Postings cutoff.** The `lookup_postings` cutoff is computed in SQL, over the non-private postings of other podcasts.
- **SQLite transactions.** No method holds a transaction while querying `self.pool` (`rpodder-db/src/lib.rs:134-139`).
- **Foreign keys.** An FK violation caused by a fingerprint deleted concurrently is returned as `AppError::Conflict` (each backend inspects its error code). The worker turns it into a retry.

### Migration `006_audio_analysis`

PostgreSQL `up`:

```sql
CREATE TABLE IF NOT EXISTS analysis_jobs (
    episode_id  UUID PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
    podcast_id  UUID NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    status      VARCHAR(16) NOT NULL,
    priority    SMALLINT NOT NULL,
    sort_rank   BIGINT NOT NULL DEFAULT 0,
    attempts    INTEGER NOT NULL DEFAULT 0,
    not_before  TIMESTAMPTZ NOT NULL,
    lease_until TIMESTAMPTZ,
    reason      VARCHAR(64),
    analysed_duration_ms BIGINT,
    enqueued_at TIMESTAMPTZ NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_analysis_jobs_claim ON analysis_jobs (status, priority, sort_rank DESC, enqueued_at);
CREATE INDEX IF NOT EXISTS idx_analysis_jobs_podcast ON analysis_jobs (podcast_id);

CREATE TABLE IF NOT EXISTS analysis_podcasts (
    podcast_id UUID PRIMARY KEY REFERENCES podcasts(id) ON DELETE CASCADE,
    started_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS analysis_usage (day DATE PRIMARY KEY, bytes BIGINT NOT NULL DEFAULT 0);

CREATE TABLE IF NOT EXISTS episode_fingerprints (
    id             BIGSERIAL PRIMARY KEY,
    episode_id     UUID NOT NULL UNIQUE REFERENCES episodes(id) ON DELETE CASCADE,
    podcast_id     UUID NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    private        BOOLEAN NOT NULL DEFAULT FALSE,
    algo_version   SMALLINT NOT NULL,
    duration_ms    BIGINT NOT NULL,
    content_length BIGINT,
    etag           VARCHAR(256),
    fingerprint    BYTEA NOT NULL,
    energy         BYTEA NOT NULL,
    analysed_at    TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_fingerprints_podcast ON episode_fingerprints (podcast_id);

CREATE TABLE IF NOT EXISTS fingerprint_postings (
    key   BIGINT NOT NULL,
    fp_id BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    item  INTEGER NOT NULL,
    PRIMARY KEY (key, fp_id, item)
);
CREATE INDEX IF NOT EXISTS idx_fingerprint_postings_fp ON fingerprint_postings (fp_id);

CREATE TABLE IF NOT EXISTS fingerprint_matches (
    fp_a BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    fp_b BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    a_start INTEGER NOT NULL, a_end INTEGER NOT NULL, b_start INTEGER NOT NULL, b_end INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_fingerprint_matches_a ON fingerprint_matches (fp_a);
CREATE INDEX IF NOT EXISTS idx_fingerprint_matches_b ON fingerprint_matches (fp_b);

CREATE TABLE IF NOT EXISTS episode_segments (
    id           UUID PRIMARY KEY,
    episode_id   UUID NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    start_ms     BIGINT NOT NULL,
    end_ms       BIGINT NOT NULL,
    kind         VARCHAR(16) NOT NULL,
    confidence   REAL NOT NULL,
    algo_version SMALLINT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_segments_episode ON episode_segments (episode_id);
```

SQLite `up` creates the same tables, with these differences:

- UUIDs, timestamps and `day` are `TEXT`; `BLOB` replaces `BYTEA`; `INTEGER` replaces `SMALLINT`, `BIGINT` and `BOOLEAN`.
- `episode_fingerprints.id INTEGER PRIMARY KEY AUTOINCREMENT`, so ids are never reused.
- `fingerprint_postings … WITHOUT ROWID`.

Both backends are idempotent: every statement is `IF NOT EXISTS`, and there is no `ALTER TABLE`. `foreign_keys` is already on (`lib.rs:133`). The `down` scripts drop `episode_segments`, `fingerprint_matches`, `fingerprint_postings`, `episode_fingerprints`, `analysis_usage`, `analysis_podcasts` and `analysis_jobs`, in that order. Integer ids for fingerprints, postings and matches are a deliberate exception: postings grow with audio hours, and these ids never leave the server.

### Server

**Config** (`config.rs`):

| Field / env | Type, default | Meaning |
|---|---|---|
| `audio_analysis_enabled` / `RPODDER_AUDIO_ANALYSIS_ENABLED` | bool, `true` | Instance switch |
| `analysis_workers` / `RPODDER_ANALYSIS_WORKERS` | usize, `1` (1..=8) | Concurrent downloads and decodes |
| `analysis_backfill_episodes` / `RPODDER_ANALYSIS_BACKFILL_EPISODES` | u32, `3` | Newest analysable episodes queued when a podcast enters analysis |
| `analysis_episodes_per_podcast` / `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` | u32, `20` (min 3) | Fingerprints kept per podcast |
| `analysis_daily_mb` / `RPODDER_ANALYSIS_DAILY_MB` | u64, `2048`; `0` = no cap | Daily download cap (UTC day) |
| `analysis_max_rate_kb` / `RPODDER_ANALYSIS_MAX_RATE_KB` | u64, `2048`; `0` = no limit | Per-transfer rate, KB/s |
| `analysis_max_episode_mb` / `RPODDER_ANALYSIS_MAX_EPISODE_MB` | u64, `512` | Abort above this size |
| `analysis_start_delay_max_minutes` / `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES` | u64, `60` | Background work starts 10 s plus a random 0..=N min after startup |

**Cargo** (`rpodder-server`):

- `audio-analysis = ["dep:rpodder-audio", "dep:libc"]`, and `default = ["web-ui", "audio-analysis"]`.
- `[dev-dependencies]`: `rpodder-audio = { path = "../rpodder-audio", features = ["testkit"] }`.
- Test HTTP servers are hand-written loopback servers, as in `tests/feed_refresh.rs`, so there is no new test dependency.

**`analysis/mod.rs`** (always compiled):

```rust
#[derive(Clone, Debug)]
pub struct AnalysisSettings { pub workers: usize, pub backfill: i64, pub keep: i64, pub daily_cap_bytes: Option<i64>,
    pub max_rate_bytes: Option<u64>, pub max_episode_bytes: u64, pub start_delay_max: std::time::Duration }
impl From<&AppConfig> for AnalysisSettings { /* clamps */ }
pub fn enabled(cfg: &AppConfig) -> bool;          // cfg!(feature = "audio-analysis") && cfg.audio_analysis_enabled
pub fn notify_podcast_updated(podcast_id: Uuid);  // PENDING.insert + SCHEDULER_WAKE.notify_one()
pub fn notify_work();                             // WORK_WAKE.notify_waiters()
/// Serialises fingerprint store/match/prune/recompute across workers and admin purge (one process).
pub static MATCH_LOCK: tokio::sync::Mutex<()>;
pub mod metrics; pub mod limiter; pub mod scheduler;
#[cfg(feature = "audio-analysis")] pub mod thread;
#[cfg(feature = "audio-analysis")] pub mod pipeline;
#[cfg(feature = "audio-analysis")] pub mod worker;
#[cfg(feature = "audio-analysis")] pub async fn start(db: Arc<Db>, settings: AnalysisSettings) -> anyhow::Result<()>;
```

There are two separate wake signals, and a pending set:

- **`static SCHEDULER_WAKE: Notify`** is fired by `notify_podcast_updated` and awaited only by the scheduler.
- **`static WORK_WAKE: Notify`** is fired by `notify_work` and awaited only by the workers. A worker arms it before calling `run_once`, so a wake that arrives during the check is not lost:

  ```rust
  let n = WORK_WAKE.notified(); tokio::pin!(n); n.as_mut().enable();
  ```

  A 60 s sleep is the fallback.
- **`static PENDING: Mutex<HashSet<Uuid>>`** holds podcasts waiting for the scheduler. Its size is bounded by the number of podcasts.

Statics (`PENDING`, the limiter map, `MATCH_LOCK`, the per-test reset hooks) use `std::sync::LazyLock` or const constructors. `analysis::start` is called from `cmd_serve` under `#[cfg(feature = "audio-analysis")]`; without the feature it is not called. Priority 1 and priority 4 jobs are enqueued with `sort_rank = 0`.

**`limiter.rs`**:

- `try_take(user_id, now) -> bool` allows 10 promotions per user per rolling hour, tracked in a static map of `VecDeque<Instant>` pruned on use.
- `reset_for_tests()` clears it.
- A token is taken only when a request would insert a priority-1 job or promote one.

**`scheduler.rs`**:

```rust
pub async fn ensure_jobs_for_podcast(db: &Db, s: &AnalysisSettings, podcast_id: Uuid, now: DateTime<Utc>) -> Result<u64>
pub async fn full_pass(db: &Db, s: &AnalysisSettings, now: DateTime<Utc>) -> Result<()>
#[cfg(feature = "audio-analysis")] pub async fn run(db: Arc<Db>, s: AnalysisSettings, start_at: tokio::time::Instant)
```

`ensure_jobs_for_podcast`:

1. `find_by_id` the podcast. Return 0 when `subscribers == 0`, or when `last_update` is None (no feed read has finished yet, so a first read may still be inserting episodes).
2. **No `analysis_podcasts` row:**
   1. Take `episode_candidates(None, without_job = false, limit = backfill·4)`.
   2. Keep the first `backfill` that are `is_analysable`.
   3. `enqueue(3, sort_rank = subscribers)` each.
   4. `mark_analysis_started(now)`.
3. **Row exists:** take `episode_candidates(Some(started_at), without_job = true, limit = keep)`, filter with `is_analysable`, and `enqueue(2, sort_rank = 0)` each.
4. **Top-up:**
   - When `analysed_count < 3` and `queued_or_running_for_podcast == 0`, take `episode_candidates(None, without_job = true, limit = backfill + 3)` and filter with `is_analysable`.
   - Enqueue up to `3 − analysed_count` of them at priority 3.
   - The `backfill + 3` window bounds the top-up to at most 3 extra downloads per podcast, ever. It keeps a podcast whose backfill partly failed out of permanent `learning`.
5. Call `notify_work()` when anything was inserted, and return the count.

`full_pass`: `drop_queued_for_unsubscribed()`, then `ensure_jobs_for_podcast` for each podcast in `subscribed_podcasts()`. A resubscribed podcast starts afresh because its marker was deleted.

`run`:

1. Sleep until `start_at`, then run `full_pass`.
2. Loop:
   - `select!` on `SCHEDULER_WAKE.notified()` or a 30 min timer;
   - drain `PENDING`, calling `ensure_jobs_for_podcast` for each id;
   - run `full_pass` when 30 min have passed since the last one.
3. Errors are logged with ids and never stop the loop.

**`thread.rs`**:

- `AnalysisThread::spawn(name)` starts one long-lived OS thread. On Linux it calls `libc::nice(19)` once (nice is per-thread there).
- `async fn run<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static) -> Result<(R, Duration), String>`:
  - runs `f` inside `catch_unwind(AssertUnwindSafe(f))`;
  - measures thread CPU time with `libc::clock_gettime(CLOCK_THREAD_CPUTIME_ID)` on Unix (wall time elsewhere);
  - replies through a `tokio::sync::oneshot`;
  - returns `Err(panic message)` on a panic.

**`pipeline.rs`**:

```rust
pub enum PipelineError { Http(u16), Network, Timeout, TooLarge, Forbidden, Truncated, Analyze(rpodder_audio::AnalyzeError), Panic(String) }
pub struct Downloaded { pub result: Result<rpodder_audio::Fingerprinted, PipelineError>, pub bytes: i64,
    pub content_length: Option<i64>, pub etag: Option<String>, pub cpu: Duration }
pub async fn download_and_fingerprint(fetcher: &MediaFetcher, thread: &AnalysisThread, url: &str, mime: Option<&str>, s: &AnalysisSettings) -> Downloaded
```

1. **Fetch** with `fetcher.get(url)` and map errors:
   - `Status(c)` → `Http(c)`;
   - `Forbidden` → `Forbidden`;
   - `Http(e)` with `e.is_timeout()` → `Timeout`;
   - any other `Http` → `Network`.
2. **Size check:** if `Content-Length` exceeds `max_episode_bytes`, return `TooLarge` and read nothing.
3. **Set up the decoder:**
   - `tokio::sync::mpsc::channel::<std::io::Result<bytes::Bytes>>(8)`;
   - `ChannelReader { rx: std::sync::Mutex<Receiver<…>>, cur: Bytes }` implements `Read` with `blocking_recv()`. The `Mutex` makes it `Sync`; a closed channel is EOF, and an `Err` item becomes a read error;
   - a shared `cancel: Arc<AtomicBool>`;
   - the analysis thread runs `fingerprint_stream(reader, mime, ext, &DecodeLimits { max_seconds: 21_600 }, &cancel)`, with `ext` taken from the URL path's suffix.
4. **Download loop** (async), over `response.chunk().await`:
   1. Split each chunk into pieces of at most 64 KB and send each with `tx.send(Ok(piece)).await`, so at most about 512 KB is in flight.
   2. **A failed send means the decoder already returned** (`Unsupported`, `TooLong`, `Empty`, …). Stop downloading at once and drop the response; the decoder's result stands, and the bytes counted so far still count.
   3. Count bytes. Above `max_episode_bytes`, set `cancel` and record `TooLarge`.
   4. Throttle: sleep `bytes/rate − elapsed` when it is positive.
   5. On a chunk error, send `Err(io::Error::other("network"))` and record `Network`, or `Timeout` for a reqwest timeout.
   6. After the last chunk, if `Content-Length` is known and larger than the bytes received, send an error and record `Truncated`.
   7. Drop `tx` and await the thread's result.
5. **Timeout:** step 4 runs under `tokio::time::timeout(30 min)`. On expiry, set `cancel`, drop `tx` and record `Timeout`.
6. **Precedence:** an async-side reason (`TooLarge`, `Network`, `Timeout`, `Truncated`) wins over the decoder's result. Otherwise the result is the decoder's `Ok` or `Analyze(e)`, and a panic is `Panic`.

**`worker.rs`**:

```rust
pub struct Worker { db: Arc<Db>, s: Arc<AnalysisSettings>, fetcher: MediaFetcher, thread: AnalysisThread, start_at: tokio::time::Instant }
impl Worker {
    pub fn new(db: Arc<Db>, s: Arc<AnalysisSettings>, fetcher: MediaFetcher, thread: AnalysisThread, start_at: tokio::time::Instant) -> Self;
    pub async fn run_once(&self, now: DateTime<Utc>) -> anyhow::Result<bool>;   // true if a job was claimed
    pub async fn run(self);
}
```

`run_once`:

1. **Claim.**
   - `max_priority` is 1 before `start_at`, or when a cap is set and `usage_for(today_utc) ≥ cap`; otherwise it is 4.
   - Call `claim_next(now, now + 45 min, max_priority)`. If nothing is claimed, return false.
   - Spawn a lease renewer that calls `renew_lease(…, now + 45 min)` every 10 min until the job ends.
2. **Load and check** the episode, its primary URL and its podcast:
   - episode missing → `delete_job`;
   - `subscribers == 0` and priority ≠ 1 → `delete_job`;
   - `!is_analysable` → finish `Unsupported` / `not_audio`.
3. **Download.** Call `download_and_fingerprint`, then `add_usage(today_utc, bytes)`. On an error, finish according to the failure-mode table.
4. **Match**, under `MATCH_LOCK`:
   1. `transient = newer_retained_count(podcast, episode) >= keep`.
   2. Load the podcast's other retained fingerprints.
   3. `sample_postings(new)`, then `lookup_postings(keys, podcast, 256)`, then `cross_candidates`, then load those fingerprints.
   4. On the analysis thread: `match_pair` against each same-podcast fingerprint, and `verify_at_offset(…, items_for_ms(cross_min_run_ms))` against each cross candidate.
   5. **Transient path.** If `!job_is_current`, stop and drop everything. Otherwise build `Evidence` from the in-memory runs, call `derive_segments` with `podcast_episode_count = analysed_count + 1`, and write the segments for this episode only (step 7). No fingerprint, postings or matches are stored.
   6. **Normal path.**
      - Call `store_fingerprint(…, private = is_likely_private_url(podcast canonical URL), claimed_attempts, now)`. `None` means the job was purged or reclaimed: stop and drop everything.
      - `replace_matches(fp, runs)`.
      - `prune_fingerprints(podcast, keep)` returns `(deleted, partners)`.
      - The affected set is the podcast's retained fingerprints, plus the cross-matched ones, plus the partners, minus the deleted ones.
      - When the new fingerprint is `private`, cross-matched fingerprints of other podcasts are **not** added to the affected set.
      - For each affected fingerprint: `load_fingerprint` and `matches_for`, build `Evidence` (`cross` when the other podcast differs), run `derive_segments` on the thread with `analysed_count(its podcast)`, and write (step 7). **X17 filter:** when building `Evidence` for a non-private fingerprint, cross matches whose `other_private` is true are dropped, so a private subscription never changes what other podcasts show. A private fingerprint may use public evidence.
   7. **Writing segments.** Load `list_for_episode`. A new segment reuses the `id` and `created_at` of an existing one with the same kind and both edges within ±1000 ms; otherwise it gets a new UUID v7 and `created_at = now`. Every segment gets `algo_version = ALGO_VERSION`. Then call `replace_for_episode`.
5. **Finish.**
   - `finish_job(Done, analysed_duration_ms)`.
   - Update the metrics: bytes, thread CPU time, result counters, processing wall time.
   - Stop the renewer.

Errors in step 4:

- `AppError::Conflict` (an FK race with a CLI purge) finishes the job `Queued`, reason `conflict`, `not_before = now + 1 min`.
- Any other database error is logged with ids and leaves the job `running`. It is reclaimed after the lease, for at most 3 attempts in all, and then ends as `crashed`.

`start()`:

1. `reset_running(now)`, then `requeue_outdated(ALGO_VERSION, now)`.
2. `start_at = now + 10 s + rand(0..=start_delay_max)`.
3. Spawn the scheduler and `workers` copies of `Worker::run`, each with its own `AnalysisThread::spawn("rpodder-analysis-{n}")` and `MediaFetcher::new(&analysis_user_agent())`.
4. Log the settings.

**`MediaFetcher`** (`rpodder-feed/src/media.rs`):

```rust
pub struct MediaFetcher { client: reqwest::Client, allow_private: bool }
impl MediaFetcher {
    pub fn new(user_agent: &str) -> Self;                          // global ALLOW_PRIVATE, like FeedFetcher
    pub fn with_private(user_agent: &str, allow_private: bool) -> Self;
    pub async fn get(&self, url: &str) -> Result<reqwest::Response, FetchError>;
}
pub fn analysis_user_agent() -> String; // concat!("rpodder-skipbot/", env!("CARGO_PKG_VERSION"), " (+https://github.com/thekoma/rpodder/blob/main/docs/bot.md)")
```

- **Client:** `connect_timeout(10 s)`, `read_timeout(30 s)`, no total timeout, `.no_gzip().no_brotli()`, at most 10 redirects each checked with `check_target`. It uses `PublicResolver` and `no_proxy()` unless private addresses are allowed.
- **`get`:**
  1. `check_url` first; a failure is `Forbidden`.
  2. GET with `Accept-Encoding: identity` and no other custom header.
  3. A non-2xx status is `Status`.
  4. On a send error, walk `source()`: a `FetchError::Forbidden`, or a message containing `"has no public address"`, is `Forbidden`; anything else is `Http(e)`.

The feed User-Agent at `fetcher.rs:115` becomes `concat!("rpodder/", env!("CARGO_PKG_VERSION"), " (+https://github.com/thekoma/rpodder)")`, and `Cargo.toml:13` becomes `repository = "https://github.com/thekoma/rpodder"`.

**Feed updater hook:** in `update_podcast_feed_body`, right after the `PodcastRepo::update` at `feed_updater.rs:425-428`, add `if new_episodes > 0 { crate::analysis::notify_podcast_updated(podcast.id); }`.

**Request logging:** `TraceLayer::new_for_http().make_span_with(request_span)` at `main.rs:499`, where `fn request_span(req: &Request<Body>) -> tracing::Span` returns `debug_span!("request", method = %req.method(), path = %req.uri().path())`. No route logs query strings any more.

### HTTP API

**`GET /api/2/me/segments?podcast=<url>&episode=<url>`** (authenticated group; Basic, cookie and SSO sessions behave the same). Handler in `routes/segments.rs`:

1. **Disabled.** If analysis is disabled, answer 200 with `{"status":"disabled","reason":null,"analysed_duration_ms":null,"algo_version":null,"segments":[]}`.
2. **Lookup.** `normalize_url` both parameters, then `PodcastRepo::find_by_url` and `EpisodeRepo::find_by_url`; either missing → 404.
3. **Privacy.** If `is_likely_private_url(&podcast_param)` and `!is_subscribed(user, podcast.id)`, answer 404.
4. **Backfill.** If `subscribers > 0` and there is no `analysis_started_at`, call `scheduler::ensure_jobs_for_podcast`.
5. **Status.** Load `job = job_for_episode` and `segments = list_for_episode`, then:

   | Situation | Status / reason | Side effect |
   |---|---|---|
   | No job, `subscribers == 0` | `unsupported` / `not_subscribed` | – |
   | No job, `!is_analysable` | `unsupported` / `not_audio` | – |
   | No job, otherwise | `queued` | `enqueue(1)` if `try_take`, else `enqueue(4)`; `notify_work()` |
   | `queued`, priority > 1 | `queued` | if `try_take`: `promote(1)`, `notify_work()` |
   | `queued`, priority 1 | `queued` | – |
   | `running` | `running` | – |
   | `failed` / `unsupported` | same, with its reason | – |
   | `done`, `analysed_count < 3` | `learning` | – |
   | `done` | `done` | – |

6. **Response.** Segments are returned whatever the status. `algo_version` is the segments' version, or null. `analysed_duration_ms` comes from the job.

```json
{"status":"done","reason":null,"analysed_duration_ms":150000,"algo_version":1,
 "segments":[{"id":"0193…","start_ms":800,"end_ms":12000,"kind":"intro","confidence":0.88}]}
```

**`has_segments`:** `EpisodeListItem` (`routes/directory.rs:275`) gets `pub has_segments: bool`, always serialized.

- It is true only when all of these hold:
  - analysis is enabled;
  - the episode has at least one segment of any kind (checked with one `episodes_with_segments` call);
  - the feed URL (`params.url`) is not private-looking, or the caller is authenticated (`middleware::auth::authenticate(&state, &headers)`) and subscribed.
- Otherwise it is false. When analysis is disabled, no query runs.

**Chapters mirror** (`routes/chapters.rs`):

- **`get_chapters`.** If analysis is enabled and the feed is not private-looking (`!is_likely_private_url(&params.podcast)`) or the user is subscribed, append the episode's intro, outro and ad segments created after `since` (all of them when `since` is absent):
  - `start = floor(start_ms / 1000)`, `end = ceil(end_ms / 1000)`;
  - `label = "Intro" | "Outro" | "Ad"`;
  - `advertisement = (kind == ad)`.

  The user's own chapters come first, then the mirrored ones by start.
- **`update_chapters`.** An `add` exactly equal to a mirrored segment of that episode is skipped, so a client that writes back what it read creates no user chapters.
- Shapes and status codes are unchanged.

**Admin** (`routes/analysis_admin.rs`, admin group):

- `GET /api/admin/analysis` returns `{"enabled", "workers", "daily_cap_bytes": n|null, …AnalysisStats}` for the current UTC day, including the 10 newest failed or unsupported jobs.
- `POST /api/admin/analysis/reanalyse?podcast=<url>` returns `{"requeued": n}`. No `podcast` means all; an unknown podcast is 404. It calls `notify_work()`.
- `POST /api/admin/analysis/purge?podcast=<url>` returns `{"purged": n}`, runs under `MATCH_LOCK`. As for reanalyse: no `podcast` means all; an unknown `podcast` is 404 (never "all"), so a mistyped URL cannot wipe everything.

**CLI** (`Commands::Analysis { action }`): `status` prints the stats JSON; `reanalyse [--podcast URL]` and `purge [--podcast URL]` call the repo directly and work without the feature.

**Metrics** (`routes/health.rs`):

- Gauges from SQL: `rpodder_analysis_jobs{status}` (5 statuses), `rpodder_segments{kind}` (4 kinds).
- Counters from atomics: `rpodder_analysis_bytes_total`, `rpodder_analysis_cpu_seconds_total` (thread CPU time), `rpodder_analysis_episodes_total{result="done|failed|unsupported"}`, and `rpodder_analysis_duration_seconds_sum` / `_count` (processing wall time).

### Web

**`api.ts`**:

```ts
export type SegmentKind = 'intro' | 'outro' | 'ad' | 'unknown';
export interface Segment { id: string; start_ms: number; end_ms: number; kind: SegmentKind; confidence: number }
export type AnalysisStatus = 'disabled' | 'learning' | 'queued' | 'running' | 'done' | 'failed' | 'unsupported';
export interface SegmentsResponse { status: AnalysisStatus; reason: string | null; analysed_duration_ms: number | null; algo_version: number | null; segments: Segment[] }
export async function getSegments(podcastUrl: string, episodeUrl: string): Promise<SegmentsResponse | null>;
export interface AnalysisAdmin { enabled: boolean; workers: number; daily_cap_bytes: number | null; queued: number; running: number; done: number; failed: number; unsupported: number; intro: number; outro: number; ad: number; unknown: number; bytes_today: number; recent_errors: { episode_title: string; podcast_title: string; status: string; reason: string; updated_at: string }[] }
export async function getAnalysisAdmin(): Promise<AnalysisAdmin | null>;
export async function reanalyse(podcastUrl?: string): Promise<number | null>;
export async function purgeAnalysis(podcastUrl?: string): Promise<number | null>;
```

**`segments.ts`** (pure, type-only imports):

```ts
export const DURATION_TOLERANCE_S = 2; export const POLL_MS = 15_000; export const POLL_MAX_MS = 15 * 60_000;
export function durationMatches(mediaDuration: number, analysedMs: number | null): boolean | null;
export function shouldPoll(status: AnalysisStatus): boolean;              // queued | running | learning
export function visibleSegments(r: SegmentsResponse | null, mediaDuration: number): Segment[];
export function segmentAt(segs: Segment[], seconds: number): Segment | null;   // start_ms <= s*1000 < end_ms
export function markerBoxes(segs: Segment[], durationS: number): { left: number; width: number; kind: SegmentKind }[];
export function summary(segs: Segment[]): string;
export function statusLabel(r: SegmentsResponse | null, durationOk: boolean | null): { text: string; title: string } | null;
```

- **`durationMatches`** returns null unless `mediaDuration` is finite and above 0 and `analysedMs` is not null. Otherwise it returns `|mediaDuration − analysedMs/1000| ≤ 2`.
- **`visibleSegments`** returns `[]` unless `durationMatches` is true.
- **`markerBoxes`** returns percentages of `durationS` clamped to [0, 100], and `[]` when `durationS ≤ 0`.
- **`summary`**:
  - Counts each kind, in the order intro, outro, ad, unknown, as `"1 intro"/"2 intros"`, `"1 outro"/"2 outros"`, `"1 ad"/"2 ads"`, `"1 other segment"/"2 other segments"`.
  - Joins them as `"<a> marked"`, `"<a> and <b> marked"`, or `"<a>, <b> and <c> marked"`.
  - Returns `""` when there are no segments.
  - Example: `"1 intro, 1 outro and 2 ads marked"`.
- **`statusLabel`**:

  | Input | text | title |
  |---|---|---|
  | `null`, `disabled` | (null) | |
  | `queued`, `running` | `Analysing…` | `This episode is being analysed` |
  | `learning` | `Learning this podcast` | `Segments appear once 3 episodes are analysed` |
  | `done`, `durationOk === null` | (null) | |
  | `done`, `durationOk === false` | `Markers hidden` | `This copy differs from the analysed one` |
  | `done` with segments | `summary(segs)` | `Recurring segments found by audio analysis` |
  | `done` without segments | `No segments` | `No recurring jingles or ads found` |
  | `failed`, `unsupported` | `Analysis unavailable` | `not_subscribed` → `Subscribe to analyse this podcast`; `not_audio`, `unsupported_format`, `unsupported_codec` → `Format not supported`; anything else → `Couldn't analyse this episode` |

**`player.svelte.ts`**:

- **New state:**
  - `analysis = $state<SegmentsResponse | null>(null)`.
  - `mediaDuration = $state(0)`: the `<audio>` element's own duration. It is set in `#mirrorDuration` when `a.duration` is finite and above 0, and reset to 0 in `play()`, `close()` and `reset()`.
  - The existing `duration` keeps holding the feed value until metadata arrives, then the element's; it remains the sliders' `max`.
- **New private fields:** `#analysisGen = 0`, `#analysisTimer`, `#analysisStarted`. `#analysisGen` is bumped only in `play()`, `close()` and `reset()`, so pausing and resuming (which bump `#gen`) never stop polling.
- **`play(ep)`:** after `this.episode = ep`:
  1. clear the timer and set `this.analysis = null`;
  2. `const ag = ++this.#analysisGen` and `#analysisStarted = Date.now()`;
  3. `void this.#refreshAnalysis(ag, ep)`.
- **`#refreshAnalysis(ag, ep)`:**
  1. Calls `getSegments` and ignores the result if `ag !== this.#analysisGen`.
  2. Sets `analysis` when the result is non-null.
  3. If `shouldPoll(status)` (or the result was null) and less than `POLL_MAX_MS` has passed, it schedules itself again with `setTimeout(POLL_MS)`. A tick that fires while paused reschedules without fetching.
- **`close()` and `reset()`** clear the timer and bump `#analysisGen`.

**`MiniPlayer.svelte`**:

- **Derived values:**
  - `segs = $derived(visibleSegments(player.analysis, player.mediaDuration))`;
  - `boxes = $derived(markerBoxes(segs, player.duration))` (the sliders' `max`, so markers line up);
  - `durOk = $derived(durationMatches(player.mediaDuration, player.analysis?.analysed_duration_ms ?? null))`;
  - `label = $derived(statusLabel(player.analysis, durOk))`.
- **3 px bar (`:67-70`):** gets `relative`. The boxes come first, as `<div class="absolute inset-y-0 seg seg-{b.kind}" style="left:{b.left}%;width:{b.width}%">`, then the fill, which also gets `relative`. The bar stays `aria-hidden`.
- **Sliders** (desktop `:118-121`, sheet `:179-181`): each goes in `<div class="relative flex-1 min-w-0">` (`w-full` in the sheet). Under the input sits a rail, `<div class="seg-rail relative h-1.5 mt-1 mx-2" aria-hidden="true">`, with the same boxes. `mx-2` is about half the thumb width.
- **CSS:**
  - `.seg-intro`, `.seg-outro`: `background: var(--seg-jingle)`;
  - `.seg-ad`: `background: var(--seg-ad)`;
  - `.seg-rail .seg-ad`: `repeating-linear-gradient(135deg, var(--seg-ad) 0 3px, transparent 3px 6px)`;
  - `.seg-unknown`: `outline: 1px solid var(--ink-2)`;
  - the tokens `--seg-jingle` and `--seg-ad` are defined in both theme blocks with at least 3:1 contrast against `--rule` and `--red`, and the measured ratios go in a comment.
- **Accessibility:**
  - Each slider gets `aria-valuetext`: `formatClock(shown)`, plus `", in intro" | ", in outro" | ", in ad" | ", in marked segment"` when `segmentAt` returns a segment.
  - Each slider gets `aria-describedby="seg-summary-desktop"` (or `"seg-summary-sheet"`), pointing to a visually hidden span holding `summary(segs)`. The span and the attribute exist only when the summary is non-empty.
- **Indicator**, when `label` is non-null:
  - desktop: `<span class="hidden md:inline text-xs text-ink-2 truncate max-w-40" title={label.title} aria-live="polite">` after the speed button;
  - sheet: `<p class="text-xs text-ink-2 text-center" title={label.title} aria-live="polite">` under the time row.

**`routes/admin/+page.svelte`**: an "Audio analysis" section after the existing stats.

- `getAnalysisAdmin()` joins the `Promise.all` at `:28-36`.
- It shows job and segment counts, and "Downloaded today: X MB of Y MB" ("no daily cap" when there is none).
- It lists recent errors (episode, podcast, reason, time).
- A URL input with the buttons "Re-analyse podcast", "Re-analyse all", "Purge podcast" and "Purge all". The purge buttons ask `confirm()` first. Results go through `lib/toast.svelte.ts`, then the section reloads.
- When `enabled === false`, it shows "Audio analysis is turned off (RPODDER_AUDIO_ANALYSIS_ENABLED=false)" and no buttons.

The `test` script in `web/package.json` becomes `node --test src/lib/playerLogic.test.ts src/lib/format.test.ts src/lib/segments.test.ts`.

## UX flow

**Backend:**

1. A user subscribes and the feed is read.
2. New episodes trigger `notify_podcast_updated`, so the scheduler queues the backfill. Podcasts read before the subscription are covered by the 30 min `full_pass` and by the first `/me/segments` call.
3. Workers claim the jobs once `start_at` has passed.
4. When the third episode completes, all three get segments. A failed backfill job is topped up.
5. Later feed reads queue new episodes at priority 2.

**Web:**

1. `play(ep)` asks `/me/segments`. An unanalysed episode is queued or promoted, and the indicator shows "Analysing…".
2. While playing, the player polls every 15 s, for at most 15 min.
3. When analysis is `done`, the markers appear and the indicator shows, for example, "1 intro, 1 outro and 2 ads marked".
4. If the durations differ by more than 2 s, the markers are hidden and the indicator shows "Markers hidden".
5. Nothing is skipped.

**Admin:** the `/admin` card re-analyses or purges one podcast or all.

## Auth and ownership

- `/api/2/me/segments` sits in the authenticated group (`main.rs:283-387`). The user comes from `AuthUser`, and episodes are addressed by URL, so there are no ids to guess.
- A private-looking feed requires `is_subscribed`; otherwise the answer is 404, the same as for an unknown feed.
- The chapters route keeps its case-insensitive username check (`chapters.rs:92-94`), and the mirror applies the private rule.
- `/api/admin/analysis*` sits in the admin group (`main.rs:390-431`): 401 without credentials, 403 for a non-admin.
- `has_segments` follows the private rule.

## gpodder compatibility

- **Chapters:** same path, the `.json` suffix still stripped, same parameters, shapes and status codes. There are extra entries; echoes of them are skipped on `POST`.
- **`episodes.json`:** one new field.
- **mygpo endpoints** are unchanged, so Kasts, AntennaPod and gPodder are unaffected.

## Privacy

- **Logs:**
  - New code logs ids and reason codes, and reqwest errors go through `.without_url()`.
  - `TraceLayer` logs paths only, which also closes the existing leak of tokenized URLs through request logs.
  - The existing `url = podcast_url` fields in `feed_updater.rs` stay (follow-up).
- **Admin errors** show titles, not URLs.
- **Private feeds:** their segments go only to subscribers (`/me/segments`, the chapters mirror, `has_segments`), and their fingerprints never count as cross evidence for others (X17).
- **No audio is stored.**
- **The bot User-Agent** carries no user or instance identifier.
- **`RPODDER_ALLOW_PRIVATE_FEEDS=true` instances:** analysis reaches only enclosures of subscribed feeds, the same reach as the feed fetcher.

## Build variants and footprint

- **`--no-default-features`:** builds without `rpodder-audio` and `libc`.
  - These still compile: `analysis::{enabled (false), notify_*, MATCH_LOCK, metrics, limiter, scheduler::{ensure_jobs_for_podcast, full_pass}, AnalysisSettings}`, the handlers and the CLI.
  - Worker tests are `#[cfg(feature = "audio-analysis")]`.
  - CI does not build this variant; the local precommit loop does.
- **Pi 4 with SQLite** (estimates; see the benchmark gate):
  - 25–40 s of thread CPU per audio hour, at nice 19;
  - under 10 MB of RSS for decoding, plus up to `keep` × about 116 KB of matching input;
  - short write transactions;
  - a 30 min pass costs 2–4 queries per subscribed podcast and, in steady state, inserts nothing;
  - `MATCH_LOCK` serialises only the short matching phase (seconds); downloads run in parallel.
- **PG with tens of thousands of podcasts:**
  - the daily cap bounds the work;
  - postings are indexed, and the key cutoff is applied in SQL;
  - claims use `SKIP LOCKED`;
  - lower `ANALYSIS_DAILY_MB`, or turn analysis off.
- **Binary:** about 2–4 MB larger. No new runtime packages, and no Dockerfile change, since `crates/` is copied whole.

## Failure modes

| What happens | Job outcome (`reason`) | What the user sees |
|---|---|---|
| Connect, DNS or mid-body network error | Retry (`network`) after 10 min, then 30 min; then `failed` | "Analysing…", then "Analysis unavailable" |
| Body shorter than `Content-Length` | Retry (`truncated`) | Same |
| Read timeout, or the 30 min wall clock | Retry (`timeout`) | Same |
| HTTP 5xx or 429 | Retry (`http_<code>`) | Same |
| Other HTTP 4xx (including a publisher blocking the bot) | `failed` (`http_<code>`) | "Analysis unavailable" |
| A target, redirect hop or DNS answer that is not public | `failed` (`forbidden_address`) | Same |
| Above `max_episode_mb` (declared or streamed) | `failed` (`too_large`) | Same |
| Over 6 h of audio | `failed` (`too_long`) | Same |
| Probe fails; no audio track or parameters; trailing `moov`; rate or channel count out of range | `unsupported` (`unsupported_format`) | "Format not supported" |
| No decoder (HE-AAC with SBR, Opus) | `unsupported` (`unsupported_codec`) | Same |
| Over 5% corrupt packets, or a fatal decode or IO error | `failed` (`decode_error`) | "Analysis unavailable" |
| Too little audio (under ≈ 5.1 s) | `unsupported` (`empty_audio`) | Same |
| Panic | `failed` (`panic`); the worker carries on | Same |
| Not analysable (X16) | `unsupported` (`not_audio`) | "Format not supported" |
| Podcast with no subscribers | Job deleted; the API answers `unsupported` / `not_subscribed` | "Subscribe to analyse this podcast" |
| Process crash during a job | Reclaimed after the lease; the 4th claim marks it `failed` (`crashed`) | "Analysing…", then "Analysis unavailable" |
| Restart | `reset_running` re-queues at startup; a job already on its 3rd attempt is marked `failed` (`crashed`) instead, so a job that kills the process cannot loop | "Analysing…" |
| FK race (CLI purge) | Retry after 1 min (`conflict`) | "Analysing…" |
| Purge or reclaim while a job runs | `store_fingerprint` / `job_is_current` refuse the write; `finish_job` is dropped | – |
| Any other database error during a job | Left `running`, reclaimed after the lease | "Analysing…" |
| Daily cap reached | Only priority 1 runs until UTC midnight | The playing episode is still analysed |
| More than 10 promotions per hour | New jobs go in at priority 4, with no promotion | "Analysing…" (later) |
| `/me/segments` network error in the player | `getSegments` returns null; polling continues within the window | Nothing |
| Unknown feed or episode, or private and not subscribed | 404 | No markers |
| Analysis disabled | `disabled` | Nothing |
| The playing copy differs (DAI) | n/a | "Markers hidden" |

Backoff is `not_before = now + 10 min × 3^(attempts − 1)`. A retryable reason gets 3 attempts in total.

## Verification criteria

### `rpodder-audio`

**`tests/synthetic.rs`** (`testkit`):

- **`item_count_formula`:** `item_count(30_030) = 0`, `item_count(30_031) = 1`, `item_count(992_250) = 705`, `items_for_ms(5000) = 20`, `items_for_ms(10000) = 60`.
- **`fingerprint_stream_wav_length`**, on ep1:
  - fingerprint length within ±2 of `item_count(round(150 · 11025))`;
  - `duration_ms` within ±50 ms of 150,000;
  - `energy.len()` within ±1 of `samples / 1365`.
- **`pipeline_handles_rate_change`:** 60 s at 8 kHz, then 60 s at 16 kHz, gives a `duration_ms` within ±50 ms of 120,000 and a fingerprint length within ±2 of `item_count(120 · 11025)`.
- **`match_pair_finds_shared_regions`**, for every pair of `podcast_a()` episodes that share a clip:
  - each shared clip is covered by a run;
  - the mapped edges (`run_start_ms` / `run_end_ms`) lie **inside** the clip, never more than 100 ms outside it;
  - each edge is within 1.0 s of the clip edge.

  This test calibrates `EDGE_PAD`.
- **`match_pair_rejects_duplicate_episode`:** an episode against itself gives `[]`.
- **`match_pair_ignores_tone_bed`:** 30 s of one steady tone shared by two episodes gives no run.
- **`derive_segments_rules`**, with hand-built `Evidence` and energy:
  - the learning gate;
  - intro, outro, both ad rules, and unknown;
  - the cross rule needs 2 other podcasts;
  - confidence;
  - the bounds;
  - the cap removes the lowest confidence first, the longer one on a tie;
  - snapping, including ties and the no-silence case;
  - the inward move and its exceptions.
- **`postings_sampling_ratio`:** on ep1, with `r = 2^-(32 − sample_mask_shift)` (0.25 at shift 30), `postings / eligible items` (eligible = not silent, key differs from the previous item) lies between `0.6·r` and `1.4·r`; the bound follows the calibrated shift.
- **`cross_candidates_round_robin`:** each podcast's best candidate is present; at most 2 per fp and 10 in total.
- **`cross_candidates_finds_spot2`** (calibration): for each pair among a/ep4, b, c, `sample_postings` + `cross_candidates` on real posting hits finds the spot2 alignment (offset within ±2 items of the true one), and prints the merged hit counts. This gates `sample_mask_shift` and `cross_min_hits`.
- **`end_to_end_podcast_a`:** the in-memory pipeline over `podcast_a()` plus both `spot2_podcast`s finds, with each edge within ±1.5 s:
  - ep4: an intro, an outro, and an ad at spot2;
  - ep1: an intro, an outro, and an ad.
- **`blob_roundtrip`.**

**`tests/formats.rs`** (committed fixtures: 20 s tone sequences, 32 kbps mono, read through a `Read`-only wrapper so the source is unseekable):

- **`mp3_decodes_unseekable`:** `duration_ms` within ±150 ms of 20,000 (encoder padding), and a non-empty fingerprint.
- **`mp3_with_large_id3v2_tag`:** an ID3v2.4 tag with a 1.2 MB `APIC` frame, built in the test, prepended to the MP3. Same result as above.
- **`m4a_faststart_decodes`:** same checks.
- **`m4a_moov_at_end_is_unsupported`:** returns `UnsupportedFormat`.

**`rpodder-core`:** `is_analysable_cases`.

**`tests/corpus.rs`:** `#[ignore] corpus_precision_recall`.

- Reads `RPODDER_CORPUS_DIR/labels.json`. The schema is documented in the file: `{"podcasts":[{"id":"…","episodes":[{"file":"…","segments":[{"start_s":0.0,"end_s":0.0,"kind":"intro|outro|ad"}]}]}]}`.
- Runs the in-memory pipeline and prints precision and recall per kind.
- Does nothing when the variable is unset.

### `rpodder-feed` (`media.rs`, loopback servers as in `fetcher.rs:417-487`)

- **`media_get_sends_identity_and_ua`:** the request carries the UA and `Accept-Encoding: identity`, and a gzip body comes back undecoded.
- **`media_redirect_to_private_is_forbidden`:** with `with_private(false)`, both an IP-literal target and a redirect to 127.0.0.1 are refused.
- **`media_non_2xx_is_status`.**

### `rpodder-db` (`tests/analysis_repo.rs`)

The tests are generic functions over a repo. They run on in-memory SQLite, and also on PostgreSQL when `RPODDER_TEST_PG_URL` is set (an empty database; each test uses fresh rows).

- **Queue:**
  - `enqueue` is idempotent.
  - `claim_next`: order and `max_priority`, never claims twice, reclaims an expired lease, marks `crashed` after the 3rd expiry.
  - `renew_lease` and `job_is_current` check the token.
  - `finish_job`: a stale token is dropped, a `None` duration keeps the stored one, a retry sets `not_before`.
  - `reset_running` (re-queues, and marks `crashed` at attempts ≥ 3), `requeue_outdated`, `queued_or_running_for_podcast`.
- **Scheduling:**
  - `add_usage` / `usage_for`.
  - The `analysis_podcasts` marker.
  - `episode_candidates`: NULL ordering, `created_after` across mixed timestamp formats (SQLite), `without_job`.
  - `drop_queued_for_unsubscribed` also deletes the marker.
- **Fingerprints:**
  - `store_fingerprint`: aborts on a stale token, replaces, cascades; SQLite never reuses ids.
  - `newer_retained_count`.
  - `prune_fingerprints`: returns the deleted ids and the partners; NULL `released`.
  - `lookup_postings`: excludes the podcast and private rows; the cutoff counts only eligible postings.
  - `matches_for` returns `other_private` correctly in both orientations.
  - `replace_matches` / `matches_for` in both orientations.
- **Segments and admin:**
  - `replace_for_episode`, `episodes_with_segments`, `analysed_count`.
  - `requeue` scope; `purge` of one podcast and of all; `stats`.
  - `is_subscribed`; `EpisodeRepo::find_by_url` never creates.
- The existing migration tests, now including 006.

### Router tests (`crates/rpodder-server/src/tests/analysis.rs`; worker tests behind `#[cfg(feature = "audio-analysis")]`)

- **`/me/segments`:**
  - `segments_disabled_by_config`, `segments_requires_auth`, `segments_unknown_episode_404`, `segments_not_subscribed`.
  - `segments_enqueues_priority_one_and_starts_backfill`.
  - `segments_rate_limit_falls_back_to_priority_four`: the 11th new episode goes in at priority 4; polls take no token.
  - `segments_private_feed_hidden_from_non_subscriber`, and its subscriber counterpart.
- **`episodes_json_has_segments`**, including a private feed with an anonymous caller (false).
- **Chapters:**
  - `chapters_mirror_segments`: the ad entry appears, the user's own chapter is kept, `since` filters, and the echo filter works.
  - `chapters_mirror_hidden_for_private_non_subscriber`.
- **Admin:** `admin_analysis_requires_admin`, `admin_reanalyse_and_purge`.
- **`trace_span_has_no_query`:** `request_span` given a URI with a query records no query.
- **Scheduler:**
  - `ensure_skips_unread_podcast`: a podcast whose `last_update` is None gets no marker.
  - `ensure_tops_up_failed_backfill`: after one backfill job fails, one extra job is queued.
- **`worker_end_to_end`:**
  1. A loopback server serves the `podcast_a()` RSS and its WAVs.
  2. Subscribe through the API, then `update_podcast_feed_forced`.
  3. `ensure_jobs_for_podcast` with backfill 4.
  4. `Worker::new(…, start_at = now)` with `MediaFetcher::with_private(…, true)`; call `run_once` until it returns false.
  5. Expected (±1.5 s): ep4 has an intro and an outro; ep1 also has an ad.
  6. `routes::health::metrics`, called directly, shows `episodes_total{result="done"}` ≥ 4.
  7. Segment ids are stable across a second recompute.
- **`worker_transient_old_episode`:** keep 3 and 4 episodes, with ep2–ep4 claimed first (pinned with explicit priorities). ep1 then gets segments, including its ad, without storing a fingerprint, and `analysed_count` stays 3.
- **`worker_prune_recomputes_partners`:** keep 3. ep1 is analysed first and then pruned when ep4 arrives. The partners' segments are recomputed without ep1's evidence, and ep1 keeps its segments.
- **`worker_failure_modes`:**
  - 404 → `failed http_404`;
  - 503 → `queued`, about 10 min ahead;
  - `too_large`, both declared and streamed;
  - `truncated`;
  - a non-audio body → `unsupported_format`;
  - a decoder that rejects early stops the download: the loopback server counts at most 2 chunks sent after the rejection.
- **`worker_daily_cap_only_priority_one`.**
- **`private_feed_does_not_change_public_segments`:** a podcast whose feed URL looks private shares a spot with two public podcasts; the public episodes' segments are identical with and without it, and the private one still gets its own segments.
- **`worker_purge_during_job_writes_nothing`:** a purge between the download and the store leaves no fingerprint or segments.

### Web

`node --test src/lib/segments.test.ts`, part of `bun run test`:

- `durationMatches`: the ±2 s edges and the null cases;
- `visibleSegments`;
- `segmentAt` at its edges;
- `markerBoxes`;
- `summary` with 0, 1, 2 and 4 kinds;
- `statusLabel` for every status and reason, including `durationOk === null`;
- `shouldPoll`.

### Docker E2E (`tests/docker/tests/12_segments.sh`, SQLite and PostgreSQL)

**mock-rss** (Python, with the same structure and timings as `testkit`):

- `/feed/jingle-a` with 4 episodes; `/feed/jingle-b` and `/feed/jingle-c` with one spot2 episode each.
- Media at `/media/jingle-<feed>-<n>.wav`. Enclosure URLs are built from `MOCK_INTERNAL_URL` (default `http://mock-rss:8888`).
- `/stats` counts `jingle_media` GETs.

**Compose:**

- `rpodder-sqlite` and `rpodder-release` pass `RPODDER_ANALYSIS_BACKFILL_EPISODES: ${RPODDER_ANALYSIS_BACKFILL_EPISODES:-3}` and `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES: ${RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES:-60}`.
- `run-integration.sh` exports 4 and 0, so the user's defaults are unchanged.
- `keep` stays 20, so there is no prune and no order dependence. Prune and transient paths are covered deterministically by the router tests.
- The precommit loop also runs the PG repo tests: a one-off `cargo test -p rpodder-db --test analysis_repo` against the `postgres` service, with `RPODDER_TEST_PG_URL` set.

**Script:**

1. Subscribe the test user to a, b and c, and refresh each one as admin.
2. `wait_until` all six episodes (a/ep1–ep4, b/ep1, c/ep1) report `done` (or `learning` for b and c, which have one episode each). Cross evidence for a/ep4 exists only once b and c are fingerprinted; a's episodes are recomputed when b and c are processed, because their cross matches add a's fingerprints to the affected set.
3. Assert, with each edge within ±1.5 s:
   - a/ep4 has an intro, an outro, and an ad at spot2 (80–96 s);
   - a/ep1 has an ad at 40–60 s.
4. `has_segments` is true for ep1 and ep4.
5. The chapters for ep1 include an entry with `advertisement: true`.
6. `/me/segments` without auth returns 401.
7. The chapters path with another username returns 403.
8. A non-admin second user gets 403 from `/api/admin/analysis`.
9. The admin stats show `done ≥ 6`, and `jingle_media == 6`.
10. Re-analyse a: `requeued == 4`. `wait_until` all four are `done` again, then `jingle_media == 10`.
11. Purge a: `purged ≥ 4`, and `/me/segments` for ep4 returns `segments: []`.

### Gates

**Run here:**

- `cargo fmt`, `clippy -D warnings`, `cargo test --workspace`, `cargo build --no-default-features`, `bun run build`, `bun run test`.
- The PG repo tests.
- Docker E2E on both profiles, always with `COMPOSE_PROJECT_NAME=rpodder-e2e`, so `down -v` only removes the isolated E2E volumes (the user approved this mode earlier; the user's own compose project and volumes are never touched).
- A browser walkthrough of the RC image against real podcasts and the jingle feeds:
  - markers in both themes;
  - the indicator texts;
  - `aria-valuetext`;
  - "Markers hidden" (forced by editing the database);
  - the admin card.

**Not runnable here:** the Pi 4 benchmark (1 h of MP3 and 1 h of AAC-LC: CPU and peak RSS) and a real-corpus run. The final report lists both as open release gates.

## Out-of-scope follow-ups

- Phase 2 (skipping) and Phase 3 (reports).
- A Range-backed M4A source (X4).
- Fingerprint compression (X2).
- The PWA `enclosure_url` column (X1).
- OPAWG and IAB outreach.
- The existing feed-URL logging.
- A separate `analyze-worker`.
- Analyse-on-first-play for large instances.
- Recomputing cross segments after an admin purge (X14).

## Review map

### Revision 1 → revision 2

**Comprehension:**

- `start()` now calls `reset_running`.
- Priority 4 gets producers (`requeue_outdated` and the rate-limit fallback).
- `duration` versus `mediaDuration` is spelled out.

**Readiness:**

| Q | Fix |
|---|---|
| 1–2 | Time mapping and formulas |
| 3 | 150 s fixture |
| 4 | `duplicate_share` |
| 5 | Transient mode |
| 6 | Marker table |
| 7 | Two `Notify` |
| 8 | Tokens only on change |
| 9 | Source walk |
| 10 | Error channel and `Truncated` |
| 11 | Candidate rules |
| 12 | `testkit` |
| 13 | E2E waits |
| 14 | Metrics handler |
| 15 | `summary` grammar |
| 16 | Bot opt-out |
| 17 | Byte ledger |
| 18 | `id3v2` |
| 19 | Snap and cap semantics |
| 20 | `COALESCE` |

**Critic:**

| Item | Fix |
|---|---|
| A1 | Transient mode |
| A2 | Marker table |
| A3 | Byte ledger |
| A4 | Two `Notify` |
| A5 | `crashed` |
| A6 | `reset_running` and attempts token |
| A7 | Priority-4 fallback and tokens |
| A8 | `requeue` scope |
| A9 | `without_job` |
| B10 | Time mapping |
| B11 | tokio channel |
| B12 | Rate and channel bounds |
| B13 | `id3v2` |
| B14 | `Truncated` |
| B15 | Error mapping, rubato trims |
| B16 | Thread CPU |
| C17 | Per-run drop |
| C18 | Cap and candidates |
| C19 | Masked keys, distinct filter |
| C20 | Partners |
| D21–D25 | Fixtures, tests, cfg |
| E26–E28 | SQL dialect fixes |
| F29–F30 | Web |
| G31 | `TraceLayer` |
| G32 | Echo filter |
| H33–H34 | Deviations, citations |

### Revision 2 → revision 3

**Readiness** (non-blocking):

- `now` passed to `store_fingerprint`.
- `statusLabel` returns null while `durationOk` is null.
- `bot.md` contact.
- `request_span` and the return value of `scan_offset` extracted.

**Critic:**

| # | Fix |
|---|---|
| 1 | Window-extent mapping with an inward, calibrated `EDGE_PAD`; tests require edges inside the clip |
| 2 | Thresholds expressed in ms through `items_for_ms`; `ad_min_items` replaced by `ad_min_ms` / `cross_ad_min_ms` |
| 3 | spot2 lengthened to 16 s |
| 4 | Same as 2 |
| 5 | 0.4 s outro trail; edges now inside the clip |
| 6 | E2E keeps `keep = 20`; deterministic transient and prune router tests; backfill top-up |
| 7 | Cutoff 256, counting only other podcasts' non-private postings |
| 8 | Global `MATCH_LOCK`, SQLite `AUTOINCREMENT`, FK race → `conflict` retry |
| 9 | Token checked inside `store_fingerprint` and `job_is_current` |
| 10 | A failed send stops the download |
| 11 | `enable()` before the check |
| 12 | Lease renewer |
| 13 | `ensure` skips podcasts with no `last_update` |
| 14 | `drop_queued_for_unsubscribed` deletes the marker |
| 15 | Stable ids and `created_at` (X10) |
| 16 | Private rule for `has_segments` |
| 17 | X17 |
| 18 | X8 flagged |
| 19 | Committed MP3/AAC fixtures and a large-ID3v2 test |
| 20 | Env-gated PG repo tests |
| 21 | Deterministic transient and prune router tests |

### Revision 3 → revision 4

Readiness: implementation ready. Critic:

| # | Fix |
|---|---|
| 1 | `items_for_ms(5000) = 20`; `Empty` ≈ 5.1 s; numbers corrected |
| 2 | `reset_running` marks `crashed` at attempts ≥ 3 |
| 3 | Cross sampling 1 in 4, `cross_min_hits` 4, calibration test `cross_candidates_finds_spot2`, storage estimate updated (X2) |
| 4 | E2E waits for all six episodes |

Round 4: readiness asked two clarifications, both added: unknown `podcast` on purge is 404; E2E always runs isolated with `COMPOSE_PROJECT_NAME=rpodder-e2e`. Notes added: `sort_rank = 0` for priority 1 and 4, `LazyLock` statics, cfg-gated `start` call.

Round 4 critic (fixed, no further round):

| # | Fix |
|---|---|
| 1 | X17 leak through stored cross rows: `MatchView.other_private`; non-private fingerprints drop private cross evidence; a private new fingerprint does not add other podcasts to the affected set; repo test for `other_private`; router test `private_feed_does_not_change_public_segments` (b is marked private by a tokenized URL; a/ep4 loses no segment and gains none from it) |
| 2 | `postings_sampling_ratio` bounds derived from the calibrated shift |
