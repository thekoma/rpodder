# Player redesign, phase B: cuts on the podcast page

Status: rev 5, 2026-12-03 (rev 1 + ponytail's cuts + design check rounds 1-4). Implements docs/specs/player-redesign-brief.md §4 B (scope confirmed by Andrea on 2026-12-03: "Confermo"). Approved mock: board "Podcast" of the Design canvas https://claude.ai/artifact/GKNR6F6HRquLAD6aUwvdmn (`project/Podcast.dc.html`). Phase order A → D → B → C is Andrea's and is not reopened here.

## Why

Andrea's need (brief §1): "how much advertising rpodder found on that podcast, and per-podcast skip or keep choices". Today the podcast page shows only a count per episode (`AnalysisMark`, the scissors and a number) and the skip choices are account-wide (Settings and the player's skip popover). A listener who keeps the intro of one show but skips every other one has no way to say so, and cannot see where the cuts of an episode sit before playing it.

## Scope

In:
1. **Cuts on this podcast**: a section inside the catalog card (the approved mock draws it as the card's last block, under a rule; the brief's "below the catalog card" predates the mock, and the mock wins) with episodes analysed of the feed's total, total ad time, average ad time per analysed episode with its share of the audio, and the intro and outro counts. Computed on read.
2. **Per-podcast Skip / Keep** for ads and for intros/outros, stored in the account settings under `rpodder_skip_ads:<podcast_id>` and `rpodder_skip_jingles:<podcast_id>`; a missing key means the account setting applies. The player honours them.
3. **True-scale cut map on each episode row**: the row's duration bar becomes an 8 px map of the episode's cuts, from one batched read per page, with the reported and suppressed flags that `/me/segments` sends.

