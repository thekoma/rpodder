# Design: ad detection fixes from transcript ground truth

Status: draft, 2026-12-01. Follows the transcript check of 2026-12-01: 15 episodes of The Daily, Tg La7, Planet Money, Stories and Phastidio, transcribed with MacWhisper Large v3 Turbo and compared with the RC's segments. The user chose all four fixes below.

## Why (evidence)

| Podcast | Ground truth (transcript) | rpodder today |
|---|---|---|
| Stories | DAI pre-roll 0–~32 s, then the "Chora" ident, cold open, show theme ~2:21–2:36 | ident found; **pre-roll missed**; theme labelled `ad` |
| Planet Money | "Up First" promo at 0, sponsor break mid-episode, sponsor messages at the end | **nothing** |
| Tg La7 | Esselunga spot at start and end, then the La7 ident | found, but labelled `intro`/`outro` |
| The Daily | NYT house promos only | all found |

Causes (from the RC database):
1. Two Stories pre-rolls match an episode of **The Essential** (same network, mid-roll there), but `cross_podcasts_min = 2` (`crates/rpodder-audio/src/matching.rs:125`).
2. With 3 analysed episodes, a spot must recur in **all** of them (`within_episodes_min = 2`). Planet Money's "Up First" promo and "Wildcard" promo are each in 2 of 3.
3. The third Stories pre-roll matches nothing. Recurrence cannot find it, but its position is the same slot as the others: before the ident.
4. `classify_region` (`segments.rs:186`) decides by position first: a recurring spot at the start becomes `intro`.

## Changes

### 1. Backfill 3 → 10 (`config.rs`, `default_analysis_backfill_episodes`)
- The default becomes 10. It applies to podcasts entering analysis from now on; existing ones keep what they have (or use "Analyse this and the next 5").
- Docs: the CLAUDE.md config table, `configuration.md`, the admin guide and the example TOML.

