# Skip segments on copies with dynamic ads

Status: design, revision 5 (2026-12-01). The design check reached its 3-revision cap after
revision 4; the user chose to apply the remaining fixes and proceed. Items still open are listed in
"Open after the design check".
Follows: [PRD](../prds/skip-jingles-ads-chromaprint-2026-11-30.md), [phase 1](skip-segments-phase1.md),
[phases 2 and 3](skip-segments-phase2-3.md).

## Why

Hosts with dynamic ad insertion (DAI) serve different files: the ads change, so the length changes.
The player's DAI guard (PRD FR-26) then hides the markers and skips nothing, because the copy it
plays differs from the analysed one by more than 2 s.

Measured on the local RC (2026-12-01):

| Episode | Analysed copy | Later |
|---|---|---|
| Hard Fork (Simplecast via podtrac) | 62 501 300 bytes, 2334.8 s | the browser played 2270 s |
| Tg La7, 7:30 edition (Megaphone) | 16 656 022 bytes, 832.2 s | 16 344 120 bytes (about 15.6 s less) |

How the copy is chosen (same network, same minute, three requests per cell, all stable):

| Host | rpodder User-Agent | Chrome on macOS | Firefox on Linux |
|---|---|---|---|
| Simplecast, Hard Fork latest | 63 648 180 bytes | 63 507 745 bytes | 62 975 265 bytes |
| Megaphone, Tg La7 13:30 | 49 026 966 bytes | 49 026 966 bytes | 49 026 966 bytes |

Simplecast picks the ad rendition by User-Agent; Megaphone does not (on one network), but changes
its ads over time. The final URL after the redirects pins the rendition:
`…/audio/128/default.mp3/default.mp3_<id>_<hash>_63507745.mp3` returns 63 507 745 bytes whatever the
User-Agent, and every hop allows CORS (`*` or the reflected origin). So a server that downloads the
**final URL the browser reached** gets the browser's bytes, with its own honest User-Agent.

The PRD lists re-alignment as out of scope for phases 1–3 ("Scope → Out") and names it as the
mitigation of risk R1. This spec is that follow-up. Decisions taken by the user on 2026-12-01:

1. Alignment runs on the server.
2. Regions where two copies of the same episode differ are marked as ads.
3. The player sends the final URL of its copy; the server downloads that URL after checking it.
4. Ads found only in the player's copy are not reportable ("Don't skip this" is hidden on them;
   Undo works). Ads found in the analysed copy stay reportable.
5. Ads added to the analysed copy (skipped by every listener) come only from copies the server
   fetched from its own URL. A copy from the player's URL serves that copy's listeners only.

The design is the smallest version that delivers these (reviews by a `ponytail` session,
2026-12-01): copy requests live in memory, copies are one new table, existing tables and queries do
not change.

## Scope

In:

- Once the player knows its copy does not match, it probes the final URL of the source it plays,
  and from then on sends its duration with that URL and its `Content-Length`.
- The server aligns that copy to the analysed copy and serves the analysed copy's segments moved
  onto it (same ids, so reports carry over), plus the ads found only in that copy.
- Ads found only in the analysed copy join its segments for every listener, when the copy came
  from the server's own URL (decision 5).
- Labels and polling in the web player, docs, tests on both databases.

Out (follow-ups at the end): fingerprinting in the browser; a second download without a listener
asking; copies in the chapters mirror, `has_segments` and other clients; an admin view of copies;
reports on copy-only ads; a separate download budget.

## Terms

- **Analysed copy**: the copy the analysis job fingerprinted (`episode_fingerprints`).
- **Copy**: another copy of the same episode, aligned to the analysed copy (`episode_copies`),
  deleted with the analysed copy's fingerprint (re-analysis or pruning).
- **Piece**: a stretch both copies share: analysed `[start_ms, end_ms)` plays at copy time
  `t + offset_ms`.
- **Slot**: a region of one copy the other does not share, an inserted ad. *Primary slots* are in
  the analysed copy, *copy slots* in the copy.
- **Copy request**: an in-memory job: fetch and align the player's copy of an episode.
- **Own URL**: the final URL the server reaches from the episode's primary URL (`resolve`).
- **Directory** of a URL: its path up to and including the last `/`.

## Surfaces touched

| Layer | Files |
|---|---|
| Migrations | `migrations/{postgresql,sqlite}/008_segment_copies.{up,down}.sql`; `crates/rpodder-db/src/lib.rs`: `"008_segment_copies"` appended to `MIGRATIONS` (the `migrations!` macro includes both `.up.sql` files) |
| Core | `crates/rpodder-core/src/types.rs` (`EpisodeCopy`, `CopyPiece`, `CopySlot`, `NewCopy`, `StoredCopy`, constants, `EpisodeCopy::translate`); `crates/rpodder-core/src/repo.rs` (`CopyRepo`) |
| DB | new `crates/rpodder-db/src/sqlite_copies.rs` (`impl CopyRepo for SqliteRepo`) and `postgres_copies.rs` (`impl CopyRepo for PgRepo`), declared in `lib.rs` like `sqlite_analysis`; `with_repo!` dispatches to them unchanged |
| Audio | new `crates/rpodder-audio/src/copies.rs`; `lib.rs` (`pub mod copies`); `matching.rs` (`pair_offsets(…, max)`, `pub(crate) fn copy_runs`, `is_eligible` `pub(crate)`); `segments.rs` (`merge_slots`, `pub(crate) fn nearest_silence`); `time.rs` (`items_to_ms`); `testkit.rs` (`digital_silence`, `insert_clip`) |
| Feed | `crates/rpodder-feed/src/media.rs` (`MediaFetcher::resolve`) |
| Server | new `analysis/copy_queue.rs` (always compiled; `#![cfg_attr(not(feature = "audio-analysis"), allow(dead_code))]`, the pattern `analysis/mod.rs` uses); new `analysis/copies.rs` (under `audio-analysis`, like `worker.rs`); `analysis/mod.rs` (modules; `start` takes the queue); `analysis/worker.rs` (`Worker` holds the queue; `run_once` order; `analyse` calls `copies.forget`; `DeriveJob.slots`; `derive_and_write`); `analysis/metrics.rs` (`record_copy_result`); `state.rs` (`AppState.copies`); `main.rs`; `routes/segments.rs` |
| Web | `web/src/lib/api.ts`, `segments.ts`, `player.svelte.ts`, `components/SkipPopover.svelte`, `components/MiniPlayer.svelte` |
| Tests | unit tests in `copies.rs` (audio and server), `segments.rs`, `time.rs`, `copy_queue.rs`, `rpodder-core`; copy repo tests appended to `crates/rpodder-db/tests/analysis_repo.rs`; `crates/rpodder-server/src/tests/analysis/copies.rs`; `tests/analysis.rs` (`mod copies`); `tests/mod.rs` (`TestApp.copies`); `tests/analysis/worker.rs` (helpers `pub(super)`, `worker` takes the queue); `tests/auth_hardening.rs`, `tests/analysis/reports.rs` (`AppState` literals); `web/src/lib/segments.test.ts`; `tests/docker/mock-rss.py`, `tests/docker/tests/12_segments.sh` |
| Docs | see "Docs" |

No new dependency, no new configuration variable, no change to existing tables or queries.

## Constants

`rpodder-core/src/types.rs` (used by the route without the `audio-analysis` feature):

