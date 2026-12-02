# Design: player phase A (one seek bar, persistent cuts, Now playing panel, restore on reload, skip counters)

Rev 5. Implements `docs/specs/player-redesign-brief.md` §4.A, which the user confirmed on 2026-12-02. The approved mocks are the "rpodder player mocks" Design canvas: artboards Main, SeekBar and Phone. Brief points 4 (Up next) and 6 (podcast page) belong to phases C and B.

## Why

These are the user's own words, kept in Italian:
1. "l'interfaccia del player é solo in basso non posso allargarla per leggere i dettagli dell'episodio"
2. "c'é una splendida barra a scorrimento a tutto schermo che non posso cliccare (se a mouse over comparisse il pallino sarebbe comodo) e ce n'é una troppo piccola da usare per episodi lunghi, terrei solo quella grande"
3. "La colorazione della barra mostra i cut solo prima che vengano eseguiti … non ho modo di rendermene conto dopo"
5. "quando ricarico lo schermo non perdo lo stato di esecuzione". The user chose to restore paused at the position minus 5 s, with "un clic o la barra spaziatrice" to resume, and never autoplay.
7. "metriche su quanta pubblicitá/jingle abbiamo saltato … vanno raccolti durante l'ascolto". Phase A starts collecting the skip counters, so that no skip is lost before the stats screen (phase D) exists.

## Scope

In:
1. `SeekBar.svelte`: one full-width bar. It replaces the 3 px progress rule and both `<input type="range">` seek sliders (docked bar and sheet).
2. Skipped cuts stay drawn as gaps, and a click on a gap replays the cut.
3. `NowPlayingPanel.svelte`: a docked side panel from 1024 px (`lg`) that pushes the page content. Below 1024 px, the existing sheet carries the same content.
4. `CutsList.svelte`, shared by the panel and the sheet. The segment list and the "Don't skip this" report action move there from `SkipPopover.svelte`, as the user confirmed. The popover keeps the skip toggles, the analysis status and "Last skip … Undo".
5. Restore after a page reload, paused at position − 5 s.
6. The Space shortcut, which resumes only when nothing has focus.
7. Skip counters:
   - migration 013;
   - the `ListeningRepo` trait;
   - `POST /api/2/me/skips`;
   - a client report sent when the skip toast closes without Undo.
8. `GET /api/2/data/episode.json` falls back to the normalised podcast and episode URL when the raw one finds nothing. This is purely additive: every exact match still works.

Out:
- the Up next tab (phase C);
- the stats screen (phase D);
- per-podcast skip preferences (phase B);
- snapping the label to the nearest cut;
- sendBeacon or retry queues;
- rate limiting (the project has none on any route);
- the settings `scope_id` bug (a separate `/eg-fix-bug`);
- `CHANGELOG.md`, which changes only at release time (AGENTS.md).

## Surfaces touched

Web:
- `web/src/lib/components/SeekBar.svelte` (new)
- `web/src/lib/components/CutsList.svelte` (new)
- `web/src/lib/components/NowPlayingPanel.svelte` (new)
- `web/src/lib/components/EpisodeDetails.svelte` (new)
- `web/src/lib/components/Cover.svelte`: a new size, `panel: 'w-24 h-24 text-2xl'`
- `web/src/lib/seekBar.ts` (new, pure) + `seekBar.test.ts`
- `web/src/lib/skipReport.ts` (new, pure) + `skipReport.test.ts`
- `web/src/lib/nowPlaying.svelte.ts` (new)
- `web/src/lib/playerLogic.ts`: `restorePlan()`, plus tests in `playerLogic.test.ts`
- `web/src/lib/player.svelte.ts`: details below
- `web/src/lib/api.ts`: `reportSkips()`, `getEpisodeData()`
- `web/src/lib/components/MiniPlayer.svelte`, `SkipPopover.svelte`
- `web/src/routes/+layout.svelte`
- `web/package.json`: add `src/lib/seekBar.test.ts src/lib/skipReport.test.ts` to `"test"`

The Vite proxy already forwards `/api`.

Server:
- `migrations/postgresql/013_listening_skips.{up,down}.sql`, `migrations/sqlite/013_listening_skips.{up,down}.sql`. The 013 SQLite down file goes first in the `migrations_down_then_up` list (rpodder-db/src/lib.rs:630); `sqlite_migrate_is_idempotent` needs no change. Also `"013_listening_skips"` is appended to the compiled `MIGRATIONS` list in `crates/rpodder-db/src/lib.rs` (after `"012_analysis_requests_backfill"`; the test at lib.rs:483 compares the list with the files on disk)
- `crates/rpodder-core/src/repo.rs`: the `ListeningRepo` trait. The name covers phase D, which adds the listening-stats reads to it.
- `crates/rpodder-db/src/postgres.rs`: `impl ListeningRepo for PgRepo`
- `crates/rpodder-db/src/sqlite.rs`: `impl ListeningRepo for SqliteRepo`
  - The per-module `with_repo!` macros build a `PgRepo` or a `SqliteRepo` from `Db`, so importing the trait where it is used is enough: `Db` and the macros do not change.
- `crates/rpodder-server/src/routes/skips.rs` (new), `routes/mod.rs` (`pub mod skips;`)
- `crates/rpodder-server/src/main.rs`: `.route("/api/2/me/skips", post(routes::skips::report_skips))` in the same `require_auth_layer` group as `/api/2/me/segments` (main.rs:487). `crate::api_router` is what the in-crate tests use.
- `crates/rpodder-server/src/routes/directory.rs` `episode_data`. Both lookups try the raw value first and the normalised one second:
  - the podcast: `PodcastRepo::find_by_url(raw)`, then `find_by_url(&normalize_url(raw))`;
  - the episode: the existing SQL arm runs with the raw `params.url`, then once more with `normalize_url(&params.url)` if the first finds nothing.

  The response still echoes `params.podcast`, and its `url` is still the stored `eu.url` that the SQL returns.
- Tests:
  - `listening_add_skips_upserts` goes into the existing `crates/rpodder-db/tests/analysis_repo.rs`. It reuses that file's `both!` harness (SQLite always, PostgreSQL when `RPODDER_TEST_PG_URL` is set) and its `Raw` read-back helper; `ListeningRepo` is added to its `Repo` supertrait and blanket impl;
  - `crates/rpodder-server/src/tests/skips.rs` (new, registered in `src/tests/mod.rs`; it uses `TestApp`, that is the real `api_router`);
  - one case added to `crates/rpodder-server/src/tests/directory_access.rs`;
  - `tests/docker/tests/15_skips.sh` (new).
