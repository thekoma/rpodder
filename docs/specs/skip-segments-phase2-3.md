# Design: recurring-segment detection, phases 2 and 3 ("skip" and "correct")

Status: design, revision 2 (critic round 1: the early-finish path lets the element fire its own `pause`/`ended`; readiness: ready). This implements Phases 2 and 3 of [the PRD](../prds/skip-jingles-ads-chromaprint-2026-11-30.md):

- Phase 2: FR-20, FR-24 to FR-27, FR-28 skip states, FR-29 without reports, and FR-32.
- Phase 3: FR-21 to FR-23, FR-29 reports, FR-33 recent reports, and the `rpodder_segment_reports` metric (X11 in phase 1).

It builds on [phase 1](skip-segments-phase1.md), which landed in commit `145bc69`. The two phases ship as two commits.

**Legal note:** the PRD says to settle OQ1 (legal review) before shipping P2 publicly. This work is for a local release candidate; OQ1 stays open for the user.

## Phase 2: skip

### Preferences (FR-20)

- **Settings keys.** Two account-scope settings, `rpodder_skip_jingles` and `rpodder_skip_ads`, are booleans; a missing key means `true` (G26). They go through the existing `/api/2/settings/{u}/account.json`, using `fetchAccountSettings` and `postAccountSettings` in `web/src/lib/api.ts`. There is no server change.
- **New module `web/src/lib/skipPrefs.svelte.ts`:**
  - `export const skipPrefs = $state({ jingles: true, ads: true, loaded: false })`;
  - `export async function loadSkipPrefs(username: string): Promise<void>` reads both keys, treats a missing key as true, sets `loaded`, and caches for 60 s like `webDevice.ts:124-136`;
  - `export async function setSkipPref(username: string, kind: 'jingles' | 'ads', value: boolean): Promise<void>` updates the state optimistically and posts `{set: {key: value}}`. On failure it rolls back and shows an error toast.
- **Loading.** The player calls `loadSkipPrefs` in `play()`, next to its other per-user reads.
- **Not loaded means nothing is skipped.** `effectivePrefs()` enables no kind until `skipPrefs.loaded` is true, and `decide` receives `effectivePrefs()`. A failed read leaves `loaded` false (and sets `failed`). The toggles in the settings page and the popover are disabled until `loaded`, with a short "Loading…" or "Couldn't load" hint; opening the popover retries the read.
- **Races and accounts.** Every write bumps a generation counter, and a read that started before it is dropped. A read result is also dropped while any write is in flight, and a write that settles while `loaded` is false re-runs the read once, so the other key's stored value becomes known. Writes are queued per key so the POSTs arrive in toggle order; if the last queued write fails the value rolls back to the last one the server confirmed. A write that finishes after an account change touches no state. The module is a singleton, so a change of username resets the values to the defaults, sets `loaded = false` and drops in-flight reads. The pure rules (missing key means true, stale read, owner change, nothing enabled before load) live in `web/src/lib/skipPrefsLogic.ts`.

### Pure decision logic: `web/src/lib/skipScheduler.ts` (type-only imports)

```ts
export const NATURAL_STEP_S = 1.5;      // a position change larger than this between two ticks is a seek
export const LAND_BEFORE_END_S = 1.0;   // R6
export const MERGE_GAP_S = 1.0;
export const END_SLACK_S = 2.0;         // FR-25
export interface SkipInput {
  segs: Segment[];                       // visible segments (DAI guard already applied)
  prev: number;                          // media position at the previous tick (s)
  now: number;                           // media position now (s)
  userSeeked: boolean;                   // the change since prev came from a user seek/skip/scrub
  justPositioned: boolean;               // first evaluation after load/resume positioning, or after segments arrived
  durationS: number;
  prefs: { jingles: boolean; ads: boolean };
  disarmed: ReadonlySet<string>;         // ids not to auto-skip again in this playback (skipped, undone, played anyway)
}
export type SkipDecision =
  | { action: 'none' }
  | { action: 'skip'; segment: Segment; to: number; finishes: boolean; chain: Segment[] }
  | { action: 'offer'; segment: Segment };
export function eligible(seg: Segment, prefs: SkipInput['prefs']): boolean; // intro/outro → prefs.jingles; ad → prefs.ads; unknown → false; reported_by_me or suppressed → false
export function chain(segs: Segment[], from: Segment, prefs: SkipInput['prefs']): Segment[]; // `from` plus the following eligible segments that start less than MERGE_GAP_S after the previous one ends
export function decide(input: SkipInput): SkipDecision;
```