| Name | Value | Meaning |
|---|---|---|
| `COPY_TOLERANCE_MS` | 2 000 | Two lengths within this are the same copy length (PRD FR-26). |
| `COPY_MIN_SEGMENT_MS` | 5 000 | Shortest translated segment; equals `AlgoParams::V1.min_segment_ms` (test in `rpodder-audio`). |
| `MAX_COPY_DURATION_MS` | 21 600 000 | Longest accepted `duration_ms` (6 h, the decoder's limit). |
| `MAX_COPIES_PER_EPISODE` | 4 | Copies kept per episode; older ones are evicted. |
| `COPY_QUEUE_MAX` | 20 | Copy requests queued or running; beyond it, `busy`. |
| `COPY_NEGATIVE_TTL_MINUTES` | 60 | How long an unsuccessful outcome is remembered per (episode, length, URL). |
| `MAX_COPY_URL_LEN` | 2 048 | Longer `copy_url` values are ignored. |

`rpodder-audio/src/copies.rs` (part of `ALGO_VERSION` 1, not stored):

| Name | Value | Meaning |
|---|---|---|
| `COPY_OFFSETS` | 16 | Offsets scanned (each slot of a new length adds one). |
| `MIN_SHARED_SHARE` | 0.5 | Pieces must cover this share of the shorter copy. |
| `SAME_OFFSET_ITEMS` | 2 | Offsets, gap lengths or overlaps within this many items count as equal. |
| `MIN_ELIGIBLE_SHARE` | 0.3 | A same-offset gap with fewer eligible items is silence, not a slot. |
| `MAX_MATCH_SHARE` | 0.5 | A same-offset gap where this share of eligible items match is the same audio. |
| `SLOT_EDGE_SLACK_MS` | 1 000 | Inward move of a slot edge with no silence to snap to. |
| `SLOT_CONFIDENCE` | 0.95 | Confidence of a slot. |

## Alignment (`rpodder-audio`)

### `matching.rs`

- `pair_offsets(a, a_energy, b, b_energy, p, max: usize)`: today's body with
  `p.offsets_per_pair` replaced by `max`; `match_pair` passes `p.offsets_per_pair`.
- New (`Scored`, `scan_offset`, `dedupe` stay private):

  ```rust
  /// Runs shared by two copies of one episode: the best `max_offsets` offsets, each scanned at
  /// ±PAIR_OFFSET_NEIGHBOURS with no upper run length, deduplicated. No rerun rejection.
  pub(crate) fn copy_runs(a: &[u32], a_energy: &[u8], b: &[u32], b_energy: &[u8], p: &AlgoParams, max_offsets: usize) -> Vec<Run>
  ```

  Body: `let q = AlgoParams { max_run_ms: i64::MAX, ..*p };` then, as in `match_pair`, every
  offset of `pair_offsets(a, ae, b, be, &q, max_offsets)` and its neighbours through
  `scan_offset(…, items_for_ms(q.min_run_ms), &q)`, keeping `kept` (`too_long` stays empty);
  return `dedupe(kept)` (which drops a run overlapping a stronger one by more than half of the
  shorter, and sorts by `(a_start, b_start)`).
- `is_eligible` becomes `pub(crate)` (`key` is already public).

### `segments.rs`

- `pub(crate) fn nearest_silence(edge_ms, energy, prefer_later, p) -> Option<i64>`: the body of
  `snap_edge`, returning `None` when no silent hop lies within `snap_ms`; `snap_edge` becomes
  `nearest_silence(…).unwrap_or(edge_ms)`.
- `merge_slots` (below).

### `time.rs`

`pub fn items_to_ms(delta: i64) -> i64`: `delta × HOP × 1000 / SAMPLE_RATE`, rounded half away from
zero, signed.

### `copies.rs`

```rust
pub struct CopyInput<'a> { pub fingerprint: &'a [u32], pub energy: &'a [u8], pub duration_ms: i64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece { pub start_ms: i64, pub end_ms: i64, pub offset_ms: i64 }

#[derive(Clone, Debug, PartialEq)]
pub struct CopyAlignment {
    pub pieces: Vec<Piece>,               // analysed-copy time, sorted
    pub primary_slots: Vec<(i64, i64)>,   // analysed-copy time, sorted
    pub copy_slots: Vec<(i64, i64)>,      // copy time, sorted
}

impl CopyAlignment {
    /// One piece with |offset_ms| ≤ items_to_ms(SAME_OFFSET_ITEMS) and no slots: the same file.
    pub fn is_identity(&self) -> bool;
}

/// `None` when the pieces cover less than MIN_SHARED_SHARE of the shorter copy.
pub fn align_copies(primary: &CopyInput, copy: &CopyInput, p: &AlgoParams) -> Option<CopyAlignment>;
```

Side `a` is the analysed copy, side `b` the copy; item offsets are `b_item − a_item`.

1. **Runs.** `copy_runs(a, ae, b, be, p, COPY_OFFSETS)`.
2. **Chain.** Keep the subset of runs increasing on both sides with the largest total
   `a_end − a_start`: dynamic programming over the runs in `(a_start, b_start)` order, O(n²). A run
   may follow another when its `a_start ≥ prev.a_end − SAME_OFFSET_ITEMS` and its
   `b_start ≥ prev.b_end − SAME_OFFSET_ITEMS` (runs found at neighbouring offsets can overlap by an
   item or two at a boundary). After the chain is chosen, each run that overlaps the previous one
   on either side has its start moved forward on both sides by the larger of the two overlaps.
   Ties: the lexicographically smallest list of indices. Content keeps its order under DAI; the
   chain drops stray matches such as the same ad in two slots.
3. **Pieces.** For each chain run `R`: `start_ms = run_start_ms(R.a_start)`,
   `end_ms = run_end_ms(R.a_end, a.len(), primary.duration_ms)`,
   `offset_ms = items_to_ms(R.b_start as i64 − R.a_start as i64)`.
4. **Coverage.** `None` if there are no runs, or if `Σ (end_ms − start_ms)` is under
   `MIN_SHARED_SHARE × min(primary.duration_ms, copy.duration_ms)`.
5. **Gaps.** With chain runs `R0 … Rn` and pieces `P0 … Pn`:

   | Gap | Analysed side | Copy side | "Same" if | Item offset `o` |
   |---|---|---|---|---|
   | leading | `[0, P0.start_ms)` | `[0, P0.start_ms + P0.offset_ms)` | `|R0.b_start − R0.a_start| ≤ SAME_OFFSET_ITEMS` | `R0.b_start − R0.a_start` |
   | between `Pi`, `Pi+1` | `[Pi.end_ms, Pi+1.start_ms)` | `[Pi.end_ms + Pi.offset_ms, Pi+1.start_ms + Pi+1.offset_ms)` | `|oi+1 − oi| ≤ SAME_OFFSET_ITEMS` | `oi = Ri.b_start − Ri.a_start` |
   | trailing | `[Pn.end_ms, primary.duration_ms)` | `[Pn.end_ms + Pn.offset_ms, copy.duration_ms)` | `|(a.len() − Rn.a_end) − (b.len() − Rn.b_end)| ≤ SAME_OFFSET_ITEMS` | `Rn.b_start − Rn.a_start` |

   A side whose end is not after its start is empty.
6. **Slots.** Not "same": each non-empty side is a slot. "Same": the sides hold either the same
   audio the scan missed (silence, a music bed) or two ads of equal length. Over the analysed
   side's items `i` (`[0, R0.a_start)`, `[Ri.a_end, Ri+1.a_start)` or `[Rn.a_end, a.len())`),
   skipping any `i` whose `j = i + o` falls outside `[0, b.len())`, count the eligible items
   (`is_eligible(a, ae, i, p)`) and among them the matches
   (`(a[i] ^ b[j]).count_ones() ≤ p.max_bit_errors`). No slot if eligible items are under
   `MIN_ELIGIBLE_SHARE` of the side's items, or matches reach `MAX_MATCH_SHARE` of the eligible
   ones; otherwise both non-empty sides are slots.
7. **Edges.** Run edges sit up to about 1 s inside the shared audio, so a gap reaches up to 1 s into
   content on each side. Each interior edge (not 0, not the side's duration) of a slot on either
   side goes to `nearest_silence` of that side's energy (`prefer_later` false for a start, true for
   an end). Then a start moves later and an end earlier: by `p.inward_ms` after a snap, by
   `SLOT_EDGE_SLACK_MS` when there was no silent hop.
8. **Limits.** Drop slots shorter than `p.min_segment_ms` or longer than `p.max_segment_ms`. If a
   side's slots sum to more than `p.max_skippable_share × duration`, drop all of that side's slots.

Cost: one call is one `match_pair`-sized job with 16 offsets instead of 8: a position map and an
offset histogram over the eligible items of two copies (about 87 000 items each for 3 h; a few MB),
on the low-priority analysis thread. The analysis job already runs up to 19 `match_pair` calls per
episode.

### Merging primary slots into the analysed copy's segments

```rust
/// Adds `slots` as Kind::Ad with SLOT_CONFIDENCE: slots are clamped to [0, duration_ms] and merged
/// where they overlap or touch; slots outside [min_segment_ms, max_segment_ms] are dropped; each
/// derived segment loses the parts a slot covers (a part shorter than min_segment_ms is dropped);
/// then `apply_cap`, then sort by start.
pub fn merge_slots(derived: Vec<DerivedSegment>, slots: &[(i64, i64)], duration_ms: i64, p: &AlgoParams) -> Vec<DerivedSegment>;
```

Slots are merged even while the podcast is learning: they come from two copies of one episode, not
from other episodes. They are real segments of the analysed copy, so they also reach `has_segments`
and the chapters mirror. They only change that episode's own segments: matches between episodes
come from fingerprints, which slots don't touch.

### Translating segments onto a copy (`rpodder-core`)

```rust
impl EpisodeCopy {
    /// [start_ms, end_ms) of the analysed copy on this copy's timeline: the longest overlap with a
    /// single piece (ties: the earlier piece), moved by its offset and clamped to
    /// [0, self.duration_ms]. None when nothing overlaps or the result is shorter than min_ms.
    pub fn translate(&self, start_ms: i64, end_ms: i64, min_ms: i64) -> Option<(i64, i64)>;
}
```

A segment inside a primary slot overlaps no piece and disappears from the copy: that ad is not in
it.

## Data (`008_segment_copies`)

SQLite (`up`):

```sql
CREATE TABLE IF NOT EXISTS episode_copies (
    id             TEXT PRIMARY KEY NOT NULL,
    episode_id     TEXT NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    fingerprint_id INTEGER NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    duration_ms    INTEGER NOT NULL,
    pieces         TEXT NOT NULL,   -- JSON [[start_ms, end_ms, offset_ms], ...]
    primary_slots  TEXT NOT NULL,   -- JSON [[start_ms, end_ms], ...]; [] unless fetched from the own URL
    copy_slots     TEXT NOT NULL,   -- JSON [["<uuid>", start_ms, end_ms], ...]
    created_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_copies_episode ON episode_copies (episode_id);
CREATE INDEX IF NOT EXISTS idx_episode_copies_fingerprint ON episode_copies (fingerprint_id);
```

PostgreSQL (`up`): the same, with `UUID` for `id` and `episode_id`, `BIGINT` for `fingerprint_id`
and `duration_ms`, `TEXT` for the JSON columns (parsed in Rust, as in SQLite), `TIMESTAMPTZ
created_at`. `down` on both: `DROP TABLE IF EXISTS episode_copies;`.

Only aligned, non-identity copies are stored, at most `MAX_COPIES_PER_EPISODE` per episode, one per
length (see `store_copy`). Purge, pruning and re-analysis delete copies through the
`fingerprint_id` cascade (foreign keys are enforced on SQLite by `Db::connect`).

## Core types and repo

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyPiece { pub start_ms: i64, pub end_ms: i64, pub offset_ms: i64 }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopySlot { pub id: Uuid, pub start_ms: i64, pub end_ms: i64 }

pub struct EpisodeCopy {
    pub id: Uuid,
    pub episode_id: Uuid,
    pub fingerprint_id: i64,
    pub duration_ms: i64,
    pub pieces: Vec<CopyPiece>,
    pub primary_slots: Vec<(i64, i64)>,
    pub copy_slots: Vec<CopySlot>,
    pub created_at: DateTime<Utc>,
}

pub struct NewCopy {    // the copy id is assigned by store_copy (UUID v7); slot ids by the caller (UUID v7)
    pub episode_id: Uuid,
    pub fingerprint_id: i64,
    pub duration_ms: i64,
    pub pieces: Vec<CopyPiece>,
    pub primary_slots: Vec<(i64, i64)>,
    pub copy_slots: Vec<CopySlot>,
}

pub struct StoredCopy { pub id: Uuid, pub removed_slots: bool }
```

JSON is written and read with `serde_json` in the repo; a row that fails to parse is skipped and
logged with its id.

`CopyRepo` (new trait in `repo.rs`):

| Method | Behaviour |
|---|---|
| `store_copy(copy: &NewCopy, now) -> Option<StoredCopy>` | One transaction. `None` if no `episode_fingerprints` row has `id = fingerprint_id`. Otherwise: delete the episode's copies whose `duration_ms` is within `COPY_TOLERANCE_MS` of the new one (a newer copy of that length replaces the old), except that a copy without primary slots never replaces one with primary slots; insert; then delete the episode's copies beyond `MAX_COPIES_PER_EPISODE`: the new copy always stays, and among the others copies with primary slots are kept first, then the newest (by `created_at`, then `id`). `removed_slots` is true when a deleted copy had non-empty `primary_slots`. A listener's copy therefore never pushes out the server's own copy that carries the analysed copy's slot ads. |
| `copies_for_episode(episode_id) -> Vec<EpisodeCopy>` | Newest first. |
| `primary_slots(episode_id) -> Vec<(i64, i64)>` | The `primary_slots` of the episode's copies, concatenated (`merge_slots` merges them). |
| `analysed_content_length(episode_id) -> Option<i64>` | `content_length` of the episode's fingerprint (can be NULL). |

Copy slots keep their ids for as long as their copy exists. A copy replaced by a newer one of the
same length brings new slot ids (accepted: on a host that changes ads per request the player may see
a slot re-armed after a replacement).

## Copy queue (`analysis/copy_queue.rs`, always compiled)

```rust
pub struct CopyRequest {
    pub episode_id: Uuid,
    pub podcast_id: Uuid,
    pub mime: Option<String>,          // the episode's mimetype, the decoder hint
    pub duration_ms: i64,
    pub copy_url: Option<String>,
}
pub enum CopyState { Pending, Unavailable(&'static str) }

#[derive(Default)]
pub struct CopyQueue(std::sync::Mutex<Inner>);
// Inner { queue: VecDeque<CopyRequest>,
//         in_flight: Vec<(Uuid, i64)>,                                   // queued or running
//         failures: HashMap<Uuid, Vec<(i64, Instant, &'static str)>> }   // episode → (duration_ms, expiry, reason)

/// Returned by `pop`. `finish` consumes it; a guard dropped without `finish` (a panic) records
/// `failed` with no remembered failure.
pub struct InFlight { queue: Arc<CopyQueue>, episode_id: Uuid, duration_ms: i64, done: bool }

impl CopyQueue {
    /// Pending when an in-flight entry of the episode is within COPY_TOLERANCE_MS of duration_ms;
    /// else Unavailable(reason) when an unexpired failure is; else None.
    pub fn state(&self, episode_id: Uuid, duration_ms: i64, now: Instant) -> Option<CopyState>;
    pub fn len(&self) -> usize;                       // in-flight entries
    /// False when len() ≥ COPY_QUEUE_MAX or an in-flight entry matches (within tolerance): the
    /// request (and its copy_url) is dropped, since the same length is already being fetched.
    pub fn push(&self, req: CopyRequest) -> bool;
    pub fn pop(self: &Arc<Self>) -> Option<(CopyRequest, InFlight)>;
    /// Drops the episode's failures (called after a new fingerprint of the episode is stored).
    pub fn forget(&self, episode_id: Uuid);
}

impl InFlight {
    /// Removes the in-flight entry; Some(reason) records a failure until now + COPY_NEGATIVE_TTL
    /// (replacing one within tolerance). Expired failures of the episode are dropped here.
    pub fn finish(mut self, remember: Option<&'static str>, now: Instant);
}
```

A remembered failure lasts `COPY_NEGATIVE_TTL` and is keyed by the episode, the length (within
`COPY_TOLERANCE_MS`) and a hash of the request's `copy_url` (none for a request without one; the
URL itself is never kept). A request sees only failures recorded for its own URL key, so a false
`duration_ms` or a bad URL from one listener never blocks another listener of the same length, and
reopening an episode with the same URL does not download the same copy again. A `daily_cap` applies
to every request of the episode and length. In-flight requests stay keyed by episode and length
(one download per length at a time). `finish` releases the in-flight entry and records the failure
under one lock, and drops the expired failures of every episode. `push` returns `Queued`, `InFlight` (answered `pending`) or `Full` (answered
`busy`).

`AppState` gains `copies: Arc<CopyQueue>`, created in `main.rs` and passed to `analysis::start`,
which hands it to every `Worker` (`Worker::new` gains the parameter). Each `TestApp` has its own
queue, so parallel tests never share one. Nothing is persisted: after a restart the queue is empty
and the player's next poll queues its request again. The analysis already assumes one process
(`MATCH_LOCK`; `docs/ARCHITECTURE.md`: "one process-wide lock"). With several instances on
PostgreSQL two of them could each run the same request once: duplicate work, same result.

## Copy request processing (`analysis/copies.rs`)

`Worker::run_once(now)` starts with `if let Some((req, in_flight)) = self.copies.pop() { … return
Ok(true) }`, before `max_priority` and the analysis claim: build a `Clock` as for analysis jobs,
`let (result, remember) = process_copy(&req, &clock).await;`, then `in_flight.finish(remember,
Instant::now())`, log `info!(episode_id, podcast_id, result, "copy request finished")` and call
`metrics::record_copy_result(result)`. Copy requests therefore run before the start delay (the loop
wakes on `notify_work()` like for analysis jobs) and before queued analysis jobs, but not before a
running one: with the default single worker a listener waits at most for the analysis in progress
(its download is bounded by the 30-minute timeout; typically a minute or two), then for the copy's
own download and alignment. Each of the `RPODDER_ANALYSIS_WORKERS` workers can run one copy request
at a time. `copies.rs` uses `const P: AlgoParams = AlgoParams::V1;` and the worker's `db`, `s`,
`fetcher`, `thread`, `account` and `recompute` (made `pub(super)`). After `store_and_link` stores a
new fingerprint, `analyse` calls `self.copies.forget(episode_id)`.

`process_copy(req, clock) -> (&'static str, Option<&'static str>)` returns the result and what to
remember. Any `Err` from a repo call, from `recompute` (`StepError`) or from the analysis thread is
logged with the episode id and returns `failed`.

| Step | Check | Result | Remembered (no `copy_url` / with `copy_url`) |
|---|---|---|---|
| 1 | `self.s.daily_cap_bytes` is `Some(cap)` and `AnalysisRepo::usage_for(today)` ≥ `cap` (as in `Worker::max_priority`) | `daily_cap` | yes / yes |
| 2 | Episode or podcast gone | `gone` | no / no |
| 2 | Not from a feed read (`from_feed`) or primary URL not analysable (`is_analysable` on the primary URL, as `load_target` does) | `failed` | yes / no |
| 3 | No retained fingerprint, or it does not decode | `failed` | yes / no |
| 4 | `copy_url` rejected by the URL check | continues with the primary URL; the result below becomes `rejected_url` unless it is `matched` | — |
| 5 | Download or decode error | `failed` | yes / no |
| 6 | `align_copies` → `None` | `not_aligned` | yes / no |
| 6 | `is_identity()` | `same_copy` when the server downloaded the player's `copy_url`; otherwise `different_copy` (the server only got the analysed copy again, which says nothing about the player's file) | yes |
| 7 | `store_copy` → `None` (fingerprint replaced meanwhile) | `failed` | yes / no |
| 8 | Stored, `|duration − req.duration_ms| ≤ COPY_TOLERANCE_MS` | `matched` | no / no |
| 8 | Stored, another length | `different_copy` | yes / no |

There is no subscriber check: a copy request comes from a listener who passed the visibility check
and plays the episode (as priority-1 analysis jobs do).

1. **Daily cap.** As in the table. Copy bytes count against the same cap as analysis.
2. **Target.** `EpisodeRepo::find_by_id`, `PodcastRepo::find_by_id`, `from_feed`, and the primary
   URL from `EpisodeRepo::primary_urls` filtered by `is_analysable(episode.mimetype, url)`.
3. **Analysed copy.** The episode's `FingerprintMeta` from `fingerprints_for_podcast(podcast_id)`;
   `load_fingerprint(meta.id)` → `FingerprintData { fingerprint: Vec<u8>, energy: Vec<u8>, .. }`;
   `decode_fingerprint(&data.fingerprint)` → `Vec<u32>`.
4. **Which URL.** `url` = the primary URL, `own_choice = true`. If `req.copy_url` is set:
   `fetcher.resolve(primary)` gives `own`; if `copy_url` passes the URL check against `own`,
   `url = copy_url` and `own_choice = (copy_url == own)`; otherwise (or when `resolve` fails) the
   primary URL stays, `own_choice = true`, and the result is reported as `rejected_url` (logged at
   `debug` without URLs).
5. **Download.** `download_and_fingerprint(fetcher, thread, url, req.mime.as_deref(), s)`,
   unchanged; the decoder also uses `url`'s extension, as for any enclosure. Its `Ok` value is a
   `Fingerprinted { fingerprint: Vec<u32>, energy: Vec<u8>, duration_ms: i64, .. }`. Bytes are
   accounted with `account`.
6. **Align** on the analysis thread: `align_copies(&CopyInput { fingerprint: &decoded, energy:
   &data.energy, duration_ms: meta.duration_ms }, &CopyInput { fingerprint: &f.fingerprint,
   energy: &f.energy, duration_ms: f.duration_ms }, &P)`.
7. **Store** under `MATCH_LOCK`: `store_copy` with the pieces, the primary slots (only when
   `own_choice`, else `[]`) and the copy slots, each slot with `Uuid::now_v7()`. If the stored
   copy has primary slots or `removed_slots` is true, `recompute(&BTreeSet::from([meta.id]),
   clock)` under the same lock.
8. **Outcome.** As in the table. A `different_copy` copy stays stored: it is valid, another
   listener may have it, and its slots already help.

**URL check** (a pure function in `copies.rs`, unit-tested): before parsing, reject a `copy_url`
whose text contains `%2f` or `%5c` (any case) or a `/./`, `/../` segment, or ends with `/..`.
Then both must parse as `http`/`https` URLs, `copy_url` without user info, with the same scheme,
the same host (ASCII case-insensitive), the same port (explicit or default) and the same directory.
The fragment is ignored; the query is kept and downloaded as is. Redirects after `copy_url` follow
the media fetcher's per-hop rules (no private addresses, at most its redirect limit), as for any
enclosure. What this check protects is the server's download on a listener's behalf: only files the
feed's own redirect chain points next to. Shared segments are protected by decision 5 instead.

`MediaFetcher::resolve(url) -> Result<String, FetchError>` (`rpodder-feed/src/media.rs`): the
first-URL check, then a `HEAD` through the same client (same per-hop checks and redirect limit).
Returns `response.url().to_string()` for a 2xx, else `FetchError::Status`. A host that refuses
`HEAD` makes the copy URL unusable (`rejected_url`, the primary URL is downloaded).

Derive path: `DeriveJob` gains `slots: Vec<(i64, i64)>`; `recompute` fills it with
`primary_slots(episode_id)`; `derive_transient` passes an empty list (a transient episode has no
fingerprint, so no copies); `derive_and_write` applies
`merge_slots(segments, &j.slots, j.duration_ms, &P)` after `derive_segments`. Recomputes triggered
by other episodes' analyses keep the primary slots, and `stable_segments` keeps their ids within
±1 s; a slot whose edges move further gets a new id, and `replace_for_episode` deletes the old row
with its reports. The episode's own re-analysis replaces its fingerprint, which deletes its copies:
its slot ads go with them until a listener's copy request brings them back. A pruned episode keeps
its last segments and is no longer recomputed (as today); an `ALGO_VERSION` bump re-analyses, so
copies go as with any re-analysis.

## API

`GET /api/2/me/segments?podcast=<url>&episode=<url>&duration_ms=<int>&copy_url=<url>&copy_bytes=<int>`
(an rpodder endpoint, not gpodder; additive). `SegmentsQuery` gains `duration_ms`, `copy_url` and
`copy_bytes` as `Option<String>`, parsed leniently: a value that does not parse, or is out of range,
is ignored (never a 400).

- `duration_ms`: the player's duration, valid in `1..=MAX_COPY_DURATION_MS`.
- `copy_url`: the final URL of the player's source, at most `MAX_COPY_URL_LEN`. The application
  never logs, stores or returns it; it lives in the in-memory request only.
- `copy_bytes`: that URL's `Content-Length`, ≥ 1.

The response gains `copy`: `null`, or `{"status": "matched" | "pending" | "unavailable", "reason":
null | "same_copy" | "different_copy" | "rejected_url" | "not_aligned" | "daily_cap" | "failed" |
"busy"}`. Every segment gains `reportable` (true for the analysed copy's segments, false for copy
slots). The disabled response carries `"copy": null`.

In `routes/segments.rs`, `me_segments` computes `job`, `segments`, `states` and `status` as today,
then calls `copy_outcome(&state, user_id, &podcast, &episode, job.as_ref(), &params) ->
Result<Option<CopyOutcome>, StatusCode>`, with `params: &SegmentsQuery` and `enum CopyOutcome {
Matched(EpisodeCopy), Pending, Unavailable(&'static str) }`. It returns `None` unless `d` is valid,
`job` is `Some` with status `Done` (API `done` or `learning`), `a = job.analysed_duration_ms` is
`Some`, and `|d − a| > COPY_TOLERANCE_MS`. Then, with `now = Instant::now()`:

```rust
if copy_bytes.is_some() && copy_bytes == analysed_content_length(episode.id) { Unavailable("same_copy") }
else if let Some(c) = closest(copies_for_episode(episode.id), d) { Matched(c) }
else if let Some(s) = state.copies.state(episode.id, d, now) { s }                  // Pending or Unavailable(reason)
else if state.copies.len() >= COPY_QUEUE_MAX || !limiter::try_take(user_id, now) { Unavailable("busy") }
else {
    state.copies.push(CopyRequest { episode_id: episode.id, podcast_id: podcast.id,
        mime: episode.mimetype.clone(), duration_ms: d, copy_url });
    notify_work(); Pending                                                           // push false (a race) → Pending too
}
```

`fn closest(copies: Vec<EpisodeCopy>, d: i64) -> Option<EpisodeCopy>`: the copy with the smallest
`|duration_ms − d|` within `COPY_TOLERANCE_MS`; ties go to the newest (the list is newest first).
`same_copy` is the player measuring the analysed file differently (a VBR estimate); the worker
reaches the same answer from an identity alignment when `copy_bytes` is missing or the fingerprint
has no `content_length`. The limiter is the existing per-user one (`PROMOTIONS_PER_HOUR` = 10),
shared with priority promotions; a refused `try_take` consumes nothing. When the fingerprint was
pruned but the job is `Done`, the request is queued and ends `failed`.

Response with `Matched(c)`:

- `analysed_duration_ms` = `c.duration_ms`;
- `segments` = each analysed-copy segment (`list_for_episode`) through
  `c.translate(start, end, COPY_MIN_SEGMENT_MS)`, keeping id, kind, confidence and report flags
  (`report_states`, called as today with the analysed segments), plus each copy slot as
  `{id, start_ms, end_ms, kind: "ad", confidence: 0.95, reported_by_me: false, suppressed: false,
  reportable: false}`, sorted by `start_ms`;
- `algo_version` as today (first analysed segment, else `null`).

Otherwise `analysed_duration_ms` and `segments` are as today. A report on a copy slot's id gets 404
(no such segment); the player never sends one.

## Web player

`api.ts`:

```ts
export type CopyStatus = 'matched' | 'pending' | 'unavailable';
export interface CopyInfo { status: CopyStatus; reason: string | null }
export interface CopyProbe { url: string; bytes: number | null }
// SegmentsResponse gains `copy: CopyInfo | null`; Segment gains `reportable: boolean` (always sent
// by the server; the popover hides the report button only on `=== false`).
export async function getSegments(podcastUrl: string, episodeUrl: string, durationS = 0, probe: CopyProbe | null = null): Promise<SegmentsResponse | null>
// &duration_ms=round(durationS*1000) when durationS is finite and > 0; with it &copy_url and
// &copy_bytes (bytes only when not null) when probe is set
export async function probeCopy(src: string): Promise<CopyProbe | null>
// null when the page is https: and src is http: (mixed content). Else
// fetch(src, {method: 'HEAD', mode: 'cors', credentials: 'omit', redirect: 'follow', cache: 'no-store'})
// with a 10 s AbortController; on a 2xx: {url: r.url, bytes: Number(r.headers.get('content-length')) || null};
// otherwise or on any error, null.
```

`segments.ts` (pure, tested):

- `shouldPoll(r: SegmentsResponse): boolean` replaces `shouldPoll(status)`: true for `queued`,
  `running`, `learning`, `r.copy?.status === 'pending'`, or an `unavailable` copy with reason
  `busy` (the next poll may find room; a refused limiter token costs nothing).
- `mismatchKnown(r: SegmentsResponse | null, mediaDuration: number): boolean`: `r` is `done` or
  `learning` and `durationMatches(mediaDuration, r.analysed_duration_ms) === false`.
- `shouldAskCopy(r, mediaDuration, copyAsked): boolean`: `!copyAsked && mismatchKnown(r,
  mediaDuration) && r.copy === null`.
- `statusLabel(r, durationOk, pollingStopped = false)`: for `done` or `learning` with
  `durationOk === false` and a non-null `r.copy`:
  - `pending`, not `pollingStopped` → "Matching markers…", title "This copy has different ads;
    matching it to the analysed one";
  - `pending`, `pollingStopped` → "Markers hidden", title "Matching this copy is taking long;
    reopen the episode to try again";
  - `unavailable` → "Markers hidden", title by reason: `same_copy` "This player measures this
    file's length differently"; `different_copy` "The server got a different copy than this
    player"; `rejected_url` "The server couldn't use this player's copy"; `not_aligned` "This copy
    doesn't match the analysed one"; `daily_cap` "Today's analysis limit is reached"; `busy` "Too
    many requests; trying again"; otherwise "This copy differs from the analysed one".

  Every other case is unchanged. With `matched` the duration matches and `done` shows the summary,
  titled "Recurring segments found by audio analysis, matched to this copy".

**Status LED** (added after the user tried RC4, designed with the `impeccable` skill; the user
asked for a visual signal of background work instead of text): a pure `statusLed(r, durationOk,
pollingStopped, copyUnanswered) -> 'working' | 'hidden' | 'error' | null` in `segments.ts` drives a
12 px light on the skip (scissors) button, `.status-led` in `web/src/app.css`: a breathing brass dot
while the server works (queued, running, a mismatch not answered yet, a pending copy, a `busy`
retry), a hollow ink ring when the markers are hidden, a danger square when the episode can't be
analysed, nothing otherwise; under `prefers-reduced-motion` the dot holds still. The button's
`aria-label` and `title` carry the status words, the popover shows the light before its status line,
and the mini player keeps one `sr-only` `aria-live` region instead of the visible label. The phone's
docked bar has no skip button, so the light sits on the cover's corner. A mismatch whose copy is not
answered yet shows "Matching markers…"; `copyUnanswered` (a response to a request that carried the
duration, with no `copy`) turns it into "Markers hidden".

`player.svelte.ts`:

- New fields: `#analysisSeq = 0`, `#analysisApplied = 0`, `#copyAsked = false`,
  `#probe: Promise<CopyProbe | null> | null = null`, and public `analysisPollingStopped =
  $state(false)`. `#clearAnalysis` resets `#copyAsked`, `#probe` and `analysisPollingStopped`.
- Both `#refreshAnalysis(ag, ep, first)` and `refreshAnalysisNow()` (after a report) build their
  request the same way: `const seq = ++this.#analysisSeq`; once `#copyAsked` is set, every request
  sends `this.mediaDuration` and the probe, `probe = await (this.#probe ??= probeCopy(this.#src))`
  (the source the element actually plays, after any http → https upgrade; one probe per episode
  load); before that, no duration. Then `getSegments(ep.podcastUrl, ep.url, sent, probe)`. A
  response applies only if `ag === this.#analysisGen && seq > this.#analysisApplied`; then
  `this.#analysisApplied = seq`. Sending the duration does not depend on the last response, so a
  matched copy stays matched on later requests.
- `#maybeAskCopy()`: when `shouldAskCopy(this.analysis, this.mediaDuration, this.#copyAsked)`, set
  `#copyAsked = true`, clear `#analysisTimer` and call `#refreshAnalysis(this.#analysisGen, ep,
  true)`. It runs after every applied response and in `#mirrorDuration` whenever `mediaDuration`
  changes to a known value, so it fires once per load, whichever comes last: the analysis response,
  the first duration, or a revised VBR estimate that turns a match into a mismatch.
- After applying a response in `#refreshAnalysis`: `again = shouldPoll(result)`; when `again` holds
  but `POLL_MAX_MS` has passed, set `analysisPollingStopped = true` and stop. The paused-tick branch
  uses `shouldPoll(this.analysis)`.
- "Segments arrived" (`had`) compares `visibleSegments(…).length` before and after, so a matched
  copy re-evaluates a playhead already inside a segment.

Callers to update: `shouldPoll` in `player.svelte.ts` (the fetched branch and the paused-tick
branch); `statusLabel` in `SkipPopover.svelte` (line 24) and `MiniPlayer.svelte` (line 30), which
pass `player.analysisPollingStopped`; the existing `shouldPoll` cases in `segments.test.ts`, which
take responses. `SkipPopover.svelte` hides "Don't skip this" when `s.reportable === false`. After
`analysisPollingStopped` nothing rechecks until the episode is opened again. `player.svelte.ts` has
no unit harness; its decisions (`shouldAskCopy`, `shouldPoll`, `mismatchKnown`) are pure functions
in `segments.ts`, and the browser walkthrough covers the wiring.

## Auth and ownership

The route stays in the `require_auth_layer` group. `find_episode` keeps the visibility rule (404 for
an unknown episode or a private-looking feed the user doesn't subscribe to), so a copy request only
exists for an episode the user may see. Copies carry no user id; their results are shared like
segments (PRD FR-17).

`duration_ms`, `copy_url` and `copy_bytes` are untrusted. What a user can trigger is bounded by the
per-user limiter (10 requests per hour), the queue cap (20), one request per (episode, length) in
flight, the failure memory of server-chosen URLs, the daily byte cap and the per-transfer rate limit.
A listener's URL can shape only the copy that listener (and others of the same length) receives;
the analysed copy's segments change only from the server's own URL (decision 5). Copy bytes share
the analysis daily cap: on an instance with open registration, many accounts could spend it and
pause analysis until midnight UTC. That is the same exposure as priority promotions today and fits
the PRD's load (1–10 household users); a separate budget is a follow-up.

## gpodder compatibility

No gpodder endpoint changes. The chapters mirror, `has_segments` and the Simple API serve the
analysed copy (its segments include primary slots).

## Privacy and publishers

The application never logs, stores or returns `copy_url`. As a query parameter, like the `podcast`
and `episode` URLs this endpoint already takes, it can appear in a reverse proxy's access log; that
is the existing exposure of this endpoint, accepted for the same reason. A copy request downloads
either the feed's primary URL or a URL in the same directory of the same host the feed's redirects
lead to, with the same media fetcher (honest User-Agent, no forwarded headers). Nothing reaches the
directory.

What a copy request costs the publisher: with a `copy_url`, one `HEAD` through the feed's trackers
for `resolve`; then one download (of the copy URL directly, or of the primary URL through the
trackers), which may count as a download and an ad impression. The browser's probe is one more
`HEAD` through the trackers per episode load. All of it happens only when a listener's copy does
not match.

## Build variants and footprint

- `--no-default-features`: the route compiles without `rpodder-audio` (`copy_queue.rs`, the
  constants and `translate` don't need it; `copy_queue.rs` allows `dead_code` there); with the
  feature off, `analysis::enabled` is false and the response is `disabled`. `copies.rs` sits under
  the same gate as `worker.rs`.
- Memory: at most 20 requests; failure entries are small and expire after an hour.
- After a restart, queued requests come back with the next polls and run without the start delay:
  up to `RPODDER_ANALYSIS_WORKERS` (default 1) downloads and alignments at a time.
- CPU: one alignment per copy (see "Cost").
- Storage: at most 4 small rows per retained episode.
- Queries per segments request with a mismatch: `analysed_content_length` and `copies_for_episode`.

## Failure modes

| What breaks | What the listener sees | API |
|---|---|---|
| The player measures the same file differently (VBR) | "Markers hidden" — "This player measures…" | `unavailable`, `same_copy` (without `copy_bytes`: after one download) |
| The probe fails (a redirect hop without CORS, as on The Daily; mixed content; `HEAD` refused; network) | the request goes without a URL and the server uses its own; on a host that picks copies by User-Agent: "The server got a different copy…" | `pending`, then `unavailable`, `different_copy` (remembered 1 h) |
| The copy URL fails the URL check, or `resolve` fails | "Markers hidden" — "The server couldn't use this player's copy" | `unavailable`, `rejected_url` (1 h, for that URL) |
| The URL led to another copy (ads per request) | "Markers hidden" — "The server got a different copy…" | `unavailable`, `different_copy`; the copy is kept, replacing an older one of that length |
| A signed copy URL expired while queued | "Markers hidden" | `unavailable`, `failed` (1 h, for that URL) |
| Copies share too little audio | "Markers hidden" — "This copy doesn't match…" | `unavailable`, `not_aligned` |
| Fingerprint pruned, download or decode error, database error | "Markers hidden" | `unavailable`, `failed` |
| Daily cap reached | "Markers hidden" — "Today's analysis limit…" | `unavailable`, `daily_cap` (1 h) |
| Limiter refuses, or the queue is full | "Markers hidden" — "Too many requests; trying again" (polling continues) | `unavailable`, `busy` |
| Still queued after 15 min of polling (a long analysis in progress) | "Markers hidden" — "Matching this copy is taking long…" | `pending` |
| Server restart with requests queued | "Matching markers…"; the next poll queues the request again | `pending` |
| Episode re-analysed | its copies and slot ads are gone until a new copy request; failures forgotten | as for a new request |
| A copy with the analysed length but different ads | wrong markers, as today: the guard cannot see it | `copy: null` |
| A slot covers content (alignment error, or a re-edited episode, which looks like DAI) | the listener skips content and can Undo; a primary slot can be reported | — |
| A primary slot's edges move by more than 1 s when a second copy's slot merges | the slot gets a new id and its reports are deleted | — |

## Metrics

Counter `rpodder_copy_jobs_total{result="matched|same_copy|different_copy|rejected_url|not_aligned|daily_cap|failed|gone"}`:
one `static AtomicU64` per result in `analysis/metrics.rs`, as for the existing job counters;
`record_copy_result(result: &str)` increments the matching one; `render` appends the eight lines
after the job counters. The route's own answers (`same_copy` from `copy_bytes`, `busy`) are not
counted.

## Docs

- `docs/src/api/episodes.md` and `docs/API_REFERENCE.md` (both document `me/segments`): the three
  parameters, `copy` with its statuses and reasons, `reportable`, the matched response.
- `docs/src/admin-guide/audio-analysis.md`: what a copy request downloads and when, the bounds
  (limiter, queue, failure memory, daily cap), the publisher cost, decision 5, the counter.
- `docs/src/user-guide/web-ui.md`: "Matching markers…", the "Markers hidden" reasons, copy-only ads
  without "Don't skip this".
- `docs/ARCHITECTURE.md`: the copy queue, copy requests in the worker, `episode_copies`.

## Verification

Unit tests in `rpodder-audio`. Fixtures: `programme(seed, s)`, `melody(seed, s)`, the new
`digital_silence(s) -> Vec<i16>` and `insert_clip(wav: &[u8], at_s: f64, clip: &[i16]) -> Vec<u8>`
(reads a WAV written by `wav_bytes`, splices the samples in at `at_s`, writes it back). Copies are
sample vectors joined, written with `wav_bytes(…, FIXTURE_RATE)` and fingerprinted with
`fingerprint_wav`. `prog = programme(7, 150.0)`; `prog[x..y]` is the slice between those seconds.

- `copies::tests::align_finds_preroll_and_midroll_slots`: analysed = `melody(11, 15)` + prog[0..60]
  + `melody(12, 20)` + prog[60..150]; copy = prog[0..60] + `melody(13, 30)` + prog[60..150]. Two
  pieces, offsets −15 000 and −5 000 ms (±150); primary slots ≈ (0, 15 000) and (75 000, 95 000);
  copy slots ≈ (60 000, 90 000); edges within 1.5 s.
- `align_equal_length_ads_are_slots`: analysed = prog[0..60] + `melody(12, 20)` + prog[60..150];
  copy = prog[0..60] + `melody(13, 20)` + prog[60..150]; slots ≈ (60 000, 80 000) on both sides.
- `align_silence_gap_is_not_a_slot`: both = prog[0..70] + `digital_silence(6)` + prog[70..150];
  pieces at offset 0, no slots.
- `align_identical_copies`: `is_identity()`.
- `align_rejects_unrelated_audio`: `programme(7, 150)` vs `programme(8, 150)` → `None`.
- `segments::tests::merge_slots_cuts_and_merges`: derived intro (0, 34 000) with slot (0, 30 000) →
  one ad (0, 30 000); slots (10 000, 20 000) and (18 000, 30 000) → (10 000, 30 000); over the cap
  the lowest confidence goes first.
- `copy_min_segment_matches_params`; `time::tests::items_to_ms_is_signed`.

`rpodder-core`: `translate_inside_piece`, `translate_longest_overlap`, `translate_too_short`,
`translate_clamps_to_duration`, `translate_no_overlap_is_none`.

`copy_queue.rs` (explicit `Instant`s): `push_pop_finish`, `push_refuses_at_cap`,
`push_refuses_within_tolerance` (4 001 ms after 3 999 ms in flight), `state_pending_then_failure`,
`failure_expires`, `finish_without_remember_records_nothing`, `forget_drops_failures`,
`dropped_in_flight_frees_the_key`.

Server `copies.rs` unit tests of the URL check: same directory accepted; other directory, other
host, other port, other scheme, user info, `%2f`, `%2F`, `%5c`, `/../`, `/./` and a trailing `/..`
rejected; query kept, fragment ignored.

Repo tests, appended to `crates/rpodder-db/tests/analysis_repo.rs` (to reuse its `both!` macro and
its episode and fingerprint helpers): `store_copy_round_trips_json`,
`store_copy_none_without_fingerprint`, `store_copy_replaces_same_length` (`removed_slots` true when
the old one had primary slots), `store_copy_keeps_four`, `copies_cascade_with_fingerprint`,
`primary_slots_concatenates`, `analysed_content_length_reads_fingerprint`. The existing
`sqlite_migrate_is_idempotent` runs migration 008 twice.

Server tests, new `crates/rpodder-server/src/tests/analysis/copies.rs`, registered in
`tests/analysis.rs` as `#[cfg(feature = "audio-analysis")] mod copies;`. In
`tests/analysis/worker.rs`, `Show`, `show`, `media_path`, `rss`, `publish`, `settings`, `drain`,
`segments`, `near`, `has` and `assert_has` become `pub(super)`, and `worker` becomes
`pub(super) fn worker(db: &Arc<Db>, s: AnalysisSettings, copies: Arc<CopyQueue>) -> Worker` (its
existing callers pass `Arc::new(CopyQueue::default())`). The new file adds
`async fn serve_cdn(shows: &[Show], files: Arc<Mutex<HashMap<String, Bytes>>>) -> String`: the feed
routes of `serve_site` (with `rss`); `/media/{slug}-ep{n}.wav` answers `302` to
`/cdn/{slug}/ep{n}/a.wav`; a fallback route serves `files[path]` for any other path, read at
request time, or 404 (axum sets `Content-Length`). `files` starts with each episode's published
bytes at `/cdn/{slug}/ep{n}/a.wav`; tests insert or replace files before requesting. The media
fetcher allows private addresses, as in the worker tests. Fixture facts (from the `FixtureEpisode`
fields): `podcast_a()` episode 4 lasts 150 s, intro (0.9, 12.9), spot2 (80, 96), outro
(139.6, 149.6).

- `copy_realigns_inserted_ad`: podcast A analysed; `files["/cdn/a/ep4/b.wav"] =
  insert_clip(ep4.wav, 60.0, &melody(3001, 25.0))` (175 s). `GET` with
  `duration_ms=175000&copy_url=<base>/cdn/a/ep4/b.wav` → `pending`; `drain`; `GET` → `matched`,
  `analysed_duration_ms` 175 000, the intro with its id at the same place (±150 ms), the outro 25 s
  later (±1.5 s), an ad at (60, 85) ± 1.5 s with `reportable: false`; the analysed copy's segments
  are unchanged (the URL was the player's).
- `copy_from_own_url_adds_primary_slot`: a show of podcast A's episodes 1–3 plus episode 4
  published as `insert_clip(ep4.wav, 60.0, &melody(3002, 20.0))` (170 s; an ad no other episode
  has). After the analysis no segment overlaps (60, 80). Replace `files["/cdn/<slug>/ep4/a.wav"]`
  with `ep4.wav` (the host changed its ads); `GET` with `duration_ms=150000` and `copy_url` = that
  same `a.wav` URL → `pending`; `drain` → `matched`, no ad at 60 s in the copy; `list_for_episode`
  and a `GET` without `duration_ms` now include a reportable ad at (60, 80) ± 1.5 s.
- `copy_url_outside_directory_is_rejected`: the 175 s file at `/cdn/other/b.wav` → after `drain`,
  `unavailable`/`rejected_url` (the server downloaded its own copy); the same length again →
  `pending` (nothing remembered).
- `copy_same_bytes_is_same_copy`: `copy_bytes` = the analysed content length → `unavailable`/
  `same_copy`, queue length 0.
- `copy_null_without_duration`, `copy_null_within_tolerance`, `copy_null_when_job_not_done`,
  `copy_params_lenient` (`duration_ms` = `abc`, `0`, `-5`, `30000000`; `copy_bytes` = `x` → no 400).
- `copy_busy_when_limiter_exhausted` (a fresh user, 10 `limiter::try_take` first),
  `copy_busy_when_queue_full` (20 requests pushed on the `TestApp` queue).
- `copy_failure_is_remembered_for_own_url`: a request without `copy_url` whose own copy has another
  length → `different_copy`; the same length again → `unavailable` with no new request; a length
  10 s away → `pending`.
- `copy_disabled`: analysis off → disabled response with `copy: null`.

Web (`segments.test.ts`): `shouldPoll` with a pending copy and with `busy`; `mismatchKnown` and
`shouldAskCopy` truth tables; `statusLabel` for `pending` (with and without `pollingStopped`), each
`unavailable` reason, `matched`, and `learning` with a pending copy.

Docker E2E (`12_segments.sh`, SQLite and PostgreSQL), before the purge section, using the script's
existing `MOCK_URL`, `MOCK_FEED_HOST`, `segments_of`-style requests and `assert_seg`. `mock-rss.py`
gains feed `jingle-dai` ("Jingle DAI", 3 episodes): `JINGLE_EPISODES` entries `("dai", 1)`,
`("dai", 2)`, `("dai", 3)` as dicts like the others, with `"seed"` 301–303, `"lead": 0.2` and
`"clips": "dai"` (so `make_jingle_wav` uses the clips `dai_intro`, 12 s, seed 1011, and
`dai_outro`, 10 s, seed 1012, built by `_clip_samples`, sharing no audio with feeds a–c); episode 1
also has `"splice": ("dai_unique", 60.0)` (20 s, seed 1014) spliced in after the usual layout
(170 s). `/media/jingle-dai-<n>.wav` answers `302` to `/cdn/dai/<n>/a.wav`, which serves episode n.
`GET /dai/switch` makes `/cdn/dai/1/a.wav` serve the base episode 1 (without `dai_unique`) with
`dai_spot` (25 s, seed 1013) spliced in at 100 s (175 s) and answers
`{"switched": true, "duration_ms": 175000}`; `/reset` undoes it. The script subscribes, waits for
the three analyses, calls the switch, requests episode 1 with
`duration_ms=175000&copy_url=<MOCK_FEED_HOST>/cdn/dai/1/a.wav` (the own URL), `wait_until`
`copy.status == "matched"`, and checks (±1.5 s): in the copy, intro 0.2–12.2, an ad 100–125, outro
164.6–174.6; in the analysed copy (a request without `duration_ms`), an ad 60–80 (the primary slot,
merged on both backends).

Before merge: `cargo build --no-default-features`; the repo tests against PostgreSQL (CI does not
set `RPODDER_TEST_PG_URL`, so run them locally against a PostgreSQL container under
`COMPOSE_PROJECT_NAME=rpodder-e2e`); rpodder started twice against a fresh PostgreSQL to check
migration 008 re-applies cleanly.

Browser walkthrough on the local RC (Playwright in Docker, as for phases 2–3), on Tg La7 and Hard
Fork: "Matching markers…", then markers; a crossing skips at the translated time; the popover lists
the copy slot without "Don't skip this"; a report on a translated segment keeps the copy matched.

## Open after the design check

Accepted by the user when the design check hit its cap; to watch in review and on the RC:

- Copy-slot ids change when a copy is replaced (re-armed slots on hosts with ads per request).
- A copy request waits behind a running analysis (single worker by default).
- Re-analysis drops an episode's slot ads until a listener asks again.
- Hosts whose redirect chain has a hop without CORS headers cannot be matched: the browser cannot read its final URL (measured on The Daily: `pfx.vpixl.com` answers its 302 without `Access-Control-Allow-Origin`). The server then downloads its own copy and answers `different_copy`. Accepted by the user on 2026-12-01 (no User-Agent forwarding).
- The browser probe and `resolve` rely on `HEAD`; hosts that refuse it get `rejected_url` or the
  server's own copy.
- PostgreSQL repo tests run only locally (CI sets no `RPODDER_TEST_PG_URL`).
- No harness for `player.svelte.ts`; its wiring is checked in the browser.

## Out-of-scope follow-ups

- Browser-side fingerprinting (WASM) for copies the server cannot fetch.
- A proactive second download after analysis, to find DAI slots before anyone asks.
- Reports on copy-only ads (would need copy slots as segment rows).
- Carrying a report to a primary slot whose edges moved more than 1 s.
- A separate daily budget for copy downloads.
- Copies in the chapters mirror; an admin view of copies.
- Offline episodes (PWA): match the saved file against stored copies.

## Revision log

Revision 5 applies the round-4 findings after the user's override, decision 5, and the `ponytail`
review of revision 4 (ranged `GET` fallbacks cut, `InFlight` simplified, one trigger for the copy
request instead of a drift re-check).

| Finding | Resolution |
|---|---|
| Markers flip after a match (`refreshAnalysisNow`, duration derived from the last response) | `#copyAsked`: once set, every request sends duration and probe |
| One listener's bad URL blocks others for 1 h; a rejected URL reported as `same_copy` | Failures remembered only for server-chosen URLs; new reason `rejected_url` |
| Shared CDN directories let a listener plant primary slots | Decision 5: primary slots only from the own URL |
| Percent-encoded separators and dot segments | URL check, unit-tested |
| Subscriber check stricter than `load_target` | Removed |
| Re-analysis, pruning and `ALGO_VERSION` effects on slots | Derive path |
| Waiting behind a running analysis | Copy request processing; "Open" |
| Copy-slot ids on replacement | Core types; "Open" |
| `dead_code` without the feature | `cfg_attr` on `copy_queue.rs` |
| Ranged `GET` probe | Cut (ponytail); `HEAD` only |
| Untested decisions in the player | `shouldAskCopy`, `shouldPoll`, `mismatchKnown` in `segments.ts` |
| `busy` never retried | `shouldPoll` includes `busy` |
| Decoder hint for a copy URL | `CopyRequest.mime` |
| Tracker hits | "Privacy and publishers" |
| PostgreSQL repo tests in CI | Run locally before merge; "Open" |
| Readiness: equal-length test input, `both!` location, `CopyRequest` fields, `closest`, `params`, `now`, step 2, `run_once` placement, daily-cap code, metric statics, `reportable`, callers, E2E variables and mock shape, `worker` helper | All stated in their sections |