- Docs:
  - `docs/API_REFERENCE.md` and `docs/src/api/episodes.md`: a "POST /api/2/me/skips" section right after the `/api/2/me/segments` one;
  - `docs/src/user-guide/web-ui.md`: the player section (seek bar, Now playing, restore, Space);
  - `CLAUDE.md`: the stale "13 repo traits" / "13 async traits" become 17 (`grep -c '^pub trait' crates/rpodder-core/src/repo.rs` gives 16 today).

## Interfaces

### `POST /api/2/me/skips`

The handler is `report_skips(State, Extension<AuthUser>, body: Bytes)`, in `routes/skips.rs`.

Request:
```json
{ "podcast": "<feed URL as the player has it>", "episode": "<episode URL>",
  "skipped": [ { "kind": "ad", "seconds": 15 }, { "kind": "intro", "seconds": 8 } ] }
```

Order of the checks:
1. Parse with `serde_json::from_slice::<SkipsBody>(&body)` into `struct SkipsBody { podcast: String, episode: String, skipped: Vec<SkipItem> }` and `struct SkipItem { kind: String, seconds: i64 }`. Any parse error gives 400, as in `analysis_requests.rs:64`. The Content-Type is not checked, and axum's default body limit applies (413 above it).
2. Validate, still without touching the DB. Each failure gives 400:
   - `skipped` has 1 to 3 items;
   - `kind` must give `SegmentKind::parse(kind) ∈ {Ad, Intro, Outro}`, so `"unknown"` and any other string give 400;
   - no kind appears twice;
   - `seconds` is from 1 to 43 200.
3. `routes::segments::find_episode(&state, user_id, &body.podcast, &body.episode)` gives 404 for an unknown podcast or episode, and for a private feed the caller does not subscribe to.
4. `ListeningRepo::add_skips(user_id, podcast.id, Utc::now().date_naive(), &list)`: one call, in one transaction. On success: 204. A DB error gives 500.

The handler logs nothing that contains a URL. The route does not check whether analysis is enabled: with analysis off there are no skips, so the client never calls it.

### Data: migration 013

PostgreSQL `013_listening_skips.up.sql`:
```sql
CREATE TABLE IF NOT EXISTS listening_skips (
    user_id    UUID    NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    podcast_id UUID    NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    day        DATE    NOT NULL,
    kind       TEXT    NOT NULL CHECK (kind IN ('ad', 'intro', 'outro')),
    seconds    BIGINT  NOT NULL DEFAULT 0,
    skips      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, podcast_id, day, kind)
);
```
SQLite: the same, with `user_id TEXT`, `podcast_id TEXT`, `day TEXT` (`YYYY-MM-DD`) and `seconds INTEGER`.

Both `.down.sql` files run `DROP TABLE IF EXISTS listening_skips;`. Dropping the counters on a down migration is deliberate.

**Columns.**
- `seconds`: the sum of the seconds reported for that kind.
- `skips`: how many reports included that kind, that is, skip events. A chain of two ads in one jump counts 1.

**Days.** `day` is the UTC day the server received the report. Phase D aggregates by these UTC days.

**Indexes.** The primary key serves the per-user, per-podcast upsert. It does not serve a per-user read by day; phase D adds `(user_id, day)` along with its reads.

### Repo

`rpodder-core/src/repo.rs`:
```rust
pub trait ListeningRepo: Send + Sync {
    /// Adds each (kind, seconds) to the user's counter for the podcast and UTC day; each entry
    /// adds 1 to that counter's `skips`. All entries in one transaction. The handler passes
    /// distinct kinds; a repeated kind would simply be applied twice.
    fn add_skips(
        &self,
        user_id: Uuid,
        podcast_id: Uuid,
        day: chrono::NaiveDate,
        skips: &[(SegmentKind, i64)],
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}
```

Statement, one per entry, the same in both dialects except for the placeholders:
`INSERT INTO listening_skips (user_id, podcast_id, day, kind, seconds, skips) VALUES (?, ?, ?, ?, ?, 1) ON CONFLICT (user_id, podcast_id, day, kind) DO UPDATE SET seconds = listening_skips.seconds + excluded.seconds, skips = listening_skips.skips + 1`.

Mechanics, in both impls: `let mut tx = self.pool.begin().await?`, then one `execute(&mut *tx)` per entry, then `tx.commit().await?`. On an error, dropping `tx` rolls back. SQLite already waits up to 30 s for a contending writer (`busy_timeout`, rpodder-db/src/lib.rs:362).

Binding:
- PostgreSQL binds `Uuid` and `NaiveDate`.
- SQLite binds `uuid.to_string()` and `day.format("%Y-%m-%d").to_string()`, as the other SQLite repos do.
- `kind` is `SegmentKind::as_str()`.

### Web: pure logic

`skipReport.ts`:
```ts
export type SkipEntry = { kind: 'ad' | 'intro' | 'outro'; seconds: number };
export type SkipReport = { podcast: string; episode: string; skipped: SkipEntry[] };
/** Per kind: sum over the chain of max(0, min(end, toS·1000) − max(start, fromS·1000)) ms, then
 *  Math.round to seconds, then drop entries under 1 s. `unknown` is left out. Order: first appearance. */
export function secondsByKind(chain: Segment[], fromS: number, toS: number): SkipEntry[];
/** The report to send when a toast is replaced or closed: the old toast's report, unless `drop` (an Undo, or a reset). */
export function reportOnToastChange(prev: { report: SkipReport | null } | null, drop: boolean): SkipReport | null;
```

`seekBar.ts` (it imports `eligible` from `skipScheduler.ts` and `formatClock` from `format.ts`):
```ts
export type CutState = 'skipped' | 'will-skip' | 'kept';
export function cutState(seg: Segment, o: { skipped: readonly string[]; disarmed: ReadonlySet<string>;
  restoredAt: number | null; prefs: SkipPrefs }): CutState;
export function keyTarget(key: string, now: number, duration: number): number | null;
export function hoverLabel(t: number, seg: Segment | null, state: CutState | null): string;
export function valueText(shown: number, duration: number, seg: Segment | null): string;
export function spaceToggles(e: { key: string; repeat: boolean; isComposing: boolean; ctrlKey: boolean;
  metaKey: boolean; altKey: boolean; shiftKey: boolean; targetIsPage: boolean }): boolean;
```

**`cutState`**, in order:
1. The id is in `skipped`: `skipped`.
2. The id is in `disarmed`: `kept`. That covers a cut that was replayed, undone or played anyway; it will not be skipped again in this play.
3. `restoredAt !== null`, `seg.end_ms / 1000 <= restoredAt` and `eligible(seg, prefs)`: `skipped` (derived after a reload).
4. `eligible(seg, prefs)`: `will-skip`.
5. Anything else: `kept`. `eligible` is already false for a segment that is `reported_by_me` or `suppressed`, for `unknown`, and for a kind the user turned off.