Out (brief §4 B, §4 "Out of scope"):
- The mock's "Analyse the next 10" button and its dashed "Analysis strategy" slot: deferred to the PRD phase 2 strategy selector. Nothing is rendered in their place.
- The mock's "How cuts are found" link: there is no in-app help page to point at (follow-up).
- The mock's grid row (play, title, length, map, status columns): the existing row (summary, menu with Analyse / Analyse this and the next 5, download link, `AnalysisMark`) stays; only its duration bar becomes the map. The mock's per-row "Analyse" button is the existing menu item (brief §4 B: "the per-row 'Analyse' and 'Analyse this and the next 5' cover the need").
- Copy-only ad slots (DAI copies, `reportable: false` in `/me/segments`) and the copy or cache-entry timelines `/me/segments` translates to: the map draws the analysed file's segments on the analysed file's timeline.
- Changing the auto-skip rules, syncing preferences to gpodder clients, a third "follow the account" control (see the store rule under "Skip preferences": choosing the account's own value is the way back).
- The settings handler ignoring `?podcast=` scopes (`scope_id` always `None`), and the settings POST rewriting the whole account object without a lock (two clients writing at once can lose a key): both pre-existing, separate `/eg-fix-bug`s. This browser never sends two settings POSTs at once (one queue, below).

## Surfaces touched

- `crates/rpodder-core/src/types.rs`: `PodcastCuts`, `CutRow`.
- `crates/rpodder-core/src/repo.rs`: two `SegmentRepo` methods, `podcast_cuts` and `cut_rows`.
- `crates/rpodder-db/src/postgres_analysis.rs`, `crates/rpodder-db/src/sqlite_analysis.rs`: their impls (the segment SQL lives in these files, next to `segment_counts` and `report_states`).
- `crates/rpodder-server/src/routes/directory.rs`: `podcast_episodes` adds `cut_summary` and per-episode `cut_map`; `episode_analysis` is split so the caller is resolved once.
- `crates/rpodder-server/src/routes/segments.rs`: `SegmentsResponse` gains `podcast_id`.
- Tests: `crates/rpodder-db/tests/analysis_repo.rs`; new `crates/rpodder-server/src/tests/analysis/podcast_cuts.rs` (declared in `crates/rpodder-server/src/tests/analysis.rs` as `#[cfg(feature = "audio-analysis")] mod podcast_cuts;`); `crates/rpodder-server/src/tests/analysis/requests.rs` (`finished`, `cookie` and the new `page_of` become `pub(super)`; absence asserts in three existing tests); `crates/rpodder-server/src/tests/episode_cache.rs` (two `podcast_id` asserts); new `crates/rpodder-server/src/tests/account_settings.rs` (declared in `crates/rpodder-server/src/tests/mod.rs`, not feature-gated); new `tests/docker/tests/18_podcast_cuts.sh`.
- Web: `web/src/lib/api.ts`, `web/src/lib/skipPrefsLogic.ts` (+ test), `web/src/lib/skipPrefs.svelte.ts`, `web/src/lib/skipScheduler.ts` (parameter type of `eligible`), `web/src/lib/player.svelte.ts`, `web/src/lib/components/{SeekBar,CutsList,MiniPlayer,SkipPopover}.svelte`, new `web/src/lib/podcastCuts.ts` (+ `podcastCuts.test.ts`), new `web/src/lib/components/{PodcastCuts,EpisodeCutMap}.svelte` (named apart from the `CutMap` type), `web/src/routes/discover/podcast/+page.svelte`, `web/package.json` (test script).
- Docs: `docs/API_REFERENCE.md`, `docs/src/api/directory.md`, `docs/src/api/episodes.md`, `docs/src/user-guide/web-ui.md`, `docs/src/admin-guide/audio-analysis.md`.

No migration, no new route, no new config, no new dependency.

## Interfaces

### Core types (`rpodder-core/src/types.rs`, next to `AnalysisStats`)

```rust
/// One podcast's cut totals for one user (`SegmentRepo::podcast_cuts`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PodcastCuts {
    /// Episodes of the podcast that came from a feed read (`FROM_FEED_SQL`), the brief's
    /// "episodes in the feed": items that can never be analysed (no audio) count too,
    /// so a fully analysed show can read "20 of 23".
    pub episodes: i64,
    /// Of those, the episodes whose analysis job is `done`.
    pub analysed: i64,
    /// Sum of `analysis_jobs.analysed_duration_ms` over those jobs (NULL counts 0).
    pub analysed_ms: i64,
    /// Sum of `end_ms − start_ms` over the counted `ad` segments.
    pub ad_ms: i64,
    /// Counted `intro` and `outro` segments.
    pub intros: i64,
    pub outros: i64,
}

/// One segment of a listed episode, for its cut map (`SegmentRepo::cut_rows`).
#[derive(Debug, Clone, PartialEq)]
pub struct CutRow {
    pub episode_id: Uuid,
    /// The episode job's `analysed_duration_ms` (None without a job or a duration).
    pub analysed_duration_ms: Option<i64>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: SegmentKind,
    pub reported_by_me: bool,
    pub suppressed: bool,
}
```

Two sets, on purpose:
- **Totals** (`podcast_cuts`) count the segments of the `analysed` episodes (from a feed read, job `done`), minus the ones the user reported and the suppressed ones (the `suppressed_sql!` rule: two distinct users, or an admin): the ads the player would skip under "skip ads" in the episodes whose analysis is finished, with `analysed_ms` as the matching denominator. Segments of kind `unknown` are not counted. The worker records `analysed_duration_ms` when it finishes a job `done`; a done job without one adds its ads but no length, which only makes the share an over-estimate, and is accepted.
- **The map** (`cut_rows`) draws every stored segment of a listed episode, whatever its job status, as `/me/segments` returns them to the player (segments.rs:178 reads `list_for_episode` without a status filter), with the same flags. During a re-analysis (job back to queued or running, old segments still stored) a row can show marks the totals leave out until the job is `done` again.

### Repo (`SegmentRepo` in `rpodder-core/src/repo.rs`, after `segment_counts`)

```rust
/// The podcast's cut totals for `user_id` (see `PodcastCuts`).
fn podcast_cuts(&self, podcast_id: Uuid, user_id: Uuid)
    -> impl Future<Output = Result<PodcastCuts>> + Send;
/// Every segment of the given episodes, whatever their job status, with the
/// job's analysed duration and the user's report flags; ordered by episode id,
/// start, end, segment id. Empty input: no query, empty output.
fn cut_rows(&self, episode_ids: &[Uuid], user_id: Uuid)
    -> impl Future<Output = Result<Vec<CutRow>>> + Send;
```

PostgreSQL (`postgres_analysis.rs`), `podcast_cuts`: two queries, built with `format!` around the compile-time constant `crate::FROM_FEED_SQL` (aliased `e`) and `suppressed_sql!()` (segments aliased `s`).

```sql
-- 1: episodes, analysed, analysed_ms. Binds: $1 podcast_id.
SELECT
  (SELECT COUNT(*) FROM episodes e WHERE e.podcast_id = $1 AND <FROM_FEED_SQL>),
  (SELECT COUNT(*) FROM analysis_jobs j JOIN episodes e ON e.id = j.episode_id
    WHERE j.podcast_id = $1 AND j.status = 'done' AND <FROM_FEED_SQL>),
  (SELECT CAST(COALESCE(SUM(j.analysed_duration_ms), 0) AS BIGINT)
     FROM analysis_jobs j JOIN episodes e ON e.id = j.episode_id
    WHERE j.podcast_id = $1 AND j.status = 'done' AND <FROM_FEED_SQL>)
-- 2: counted segments by kind. Binds: $1 podcast_id, $2 user_id.
SELECT s.kind, COUNT(*), CAST(COALESCE(SUM(s.end_ms - s.start_ms), 0) AS BIGINT)
  FROM episode_segments s
  JOIN analysis_jobs j ON j.episode_id = s.episode_id
  JOIN episodes e ON e.id = s.episode_id
 WHERE j.podcast_id = $1 AND j.status = 'done' AND <FROM_FEED_SQL>
   AND NOT EXISTS (SELECT 1 FROM segment_reports r WHERE r.segment_id = s.id AND r.user_id = $2)
   AND NOT <suppressed_sql!()>
 GROUP BY s.kind
```

Query 1 decodes as `(i64, i64, i64)`; query 2 as `Vec<(String, i64, i64)>`, mapped as `AnalysisRepo::stats` maps its kind counts (postgres_analysis.rs:950): `SegmentKind::parse` → `Ad` sets `ad_ms` (the sum), `Intro` sets `intros` (the count), `Outro` sets `outros`, anything else is ignored. `CAST … AS BIGINT` keeps `SUM(bigint)` (NUMERIC on PostgreSQL) decodable as `i64`; `analysed_ms` cannot exceed `episodes` × the longest file, far inside `i64`.

`cut_rows`, binds `$1 user_id`, `$2 episode_ids` (`&[Uuid]`):

```sql
SELECT s.episode_id, j.analysed_duration_ms, s.start_ms, s.end_ms, s.kind,
       EXISTS (SELECT 1 FROM segment_reports r WHERE r.segment_id = s.id AND r.user_id = $1),
       <suppressed_sql!()>
  FROM episode_segments s
  LEFT JOIN analysis_jobs j ON j.episode_id = s.episode_id
 WHERE s.episode_id = ANY($2)
 ORDER BY s.episode_id, s.start_ms, s.end_ms, s.id
```

Decoded as `(Uuid, Option<i64>, i64, i64, String, bool, bool)`; `kind` through `parse_segment_kind` (as `SegmentRow` does, an unknown string is an error). `analysis_jobs.episode_id` is the primary key, so the LEFT JOIN adds no rows.

SQLite (`sqlite_analysis.rs`): the same statements with one `?` per placeholder occurrence, bound in text order: query 1 has three subqueries, so the podcast id is bound three times; query 2: podcast id, user id; `cut_rows`: user id, then the ids; ids bound as strings as the file's other queries do, and `s.episode_id IN (SELECT value FROM json_each(?))` bound with `uuid_json(episode_ids)` as in `segment_counts`. No `CAST` is needed (SQLite `SUM` of integers is an integer; keep the `COALESCE`). Ids come back as `String` through `parse_uuid`; `EXISTS` and `suppressed_sql!()` decode as `bool`, as in `report_states`.

Indexes used: `analysis_jobs(podcast_id)`, `analysis_jobs` primary key `(episode_id)`, `episodes(podcast_id)`, `episodes` primary key, `episode_segments(episode_id)`, `segment_reports` primary key `(segment_id, user_id)`. No new index.

### episodes.json (`routes/directory.rs`)

`GET /api/2/data/podcast/episodes.json?url=…&page=…&per_page=…` gains two optional fields, under exactly the rule that gives `analysis` today: analysis on (`analysis::enabled`), a caller, and that caller subscribes to the podcast (`SubscriptionRepo::is_subscribed`). The caller is the auth layer's user, else the session cookie's user. With `public_directory` on (the default) the route is public and Basic Auth is not read, so a Basic Auth caller gets neither `analysis` nor the new fields; with `public_directory` off the route sits behind `require_auth_layer` and its user, Basic Auth included, gets them (main.rs:626-638; existing tests `episodes_json_analysis_ignores_basic_auth` and `episodes_json_analysis_with_private_directory`).

```rust
#[derive(Debug, Serialize)]
pub struct CutSummary {
    pub podcast_id: Uuid,
    pub episodes: i64,
    pub analysed: i64,
    pub analysed_ms: i64,
    pub ad_ms: i64,
    pub intros: i64,
    pub outros: i64,
}

#[derive(Debug, Serialize)]
pub struct CutMap {
    /// The analysed file's length; null when the job has none.
    pub duration_ms: Option<i64>,
    pub cuts: Vec<CutView>,
}

#[derive(Debug, Serialize)]
pub struct CutView {
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: SegmentKind,          // serde lowercase, as in /me/segments: "ad", "intro", "outro", "unknown"
    pub reported_by_me: bool,
    pub suppressed: bool,
}
```

- `PodcastEpisodesResponse` gets `#[serde(skip_serializing_if = "Option::is_none")] pub cut_summary: Option<CutSummary>`, from `podcast_cuts(podcast.id, user.id)`, on every page, including a page past the end (no episodes). The page replaces its whole `data` on each Prev / Next (`+page.svelte` assigns `data = d`), so every page carries it.
- `EpisodeListItem` gets `#[serde(skip_serializing_if = "Option::is_none")] pub cut_map: Option<CutMap>`: the `cut_rows` rows grouped by `episode_id` into a `HashMap<Uuid, CutMap>` and taken per listed episode with `remove(&e.id)`, as the handler already does with `analysis` (`analysis.remove(&e.id)`); each map keeps its rows in order; `duration_ms` is the first row's `analysed_duration_ms` (one job per episode, so all its rows carry the same value). An episode without rows has no `cut_map`.
- Refactor: today's `episode_analysis` checks "analysis on, page not empty, caller resolved, subscribed" and then calls `analysis_views`. It becomes `analysis_caller(state, headers, caller, podcast) -> Result<Option<User>, StatusCode>` (analysis on, caller resolved, subscribed; the same checks and errors as today, without the empty-page check) and `podcast_episodes` calls it once. With `Some(user)`: `analysis_views` (skipped when the page is empty, as today), `cut_rows(&episode_ids, user.id)` (returns at once for an empty page) and `podcast_cuts(podcast.id, user.id)`. With `None`: none of the three runs and `analysis`, `cut_summary` and `cut_map` are absent. Repo errors of the two new reads map to 500 with the existing `internal`, as `analysis_views` errors do: they read the same database in the same request, so a failure there is a database failure the page would hit anyway; degrading to a page without cuts is not worth a second error path.

Example (fields added to today's response):

```json
{
  "podcast": { "...": "..." },
  "cut_summary": { "podcast_id": "0193…", "episodes": 755, "analysed": 20, "analysed_ms": 43380000,
                   "ad_ms": 2086000, "intros": 3, "outros": 2 },
  "episodes": [
    { "title": "…", "duration": 6867, "has_segments": true,
      "analysis": { "state": "done", "analysable": true, "segments": 5 },
      "cut_map": { "duration_ms": 6867000, "cuts": [
        { "start_ms": 0, "end_ms": 44000, "kind": "intro", "reported_by_me": false, "suppressed": false },
        { "start_ms": 824000, "end_ms": 852000, "kind": "ad", "reported_by_me": false, "suppressed": false } ] } }
  ]
}
```

### /me/segments (`routes/segments.rs`)

`SegmentsResponse` gains `#[serde(skip_serializing_if = "Option::is_none")] pub podcast_id: Option<Uuid>`. It is built in exactly three places (grep `SegmentsResponse {`): `disabled()` (`None`), the cache-entry return at line 196 and the final return at line 218 (both `Some(podcast.id)`; `podcast` comes from `find_episode` at line 170). The player needs it to look up the per-podcast preference; every `player.analysis` assignment (player.svelte.ts:487, :570) takes the result of `#fetchSegments`, that is this response, so the id is there after a copy match or with a cache entry too. The response only reaches a caller who passed `find_episode` (subscriber check on private feeds), so the id adds no exposure.

### Web types (`web/src/lib/api.ts`)

```ts
export interface CutSummary {
  podcast_id: string; episodes: number; analysed: number; analysed_ms: number;
  ad_ms: number; intros: number; outros: number;
}
export interface EpisodeCut {
  start_ms: number; end_ms: number; kind: SegmentKind; reported_by_me: boolean; suppressed: boolean;
}
export interface CutMap { duration_ms: number | null; cuts: EpisodeCut[] }
```
- `EpisodeListItem` gets `cut_map?: CutMap`; `PodcastEpisodesResponse` gets `cut_summary?: CutSummary`; `SegmentsResponse` gets `podcast_id?: string`.
- `postAccountSettings(username, set, remove: string[] = [])` sends `{ set, remove }` (the settings POST already accepts `remove: Option<Vec<String>>`, settings.rs:50). Existing callers (webDevice.ts:157, skipPrefs) keep working unchanged.

### Skip preferences

`web/src/lib/skipPrefsLogic.ts` (pure, tested):

```ts
/** Moved here from skipPrefs.svelte.ts (today a local type there), which then imports it. */
export type Kind = 'jingles' | 'ads';
// `Prefs` is the existing `export interface Prefs { jingles: boolean; ads: boolean }` (skipPrefsLogic.ts:5),
// the same shape as skipScheduler's `SkipPrefs` (skipScheduler.ts:9); a `Prefs` value is passed wherever a
// `SkipPrefs` is expected, as `effectivePrefs()` already is.
/** podcast id → the kinds that podcast overrides. */
export type Overrides = Record<string, Partial<Prefs>>;
/** `${SKIP_KEYS[kind]}:${podcastId}`, e.g. "rpodder_skip_ads:<id>". */
export function podcastKey(kind: Kind, podcastId: string): string;
/** Every key of the form `${SKIP_KEYS[kind]}:<id>` with a boolean value; any other key, or a non-boolean value, is ignored. */
export function podcastOverrides(account: Record<string, unknown>): Overrides;
/** A new Overrides with `kind` of `podcastId` set to `value`, or removed when `value` is undefined (an emptied podcast entry is dropped). Never mutates `o`. */
export function withOverride(o: Overrides, podcastId: string, kind: Kind, value: boolean | undefined): Overrides;
/** The account prefs with the podcast's overrides on top; no id (or no entry) → the account prefs. */
export function prefsFor(account: Prefs, o: Overrides, podcastId: string | null | undefined): Prefs;
```

`web/src/lib/skipPrefs.svelte.ts`: one write path for account keys and podcast keys.
- `skipPrefs` gains `podcasts: {} as Overrides`.
- Today's per-kind `pending`, `confirmed` and `queue` become `pending: Map<string, number>` and `confirmed: Map<string, boolean>`, keyed by the settings key (`SKIP_KEYS[kind]` or `podcastKey(kind, id)`), and a single `queue: Promise<void>` for every key, so this browser never sends two settings POSTs at once (the settings POST reads, changes and saves the whole account object, settings.rs:93-134; two overlapping POSTs for different keys would lose one). `confirmed` starts with both account keys `true`, as today; a podcast key missing from it means "no override on the server". `anyPending()` becomes "some value of `pending` > 0", which the two `acceptRead` calls in `loadSkipPrefs` already use, so a read never overwrites a podcast write in flight either.
- `adopt` also resets `skipPrefs.podcasts = {}`, `pending.clear()`, `confirmed` to the two account keys `true`, `queue = Promise.resolve()`.
- `loadSkipPrefs`, where it applies a read today: also `skipPrefs.podcasts = podcastOverrides(account)`, and rebuilds `confirmed` from that read: the two account keys from `mergePrefs(account)` plus one entry per override (entries for keys no longer on the server go away).
- Internal `write(username, key, value: boolean | undefined, apply: (v: boolean | undefined) => void): Promise<void>`, today's `setSkipPref` body generalised: `apply(value)`, `gen++`, `pending` +1 for `key`; chained on `queue`: `postAccountSettings(username, value === undefined ? {} : { [key]: value }, value === undefined ? [key] : [])`; on success `confirmed.set(key, value)` (or `confirmed.delete(key)` when `value` is undefined) and the existing `if (skipPrefs.loaded) fetchedAt = Date.now()`; on failure, when no other write of `key` is pending, `apply(confirmed.get(key))`, `fetchedAt = 0`, then `sessionExpired` on an auth error or `notifyError("Couldn't save the skip setting, try again.")`; finally `pending` −1.
- `setSkipPref(username, kind, value)` = `write(username, SKIP_KEYS[kind], value, (v) => { skipPrefs[kind] = v ?? true; })`: same behaviour as today.
- `setPodcastSkipPref(username, podcastId, kind, skip: boolean)` = `write(username, podcastKey(kind, podcastId), skip === skipPrefs[kind] ? undefined : skip, (v) => { skipPrefs.podcasts = withOverride(skipPrefs.podcasts, podcastId, kind, v); })`.
  **Rule:** choosing the account's own value removes the podcast's key, so that podcast follows the account setting again, later changes included; choosing the other value stores it. The two buttons always show the effective choice. This is the way back to "use my account setting" without a third control (Out of scope). The comparison uses the account value shown at click time; if an account toggle still in the queue then fails and rolls back, the podcast key may end up stored with the account's value (harmless: same effective choice) or removed (it then follows the account). Accepted: the single queue makes it a two-click race on a failing network.
- `effectivePrefs(podcastId?: string | null)`: `effective(prefsFor(skipPrefs, skipPrefs.podcasts, podcastId), skipPrefs.loaded)` (nothing is skipped until the settings are known, as today). Drawing (the map, the Skip / Keep buttons) uses `prefsFor(skipPrefs, skipPrefs.podcasts, id)` directly, without the loaded gate: until the settings load (usually already done by the player or the 60 s cache), marks draw as the defaults (skip both) and may then turn into outlines for a listener who keeps a kind. Accepted: drawing them neutral would flash for every listener instead.
- No unit test for the store: like today's `skipPrefs.svelte.ts`, it is a runes module that `node --test` cannot load; its pure parts live in `skipPrefsLogic.ts` (tested), and the walkthrough exercises the write paths (below).

Key growth: at most two keys per podcast the listener sets, in the one account object every settings GET and POST carries. Keys stay after an unsubscribe on purpose (subscribing again restores the choice); a podcast merged into another (feed repair) leaves its keys orphaned, accepted (the listener sets the choice again on the surviving podcast). gpodder clients read only the keys they know; the existing `rpodder_skip_jingles` / `rpodder_skip_ads` keys already live there.

`web/src/lib/skipScheduler.ts`: `eligible(seg: Pick<Segment, 'kind' | 'reported_by_me' | 'suppressed'>, prefs)`, a parameter type widening only, so an `EpisodeCut` can be passed; its callers pass `Segment`s, which still fit.

Player call sites, each passing the playing podcast's id (`player.analysis?.podcast_id`; `this.analysis?.podcast_id` inside the class):
- `player.svelte.ts:394` (`decide`) and `:521` (`skipOffered`): `effectivePrefs(r.podcast_id)` / `effectivePrefs(this.analysis?.podcast_id)`.
- `SeekBar.svelte:40`, `CutsList.svelte:20`, `MiniPlayer.svelte:35`: `effectivePrefs(player.analysis?.podcast_id)`.
- `SkipPopover.svelte`: its two toggles stay account-wide; under them, when `player.analysis?.podcast_id && skipPrefs.podcasts[player.analysis.podcast_id]`, a line `<p class="text-xs text-ink-2">This podcast has its own skip settings, on its page.</p>`.

### Pure page helpers (`web/src/lib/podcastCuts.ts`, tested with `node --test`)

Imports as `seekBar.ts` does, so node's type stripping can load it: `import type { CutMap } from './api';` and `import { eligible, type SkipPrefs } from './skipScheduler.ts';`.

```ts
/** s = floor(ms / 1000): s < 60 → "46 s"; s < 3600 → "34 m 46 s" (seconds padded to 2); else "2 h 05 m" (minutes padded to 2). 0 → "0 s". */
export function cutTime(ms: number): string;
/** null when totalMs ≤ 0; "0 %" when adMs ≤ 0; p = adMs / totalMs × 100; "<0.1 %" when p < 0.05 (it would round to 0.0); else `${p.toFixed(1)} %`. */
export function sharePct(adMs: number, totalMs: number): string | null;
/** Width of a row's map as a percentage of the map box: 100 when longestS ≤ 0; else durationS / longestS × 100 clamped to 1.5..100. */
export function mapWidthPct(durationS: number, longestS: number): number;
export type CutStyle = 'ad' | 'jingle' | 'kept';
/** d = map.duration_ms ?? fallbackMs; [] when map is undefined or d ≤ 0. A cut with start_ms ≥ d is dropped (nothing to draw inside the file). Per remaining cut, in order:
 *  left = clamp(start_ms / d × 100), right = clamp(end_ms / d × 100), width = max(0, right − left), clamp to 0..100;
 *  style 'kept' when !eligible(cut, prefs) (reported, suppressed, unknown, or a kind the listener keeps), else 'ad' for ads and 'jingle' for intros and outros. */
export function cutBoxes(map: CutMap | undefined, fallbackMs: number, prefs: SkipPrefs): { left: number; width: number; style: CutStyle }[];
```

`unknown` segments draw as 'kept', as on the seek bar (`cutStates` gives them `kept`, since `eligible` is false for them).

### Components

`web/src/lib/components/EpisodeCutMap.svelte` (`import type { CutMap } from '#lib/api.js'`), props `{ map?: CutMap; durationS: number; longestS: number; position: number; total: number; prefs: SkipPrefs }`:

```svelte
<span class="block flex-1 sm:flex-none sm:w-[21.25rem]" aria-hidden="true">
  <span class="relative block h-2 bg-rule overflow-hidden" style="width: max({mapWidthPct(durationS, longestS)}%, 6px)">
    {#if total > 0 && position > 0}
      <span class="absolute inset-y-0 left-0 bg-red/35" style="width: {Math.min(100, (position / total) * 100)}%"></span>
    {/if}
    {#each cutBoxes(map, durationS * 1000, prefs) as b, i (i)}
      <span class="cut cut-{b.style}" style="left: min({b.left}%, calc(100% - 6px)); width: {b.width}%"></span>
    {/each}
  </span>
</span>
<style>
  .cut { position: absolute; top: 0; bottom: 0; min-width: 6px; }
  .cut-ad { background: repeating-linear-gradient(135deg, var(--seg-ad) 0 2px, transparent 2px 4px); }
  .cut-jingle { background: var(--seg-jingle); }
  .cut-kept { outline: 1px solid var(--ink-2); outline-offset: -1px; }
</style>
```
The 6 px minimum is the brief's (§5: a 15 s cut in a 4 h episode is about 1 px); the `left: min(…)` keeps a mark at the very end inside the bar, as SeekBar.svelte does. The marks reuse the seek bar's tokens (`--seg-ad`, `--seg-jingle`, the kept outline, SeekBar.svelte:253-270) with the mock's tighter 2/4 px hatch for an 8 px bar. The map is decorative (`aria-hidden`): the row's `AnalysisMark` already names the count ("5 recurring segments found"); which cuts will be skipped follows from the two Skip / Keep groups, which are announced (`aria-pressed`). Reported, suppressed and kept cuts all draw as the same outline, as on the seek bar.

`web/src/lib/components/PodcastCuts.svelte`, prop `{ summary: CutSummary }`, rendered by the page inside the catalog `<article>`, after the about block:

```svelte
<section aria-labelledby="cuts-heading" class="border-t border-card-rule px-5 sm:px-6 py-5 space-y-4">
  <h2 id="cuts-heading" class="text-base font-bold">Cuts on this podcast</h2>
  {#if summary.analysed === 0}
    <p class="text-sm text-ink-2">No episodes analysed yet: use Analyse in an episode's menu below.</p>
  {:else}
    <dl class="grid grid-cols-2 lg:grid-cols-4 gap-3 sm:gap-4">
      <!-- each card: <div class="rounded-[6px] border border-rule bg-sunk px-3.5 py-3">
           <dt class="text-[0.8125rem] text-ink-2">…</dt>
           <dd class="data mt-1 text-[1.375rem] leading-tight font-semibold text-brass">… <span class="text-sm font-normal text-ink-3">…</span></dd></div> -->
      Episodes analysed : {analysed} <small>of {episodes}</small>          (both toLocaleString('en'))
      Ads found         : {cutTime(ad_ms)}
      Per episode       : {cutTime(Math.round(ad_ms / analysed))} <small>{sharePct(ad_ms, analysed_ms)} of the audio</small>  (small omitted when sharePct is null)
      Intros and outros : {intros} <small>and</small> {outros}
    </dl>
  {/if}
  <div class="flex flex-wrap items-center gap-x-5 gap-y-3">
    <!-- twice: label "Ads" / group "Ads on this podcast" / kind 'ads';
                label "Intros, outros" / group "Intros and outros on this podcast" / kind 'jingles' -->
    <div class="flex items-center gap-2.5">
      <span class="text-sm font-semibold">{label}</span>
      <div role="group" aria-label={group} class="inline-flex rounded-[4px] border border-rule-strong overflow-hidden">
        <!-- Skip (value true), then Keep (value false) -->
        <!-- pressed = skipPrefs.loaded && shown[kind] === value: neither button is pressed until the settings load -->
        <button type="button" aria-pressed={pressed} disabled={!skipPrefs.loaded}
          onclick={() => auth.username && !pressed && setPodcastSkipPref(auth.username, summary.podcast_id, kind, value)}
          class="px-2.5 py-1.5 text-[0.8125rem] transition-colors disabled:opacity-60
            {pressed ? 'bg-primary text-primary-ink font-semibold' : 'bg-panel text-ink-2 hover:text-ink'}">…</button>
      </div>
    </div>
    <span class="text-[0.8125rem] text-ink-3">Overrides your account setting for this podcast only</span>
  </div>
  {#if !skipPrefs.loaded && skipPrefs.failed}
    <p class="text-xs text-ink-2">Couldn't load skip settings.
      <button type="button" class="underline hover:text-ink" onclick={() => auth.username && loadSkipPrefs(auth.username)}>Try again</button></p>
  {/if}
</section>
```
`shown = $derived(prefsFor(skipPrefs, skipPrefs.podcasts, summary.podcast_id))`. Clicking the button already pressed does nothing. The period buttons of History → Listening use the same group style.

### Podcast page (`web/src/routes/discover/podcast/+page.svelte`)

- After the about block, inside the `<article>`: `{#if data.cut_summary}<PodcastCuts summary={data.cut_summary} />{/if}`.
- `$effect(() => { if (browser && data?.cut_summary && auth.username) void loadSkipPrefs(auth.username); })` (the store's 60 s TTL keeps the page's polling from refetching).
- `let cutPrefs = $derived(prefsFor(skipPrefs, skipPrefs.podcasts, data?.cut_summary?.podcast_id))`.
- The row's duration group (lines 451-462) becomes:
  ```svelte
  {#if ep.duration}
    <span class="flex items-center gap-2 w-full sm:w-auto">
      <EpisodeCutMap map={ep.cut_map} durationS={ep.duration} longestS={longest} position={r.position} total={r.total} prefs={cutPrefs} />
      <span class="data shrink-0">{formatDuration(ep.duration)}</span>
    </span>
  {/if}
  ```
  An episode without a feed `duration` keeps showing no bar, as today, even with a `cut_map` (its `AnalysisMark` still shows the count). `longest` (line 300) stays the scale: the longest episode of the page shown, so after Prev / Next the same episode can get a different width, as today's bar does. Accepted (true scale within a page, the brief's comparison of neighbouring rows). `mapWidthPct`'s 1.5 % floor replaces today's `Math.max(12, …)` (true scale, the mock's floor; the 6 px CSS minimum still applies), and the 21.25 rem box (the mock's 340 px) replaces today's `h-1 w-24 sm:w-32` bar.
- Layout of the row's meta line (`flex flex-wrap items-center gap-x-3 gap-y-1.5`, unchanged): from 640 px, one line with the date, the 340 px map box, the duration, then the Played / min left stamp; below 640 px the group takes the full width (`w-full`), so the date sits on its own line, the map fills the next line with the duration at its right end, and the stamp wraps below.

## UX flow

1. A subscriber opens a podcast page (episodes.json page 0). With analysis on, the catalog card ends with "Cuts on this podcast": four cards (or the "No episodes analysed yet" line) and the two Skip / Keep groups, which show the effective choice (the override, else the account setting) and are disabled until the account settings load.
2. Each row's bar is the cut map: ads hatched, intros and outros solid, cuts the listener keeps (or reported, suppressed, unknown) as an outline, the played part tinted red. Rows without cuts (not analysed, no cuts found) show the plain bar at true scale.
3. Account setting "skip ads", the listener clicks Keep on "Ads": the button presses at once, every ad mark on the page turns into an outline, and one POST stores `rpodder_skip_ads:<id>: false`. Clicking Skip again removes the key (one POST with `remove`). A failure rolls back and shows the toast.
4. Playing an episode of this podcast: `/me/segments` returns `podcast_id`; the player, the seek bar marks, the cuts list and the skip offer use the podcast's choice; the skip popover adds "This podcast has its own skip settings, on its page."
5. While rows are queued or running, the page's existing polling re-reads the page; the summary and maps refresh with it.
6. Not subscribed, signed out, Basic Auth only on a public directory, or analysis off: no section, plain bars; the account choices apply.

## Auth & ownership

No new route. episodes.json keeps its router group (public with `public_directory`, else `require_auth_layer`, main.rs:626-638); the new fields follow `analysis` exactly (see "episodes.json" above for the Basic Auth cases). `podcast_cuts` and `cut_rows` take that user's id for `reported_by_me`; nothing of another user is returned (suppression is a count, as in `/me/segments`). `/me/segments` stays behind `require_auth_layer` (main.rs:498, 520). Per-podcast keys go through the existing account settings route, which already refuses another `{username}` with 403 (settings.rs).

## gpodder compatibility

episodes.json and `/me/segments` are rpodder endpoints used by the web UI (no mygpo equivalent). Both changes are additive optional fields, given to the same callers that get `analysis` today. The account settings route is gpodder's `/api/2/settings/{username}/account.json`; the new keys are ordinary keys a client sees in that object and ignores unless it knows them, like the existing `rpodder_skip_*` ones.

## Data & migrations

None. Reads only: `episodes`, `analysis_jobs`, `episode_segments`, `segment_reports`, `users` (through `suppressed_sql!`). Both repo impls are added in the same diff and covered by `both!` repo tests (PostgreSQL through `RPODDER_TEST_PG_URL`).

## Privacy

No URL is added to any response: the new types hold ids, numbers, an enum and booleans. `podcast_id` and the cut fields reach only subscribers (episodes.json) or callers that passed the private-feed check (`/me/segments`, `find_episode`). Nothing reaches the directory, toplist, search or suggestions. No new log line.

## Build variants & footprint

- `--no-default-features`: the new code sits in modules that already compile without `audio-analysis` (`directory.rs`, `segments.rs`, the repo crates); `analysis::enabled` is false there, so `analysis_caller` returns `None` and no new query runs, the same branch the "analysis disabled" test case covers. The `--no-default-features` build in the gates is the compile check.
- Cost per episodes.json call by a subscriber with analysis on: three queries more than today, all on indexed columns and bounded by one podcast: two for `podcast_cuts` (counts over the podcast's jobs and segments), one `cut_rows` for at most `per_page` episodes (30 from the web UI, 100 at most, directory.rs clamps it). Rows: one per segment of the listed episodes, typically 2-6 per analysed episode (intro, outro, a few ads), so under 200 rows for the web UI's page and about 2 000 in the worst case (100 episodes × 20 segments). The page's polling (only while a row is queued or running, at most `POLL_MAX_MS`) repeats them every `POLL_MS`. Fine on a Raspberry Pi with SQLite. Query 1 of `podcast_cuts` counts the podcast's episodes through the `episodes(podcast_id)` index and filters them row by row with `FROM_FEED_SQL`: a podcast with thousands of episodes means thousands of index rows per call, a few milliseconds even on SQLite, repeated on each poll tick only while a row is queued or running. Accepted. Query 2 grows with every segment of the podcast's analysed episodes (two indexed subqueries per segment); with today's backfill (10 episodes, plus new ones) that is tens to hundreds of segments. If PRD phase 2 lets a listener analyse a whole back catalogue, revisit it then (for example compute the summary on page 0 only and keep it in the page).
- Web: no dependency; two small components; at most a few dozen marks per row.

## Failure modes

- A repo error in the three reads: 500 for the page, as an `analysis_views` error is today; the page shows its existing error card.
- Account settings fail to load: the Skip / Keep buttons stay disabled with neither pressed, "Couldn't load skip settings. Try again" under them (the button calls `loadSkipPrefs` again); the map draws with the defaults (skip both), the player skips nothing (today's rule).
- A Skip / Keep write fails: the choice rolls back to what the server last confirmed and the toast "Couldn't save the skip setting, try again." shows; an expired session goes through `sessionExpired`.
- Two quick clicks (Ads, then Intros, outros; or a podcast choice while an account toggle is saving): the POSTs go one after the other through the single queue, none is lost.
- The session expires while the page is open: the next episodes.json read has no session, so the section and the maps disappear (as the analysis menu does today).
- A cut that runs past the analysed duration is clamped to the bar's end; one that starts past it is not drawn. A job without `analysed_duration_ms`: the feed's `duration` is the scale. An episode without a feed `duration`: no bar, as today.
- Analysis off or the build without `audio-analysis`: no section, plain bars, `podcast_id` absent, account preferences only.

## Verification criteria

Repo, both backends (`crates/rpodder-db/tests/analysis_repo.rs`, both added to the `both!` list; one setup helper shared by the two):
- Setup: podcast `p` (`podcast(r, 1)`); episodes `e1`, `e2`, `e3` via `episode(r, p.id, Some(t0()))` (from a feed read) and `e4` via `bare_episode` (not from a feed); `run_job(r, &e1, Done, None, t0())`, the same for `e2` and `e4` (150 000 ms each through `outcome`), `run_job(r, &e3, Failed, Some("x"), t0())`; users `u1`, `u2`, `u3` created as `reports_add_remove_and_suppression` does; segments with `seg` + `replace_for_episode`: e1 intro 0–5 000, ad 30 000–60 000, ad 90 000–95 000 (reported by `u2` and `u3`: suppressed); e2 ad 70 000–100 000, outro 140 000–150 000, ad 120 000–125 000 (reported by `u1`); e3 ad 0–10 000 (failed job); e4 ad 0–10 000 (done job, not from a feed).
- `podcast_cuts_rules`:
  - `podcast_cuts(p, u1)` = `{episodes 3, analysed 2, analysed_ms 300 000, ad_ms 60 000, intros 1, outros 1}` (e3 failed and e4 not from a feed count nowhere);
  - `podcast_cuts(p, u2)` = the same with `ad_ms 65 000` (the 120 000 ad is only `u1`'s report);
  - a second podcast `p2` (`podcast(r, 1)`) with one episode from `episode(r, p2.id, Some(t0()))` and no job: `{episodes 1, all else 0}`.
- `cut_rows_rules`: `cut_rows(&[e1, e2, e3], u1)` returns 7 rows ordered by episode id, then start (assert against the ids sorted); e1 and e2 rows carry `Some(150 000)`, the e3 row `None` (`outcome` sets a duration only for `Done`); the e1 90 000 row has `suppressed` true and `reported_by_me` false; the e2 120 000 row `reported_by_me` true and `suppressed` false; `cut_rows(&[e4], u1)` returns its one row (the map does not filter on feed reads); `cut_rows(&[], u1)` is empty; `cut_rows(&[e1], u2)`'s 90 000 row has `reported_by_me` true.

Server (`crates/rpodder-server/src/tests/analysis/requests.rs` and the new `podcast_cuts.rs`):
- In `requests.rs`: `page_of(app, headers) -> Value` returns the whole episodes.json body for `FEED` (what `analysis_of` does today, which then maps over it). In the three existing gating tests, after their current asserts, assert the new fields with `page_of` on the same headers, after adding one segment to the first episode (`SegmentRepo::replace_for_episode`, intro 0–5 000) so a `cut_map` would exist:
  - `episodes_json_analysis_ignores_basic_auth` (default config, Basic Auth): no `cut_summary` key, no episode with `cut_map`;
  - `episodes_json_analysis_hidden_for_anonymous_non_subscriber_and_disabled` (anonymous, bob's cookie, alice with analysis disabled): the same absences in each case;
  - `episodes_json_analysis_with_private_directory` (Basic Auth, `public_directory` false): `cut_summary.episodes == 1` and "Episode 1" has a `cut_map` with one cut.
- In `podcast_cuts.rs` (module gated on `audio-analysis`, using the parent's `podcast`, `episodes`, `subscribe`, `segment`, `media_url`, `segments_uri`, `FEED` and `requests::{finished, cookie}`):
  - `episodes_json_has_cut_summary_and_maps`: `podcast(FEED)`, `episodes(3)`, alice subscribed; `finished(e1, Done)`, `finished(e2, Done)` (150 000 ms each); segments via `SegmentRepo::replace_for_episode`: e1 intro 0–5 000, ad 30 000–60 000; e2 ad 70 000–100 000, outro 140 000–150 000, ad 120 000–125 000, the last reported by alice (`SegmentRepo::add_report`). GET episodes.json with alice's cookie:
    - `cut_summary` = `{podcast_id: p.id, episodes 3, analysed 2, analysed_ms 300000, ad_ms 60000, intros 1, outros 1}`;
    - "Episode 1" `cut_map` = `{duration_ms 150000, cuts [intro 0–5000, ad 30000–60000]}`, flags false;
    - "Episode 2" `cut_map.cuts` has 3 entries in start order, the 120000 one `reported_by_me: true`;
    - "Episode 3" has no `cut_map`;
    - `?page=5` (past the end): `cut_summary` still present, `episodes` empty.
  - `segments_carry_the_podcast_id`: alice subscribed, GET `segments_uri(FEED, &media_url(1))` with her Basic Auth → `podcast_id == p.id`; the same with analysis disabled (`TestApp::with_config(json!({"audio_analysis_enabled": false}))`) → no `podcast_id` key.
- In the new `account_settings.rs` (not feature-gated, so `--no-default-features` test runs keep it), using `TestApp` and `create_user` as the other test files do:
  - `podcast_skip_keys_round_trip`: no test covers the account settings route today, and this phase is the first to use its `remove`. With alice's cookie, POST `/api/2/settings/alice/account.json` `{"set": {"rpodder_skip_ads": true, "rpodder_skip_ads:P": false}}` → 200; GET has both; POST `{"set": {}, "remove": ["rpodder_skip_ads:P"]}` → 200; GET has `rpodder_skip_ads: true` and no `rpodder_skip_ads:P`. (Merge and remove happen in the handler; the backends only store the object, which every existing settings write already exercises on both.)
- In `crates/rpodder-server/src/tests/episode_cache.rs`, `an_analysed_episode_is_ready_and_identical` (the cache-entry return of `/me/segments`): also assert `plain["podcast_id"]` and `cached["podcast_id"]` equal `fx.podcast.id` as a string.

Web unit tests (`node --test`; `src/lib/podcastCuts.test.ts` added to `web/package.json`'s test script):
- `podcastCuts.test.ts`:
  - `cutTime`: 0 → "0 s", 46 000 → "46 s", 64 000 → "1 m 04 s", 2 086 000 → "34 m 46 s", 7 500 000 → "2 h 05 m";
  - `sharePct`: (2 086 000, 43 380 000) → "4.8 %", (0, 1000) → "0 %", (10, 1 000 000) → "<0.1 %", (700, 1 000 000) → "0.1 %", (5, 0) → null;
  - `mapWidthPct`: (3600, 7200) → 50, (60, 7200) → 1.5, (7200, 7200) → 100, (100, 0) → 100;
  - `cutBoxes` with prefs `{jingles: true, ads: true}` unless noted: map `{duration_ms: 100000, cuts: [intro 0–5000, ad 30000–60000]}` → `[{left 0, width 5, style 'jingle'}, {left 30, width 30, style 'ad'}]`; map `{duration_ms: null, cuts: [ad 10000–20000]}` with fallback 200 000 → `[{left 5, width 5, style 'ad'}]`; a cut 90 000–120 000 with duration 100 000 → `{left 90, width 10}`; a cut 120 000–130 000 with duration 100 000 → dropped; the ad with prefs `{jingles: true, ads: false}` → 'kept'; a reported intro → 'kept'; an outro → 'jingle'; `undefined` map → `[]`; duration 0 and fallback 0 → `[]`. (Suppressed and `unknown` → 'kept' come from `eligible`, already covered in skipScheduler.test.ts.)
- `skipPrefsLogic.test.ts`: `podcastKey('ads', 'P')` → "rpodder_skip_ads:P"; `podcastOverrides({"rpodder_skip_ads:P": false, "rpodder_skip_jingles:P": true, "rpodder_skip_ads:Q": "no", "rpodder_skip_ads": true, "other:P": false})` → `{P: {ads: false, jingles: true}}`; `withOverride` (sets a kind; removes it; dropping the emptied entry; the input object unchanged); `prefsFor` (the override on top of the account, the other kind from the account, no id → the account, unknown id → the account).

Docker E2E (`tests/docker/tests/18_podcast_cuts.sh`; runs after `12_segments.sh`, which leaves `jingle-dai` analysed, its ep1 with stored segments (intro, the 60-80 s ad, outro), and `$RPODDER_USER` subscribed through device `e2e-seg`; `16_episode_cache.sh` only reads `jingle-dai` and scripts 13-17 change nothing on it (not `jingle-a`: 12 purges it at its end; not `jingle-b`: its single episode carries one clip shared with other podcasts and may keep no stored segment, so a count comparison there can be 0 = 0); it defines its own `MOCK_FEED_HOST` and feed variable with the same defaults as 12 rather than relying on 12's variables; same skips as 12 when mock-rss or analysis is unavailable; the compose instances run with the default `public_directory` true; cookie login as in `17_listening.sh`):
1. Cookie login as `$RPODDER_USER`; `wait_until` episodes.json of `jingle-dai` (cookie) has `.cut_summary.analysed >= 1`.
2. `cut_summary.podcast_id` is a non-empty string; `.cut_summary.episodes >= .cut_summary.analysed`; `ad_ms`, `intros`, `outros` are numbers ≥ 0.
3. For "Jingle DAI ep1": `(.cut_map.cuts // []) | length` is at least 1 and equals `[/me/segments (Basic Auth) .segments[] | select(.reportable != false)] | length` (copy-only ads are built at read time, segments.rs:354, never stored, so the filter leaves exactly the stored segments), and `/me/segments .podcast_id` equals `cut_summary.podcast_id`.
4. episodes.json with Basic Auth only: no `cut_summary` key and no episode with `cut_map`.

Gates: `cargo fmt`, `clippy -D warnings`, `cargo test --workspace` with `RPODDER_TEST_PG_URL` (repo tests on PostgreSQL too), `cargo build --no-default-features`, `bun run build`, `bun run test` in web, the Docker E2E on SQLite and PostgreSQL (`COMPOSE_PROJECT_NAME=rpodder-e2e`). The web has no `svelte-check` script; `bun run build` is its compile check.

Browser walkthrough (rebuilt image on a spare port, a subscriber of a podcast with analysed episodes, account settings "skip both"). Expected results:
- The four cards equal the API's `cut_summary` passed through `cutTime` / `sharePct` (checked against `curl` of episodes.json); on a subscribed podcast with no done job, the "No episodes analysed yet" line and the two groups.
- Keep on "Ads": every hatched mark on the page becomes an outline at once; `GET /api/2/settings/<user>/account.json` has `rpodder_skip_ads:<id>: false`; after a reload Keep is still pressed; Settings → playback still shows "Skip ads" on. Skip on "Ads" again: the key is gone from account.json and the marks are hatched again.
- With "Keep ads" on this podcast, play an episode across an ad mark: no skip and no skip toast; the skip popover shows "This podcast has its own skip settings, on its page."; an episode of another podcast still skips its ads.
- With the network set to offline (DevTools emulation), click Keep: the button returns to Skip and the toast "Couldn't save the skip setting, try again." shows. With an override stored, offline, click the account's value (a removal): the button returns to the override.
- Click Keep on "Ads" and Keep on "Intros, outros" in quick succession: account.json then holds both keys.
- Sign out and sign in as another user: that user's buttons show their own choices, not the first user's.
- With the settings request blocked (DevTools request blocking on `account.json`), open the page: both buttons disabled, neither pressed, "Couldn't load skip settings. Try again"; unblock and click Try again: the buttons enable and show the choice.
- Bob (not subscribed) and a signed-out visitor: no section, bars without marks.
- Phone 390 px: cards 2 × 2, the two groups wrap under the cards, each row's map on its own line with the duration at its right end; desktop 1280 px: cards in one row of four, the map box 340 px wide.
- Dark and light themes: hatch, solid and outline marks all visible on the bar.
- True scale: a 2-hour episode's bar fills the box; a 2-minute episode next to it is a 6 px sliver.

## Docs

- `docs/API_REFERENCE.md`: the episodes.json row (line 51) adds "and, for subscribed callers with a session, `cut_summary` and per-episode `cut_map`"; the `/me/segments` row (line 99) adds "the response names the `podcast_id`".
- `docs/src/api/directory.md`, after the `has_segments` row: rows for `cut_summary` ("For a subscribed caller with a session (or any authenticated caller when the directory is private), when analysis is on: the podcast's id, its episodes from feed reads, how many are analysed, their analysed length, and the ad time, intros and outros found in them, leaving out segments you reported and suppressed ones") and `cut_map` ("Same condition: the episode's segments with their kind, position and report flags, and the analysed file's length; absent when it has none").
- `docs/src/api/episodes.md`, the `/me/segments` field table: `podcast_id` ("The podcast's id; absent when analysis is off. Per-podcast skip preferences are stored under `rpodder_skip_ads:<podcast_id>` and `rpodder_skip_jingles:<podcast_id>` in the account settings; a missing key means the account setting applies").
- `docs/src/user-guide/web-ui.md`, after the Skip jingles / Skip ads paragraph (line 167) and in the podcast page section: "Cuts on this podcast", the per-podcast Skip / Keep (overrides the account setting for that podcast only, honoured by the web player; choosing the same value as the account setting makes the podcast follow it again), and the cut map on each episode.
- `docs/src/admin-guide/audio-analysis.md` line 3: "(**Skip jingles** and **Skip ads**, on by default, saved with each account and adjustable per podcast)".

## Out-of-scope follow-ups

- "Analyse the next 10" and the analysis strategy selector (PRD phase 2).
- A help page for "How cuts are found".
- Copy-only ad slots and copy / cache-entry timelines on the map.
- A per-podcast override in the player's skip popover (today it only says one exists).
- The settings handler: ignored `?podcast=` scope, and a whole-object read-modify-write that two clients can race (`/eg-fix-bug`).