### 2. One other podcast is enough (`matching.rs` `AlgoParams::V1`, `segments.rs`)
- `cross_podcasts_min: 1`.
- New `cross_only_max_ms: 120_000`. A region that qualifies only through cross evidence (max `within` < `within_episodes_min`) and is longer than 120 s is dropped. This keeps two feeds that carry the same episode, or a long shared programme, from being skipped. `max_segment_ms` (180 s) and the 30% cap still apply to everything.
- `cross_ad_min_ms` stays 10 s (the matcher's cross runs are at least 10 s anyway).

### 3. Ad label from cross evidence (`segments.rs` `classify_region`)
- `cross_ad` is tested **first**. Any region with cross evidence meeting `cross_ad` is `Ad`, even inside the intro/outro zones. A network ident shared by two shows becomes `ad`; it is skipped either way (both toggles are on by default).

### 4. Learn the pre-roll slot (server worker + DB), single pass (ponytail)
- **Data:** `MatchView` gains `other_start: i32`, the run's first item on the other episode's side, as seen from `fp_id`. `matches_for` already reads both sides of `fingerprint_matches` in both backends.
- **Hint (pure helper in `analysis/worker.rs`):**

  ```rust
  fn preroll_hint(own: &[DerivedSegment], views: &[MatchView], peer_segments: &HashMap<Uuid, Vec<EpisodeSegment or DerivedSegment>>) -> Option<i64>
  ```

  - **Anchor:** the episode's earliest segment that is not `ad`, with start `x0` and 8 s ≤ x0 ≤ `cross_only_max_ms` (120 s), and no segment before it.
  - **Peer evidence:** there must be a same-podcast view `v` that **overlaps** the anchor segment's items, for a peer `P` where:
    - `y0 = v.other_start + (anchor_start_item − v.start)` is the anchor's position in `P` (negative offsets clamp to `v.other_start`);
    - `P` has an `ad` segment starting ≤ 1 s, with confidence above `PREROLL_CONFIDENCE` (so a learned pre-roll never teaches another), that **covers at least 70% of `[0, y0)`**. The peer's found pre-roll may end a few seconds before the ident (a silent tail), or merge into it (`merge_gap_items`) and end after it. Both pass.
  - **Result:** with at least one such peer, `Some(x0_ms)`; otherwise `None`.
- **`segments::add_preroll(segments, end_ms, duration_ms, p)` (rpodder-audio, pure):**
  - It pushes `Ad [0, end_ms)` at confidence 0.4 (`PREROLL_CONFIDENCE`), unless the length is outside `min_segment_ms..=cross_only_max_ms`. The caller's hint guarantees that no segment starts before the anchor.
  - It then applies the 30% cap and sorts.
- **Recompute (`worker.rs` `recompute` / `derive_and_write`), one pass:**
  1. Derive every affected fingerprint as today (and `merge_slots`), and keep the results in memory per episode.
  2. For each, compute `preroll_hint` from its views, using peer segments from the in-memory batch, or `SegmentRepo::list_for_episode` for a peer outside the batch.
  3. Apply `add_preroll` where `Some`, then write once.
- **Order:** an episode learns from a peer derived in the same batch. A peer outside it uses its stored segments, which converge at the next recompute.

## Existing segments

No `ALGO_VERSION` bump: that would re-download every episode. The new rules apply when segments are recomputed from stored matches: when a neighbour is analysed (its peers are recomputed), or after a request. Segments of podcasts nobody analyses again stay as they were. Recorded in the admin guide.

## Tests

- **`rpodder-audio` unit tests:**
  - `cross_one_podcast_is_an_ad`;
  - `cross_only_region_over_120_s_is_dropped`;
  - `cross_evidence_wins_over_intro_zone`;
  - `add_preroll_pushes_leading_ad`;
  - `long_cross_only_run_does_not_swallow_the_intro` (review round 1: long cross-only runs are dropped per item before merging);
  - `add_preroll_drops_first_at_the_cap` (review round 1: the learned pre-roll has confidence 0.4, below any evidence-backed segment);
  - update the existing tests that relied on `cross_podcasts_min = 2`.
- **Server unit test:** `preroll_hint` cases (peer ad covering ≥70% of the pre-ident region gives `Some`; peer ad merged past the ident gives `Some`; no peer ad gives `None`; anchor at 150 s gives `None`; anchor at 3 s gives `None`; anchor shifted 1 s before the view start still matches through overlap).
- **Worker test** (`src/tests/analysis/worker.rs`): seed 3 fingerprints of one podcast, the matches and the segments (eps 1–2 with a leading `ad` ending at their ident), run `recompute`, and check that ep 3 gets `ad` `[0, x0)`.
- **DB tests:** `matches_for` returns `other_start` (both backends; PG through `RPODDER_TEST_PG_URL`).
- **Docker E2E:**
  - `mock-rss.py` adds `/feed/preroll-a`: 3 episodes of `[pre-roll][ident][body]`. Eps 1–2 carry a spot also present mid-roll in `/feed/preroll-b`; ep 3's pre-roll is unique.
  - A new `14_preroll.sh` checks that all three get an `ad` from 0 to the ident and the ident is not `ad`.
  - It also checks that the shared spot in `preroll-b` is `ad` with one other podcast.
- **Mock clips:** `jingle-req` (from phase 1) gets its own intro, outro and ad clips. With `cross_podcasts_min = 1` the clips it shares with `jingle-a` would turn `jingle-a`'s intro into an ad and break `12_segments.sh`. The new `preroll-a` and `preroll-b` feeds use clips of their own.
- **Ground truth (not committed, ponytail):** the transcript spans stay in the scratchpad (`eval/groundtruth.json` plus an eval script). A DAI copy differs per download, so the spans are not repeatable over time, and the file would commit enclosure URLs. Before and after the change, the RC is scored against them, and the numbers go in the final report.

## Out of scope
- Unique mid-roll DAI ads with no positional anchor (NPR sponsor breaks); they need ASR or copies.
- Recomputing old segments without a new analysis.
- A different label for a show theme in the middle of an episode (Stories' theme stays `ad` via the jingle-share path when it is outside the zones; follow-up).