**`keyTarget`**, clamped to [0, duration]; any other key returns null:
- `ArrowLeft` / `ArrowDown`: now − 5;
- `ArrowRight` / `ArrowUp`: now + 5;
- `PageDown`: now − 60;
- `PageUp`: now + 60;
- `Home`: 0;
- `End`: duration.

**`hoverLabel`.** With no segment it returns `formatClock(t)`. Otherwise it returns `${formatClock(t)} · ${name}, ${dur} · ${stateText}`:
- `name`: ad Ad, intro Intro, outro Outro, unknown "Marked segment".
- `dur`: `d = Math.round((end_ms − start_ms) / 1000)`, written `${d} s` when d < 60 and `formatClock(d)` otherwise.
- `stateText`: skipped "skipped · click to replay", will-skip "will skip", kept "kept".

Examples: "1:21:59 · Ad, 17 s · will skip" and "31:00 · Ad, 30 s · skipped · click to replay".

**`valueText`.** It returns `${formatClock(shown)} of ${formatClock(duration)}`, plus `, in ad` / `, in intro` / `, in outro` / `, in marked segment` when a segment is given.

**`spaceToggles`.** True only when all of these hold:
- `e.key === ' '`;
- not a repeat, and not part of a composition;
- no ctrl, meta, alt or shift;
- `targetIsPage`.

`playerLogic.ts` (with `import type { PlayerEpisode }`):
```ts
export const RESTORE_REWIND_S = 5;
/** The resumeAt rule on its own: total = pos.total ?? duration; finished when total > 0 and
 *  pos.position >= total − 30. An unknown total (both null or 0) is not finished. resumeAt uses it. */
export function isFinished(pos: KnownPosition | null, duration: number | null): boolean;
/** Parses the last-episode entry and decides whether to restore it. Null when the raw value is
 *  missing, is not JSON, lacks a string url/title/podcastUrl/podcastTitle, fails isSafeMediaUrl(url), or
 *  isFinished(entry, ep.duration ?? null). Otherwise { ep, at: entry ? max(0, entry.position) : 0 }. */
export function restorePlan(raw: string | null, entry: KnownPosition | null): { ep: PlayerEpisode; at: number } | null;
```
`LocalEntry` extends `KnownPosition` (positions.ts:6), so `localGet(...)` can be passed directly.

### Web: player (`player.svelte.ts`)

**State.**
- `#disarmed` becomes a public `disarmed = new SvelteSet<string>()` (from `svelte/reactivity`; it extends `Set`, so `decide()` is unchanged). `#clearAnalysis` calls `this.disarmed.clear()` instead of creating a new `Set`.
- `skippedIds = $state<string[]>([])`:
  - `#performSkip` appends the chain's ids, without duplicates;
  - `undoSkip()` removes the last chain's ids;
  - `playAnyway(seg)` removes `seg.id`;
  - `#clearAnalysis()` empties it.
- `restoredAt = $state<number | null>(null)`. It lives for the rest of the session on that episode, through `toggle()` and playback, so the cuts skipped before the reload stay visible:
  - a restore sets it (see `#load`);
  - a normal `play()` and `reset()` clear it;
  - a listener `seek(t)` with `t < restoredAt` lowers it to `t`. The cuts between `t` and the old value become `will-skip` again, which is true: playback will reach them and skip them.
- `loading = $state(false)`: true from the start of `#load` until `#startAt` runs, at most `POSITIONING_TIMEOUT_MS`. While it is true, `SeekBar` is disabled. It does not wait for metadata. On iOS, metadata arrives only after Play, and the bar stays usable meanwhile (see `seek()` below).
- `#restoredIdle` (private boolean):
  - a restore sets it to true;
  - the first `playing` event, `play()` and `reset()` set it to false.
  - While it is true, `#saveLocal()` called without an explicit position returns at once. That covers the `pause`, `pagehide`, `visibilitychange` and timer saves. Reloading twice without pressing Play therefore keeps the stored position, instead of rewinding another 5 s each time. A listener seek still saves, because it passes its target.
- `seek(seconds)` change: when `#positioning` is true, `#ready` is false and `#pendingStart !== null` (a restore waiting for metadata), it clamps the target to [0, duration]. It then sets `#pendingStart` to the target and `position` to the target, and returns. The start applies when metadata arrives. Nothing is saved on this path: a reload before metadata keeps the previous stored position. Otherwise `seek` behaves as today.
- `player.position`, `player.duration`, `player.seek()`, `player.playAnyway()` and `player.mediaDuration` are already public (player.svelte.ts:86-88, :433, :881).

**`#load(username, ep, opts: { autoplay: boolean })`.**
- It is extracted from today's `play()`, from `const gen = ++this.#gen` to the end. `play()` keeps its checks (a user switch resets, and the same episode toggles) and calls `#load(username, ep, { autoplay: true })`.
- With `autoplay: false`, it neither mutes nor calls `a.play()`. It then follows the same two branches as today's `play()` (player.svelte.ts:799-818). Only the last step differs:
  - When the lookup won the race: `pos = pickResume(first.positions.get(key), this.recent[key])`, and `#remoteKnown` / `#lastRemoteRead` are set as today.
  - When the timeout won: `pos = this.#localKnown(ep)`. The late lookup result is handled exactly as today (`remoteAccepted`).
  - In both branches:
    - if `isFinished(pos, ep.duration ?? null)`, call `this.reset()`, remove the last-episode key, and stop;
    - otherwise `target = resumeAt(pos, ep.duration ?? null)` (0 without a position), then `start = Math.max(0, target − RESTORE_REWIND_S)`, then `restoredAt = start > 0 ? start : null`, then `#startAt(start)`.
    - `restoredAt` is the start, not the stored position. A cut that ends in those last 5 s is ahead of the playhead, so it is drawn as `will-skip`, and playback skips it again.
  - The position the plan read from `localGet` is used only for the first display. The branch's pick (`pickResume`) decides the start, so the bar can move once when a newer remote position wins.
  - It sets `#restoredIdle = true` before the race.
- With `autoplay: true` the branches end with today's `#startAt(resumeAt(...))`, unchanged.
- `#load` sets `this.position` at once: with autoplay false, to `max(0, plan.at − 5)`; with autoplay true, to 0, as today. Then `#startAt` sets the final value.
- Before `#clearAnalysis()`, `#load` calls `#flushReport()`. Switching episodes as the same user therefore counts the old toast's skip.
- `#load` writes the last-episode key, `rpodder_player_last_<username lowercased>` = `JSON.stringify(ep)`, in a try/catch.