**`decide`:**

1. Let `inside` be the eligible, non-disarmed segment that contains `now` (`start ≤ now < end`, in seconds). If there is none, return `none`.
2. **Natural crossing.** If `!userSeeked`, `0 ≤ now − prev ≤ NATURAL_STEP_S`, and `prev < inside.start`, return `skip`.
3. **Already inside after positioning.** If `justPositioned`, return `skip`. (The player acts on a `skip` only while the element is playing; `#justPositioned` is cleared only by an evaluation while playing, or by a seek.) This covers a resume inside a segment, segments that arrive with the playhead already inside, and a position synced from another device.
4. Otherwise return `offer`. This covers a user seek or scrub into the segment, and any jump bigger than `NATURAL_STEP_S`.

For `skip`:

- `chain = chain(segs, inside, prefs)`;
- `end` is the last chain element's end;
- `to = max(now, end − LAND_BEFORE_END_S)`;
- `finishes = end ≥ durationS − END_SLACK_S`.

### Player integration (`web/src/lib/player.svelte.ts`)

**New public state:**

- `lastSkip = $state<{ chain: Segment[]; from: number } | null>(null)`;
- `skipOffer = $state<Segment | null>(null)`;
- `toast = $state<{ id: number; chain: Segment[]; finished: boolean } | null>(null)`.

**New private fields**, all reset in `play()`, `close()` and `reset()`:

- `#disarmed = new Set<string>()`;
- `#prevPos = 0`;
- `#userSeekPending = false`;
- `#justPositioned = false`.

**User seeks versus automatic skips.**

- These set `#userSeekPending = true` before seeking: `seek(v)`, `skip(delta)`, the mediaSession `seekto`/`seekbackward`/`seekforward` handlers, and `undoSkip()` and `playAnyway()`.
- The internal `#autoSkipTo(t)` does not.
- `#finishPositioning()` sets `#justPositioned = true`. A paused `timeupdate` never auto-skips (it may still show an offer), so the flag waits for the first evaluation while playing. A seek also clears it.
- When `analysis` gains segments while playing, `#refreshAnalysis` sets `#justPositioned = true` and calls `#evaluateSkip()` once.

**`#evaluateSkip()`** runs on every `timeupdate`, after `position` is set:

1. If `analysis` is null, or `durationMatches(mediaDuration, analysis.analysed_duration_ms) !== true`: set `#prevPos = now` and return. This is the DAI guard (FR-26). That early return also clears `#userSeekPending` and `skipOffer`.
2. `d = decide({ segs: visibleSegments(analysis, mediaDuration), prev: #prevPos, now, userSeeked: #userSeekPending, justPositioned: #justPositioned, durationS: duration, prefs: effectivePrefs(), disarmed: #disarmed })`.
3. Then set `#userSeekPending = false` and `#prevPos = now`, and clear `#justPositioned` only when the element is playing: a paused tick keeps it, and never acts on a `skip` decision.
4. Act on the decision:
   - **`skip`:**
     - jump first, with `finishes ? #finishFromSkip(now) : #autoSkipTo(to)` (both return whether the jump happened) and only on success:
     - disarm every chain id;
     - `lastSkip = { chain, from: now, wasPlaying }`, `skipOffer = null`, `toast = { id: ++n, chain, finished: finishes }`;
     - then `navigator.mediaSession?.setPositionState?.({ duration, position, playbackRate })`, inside try/catch.
   - **`offer`:** `skipOffer = segment`.
   - **`none`:** if `skipOffer` is set and `now` is no longer inside it, set `skipOffer = null`. Before acting, any `skipOffer` that has become ineligible (the preferences changed) is dropped too.