**`restore(username)`.**
- It runs at most once per page load (`#restoreTried`).
- It returns if `this.episode` is set.
- Otherwise: `plan = restorePlan(localStorage value, localGet(username, value.url))`; if there is a plan, it sets the user (as `play()` does) and calls `#load(username, plan.ep, { autoplay: false })`.
- `#remoteKnown` comes out of the lookup exactly as in `play()`. When sync is on and the remote was not read, the first resume (`toggle()`) runs today's remote check.

**`close()`** calls `#flushReport()` first, then removes the last-episode key, then does what it does today. Logout already calls `player.close()` before `apiLogout` (`+layout.svelte` `handleLogout`). Logging out therefore removes the key too, and the keepalive report leaves while the session is still valid.

**Analysis on restore.** `#load` keeps `play()`'s `#refreshAnalysis` call, so a restore reads `/api/2/me/segments` (and may ask about the copy) just as a resumed play does. That is what draws the gaps before the user presses Play.
- The episode was playing before the reload, so its job and any copy match normally exist already. The read then enqueues nothing.
- A job that was missing is created once: `enqueue` is `ON CONFLICT (episode_id) DO NOTHING`, sqlite_analysis.rs:208.
- The cost per reload is one read.

**After a restore.** Pressing Play goes through today's resume path. `#finishPositioning` set `#justPositioned`, so a restored start that lands inside a cut behaves exactly as today's resume into a cut. A start before a cut plays up to the cut and skips it, with a toast and one report.

**`toggle()`.** In the existing `#positioning` branch it calls `this.#mute()` before `a.play()`. Play or Space pressed during the load then plays muted until `#finishPositioning` applies the start and restores the volume. That also covers iOS, which loads metadata only on play.

**Toast and report.** The toast type becomes `{ id, chain, finished, report: SkipReport | null }`.
- `#setToast(next, opts?: { drop?: boolean })`:
  - `const send = reportOnToastChange(this.toast, !!opts?.drop)`;
  - `this.toast = next`;
  - `if (send) void reportSkips(send)`.
- The four places that assign `toast` go through it:
  - `#clearAnalysis` → `#setToast(null, { drop: true })`. It is reached by `reset()`, which also runs on a user switch in `play()`, on session end and in `#bail`; the cookie may then belong to someone else. `#load` and `close()` flush first, so a same-user episode change or close still counts.
  - `#performSkip` → `#setToast({ id, chain, finished, report })`.
    - `report = { podcast: ep.podcastUrl, episode: ep.url, skipped: secondsByKind(ch, from, finishes ? this.duration : to) }`, or null when `skipped` is empty.
    - `from` and `to` are the method's existing arguments, in seconds: from `#evaluateSkip` they are `now` and `d.to`; from `skipOffered` they are `this.position` and `max(position, end − 1)`.
  - `dismissToast()` → `#setToast(null)`. `SkipToast.svelte` calls it for both Esc and its timer.
  - `undoSkip()` → `#setToast(null, { drop: true })`.
- `#flushReport()` is called by `#load`, by `close()`, and as the first statement of the existing `pagehide` listener (player.svelte.ts:219) and of the `visibilitychange` listener (:224). In both listeners it runs before their `!this.#ready` guard. It sends `toast.report` if present and sets `this.toast = { ...this.toast, report: null }`. The toast stays on screen.
- Accepted shortcuts, each marked `shortcut:` in the code:
  - a failed request is not retried;
  - an Undo from the popover after the toast closed does not uncount the skip;
  - flushing on `visibilitychange` (needed on mobile) counts a skip whose Undo comes after the user came back to the tab.
- `#flushReport` takes the report off the toast before it sends it (`const r = this.toast?.report; if (r) { this.toast = { ...this.toast, report: null }; void reportSkips(r); }`). So hiding the tab, the page closing and the later dismiss together send each report at most once.

### Web: `api.ts`

```ts
export async function reportSkips(r: SkipReport): Promise<void>
// request('/api/2/me/skips', { method: 'POST', keepalive: true, body: JSON.stringify(r) }); the
// status is ignored and everything is in try/catch. It never calls sessionExpired (`request` is plain fetch).
export interface EpisodeData { description?: string | null; released?: string | null; duration?: number | null }
export async function getEpisodeData(podcastUrl: string, episodeUrl: string): Promise<EpisodeData | null>
// GET /api/2/data/episode.json?podcast=&url= via request(); null on a non-OK status or on any error.
```

### Web: `SeekBar.svelte`

Prop: `{ variant: 'bar' | 'sheet' }`. It reads `player`, `effectivePrefs()` and `segs = visibleSegments(player.analysis, player.mediaDuration)`. That returns nothing for a copy whose duration does not match, so such a copy shows no marks and no derived gaps.

```
div.hit  role=slider tabindex=0 aria-label="Seek" aria-valuemin=0 aria-valuemax=floor(duration)
         aria-valuenow=floor(shown) aria-valuetext=valueText(shown, duration, segmentAt(segs, shown))
         aria-disabled=(loading || duration <= 0) aria-describedby=<summary id when segs.length>
         style touch-action:none
  div.track    4 px at rest; 8 px when the hit area is hovered, focused or dragged; `sheet`: always 8 px
    div.fill   width = shown/duration·100%, background var(--red)
    div.mark   one per segment: left = min(L%, calc(100% − 6px)), width = W% (markerBoxes), min-width 6px
    div.knob   `bar`: 16 px, visible on hover, focus or drag; `sheet`: 20 px, always visible; centred on shown
  div.label    above the track while hovering (mouse or pen) or dragging; hoverLabel(...); clamped 8 px
               inside the viewport; background var(--ink), text var(--panel)
span.sr-only#seg-summary-{variant}: summary(segs), as today
```

**Hit area.**
- `bar` below `md` (phones) is display only, like today's 3 px rule. `SeekBar` reads `matchMedia('(min-width: 768px)')`, with a change listener in an `$effect` that has a `browser` guard. When that does not match, the `bar` variant renders the track, fill and marks inside an `aria-hidden="true"` wrapper with `pointer-events: none`. It then has no slider role, no tabindex and no label. On phones a tap on the docked bar's title opens the sheet, as today, and seeking happens in the sheet.
- `bar` from `md`: `absolute inset-x-0 -top-[6px] h-4`, inside the docked `section`, which is `position: fixed`, so the section's height does not change. It shares the section's `z-40`.
  - `SkipToast` (`z-[65]`) and `Toasts` (`z-[70]`) sit above it, so it never blocks their buttons.
  - It covers the panel's bottom 6 px (`z-30`), on purpose. The panel body ends with `pb-4`, so nothing clickable sits there.
- `sheet`: `relative h-11`, full width.

`shown` is the drag value while dragging, otherwise `player.position`.

**Marks.** The tokens exist in `app.css`. The classes are new and live in `SeekBar.svelte`'s scoped `<style>`; the ad hatch is copied from MiniPlayer's `.seg-rail .seg-ad` rule before that rule is removed.
- `cut` (skipped): `background: var(--panel)`, `border-inline: 2px solid var(--ink)`, extending 3 px above and below the track. That is the gap in the red line.
- `ad` (will skip): `repeating-linear-gradient(135deg, var(--seg-ad) 0 3px, transparent 3px 6px)`, the existing ad hatch.
- `jingle` (will skip, intro or outro): `background: var(--seg-jingle)`.
- `kept`: `outline: 1px solid var(--ink-2)`, with no fill.

Mapping from state to class:
- `skipped` gives `cut`, whatever the kind;
- `will-skip` gives `ad` for an ad, and `jingle` for an intro or outro (`unknown` is never `will-skip`);
- `kept` gives `kept`.

A cut behind the playhead that was neither skipped nor disarmed (the listener seeked over it) stays `will-skip`. That is true: seeking back before it makes playback skip it.

With reduced motion the height change is instant; otherwise it is a 120 ms height transition.

**Pointer handling.** It is ignored while `aria-disabled`.
- `pointerdown`, primary button only:
  - `setPointerCapture`;
  - `dragging = true`;
  - `dragValue = clamp((x − rect.left) / rect.width) · duration`;
  - remember `downX`.
- `pointermove`: while dragging, update `dragValue`; otherwise, for `pointerType` mouse or pen, set the hover time.
- `pointerup`: if `|x − downX| ≤ 4`, look for the cut under the pointer:
  - each `.mark.cut` element is checked with `getBoundingClientRect()`, widened vertically to the hit area;
  - the last matching mark in DOM order wins;
  - on a hit, call `player.playAnyway(seg)`. Otherwise call `player.seek(dragValue)`.
  Then `dragging = false`.
- `pointercancel`, or Escape while dragging: `dragging = false` with no seek; the knob goes back to `player.position`. On Escape during a drag, the bar's own `keydown` handler calls `preventDefault()` and `stopPropagation()`. The window-level Escape handlers (MiniPlayer's sheet close and SkipToast's dismiss, SkipToast.svelte:74) therefore do not also act. When no drag is in progress, Escape is left alone.
- `pointerleave`: clear the hover.

**Keyboard.** `keydown` with `keyTarget(e.key, player.position, player.duration)`: a non-null result calls `player.seek(t)` and `preventDefault()`. Keyboard users get `aria-valuetext` and no visual label.

Seeking into a skippable segment is a listener seek (`userSeeked`), so it plays. That is today's behaviour.

### Web: `CutsList.svelte` (no props)

**Header.** "Cuts" as an h3. The status comes from the same calls MiniPlayer makes today:
- `durOk = durationMatches(player.mediaDuration, player.analysis?.analysed_duration_ms ?? null)`;
- `statusLabel(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered)`, and `statusLed(...)` with the same arguments;
- "done" means `player.analysis?.status === 'done'`.

On the right:
- when N > 0 cuts are `skipped`: "N skipped · M:SS saved" (`text-brass data`). N counts every cut whose `cutState` is `skipped`, explicit or derived after a reload. M:SS is `formatClock` of their summed lengths;
- otherwise, when analysis is not done: the `statusLabel(...)` text with its LED (the existing vocabulary);
- otherwise, when analysis is done with no segments: "No cuts found".

**Rows** (`ol`, each at least 44 px tall):
- the start time, `formatClock(s.start_ms / 1000)` (`data`);
- the kind and duration, e.g. "Ad" plus "15 s" (the `hoverLabel` duration rule);
- the state:
  - `skipped`: a `.stamp` "Skipped" in `text-success`;
  - `will-skip`: "will skip" (`text-ink-2`);
  - `kept`: "kept" (`text-ink-2`).

**Row actions.**
- "Replay" on skipped rows and "Play" on the others; both call `player.playAnyway(s)`.
- "Don't skip this" / "Undo report" when `s.kind !== 'unknown' && s.reportable !== false`, the predicate SkipPopover uses today. This is moved verbatim from SkipPopover:
  - `report()`, with a local `reporting` state;
  - `reportSegment` / `unreportSegment` from `#lib/api.js`;
  - `notify` / `notifyError` from `#lib/toast.svelte.js`;
  - `player.refreshAnalysisNow()` after a success.
- `playAnyway(seg)` (player.svelte.ts:433) disarms the cut and seeks to its start, so the cut plays from its beginning. With the `skippedIds` removal above, its state becomes `kept`.

### Web: `NowPlayingPanel.svelte`, `nowPlaying.svelte.ts`, `EpisodeDetails.svelte`

**`nowPlaying.svelte.ts`.**
- `export const nowPlaying = $state({ open: readOpen() })`. `readOpen()` returns `localStorage.getItem('rpodder_now_playing_open') === '1'` inside try/catch, and false when `localStorage` is undefined.
- `setNowPlayingOpen(v)` sets the state and writes `'1'` or `'0'`.
- `open` persists whether or not an episode is playing.

**Panel.**
```
{#if nowPlaying.open && player.episode}
aside#now-playing-panel aria-label="Now playing"
  class="hidden lg:flex fixed right-0 top-14 bottom-[calc(4.5rem+1px)] w-[25rem] z-30 flex-col bg-panel border-l border-rule"
  header (h-12, border-b): h2 "Now playing" + X button (aria-label "Close panel") → setNowPlayingOpen(false)
  body (flex-1 overflow-y-auto p-5 space-y-6): <EpisodeDetails/> <CutsList/>
```
- `top-14` is the shell header (`h-14`).
- `4.5rem + 1px` is the docked section at `md+`: its row is `md:h-[4.5rem]`, plus the 1 px top border. The row is one non-wrapping flex line with truncation.
- The panel is not modal: no focus trap, and Esc does not close it.

**`EpisodeDetails.svelte`.** Prop: `{ compact?: boolean }`.
- **Not compact:** the cover (`<Cover size="panel">` from `ep.imageUrl`; Cover has its own fallback), the title (h3, from `PlayerEpisode`), and the podcast link to `/discover/podcast?url={encodeURIComponent(ep.podcastUrl)}`.
- **Both modes:**
  - a meta line "date · duration":
    - date: `formatDate(released)`, else `formatDate(released.slice(0, 10))`, else omitted;
    - duration: `formatClock(player.duration || data?.duration || ep.duration)`, omitted when 0;
  - the description: `plainText(data.description)` (format.ts:124), never `{@html}`, in a `<p class="text-sm leading-relaxed">`.