**Automatic jumps and early finish.**

- `#autoSkipTo(t)` seeks through the same internal path as `seek()`: the seek burst closes the play segment, and the local position is saved. It does not set `#userSeekPending`.
- The body of the existing `ended` listener moves into `#handleEnded(endSeconds)` (a pure refactor; the listener calls it).
- `#finishFromSkip()` does **not** pause by hand. It moves the playhead to the end through `#autoSkipTo(a.duration)` (`a.currentTime = a.duration`). The element then finishes by itself and fires `pause` and `ended` in that order. The existing `pause` listener saves `a.currentTime`, which is now the duration, and the `ended` listener runs `#handleEnded`. So the local record and the uploaded play action both say "finished" (FR-25, R4), and no saved position goes back to the start of the outro. A paused element fires neither `pause` nor `ended` and has no open play segment (only `skipOffered()` can reach this: a paused `timeupdate` never auto-skips), so there `#finishFromSkip` calls `#handleEnded(Math.floor(a.duration))` and uploads the finished position directly with `#upload(Math.floor(from), Math.floor(a.duration))`. `#autoSkipTo` and `#finishFromSkip` return whether the jump happened, and the disarm, `lastSkip` and toast bookkeeping is committed only on success.

**Public methods:**

| Method | Behaviour |
|---|---|
| `undoSkip()` | If `lastSkip` is set: user-seek to `lastSkip.chain[0].start_ms / 1000`. The chain stays disarmed. Clear `toast` but keep `lastSkip`, so Undo stays reachable in the popover until the next skip (R3). If the skip had finished the episode, the element is in the ended state: and it was playing when the skip fired (`lastSkip.wasPlaying`; a paused finish stays paused), call `a.play()` after the seek, which restarts from the new position, and the normal `playing` listener opens a new play segment. |
| `skipOffered()` | If `skipOffer` is set and the DAI guard still holds (`durationMatches(...) === true`): build its chain, disarm it, then finish or `#autoSkipTo(end − 1)` as above. Set `lastSkip` and `toast`. |
| `playAnyway(seg)` | Disarm `seg`, then user-seek to `seg.start_ms / 1000`. |

### UI

**New `web/src/lib/components/SkipToast.svelte`**, mounted once in `routes/+layout.svelte` next to `MiniPlayer`:

- An always-present `<div role="status" aria-live="polite">`.
- With `player.toast` set it shows the text and an `Undo` button (at least 24×24 px, reachable with Tab). Focus is not moved.
- Text: `Skipped ad · 0:32`, `Skipped intro · 0:12`, or `Skipped outro · Episode finished`. The kind comes from `chain[0]`, and the time is the chain's total length in media time (`formatClock`).
- It stays 8 s. The timer pauses while the toast is hovered or focused, and Esc dismisses it.
- It is positioned above the docked player and never covers the focused control.

**`MiniPlayer.svelte`:**

- When `player.skipOffer` is set, show a button `Skip ad` / `Skip intro` / `Skip outro`: next to the play controls on desktop, under the slider in the phone sheet. It calls `player.skipOffered()`.
- A new icon button (lucide `Scissors`, `aria-label="Skip settings"`) next to the speed button opens `SkipPopover`, on desktop and in the sheet.

**New `web/src/lib/components/SkipPopover.svelte`:**