- **Data:** `getEpisodeData(ep.podcastUrl, ep.url)` runs in an `$effect` with a `browser` guard whenever the episode URL changes.
  - A module-level single entry, `let cached: { key: string; data: EpisodeData } | null`, keyed by `normalizeUrl(podcastUrl) + ' ' + normalizeUrl(url)`. `normalizeUrl` comes from `#lib/playerLogic.js`.
  - The effect captures the key before the fetch. After the await, it ignores the response if the current episode's key differs, so a quick episode switch cannot show the wrong description.
  - A null result is not cached; the next mount retries.
  - While loading the component shows "Loading…" (`text-ink-3`). On null the description block is left out.

### Web: `MiniPlayer.svelte`

**Removed:**
- the 3 px rule;
- both seek range inputs and their `seg-rail`s;
- `onInput`, `onChange`, `dragging`, `dragValue`, `boxes` and `off`;
- the `.seg-*` styles, after the ad hatch has been copied into `SeekBar`'s style.

**Docked row:**
1. `<SeekBar variant="bar"/>` as the section's first child.
2. The title block becomes `flex-1 min-w-0`.
3. From `md`: −15, play, +30, the offer button, and the time "1:04:12 / 2:29:12" (`data`, `player.position` / `player.duration`; just the position when the duration is 0).
4. Rate, SkipPopover and the mute button.
5. The "Now playing" toggle (lucide `PanelRight`, `aria-controls="now-playing-panel"`).
   - From `lg` it toggles `nowPlaying.open`, with `aria-expanded={nowPlaying.open}`.
   - Between `md` and `lg` it sets `expanded = true`, with `aria-expanded={expanded}`. A `matchMedia('(min-width: 1024px)')` check made at click time picks the branch.
6. The volume slider and the download link only from `lg` (`hidden lg:flex`).
7. Close.

**Sheet:**
- It shows below `lg` (`md:hidden` becomes `lg:hidden`). The phone's "Open player" button stays `md:hidden`.
- A `matchMedia('(min-width: 1024px)')` change listener, added in an `$effect` with a `browser` guard, sets `expanded = false` when the window grows past 1024 px.
- Its content in order:
  1. cover, title and podcast link (existing);
  2. `<SeekBar variant="sheet"/>` and the times row (existing);
  3. the offer button and the controls (existing);
  4. volume, rate, popover and download (existing);
  5. `<CutsList/>`;
  6. `<EpisodeDetails compact/>`.

**Space.** In `onKey`: `if (player.episode && !player.error && spaceToggles({ key: e.key, repeat: e.repeat, isComposing: e.isComposing, ctrlKey: e.ctrlKey, metaKey: e.metaKey, altKey: e.altKey, shiftKey: e.shiftKey, targetIsPage: e.target === document.body || e.target === document.documentElement })) { e.preventDefault(); player.toggle(); }`. With the sheet open, focus is inside the dialog, so Space does nothing there; the sheet has its own Play button.

### Web: `SkipPopover.svelte`

Remove the segment `<ul>`, `report()`, `reporting`, `noteFor`, `KIND_LABEL` (used only by those) and their imports. Keep the toggles, the loading notice, the status label and "Last skip … Undo".

### Web: `+layout.svelte`

- `main` gets a wrapper, `<div class="flex-1 flex flex-col {nowPlaying.open && player.episode ? 'lg:pr-[25rem]' : ''}">`.
  - The header, the docked player, `Toasts` and `SkipToast` stay where they are.
  - The panel sits under the header and above the docked player. `Toasts` (`z-[70]`, centred at the top) may overlap the panel's top edge and stays above it.
- Restore: `$effect(() => { if (browser && auth.loggedIn && auth.username) player.restore(auth.username); })`. `restore` guards against running twice.
- `<NowPlayingPanel/>` is mounted in `+layout.svelte` right after `<MiniPlayer/>`.

## Rev 5 decisions (the design check hit its 3-revision cap; the user chose to proceed with these)

1. **`#load(username, ep, opts: { autoplay: boolean; at?: number })`.**
   - `restore()` passes `at`, which is used only for the first display: `position = max(0, at − 5)`.
   - `play()` and `restore()` share a new `#adoptUser(username)` with today's preamble: the reset on a user switch, `#username`, and the `#recentOwner` / `recent` reset. Everything from `const gen = ++this.#gen` moves into `#load`, `loadSkipPrefs` included.
   - With `autoplay: false`, `#load` still sets `#positioning = true` and `a.src`, and skips `#mute()` and `a.play()`. `#finishPositioning` then calls `#restoreVolume()`, which does nothing because `#positionMuted` is false.
2. **`loading`.**
   - It goes false in `#startAt` and in `reset()`. `#bail` and the finished-episode path end in `reset()`.
   - A load overtaken by a newer generation leaves `loading` to that newer load.
   - In a paused restore whose metadata has not arrived, `#positioning` stays true until `#finishPositioning`, while `loading` is already false. Play during that window is the muted `toggle()` branch.
3. **`#restoredIdle`.** It goes false in the existing `playing` listener (player.svelte.ts:187), including the muted `playing` of a positioning Play.
4. **Report flush as a pure step.** `skipReport.ts` adds `takeReport<T extends { report: SkipReport | null }>(toast: T | null): { toast: T | null; send: SkipReport | null }`, which returns the toast with `report: null` and the report to send. `#flushReport` is `const { toast, send } = takeReport(this.toast); this.toast = toast; if (send) void reportSkips(send);`. `skipReport.test.ts` covers:
   - `takeReport` then `reportOnToastChange` gives one report in total ("hide, then dismiss": one POST);
   - Undo after `takeReport` sends nothing more;
   - `takeReport` on null.
5. **`visibilitychange`.** The listener's first statement becomes `if (document.visibilityState === 'hidden') this.#flushReport();`. The existing early return for the visible state follows unchanged.
6. **Guard in `secondsByKind`.** It returns `[]` unless `Number.isFinite(fromS) && Number.isFinite(toS) && toS > fromS`, and it drops any entry whose seconds are not finite. A test covers `toS = NaN` and `toS = 0`.
7. **Touch target on tablets.** The `bar` hit area adds `[@media(pointer:coarse)]:h-11 [@media(pointer:coarse)]:-top-5`. It is 44 px tall for fingers from `md` and 16 px for a mouse.
8. **Mark markup.** Each mark is `<div class="mark {cls}" data-index={i}>`, where `cls` is one of `cut`, `ad`, `jingle` or `kept`. `markerBoxes(segs, duration)[i]` and `segs[i]` are index-aligned, as today's `boxes` / `off` are. The label's segment comes from the same pixel hit test used for a click on a `.mark.cut`. When no cut is under the pointer, it falls back to `segmentAt(segs, hoverTime)`.
9. **`episode_data` helper.** The two SQL arms move into a private `async fn episode_row(state: &AppState, podcast_id: Uuid, url: &str) -> Result<Option<EpRow>, StatusCode>`, called with the raw URL and then with the normalised one. The podcast lookup is `find_by_url(raw)`, then `find_by_url(&normalize_url(raw))`.
10. **Below `md`.** The docked row stays as today: the cover and title button that opens the sheet, Play, and the error icon.
11. **Layout wrapper.** It wraps `<main>` only.
12. **Test fixtures.** `src/tests/skips.rs` builds its user, podcast and episode with `TestApp::create_user` and the repo calls in `tests/analysis/reports.rs`.
13. **PostgreSQL gate.** The pre-commit gate runs `cargo test -p rpodder-db --test analysis_repo` with `RPODDER_TEST_PG_URL` pointing at a throwaway `postgres` container, so the PostgreSQL upsert runs.

## UX flow

1. **Desktop.** A thin red line sits at the top of the player. On hover it thickens, the knob appears, and the label shows the time and what is under the pointer. A click seeks and a drag scrubs. On focus, the arrows, PageUp/PageDown and Home/End seek.
2. **An auto-skip.**
   - The toast shows, as today.
   - The cut becomes a gap and stays one.
   - When the toast closes without Undo, through its timer, Esc, the next skip, another episode, close, or the page hiding, the client POSTs the report.
   - After Undo, nothing is sent and the cut shows as kept.
3. **Panel.** "Now playing" opens the panel and the content shifts left. The panel shows the details, the description and the cuts. "Replay" plays a skipped cut, which then shows as kept.
4. **Reload.**
   - The player bar comes back paused at the stored position − 5 s.
   - The bar is disabled for at most a few seconds while the start resolves.
   - The cuts before that point show as gaps once the analysis arrives.
   - Play, or Space with nothing focused, resumes. When sync is on and the remote was not read during the load, today's remote check runs first.
5. **Below 1024 px.** On a phone, a tap on the bar opens the sheet; on a tablet, the toggle does. The sheet has a 44 px bar with the knob always visible, the controls, the cuts and the description.

## Auth & ownership

- `POST /api/2/me/skips` sits in the `require_auth_layer` group with `/api/2/me/segments`. A session cookie or Basic Auth both work; OAuth users arrive through a session.
- There is no `{username}` segment, and the route writes only `AuthUser`'s counters.
- `find_episode` hides private feeds from callers who do not subscribe.
- Nobody reads the counters yet. Phase D adds reads scoped to the user.
- `data/episode.json` stays public (it is the mygpo contract), and it does not apply the private-feed check today. That is unchanged.
  - A lookup needs the full feed URL, token included, which already grants reading the feed itself.
  - The fallback adds only the trailing-slash, fragment and host-case variants of a URL the caller already holds, so the exposure is unchanged.

## gpodder compatibility

- No path, status, field or format changes.
- `data/episode.json` tries the raw URLs first, exactly as today, and only on a miss retries with the normalised ones. Every request that matched before matches the same row, including rows stored unnormalised. The response fields are unchanged.
- The new route is rpodder-only, under `/api/2/me/`.
- Episode actions are untouched.

## Data & migrations

Migration 013 runs on both databases. It is idempotent: `CREATE TABLE IF NOT EXISTS` on the way up, `DROP TABLE IF EXISTS` on the way down. There is no backfill.

## Privacy

- The counters belong to their user only and never reach the directory, the toplists, search or suggestions. Feed URLs travel in the JSON body and are never logged.
- **New local entry:** the last-episode entry holds the feed URL, which may be tokenized, and the enclosure URL. These are the same kinds of fields the per-episode position entries already hold (`LocalEntry.podcastUrl`, positions.ts:6).
- **Cleanup:** `close()` and logout remove it. An expired session, or cookies cleared elsewhere, leave it in place. It is keyed per username, so another user never reads it, and the next close or logout of that user removes it.

## Build variants & footprint

- The new server code does not touch `web_ui.rs`, so the `--no-default-features` build is unaffected.
- With analysis off, the route is never called.
- Raspberry Pi: one upsert per kind per skip. The table holds at most users × podcasts × days × 3 rows.
- Web: no new dependency, and at most one `data/episode.json` GET per episode shown.

## Failure modes

| What breaks | What the user sees | API |
|---|---|---|
| The skip report fails | Nothing; that skip is not counted (shortcut) | 4xx/5xx ignored |
| The page dies before a flush | That skip is not counted (shortcut) | — |
| The episode data GET fails or 404s | No description; title, podcast, duration still show | 404 |
| The last-episode key is missing, corrupt or unsafe | No restore | — |
| The episode is finished (local, or remote at restore) | No restore; the key is removed | — |
| The restored media fails to load | Today's error row with "Open file", on each reload until the user closes the player (close removes the key) | — |
| The analysis has not arrived, or the copy does not match | No marks and no derived gaps | — |
| Below 1024 px | No panel; the toggle opens the sheet | — |
| Two tabs | The last episode loaded in any tab is the one restored (last writer wins) | — |
| Play or Space during the restore load | Plays muted until the start applies, then at the restored position | — |
| The restored episode's feed was unsubscribed or became private | `/me/segments` answers 404, so no marks and no gaps; positions and playback work as for any episode the URL still serves | 404 |

## Accepted limits

- **Derived gaps after a reload.** They can mark a cut the listener seeked over as skipped. They can also mark one that was played anyway before the reload, because `disarmed` is not persisted.
- **Trusted counters.** Skip counters trust the client: they are the user's own numbers, capped at 43 200 s per entry.
- **Skips nobody sees.** A background tab counts its skips when the toast closes, or when the tab hides.
- **Lost reports.** A report pending when the user changes or the session ends is dropped, never sent under another account.
- **Skips counted twice.** An explicitly skipped cut stays disarmed, so a backward seek never skips it again (skipScheduler.ts:52). A second report can come only from a cut skipped before a reload: one that ended in the 5 s before the restored position, or one the listener seeks back before. The player did save the listener that time again.
- **Feed URL in a query string.** `data/episode.json` carries the feed URL, possibly tokenized, in its query string, just as `/api/2/me/segments` already does for every played episode. A reverse proxy that logs full URIs sees it in both cases. rpodder itself logs only the path (main.rs:640).
- **A reload touches the media.** With `preload = 'metadata'` the browser fetches the media's metadata (a range request), and copy matching may send a HEAD. Nothing downloads the whole file until Play.
- **Logout and login in the same tab.** Restore runs once per page load, so it does not run again in that tab until the next reload.
- **PostgreSQL coverage.** The Docker E2E checks the real router on PostgreSQL through its status codes only. The counter values on PostgreSQL are covered by the `both!` repo test, which runs against a throwaway PostgreSQL container (`RPODDER_TEST_PG_URL`) during the pre-commit gate.
- **Dev proxy.** The Vite dev proxy does not log request bodies, so feed URLs in the report body stay out of its output too.