- The two toggles, "Skip jingles" and "Skip ads", bound to `skipPrefs` through `setSkipPref`.
- The phase 1 status label.
- `Last skip: Ad 0:32 · Undo` when `lastSkip` is set.
- The segment list. Each row shows the time range, the kind and `Play anyway`; P3 adds `Don't skip this` or `Undo report`.
- When it opens, focus moves to the first toggle. Esc closes it and returns focus to the button.

**`routes/settings/+page.svelte`:** the same two toggles go in the playback section, next to the position-sync toggle (`:59-75`, `:161-166`).

**Markers:** segments that will not be skipped get the class `.seg-off`, drawn as an outline in `var(--ink-2)` with no fill. These are disabled kinds, `unknown`, and reported or suppressed segments.

### Tests (P2)

**`web/src/lib/skipScheduler.test.ts`**, added to the `package.json` `test` script:

- a natural crossing skips;
- a step of more than 1.5 s offers;
- a user seek into a segment offers;
- `justPositioned` inside a segment skips;
- a disabled kind gives `none`;
- `unknown` never skips;
- a disarmed segment gives `none`;
- a reported or suppressed segment gives `none`;
- a merged chain lands 1 s before the last end;
- `finishes` near the end;
- the target is never before `now`;
- `chain` skips ineligible neighbours.

**Browser walkthrough** on the RC with real podcasts:

- an intro is auto-skipped, with the toast and Undo;
- seeking into an ad shows the button;
- turning off "Skip ads" stops ad skips;
- an outro finishes the episode;
- "Markers hidden" means no skips;
- a skip into the outro while paused (via the Skip button) finishes the episode, uploads the finished position, and Undo does not start audio;
- Undo after an auto-skip that finished a playing episode returns to the outro start and resumes playing;
- the toast's focus returns to the previous control when it is dismissed, when the player closes and when another episode starts;
- with the settings request failing, nothing is skipped and the toggles are disabled with a hint.

**`web/src/lib/skipPrefsLogic.test.ts`**, added to the `test` script: a missing key means true; stored booleans are used and other values count as missing; a read from before a write is stale; a different account resets; nothing is enabled before load.

## Phase 3: correct (shared reports)

### Migration `007_segment_reports` (PG and SQLite, idempotent, with `.down.sql`, registered in `MIGRATIONS`)

```sql
CREATE TABLE IF NOT EXISTS segment_reports (
    segment_id UUID NOT NULL REFERENCES episode_segments(id) ON DELETE CASCADE,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (segment_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_segment_reports_user ON segment_reports (user_id);
```

SQLite uses `TEXT` for the UUIDs and timestamps.

**Reports follow segment identity (X10).** A recompute that keeps a segment (same kind, edges within ±1 s) keeps its id, so the segment keeps its reports. A segment that moves further is a new segment, and its old reports cascade away.

`SegmentRepo::replace_for_episode` therefore changes in both backends. It no longer does a blanket `DELETE` then `INSERT`. It runs in one transaction:

1. delete the episode's segments whose id is not in the new set;
2. update the rows whose id is reused (`start_ms`, `end_ms`, `kind`, `confidence`, `algo_version`; `created_at` unchanged);
3. insert the rest.

### Repo (`SegmentRepo` additions, both backends)

```rust
fn add_report(&self, segment_id: Uuid, user_id: Uuid, now: DateTime<Utc>) -> Result<bool>; // ON CONFLICT DO NOTHING; true if inserted
fn remove_report(&self, segment_id: Uuid, user_id: Uuid) -> Result<bool>;
fn find_segment(&self, segment_id: Uuid) -> Result<Option<EpisodeSegment>>;
/// For every segment of the episode: (segment_id, reported_by_me, suppressed).
/// suppressed = reports from >= 2 distinct users OR from any admin (users.is_admin).
fn report_states(&self, episode_id: Uuid, user_id: Uuid) -> Result<Vec<(Uuid, bool, bool)>>;
fn recent_reports(&self, limit: i64) -> Result<Vec<ReportedSegment>>;   // newest last_report_at first
fn report_count(&self) -> Result<i64>;
```