## Verification criteria

Web unit tests (`node --test`, listed in `web/package.json`):
- `skipReport.test.ts`:
  - one ad;
  - an intro + ad chain;
  - a jump that starts inside a segment counts only the remainder;
  - a finishing skip;
  - a kind under 1 s is dropped;
  - `unknown` is excluded;
  - `reportOnToastChange` returns the report for a replace or a close, null on Undo, null without a previous toast, and null for a toast whose report was already flushed (`report: null`). That last case is the "hide the tab, then dismiss" path, which must give one POST.
- `seekBar.test.ts`:
  - `cutState`: explicit skip → skipped; after Undo (disarmed, not skipped) → kept; replayed → kept; derived after a restore → skipped; derived but disarmed → kept; ineligible kind → kept; reported → kept; eligible and ahead → will-skip;
  - `keyTarget`: every key and the clamping at both ends;
  - `hoverLabel`: the 4 shapes, with durations of 17 s and 75 s;
  - `valueText`: with and without a segment;
  - `spaceToggles`: the true case, and each condition that makes it false.
- `playerLogic.test.ts` `isFinished`: unknown total → false; a total from the entry; a total from the duration; exactly total − 30 → true.
- `playerLogic.test.ts` `restorePlan`:
  - null for null, non-JSON, a missing field or an unsafe URL;
  - null for a finished entry (`total` from the entry, and from `ep.duration`);
  - `at` 0 without an entry;
  - `at` equal to the position otherwise.

Rust:
- `crates/rpodder-db/tests/analysis_repo.rs`, `listening_add_skips_upserts` through `both!`. It creates a user and a podcast with the file's helpers and reads the rows back through `Raw`:
  - two calls on the same day add up seconds and skips;
  - another kind gets its own row;
  - another day gets its own row.
- `crates/rpodder-server/src/tests/skips.rs` (`TestApp`, the real router):
  - 204, with the counter row checked by a raw `sqlx` query on the SQLite pool (`let Db::Sqlite(pool) = &*app.db else { panic!() }`, as `tests/web_player.rs:121` does);
  - 400 for `"unknown"`, `"jingle"`, `seconds` 0, `seconds` 43 201, a repeated kind, an empty list, 4 items, or malformed JSON (checked to come before the episode lookup);
  - 404 for an unknown episode;
  - 404 for a private feed and a caller who does not subscribe. The private feed is built as `tests/analysis/reports.rs:102-115` does: a podcast URL with a `?token=` alias, which `feed_is_private` treats as private;
  - 401 without credentials.
- `directory_access.rs`, with a podcast and an episode stored through `TestApp`'s repo, their URLs normalised as the feed updater stores them:
  - `episode_data` finds them when the request adds a trailing slash, or an upper-case host (`Url::parse` lower-cases it);
  - the exact stored URLs still match;
  - an unrelated URL still gives 404.

Docker E2E, `tests/docker/tests/15_skips.sh`:
- It skips when mock-rss is down.
- Setup, as in `13_analysis_requests.sh`:
  - subscribe `$RPODDER_USER` (device `e2e-skips`) to `${MOCK_FEED_HOST}/feed/static`;
  - `POST /api/admin/feeds/update/single`;
  - `wait_until` `data/podcast/episodes.json` lists 2 episodes with a URL, and take the first URL;
  - log in with a cookie.
- Checks, each with `http_post_status "${RPODDER_URL}/api/2/me/skips" -b "$JAR" -H 'Content-Type: application/json' -d "$body"`, or without `-b` for the 401 case:
  - 204, twice;
  - 400 for kind `unknown`;
  - 400 for `seconds` 0;
  - 404 for an unknown episode URL;
  - 401 without credentials;
  - `GET /api/2/data/episode.json?podcast=<feed URL + "/">&url=<episode URL + "/">` gives 200 with the same title as the exact URLs. That exercises the normalisation fallback on PostgreSQL too.
- It runs on both profiles, with `COMPOSE_PROJECT_NAME=rpodder-e2e`. The PostgreSQL read-back is covered by the repo test above, run against a throwaway PostgreSQL container.

Gates: `/eg-precommit-review` runs `cargo fmt`, `clippy -D warnings`, `cargo test`, `--no-default-features` and `bun run build`, plus the `bun run test` web unit tests.

Browser (Chrome MCP on http://localhost:5173):
- **Setup:**
  - copy the SQLite file out of the `rpodder-bsmt_bsmt-data` Docker volume (the BSMT blind test: 10 analysed episodes with ads), mounted read-only, into the session scratchpad;
  - run the image built from this branch on :3006 against that copy (the volume itself is never written);
  - run `bun run dev` on :5173.
- **At 1440 px:**
  - hover shows the knob and the label, a click seeks, a drag scrubs, and each key moves the playhead;
  - the panel opens and pushes the content, and its open state survives navigation and reload.
- **At 900 px:** no panel; the toggle opens the sheet; widening past 1024 px closes the sheet.
- **At 390 px:** the sheet's bar has the knob; the cuts and description show.
- **After an auto-skip:**
  - the gap stays after the toast;
  - exactly one `POST /api/2/me/skips` once the toast times out, none after Undo;
  - a click on the gap replays the cut, which then shows as kept.
- **After a reload:**
  - paused at the position − 5 s, with the earlier cuts drawn as gaps;
  - a second reload without pressing Play restores the same position, not 5 s earlier;
  - seeking back before a derived gap turns that cut into "will skip", and playback then skips it with one POST;
  - a restore just before a cut, then Play: the cut is skipped with a toast and exactly one POST;
  - a reload of an analysed episode creates no new job (`/api/admin/analysis` counts are unchanged);
  - at 390 px a tap on the docked bar's progress line does not seek;
  - Space on the page resumes;
  - Space with the seek bar focused does not toggle playback.
- **Closing the player and reloading:** no restore.

## Out-of-scope follow-ups

- Label snapping.
- The Up next tab (phase C), the stats screen and its `(user_id, day)` index (phase D), per-podcast prefs (phase B).
- The settings `scope_id` fix.
- Rate limiting across the API.