New core type: `#[derive(Debug, Clone, Serialize)] pub struct ReportedSegment { pub episode_title: String, pub podcast_title: String, pub kind: SegmentKind, pub start_ms: i64, pub end_ms: i64, pub reports: i64, pub suppressed: bool, pub last_report_at: DateTime<Utc> }`. As in the phase 1 `stats`, a title equal to one of the item's URLs is blanked.

### API

**`POST /api/2/me/segments/report`** with body `{"segment_id": "<uuid>"}`, and **`DELETE /api/2/me/segments/report`** with the same body. Both sit in the authenticated group. `DELETE` only removes the caller's own report, so it skips the visibility and analysis-enabled checks: a user who has since unsubscribed from a private feed, or an instance with analysis switched off, can still withdraw a report.

| Case | Response |
|---|---|
| Analysis disabled (`POST` only) | 404 |
| Body is not JSON, or the UUID is malformed | 400 |
| Unknown segment (`POST` only) | 404 |
| Private feed (`feed_is_private` on the stored URLs) and the user is not subscribed (`POST` only) | 404 |
| `POST` | 200 `{"reported": true}` |
| `DELETE` | 200 `{"reported": false}` |

Both methods are idempotent.

**Other changes:**

- **`GET /api/2/me/segments`:** each segment gains `reported_by_me: bool` and `suppressed: bool`, from one `report_states` call.
- **Chapters mirror:** leaves out segments the caller reported and suppressed segments. The echo filter still compares against all segments.
- **`GET /api/admin/analysis`:** gains `recent_reports` (the 10 newest).
- **Metrics:** gauge `rpodder_segment_reports`, from `report_count`. The PRD (FR-34) names it `rpodder_segment_reports_total`; the `_total` suffix belongs to counters in Prometheus, and this value goes down when a report is withdrawn, so the gauge drops the suffix, like `rpodder_segments`.
- **Accounts:** reports are deleted with the account (FK cascade). Other users only ever see `suppressed`, never who reported.

### Web (P3)

- **`api.ts`:**
  - `Segment` gains `reported_by_me?: boolean` and `suppressed?: boolean`;
  - `reportSegment(id: string)` and `unreportSegment(id: string)` return `Promise<boolean>`;
  - `AnalysisAdmin` gains `recent_reports`.
- **`SkipPopover`:** each row gets `Don't skip this`, or `Undo report` when `reported_by_me`. On success the player refreshes `analysis` with `getSegments` straight away. Suppressed rows read `Not skipped (reported)`.
- **Admin card:** "Recent reports" lists episode, podcast, kind, time range, number of reports, and suppressed.

### Tests (P3)

- **Repo (both backends):**
  - add, remove and idempotency;
  - suppression by 2 users, and by 1 admin;
  - cascade on user delete and on segment delete;
  - reports survive a recompute that keeps the id, and vanish when the id changes;
  - `recent_reports` blanks URL titles;
  - `report_count`.
- **Router:**
  - report, then withdraw, with idempotent repeats;
  - 404 for an unknown segment, and for a private feed when not subscribed;
  - 400 for a bad UUID;
  - 401 when unauthenticated;
  - `reported_by_me` and `suppressed` in `/me/segments`, first with 2 users, then with an admin;
  - the mirror leaves out reported and suppressed segments;
  - `recent_reports`;
  - the metric.
- **Web:** `decide` ignores segments with `reported_by_me` or `suppressed`.
- **E2E (`12_segments.sh`, before the purge step):**
  - the admin test user reports ep1's ad, which becomes `suppressed: true`;
  - ep1's chapters no longer contain an advertisement entry;
  - `DELETE` brings it back.

## Out of scope

- Per-podcast overrides.
- Marking missed segments, and boundary editing.
- Admin moderation beyond the list.
- A sound cue on skip, and a time-saved counter.
- Native client support beyond the API.
