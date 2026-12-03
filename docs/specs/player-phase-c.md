# Player phase C: Up next

Rev 4, 2026-12-03. Phase C of the player redesign ([brief](player-redesign-brief.md) §4 C). It implements PRD
[analysis-on-request-up-next-2026-12-01.md](../prds/analysis-on-request-up-next-2026-12-01.md) phase 3:
FR-16 to FR-19, FR-21 and FR-22, with decisions G8, G9 and R5, R6, R8, R12. FR-20 (auto-add for serials)
needs PRD phase 2 and is out. The approved mocks are the boards "UpNext", "Main" and "Phone" of the
Design canvas (https://claude.ai/artifact/GKNR6F6HRquLAD6aUwvdmn); their values are copied into "Visual
spec" below, so the canvas is not needed to implement. The UI is built and finished with the impeccable
skill (see "Verification criteria").

Rev 2 followed the round 1 review (a cue that never resets, metrics arrays sized from the origins,
playable-only adds, idempotent adds, a cap on stored rows, `analysis_views` per podcast, the start rule
on the autoplay intent, store write ordering, focus, sheet and tab details). Rev 3 follows round 2: the
cue's analysis side effect stated, "first" defined by read order, hidden rows purged at the cap, no
`description` read, deterministic `podcast_url`, account switches, the visual spec, and the test fixtures.
Rev 4 follows round 3: `dropIndex` and `moveItem` indexes, the cued head while the list changes, a
failed load on advance, labels refreshed when the tab opens, the store's reload states, pure tested
decisions for the store, cue and advance, `sameUser`, the menu placement, panel padding, a correlated
purge, PostgreSQL casts, and the side effects on jobs stated.

## Why

The web player holds one episode. When it ends, playback stops, and the listener has to find the next
episode by hand. The player redesign asked for an Up next playlist (need 4 of the brief), and the PRD
adds a second goal: the first items of the list get analysed before they play, so their cuts are ready
at the start (G9).

## Scope

In:

1. One Up next list per user, stored on the server, at most 500 stored items (FR-16).
2. Starting an episode in the web player removes it from the list (FR-16, R5). Items of podcasts the user
   is no longer subscribed to are left out when the list is read; they stay stored and come back after a
   new subscription, unless the list reaches 500 rows (then they are deleted to make room).
3. "Play next" and "Add to Up next" in the episode menu on the podcast page; Play now, Play next, Move up,
   Move down and Remove in each list item's menu (FR-17, R6, R8).
4. The list as a tab "Up next N" of the Now playing panel on desktop and of the player sheet on phone, with
   pointer and keyboard drag, a Clear action, and every move announced in a polite live region (FR-17).
5. An "Up next" button with the count in the player bar (FR-18).
6. Auto-advance: when an episode ends while playing (including an outro skipped to the end), the head of
   the list starts and leaves the list; at the end of the list the player stops (FR-19).
7. An empty player shows the head of the list paused, like a restore (user decision "Carico il primo in
   pausa"): on page load when nothing was restored, and when an item is added while the bar is empty.
   After Close, the bar stays closed until the next page load (same decision).
8. The first 3 items are queued for analysis with origin `queue` at level soon after every change to the
   list (FR-21, G9).
9. API `GET`/`POST`/`PUT`/`DELETE /api/2/me/up-next` and `DELETE /api/2/me/up-next/{episode_id}` (FR-22).

### The R5 rule, precisely

The list holds episodes to play after the one in the player. An item leaves the list when the player
starts it: on the play intent for `play()`, auto-advance and Play now (an autoplay load), or on the first
`playing` event of a load that began paused (a restore or a cue followed by Play or Space). So a head
loaded paused by the cue rule is still in the list, and counted, until it is played; that is the user's
decision ("leaves the list only when started").

### Deviations from the PRD

- FR-22 says `POST {episode_id, at}`. This takes `{podcast, episode}` URLs instead, like
  `POST /api/2/me/analysis/requests`, because the web UI knows episodes by URL only (`PlayerEpisode` has
  no id and `episodes.json` sends none). The API is rpodder-only and the web UI is its only client.
- FR-17 puts the two add actions "on the podcast page and in the player". In the player they are the
  item menus of the Up next tab (Play next moves an item to the top, R8). The episode loaded in the player
  gets no add action, since it is not in the list (R5).
- FR-21 "queued with origin `queue`": an item that already has a queued job keeps that job, promoted to
  soon, with its origin, its rank and without a charge to the user (see "Analysis of the head").
- G9 "analysed with a priority above new episodes": the cued head (loaded paused in the bar) is treated
  like a restored episode. The player asks `GET /api/2/me/segments` for any loaded episode, and that
  endpoint promotes a queued job to priority 1, or queues one at priority 1, within the user's hourly
  promotions (`segments.rs:606-645`, the limiter). So the head of the list usually runs at once, ahead of
  the caps, as a restored episode does today. A promoted `queue` job keeps its origin, so it stays charged
  to the user. This is accepted: the head is the episode in the player.
- G15 "back catalogue only on a user action or signal": the first add of an episode whose podcast has
  no analysis yet starts that podcast's backfill (`start_backfill`, the newest 10 episodes at backfill
  level), as "Analyse" does today. Adding to Up next is a user action, so this stays within G15.
- Removing an item or clearing the list does not cancel the analysis jobs it caused, as FR-21 says for
  items that move down. Those jobs stay queued and charged until they run, so they count towards the
  20 queued jobs per user that "Analyse" also uses (`REQUEST_QUEUE_MAX`): a user who adds and removes many
  episodes can see "Analyse" refused with 429 until the queue drains.

Out:

- Auto-add for serials (FR-20, PRD phase 2).
- Removing an item when another gpodder client plays it. `upload_episode_actions`
  (`crates/rpodder-server/src/routes/episodes.rs:135`) has no side effects today, and a client uploading
  its old history would empty the list. The PRD says Up next works only in the web player (PRD line 88).
- Episode menus on pages other than the podcast page (History, Library, search).
- Syncing the list to gpodder clients; several lists; an auto-advance switch (PRD out of scope).
- Live sync between two open tabs: each tab reads the list when it starts and after its own changes
  (R12, last write wins).
- A way to open the list while the bar is closed: after Close, playing any episode or a reload brings
  the bar back (user decision on Close).
- Matching an episode by any of its URLs: the list and the player match by the primary URL (normalised).
  An episode started from a non-primary URL (an old play action on History) does not leave the list.
- Media Session "next track" (lock screen, headset buttons) and a guarantee of auto-advance with the
  phone locked: auto-advance relies on the browser letting the same audio element play again; phones are
  checked by hand once (browser step 4) and a refusal leaves the next episode loaded and paused.
- Retrying the next item when the advanced-to episode fails to load (see "Failure modes").

## Surfaces touched

Backend:

- `migrations/postgresql/016_up_next.{up,down}.sql`, `migrations/sqlite/016_up_next.{up,down}.sql`;
  `"016_up_next"` in `const MIGRATIONS` (`crates/rpodder-db/src/lib.rs:416-432`); the SQLite down file
  added first in the list of `migrations_down_then_up` (`crates/rpodder-db/src/lib.rs:731-740`).
- `crates/rpodder-core/src/types.rs`: `JobOrigin::Queue`, the Up next types and constants, `up_next_order`.
- `crates/rpodder-core/src/repo.rs`: new trait `UpNextRepo` (the 20th).
- `crates/rpodder-db/src/postgres_upnext.rs`, `crates/rpodder-db/src/sqlite_upnext.rs` (new), declared in
  `crates/rpodder-db/src/lib.rs:7-14`. `EpisodeRow` (`postgres.rs:829`) and `SqliteEpisodeRow`
  (`sqlite.rs`, the struct before line 910) become `pub(crate)` with `pub(crate)` fields so the new modules
  can flatten them; their `From<…> for Episode` impls are trait impls, usable crate-wide as they are.
- `crates/rpodder-server/src/routes/up_next.rs` (new), `routes/mod.rs`, and the `/api/2/me/*` group of
  `api_router` in `crates/rpodder-server/src/main.rs` (around lines 494-522).
- `crates/rpodder-server/src/routes/analysis_requests.rs`: the private `enqueue` (line 221) gains an
  `origin: JobOrigin` parameter and becomes `pub(crate)`; the request path passes `JobOrigin::Request`.
- `crates/rpodder-server/src/routes/directory.rs:474`: the `media` test becomes
  `pub(crate) fn primary_is_media(episode: &Episode, primary: &str) -> bool` in the same file (same logic),
  called by the listing and by the Up next POST.
- `crates/rpodder-server/src/analysis/metrics.rs`: array sizes derived from `JobOrigin::ALL.len()`.

Web:

- `web/src/lib/api.ts`: five client functions and the `UpNextItem` type.
- `web/src/lib/upNextLogic.ts` (new, pure) and `web/src/lib/upNextLogic.test.ts` (new, added to the
  `test` script of `web/package.json`).
- `web/src/lib/upNext.svelte.ts` (new store).
- `web/src/lib/player.svelte.ts`: start rule, auto-advance, `cue()`, `closedThisPage`.
- `web/src/lib/nowPlaying.svelte.ts`: a `tab` field.
- `web/src/lib/components/UpNextList.svelte` (new), `UpNextTabs.svelte` (new, the tablist shared by
  panel and sheet), `NowPlayingPanel.svelte`, `MiniPlayer.svelte`, `EpisodeMenu.svelte` (an `up` prop).
- `web/src/lib/positions.ts`: today's private `readAll(username)` (line 19) exported.
- `web/src/routes/+layout.svelte`: adopt the store, the cue effect.
- `web/src/routes/discover/podcast/+page.svelte`: the episode menu, and `reloadUpNext()` after an
  unsubscribe (line 230).
- `web/src/routes/subscriptions/+page.svelte`: `reloadUpNext()` after an unsubscribe (`unsubscribeFrom`,
  lines 109-129).

Docs and tests: `docs/src/user-guide/web-ui.md`, `docs/API_REFERENCE.md`,
`docs/src/admin-guide/audio-analysis.md` (origin `queue`), `CLAUDE.md` (19 → 20 repo traits),
`docs/ARCHITECTURE.md` (add `UpNextRepo` to the trait list at line 23), `crates/rpodder-db/tests/up_next_repo.rs`
(new), `crates/rpodder-server/src/tests/analysis/up_next.rs` (new, `mod up_next;` in
`crates/rpodder-server/src/tests/analysis.rs`), `tests/docker/tests/19_up_next.sh` (new).

## Interfaces

### Schema

PostgreSQL `016_up_next.up.sql`:

```sql
-- Up next (docs/specs/player-phase-c.md): one ordered list per user.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS up_next (
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    episode_id UUID NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    position   BIGINT NOT NULL,       -- ascending; "next" inserts below the minimum, so it can be negative
    added_at   TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, episode_id)
);
CREATE INDEX IF NOT EXISTS up_next_user_position ON up_next (user_id, position);
```

SQLite: the same with `TEXT` ids, `INTEGER` position and `added_at TEXT NOT NULL` (fixed-width RFC 3339
with microseconds and `Z`, written with `ts()` and read with `parse_ts()` from
`crates/rpodder-db/src/sqlite_analysis.rs:43/47`, already `pub(crate)`). Both `down.sql`:
`DROP TABLE IF EXISTS up_next;`. No backfill.

### Core (`crates/rpodder-core/src/types.rs`)

```rust
pub const UP_NEXT_MAX: usize = 500;
/// How many items at the head of Up next are queued for analysis.
pub const UP_NEXT_ANALYSED: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpNextAt { Next, End }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpNextAdd { Added, Moved, Unchanged, Full }

/// One stored item of a user's Up next whose podcast the user follows, in list order.
#[derive(Debug, Clone)]
pub struct UpNextEntry {
    /// Every field but `description`, which the list never shows and is not read (empty string).
    pub episode: Episode,
    /// The URL the user subscribed with (their earliest subscription row for the podcast).
    pub podcast_url: String,
    /// The episode's primary URL (`episode_urls` with the lowest "order").
    pub episode_url: String,
}

/// R12: the ids of `wanted` that are in `current`, in `wanted` order and without repeats, then the
/// rest of `current` in its order. Unknown ids are dropped.
pub fn up_next_order(current: &[Uuid], wanted: &[Uuid]) -> Vec<Uuid>;
```

`JobOrigin::Queue` (`as_str` and `parse` `"queue"`): `ALL` grows to 6 with `Queue` last (`index()` 5),
and `charged()` is true for `Request | Queue`. The `origin` column is free `TEXT`, so no migration.
Existing tests: `job_origin_round_trip` (`types.rs:753`) passes as is; `only_request_is_charged`
(`types.rs:762`) becomes `request_and_queue_are_charged` expecting `[Request, Queue]`; the loop over
`JobOrigin::ALL` in `crates/rpodder-db/tests/analysis_repo.rs:2695` covers `Queue` by itself;
`origin_for` in `crates/rpodder-server/src/tests/analysis/worker.rs:187` is unchanged (it maps a
priority to the usual origin, and `PRIORITY_SOON` stays `Request`).

Metrics (`crates/rpodder-server/src/analysis/metrics.rs:10-15`): a sixth origin would collide with
`COPY_BYTES = 5` and overflow `EPISODES`. The sizes come from the origin list instead:

```rust
const ORIGINS: usize = JobOrigin::ALL.len();
static BYTES: [AtomicU64; ORIGINS + 1] = [const { AtomicU64::new(0) }; ORIGINS + 1];
const COPY_BYTES: usize = ORIGINS;
static EPISODES: [[AtomicU64; ORIGINS]; 3] = [const { [const { AtomicU64::new(0) }; ORIGINS] }; 3];
```

The render loops (lines 148-178) already zip over `JobOrigin::ALL`, so they print `origin="queue"`.
A metrics test checks that `add_bytes(…, Some(JobOrigin::Queue))` and `record_result` for `Queue` show
up under `origin="queue"` and that `origin="copy"` is unchanged.

### Repo trait (`crates/rpodder-core/src/repo.rs`)

```rust
pub trait UpNextRepo: Send + Sync {
    /// The stored items whose podcast the user follows on some device and that have an episode URL,
    /// in list order (position, then added_at, then episode_id).
    fn up_next(&self, user_id: Uuid) -> impl Future<Output = Result<Vec<UpNextEntry>>> + Send;
    /// Add or move one episode; see the rules below.
    fn up_next_add(&self, user_id: Uuid, episode_id: Uuid, at: UpNextAt, max: usize, now: DateTime<Utc>)
        -> impl Future<Output = Result<UpNextAdd>> + Send;
    /// Delete one item; false when it was not in the list.
    fn up_next_remove(&self, user_id: Uuid, episode_id: Uuid) -> impl Future<Output = Result<bool>> + Send;
    /// Delete every item of the user.
    fn up_next_clear(&self, user_id: Uuid) -> impl Future<Output = Result<()>> + Send;
    /// R12, in one transaction: read every stored id of the user in list order, apply
    /// `up_next_order(current, wanted)`, write positions 0..n-1.
    fn up_next_reorder(&self, user_id: Uuid, wanted: &[Uuid]) -> impl Future<Output = Result<()>> + Send;
}
```

"List order" is always `ORDER BY position, added_at, episode_id`, and "first" means the first row of the
user in that order, so ties left by concurrent adds still have one first row.

`up_next_add` rules, on all stored rows of the user:

1. Present and `End`: `Unchanged`.
2. Present and `Next`: `Unchanged` when it is the user's first row; else `UPDATE up_next SET position =
   (SELECT MIN(position) FROM up_next WHERE user_id = ?) - 1 WHERE user_id = ? AND episode_id = ?` and
   `Moved`. A present item of a podcast the user no longer follows behaves the same (a 200 with no visible
   change).
3. Absent: when the user has `max` rows or more, first delete the user's rows of podcasts they no longer
   follow, correlated on each row so the planner never builds the set of all episodes:

   ```sql
   DELETE FROM up_next
   WHERE user_id = ?
     AND NOT EXISTS (SELECT 1 FROM episodes e
                     JOIN subscriptions s ON s.podcast_id = e.podcast_id AND s.user_id = up_next.user_id
                     WHERE e.id = up_next.episode_id)
   ```

   Then one statement inserts only while the user has fewer than `max` rows, and ignores a concurrent
   insert of the same row:

   ```sql
   INSERT INTO up_next (user_id, episode_id, position, added_at)
   SELECT ?, ?, (SELECT COALESCE(MIN(position) - 1, 0) FROM up_next WHERE user_id = ?), ?
   WHERE (SELECT COUNT(*) FROM up_next WHERE user_id = ?) < ?
   ON CONFLICT (user_id, episode_id) DO NOTHING
   ```

   For `End` the position is `(SELECT COALESCE(MAX(position) + 1, 0) FROM up_next WHERE user_id = ?)`.
   One row inserted: `Added`. None: read the row again; present → rule 1 or 2, absent → `Full`.

PostgreSQL uses `$n` placeholders and casts the parameters of the `SELECT` list (`$1::uuid`, `$2::uuid`,
`$4::timestamptz`), so the statement stays valid however its parameter types are inferred; both dialects
accept `INSERT … SELECT … ON CONFLICT DO NOTHING`. On PostgreSQL two concurrent adds may still pass 500 by
one under READ COMMITTED; that is accepted (R12).

The `up_next` query, written for SQLite (PostgreSQL uses `$1`):

```sql
SELECT e.id, e.podcast_id, e.guid, e.title, '' AS description, e.link, e.released, e.duration,
       e.filesize, e.mimetype, e.content_hash, e.created_at, e.updated_at,
       (SELECT s.ref_url FROM subscriptions s
         WHERE s.user_id = u.user_id AND s.podcast_id = e.podcast_id
         ORDER BY s.created_at, s.id LIMIT 1) AS podcast_url,
       (SELECT eu.url FROM episode_urls eu
         WHERE eu.episode_id = e.id ORDER BY eu."order", eu.id LIMIT 1) AS episode_url
FROM up_next u JOIN episodes e ON e.id = u.episode_id
WHERE u.user_id = ?
  AND EXISTS (SELECT 1 FROM subscriptions s WHERE s.user_id = u.user_id AND s.podcast_id = e.podcast_id)
  AND EXISTS (SELECT 1 FROM episode_urls eu WHERE eu.episode_id = e.id)
ORDER BY u.position, u.added_at, u.episode_id
```

Rows decode as `#[derive(sqlx::FromRow)] struct UpNextRow { #[sqlx(flatten)] episode: EpisodeRow,
podcast_url: String, episode_url: String }` (SQLite: `SqliteEpisodeRow`), then into `UpNextEntry` with
the episode row's `From` impl. The read is bounded by the 500-row cap.

### HTTP (`crates/rpodder-server/src/routes/up_next.rs`)

All five routes join the `/api/2/me/*` group of `api_router`, behind `require_auth_layer`:

```rust
.route("/api/2/me/up-next",
    get(up_next::list).post(up_next::add).put(up_next::reorder).delete(up_next::clear))
.route("/api/2/me/up-next/{episode_id}", delete(up_next::remove))
```

Handlers take `State(state)`, `Extension(auth_user): Extension<AuthUser>` and, for POST and PUT, `body:
Bytes` parsed with `serde_json` into structs with required fields (400 on invalid JSON, a missing or
unknown field value; like `parse_body` in `analysis_requests.rs`). Every success returns 200 with the
whole list:

```json
{
  "items": [
    {
      "episode_id": "0193…",
      "podcast_id": "0193…",
      "podcast_url": "https://example.com/feed.xml",
      "podcast_title": "Passa dal BSMT",
      "podcast_logo_url": "https://…/cover.jpg",
      "episode_url": "https://…/ep.mp3",
      "title": "GHEMON | Ho mollato tutto…",
      "duration": 5113,
      "released": "2026-11-28T06:00:00Z",
      "analysis": { "state": "done", "analysable": true, "segments": 5 }
    }
  ],
  "max": 500,
  "result": "added"
}
```

- `podcast_logo_url`, `duration` and `released` may be `null`. `analysis` is the existing
  `AnalysisView` (`analysis_requests.rs:289`), present only when `analysis::enabled(&state.config)`.
  `result` appears only on POST: `added`, `moved` or `unchanged`.
- `GET /api/2/me/up-next`: the list.
- `POST /api/2/me/up-next`, body `{"podcast": "<feed url>", "episode": "<episode url>", "at": "next" |
  "end"}`, all three required. Resolution: `find_episode(state, user_id, podcast, episode)`
  (`segments.rs:484`: 404 for an unknown podcast or episode, or a private feed the caller does not
  follow), then `SubscriptionRepo::is_subscribed` (403 when false), then the episode's primary URL
  (`EpisodeRepo::primary_urls`) must exist and pass `primary_is_media` (422 otherwise), then
  `up_next_add(…, UP_NEXT_MAX, now)`: `Full` → 409.
- `PUT /api/2/me/up-next`, body `{"episode_ids": ["<uuid>", …]}`: 400 on an id that does not parse or on
  more than `2 × UP_NEXT_MAX` ids, counted as sent, before repeats are dropped (a parsing bound; repeated ids and ids not in the caller's list are
  dropped by `up_next_order`). Then `up_next_reorder`.
- `DELETE /api/2/me/up-next/{episode_id}`: 400 when the segment is not a UUID; an id that is not in the
  list is not an error (200 with the list).
- `DELETE /api/2/me/up-next`: Clear.

The list builder, one function every handler ends with:

1. `up_next(user_id)`.
2. Load each distinct podcast once with `PodcastRepo::find_by_id`; drop an entry whose podcast is gone.
3. For POST, PUT and DELETE of one item (not GET, not Clear), when analysis is on: analysis of the head
   (below) on the first `UP_NEXT_ANALYSED` entries.
4. When analysis is on: group the entries by podcast and call today's `analysis_views(state, &s, today,
   &podcast, &episodes)` once per group, where `episodes` holds `(&entry.episode,
   Some(entry.episode_url.as_str()))`, `s = state.settings.analysis()` and `today =
   Utc::now().date_naive()` as in `directory.rs`. The signature and `directory.rs` do not change. Because
   step 3 ran first, the views already show new jobs as `queued`.
5. Serialize. Titles stay as stored; the web shows `episodeFallbackTitle(episode_url)` or
   `feedFallbackTitle(podcast_url)` (`web/src/lib/format.ts`) when one is empty.

### Analysis of the head (FR-21)

For the first `UP_NEXT_ANALYSED` entries, after `AnalysisRepo::jobs_for_episodes(&ids)` (one query) and
`AnalysisRepo::queued_requests_for(user_id)` (one count), for entry `i` (0, 1, 2) in order:

1. If `analysis::episode_analysable(podcast, &entry.episode, Some(&entry.episode_url))` is false: skip.
2. If the episode has a job: when its status is `Queued`, `AnalysisRepo::promote(episode_id,
   PRIORITY_SOON)` (promote only lowers the number, so a playing job keeps 1). The job keeps its origin,
   its `requested_by` and its `sort_rank`: a backfill or new job was going to be downloaded anyway, so it
   is not charged to the user, and within level soon it runs after jobs with a higher rank (fresh requests
   and queue jobs, `REQUEST_RANK` scale), still before every new and backfill job. Accepted. Running,
   done, failed or unsupported: nothing.
3. Else, while the count of queued jobs charged to the user is below `REQUEST_QUEUE_MAX` (20, the limit
   "Analyse" requests use; `queued_requests_for` counts every queued job with `requested_by` = the user):
   `analysis_requests::enqueue(state, podcast_id, episode_id, (PRIORITY_SOON, REQUEST_RANK - i as i64),
   user_id, JobOrigin::Queue)`, and add 1 to the count when a row was inserted.
4. Once per distinct podcast among the entries that passed step 1 (a skipped entry queues nothing and
   starts nothing): `segments::start_backfill(state, podcast)` (`segments.rs:565`, `pub(crate)`; it returns at once when
   the podcast's analysis has started), so a lone old episode has neighbours to compare with.
5. If anything was enqueued or promoted: `analysis::notify_work()`.

Items that move down keep their jobs (FR-21). The worker charges `queue` jobs to `requested_by` like
`request` jobs (G12, through `charged()`) and clears it when the job ends (FR-24, unchanged code). An
error in steps 1-5 is logged at warn (`user_id`, `episode_id`, `podcast_id`, error) and does not fail
the request: the list change is already stored, and the response shows the analysis as it stands.

### Web API (`web/src/lib/api.ts`)

```ts
export interface UpNextItem {
  episode_id: string; podcast_id: string;
  podcast_url: string; podcast_title: string; podcast_logo_url: string | null;
  episode_url: string; title: string; duration: number | null; released: string | null;
  analysis?: EpisodeAnalysis;          // the interface at api.ts:857
}
export type UpNextResult = 'added' | 'moved' | 'unchanged';
export interface UpNextList { items: UpNextItem[]; max: number; result?: UpNextResult }
export function getUpNext(): Promise<UpNextList>;
export function addToUpNext(podcast: string, episode: string, at: 'next' | 'end'): Promise<UpNextList>;
export function reorderUpNext(episodeIds: string[]): Promise<UpNextList>;
export function removeFromUpNext(episodeId: string): Promise<UpNextList>;
export function clearUpNext(): Promise<UpNextList>;
```

They use `strictJson`, which throws `ApiError(status)`. Like the other `/api/2/me/*` calls they take no
username; the store passes its owner to `sessionExpired`.

### Pure logic (`web/src/lib/upNextLogic.ts`)

```ts
/** A copy of `list` with the item at `from` removed and inserted so that it ends at index `to`. */
export function moveItem<T>(list: readonly T[], from: number, to: number): T[];
/** The final index of the lifted item for a pointer at `y`. */
export function dropIndex(others: readonly number[], y: number): number;
export function totalSeconds(items: readonly UpNextItem[]): number;            // known durations only
export function indexOfUrl(items: readonly UpNextItem[], url: string): number;  // normalizeUrl match, -1
/** The PlayerEpisode of an item, or null when its URL is not http(s) (isSafeMediaUrl). */
export function toPlayerEpisode(item: UpNextItem): PlayerEpisode | null;
/** The first item that can play and is not `exceptUrl` (normalised), or null. */
export function playableHead(items: readonly UpNextItem[], exceptUrl?: string | null): UpNextItem | null;
export type ItemLabel = { kind: 'cuts'; count: number } | { kind: 'nocuts' } | { kind: 'learning' }
  | { kind: 'analysing' } | { kind: 'waiting' } | { kind: 'later' } | null;
export function itemLabel(item: UpNextItem, index: number): ItemLabel;
export function movedMessage(position: number, total: number): string;     // 1-based: (2, 5) → "Moved to position 2 of 5"
/** "resume m:ss" and the bar's fraction, or null: see the resume rule below. */
export function resumeInfo(pos: KnownPosition | null, duration: number | null): { at: number; fraction: number | null } | null;

/** Store: apply a response only for the same epoch (one per owner), and when nothing is pending after it. */

export interface UpNextView { owner: string | null; state: 'idle' | 'loading' | 'ready' | 'error'; items: readonly UpNextItem[] }
/** The layout's cue rule: the item to cue and its key, or null. */
export function cueTarget(input: {
  username: string | null; list: UpNextView; playerBusy: boolean; closed: boolean; cued: string | null;
}): { item: UpNextItem; key: string } | null;
/** The player's auto-advance: the episode to start after `endedUrl`, or null to stop. */
export function advanceTarget(username: string | null, list: UpNextView, endedUrl: string | null): PlayerEpisode | null;
```

- `moveItem([a, b, c], 0, 1)` is `[b, a, c]`; `moveItem([a, b, c], 2, 0)` is `[c, a, b]`; `from === to`
  returns an equal copy. `to` is always the final index, for drags and for the menu moves.
- `dropIndex`: `others` holds the vertical midpoints of the items other than the lifted one, in list
  order, measured once at lift. The result is the number of those midpoints above `y` (`< y`), so it is
  already in `0..others.length` (the list length minus one). Dragging item 0 of three to between items 1
  and 2 gives 1, and `moveItem(list, 0, 1)` puts it there.
- `itemLabel`: no `analysis` → null; `done` with `segments > 0` → cuts; `done` with 0 → nocuts ("no
  cuts"); `learning` → learning ("learning the podcast": segments come once 3 episodes are analysed,
  `analysisState.ts:36`); `queued` or `running` → analysing; `waiting` → waiting; `failed` or
  `unsupported` → null; `none` → later when `index >= 3` and `analysable`, else null.
- `cueTarget`: null unless `username` is set, `list.state === 'ready'`, `sameUser(list.owner, username)`,
  `!playerBusy` (an episode loaded or loading) and `!closed`; then `head = playableHead(list.items)`, null
  when there is none or when `${username.toLowerCase()}:${head.episode_id}` equals `cued` (the id as the
  server sends it, a lowercase UUID); else the head and that key.
- `advanceTarget`: null unless `username` and `endedUrl` are set, `list.state === 'ready'` and
  `sameUser(list.owner, username)`; then `toPlayerEpisode(playableHead(list.items, endedUrl))`, or null.
  A head the player is already holding is never returned, because `endedUrl` is excepted.
- `toPlayerEpisode` maps `{url: episode_url, title, podcastUrl: podcast_url, podcastTitle: podcast_title,
  imageUrl: podcast_logo_url ?? undefined, duration: duration ?? undefined}`.
- `resumeInfo` (the resume rule): null when `pos` is null, `pos.position <= 0`, or `isFinished(pos,
  duration)` (`playerLogic.ts:89`); else `at = pos.position` and `fraction = pos.position / total` with
  `total = pos.total ?? duration`, or `fraction = null` when no total is known (the text shows, the bar
  does not).

### Store (`web/src/lib/upNext.svelte.ts`)

```ts
export const upNext: {
  items: UpNextItem[]; max: number; owner: string | null; state: 'idle' | 'loading' | 'ready' | 'error';
};
export function adoptUpNext(username: string | null): void;  // new owner → reset items, then reloadUpNext()
export function reloadUpNext(): Promise<void>;                // GET; also the Retry action and error recovery
export function addUpNext(podcastUrl: string, episodeUrl: string, at: 'next' | 'end'): Promise<UpNextResult | 'full' | 'error'>;
export function moveUpNext(from: number, to: number): Promise<void>;     // optimistic, then PUT
export function removeUpNext(episodeId: string): Promise<void>;          // optimistic, then DELETE
export function clearAllUpNext(): Promise<void>;                         // optimistic, then DELETE
export function takeStarted(username: string, episodeUrl: string): void; // remove a started episode
```

Rules (the owner, epoch and promise chain follow `skipPrefs.svelte.ts`; owners compare with `sameUser`):

- **Owner:** `adoptUpNext` with a new owner (`!sameUser`) bumps an epoch, empties `items`, sets `state`
  to `idle` and drops the taken slot; with the same owner it does nothing.
- **Order:** writes and reloads go through one promise chain, so they reach the server in order. A
  counter of pending requests: a response replaces `items` and `max` only when no request is pending after
  it, so a later optimistic change is not undone by an earlier response. A response of an older epoch
  (another owner) is dropped before that check; a handler that throws is logged and the chain goes on.
- **Errors:** a failed write shows `notifyError("Couldn't update Up next")` once and marks the store for
  a reload; the chain goes on with the writes already queued (a `PUT` carries the whole order, a
  `DELETE` is idempotent), and when the pending count reaches 0 the store calls `reloadUpNext()`, so the
  list returns to the server's state. A 401 calls `sessionExpired(username)` instead. `addUpNext` is not
  optimistic and goes through the same chain; it maps 409 to `'full'` and other failures to `'error'`
  (the caller shows the toast), and any failure but 409 also marks the store for a reload, since the add
  may have been stored before the connection broke.
- **Load:** the first load of an owner sets `state` to `loading`, then `ready` with the items, or `error`.
  A later reload keeps `state` `ready` and the items on screen while it runs; when it fails, the items stay
  and `notifyError("Couldn't refresh Up next")` is shown once; `error` is only for a first load that
  failed. Retry calls `reloadUpNext()`, which then counts as a first load.
- **Refresh points:** `reloadUpNext()` runs when the Up next tab becomes visible (panel or sheet opened
  on it, or the tab selected), so the analysis labels are fresh, and after an unsubscribe succeeds on the
  subscriptions page and on the podcast page, so items of that podcast leave the list and the count.
- **takeStarted:** for the current owner (`sameUser`), `indexOfUrl` then `removeUpNext` when found.
  Until a load of that owner has succeeded, the URL is kept in one slot (a later call replaces it) and
  applied after the next successful load, first or retry.

### Player (`web/src/lib/player.svelte.ts`)

- **Start rule (R5).** In `#load`, when `opts.autoplay`, after `this.episode = ep`: `takeStarted(username,
  ep.url)`. In the `playing` listener (line 235), after `this.#restoredIdle = false`: the first
  `playing` of a load (a private `#taken` flag, cleared in `#load`) calls `takeStarted(this.#username,
  this.episode.url)` when `this.#username` and `this.episode` are set. Autoplay loads are removed at the
  intent, so with the episode cache on (`#prepare` may take minutes) the item does not linger, and a
  refused autoplay leaves the episode loaded and paused in the bar, already out of the list. The second
  call finds nothing and does nothing.
- **Auto-advance.** `#handleEnded(endSeconds: number, advance: boolean)`. The `ended` listener (line 254)
  passes `true`; `#finishFromSkip` (line 464) passes `false`, because it calls `#handleEnded` itself only
  when the element was paused, and an outro skipped while playing reaches the native `ended` event. The
  body stays as today: `playing = false`, timers, `return` when `!#ready` (an element that never got
  ready did not really play, so it does not advance either), `#saveLocal`, `void #endSegment(end)`; then,
  as the last line, `if (advance) void this.#advance()`. `#endSegment` captures the segment and clears it
  before its first `await` (lines 714-719), so the next `#load` cannot lose it.

  ```ts
  async #advance(): Promise<void> {
    const username = this.#username;
    const ep = advanceTarget(username, upNext, this.episode?.url ?? null);
    if (username && ep) await this.#load(username, ep, { autoplay: true });
  }
  ```

  With nothing playable left, or the list not loaded, the player stops with the ended episode loaded. The
  element is the one that just played, so browsers normally let it play again without a gesture; when one
  refuses, the existing path leaves the episode loaded and paused. When the next episode fails to load
  (a media error, or the cache's failed state), it has already left the list (removed at the intent), the
  bar shows today's load error for it, and the chain stops there: no retry of the item after it.
- **`cue(username: string, item: UpNextItem)`.** `toPlayerEpisode(item)`; null → return. Then
  `#adoptUser(username)` and `#load(username, ep, { autoplay: false, cue: true })`. `#begin` gains the
  `cue` flag: with it, a finished episode starts from 0 (`resumeAt` already returns 0) instead of
  `#clearLast(); reset()`, so a cue never empties the bar. Otherwise it rewinds like a restore. Like a
  restore, the load asks `/me/segments` (see "Deviations").
- **`closedThisPage`.** A `$state` field, false at start. `close()` sets it to true as its first
  statement, before `reset()`. `#adoptUser` sets it back to false when the user changes (an account
  switch on the same page), and so does the `onSessionEnd` handler (`player.svelte.ts:1501`).

### Layout (`web/src/routes/+layout.svelte`)

```ts
$effect(() => { if (browser) adoptUpNext(auth.loggedIn ? auth.username : null); });
// The cue rule, after the restore effect. Each head is cued at most once per page and user.
let cued: string | null = null;   // plain variable: writing it must not re-run the effect
$effect(() => {
  if (!browser) return;
  const username = auth.loggedIn ? auth.username : null;
  const target = cueTarget({
    username, list: upNext, playerBusy: !!player.episode || player.loading,
    closed: player.closedThisPage, cued,
  });
  if (!username || !target) return;
  cued = target.key;
  player.cue(username, target.item);
});
```

`restore()` sets `player.episode` synchronously (`#load` assigns it before its first `await`), so a
restored episode wins. A cued head sets `player.episode` at once too, so the effect does not fire again;
the `cued` key also stops a loop if a load ever empties the player, and a different user gets their own
cue.

### Panel, sheet and bar

- `nowPlaying` (`web/src/lib/nowPlaying.svelte.ts`) gains `tab: 'episode' | 'upnext'`, in memory only,
  `'episode'` at start.
- `UpNextTabs.svelte`, props `{ idPrefix: string }`: the tablist "Episode | Up next N" bound to
  `nowPlaying.tab`. WAI-ARIA tabs: `role="tablist"` with `aria-label="Now playing sections"` (the aside
  is already labelled "Now playing"), two `role="tab"`
  buttons with `aria-selected`, `aria-controls="{idPrefix}-episode|upnext"`, ids
  `{idPrefix}-tab-episode|upnext` and roving `tabindex`; Left, Right, Home and End move the focus and
  select. "N" is shown only when `upNext.state === 'ready'`. The two tab panels are rendered by the parent
  with `role="tabpanel"`, matching ids and `aria-labelledby`.
- `NowPlayingPanel.svelte`: `UpNextTabs` (`idPrefix="np"`) directly below the "Now playing" header,
  outside the scrolling body, as a `shrink-0` row (full width, so its bottom rule meets the panel edges).
  The body below it (`flex-1 overflow-y-auto`) holds the selected tab panel: the Episode panel keeps
  today's `p-5 pb-4 space-y-6` with `EpisodeDetails` and `CutsList`; the Up next panel has no padding of
  its own and `UpNextList` pads its parts as in the visual spec.
- Phone sheet in `MiniPlayer.svelte` (the `{#if expanded}` dialog, line 245): `UpNextTabs`
  (`idPrefix="sheet"`) below the controls, then the selected panel, with the same paddings.
- Bar button in `MiniPlayer.svelte`, `hidden md:inline-flex`, before the panel toggle (line 230), shown
  only when `upNext.state === 'ready'` for the current user: the `ListOrdered` icon (`@lucide/svelte`) and
  the count in mono; `aria-label="Up next, N episodes"` ("Up next, empty" at 0), `title="Up next"`,
  `aria-expanded` true when the panel (wide) or the sheet (narrow) is open on the Up next tab. Its click
  handler lives in `MiniPlayer.svelte`, next to `togglePanel` (line 60), and uses the same `large`
  media query (from 1024 px), so 768-1023 px opens the sheet:

  ```ts
  function showUpNext() {
    const onTab = nowPlaying.tab === 'upnext';
    nowPlaying.tab = 'upnext';
    if (large) setNowPlayingOpen(!(nowPlaying.open && onTab));
    else expanded = !(expanded && onTab);
  }
  ```

### `UpNextList.svelte`

Props: `{ username: string }`.

- **States.** `loading` → "Loading Up next…"; `error` → "Couldn't load Up next." with a Retry button
  (`reloadUpNext()`); `ready` with no items → "Nothing in Up next yet." and the footer hint.
- **Header.** "N episodes · h:mm:ss" (`totalSeconds`, `formatDuration`) and a "Clear" link button. Clear
  asks with `confirm("Clear all N episodes from Up next?")`, then calls `clearAllUpNext()`.
- **List.** `<ol aria-label="Up next">`, one `<li>` per item, keyed by `episode_id`. Each item:
  - a grip `<button>` (the `GripVertical` icon), `aria-label="Move: <title>, position i of n"`,
    `aria-describedby` pointing to one hidden hint "Space to lift, arrows to move, Space to drop, Escape
    to cancel";
  - the artwork (podcast logo, or the initials fallback the bar already uses);
  - the title and a meta line: "in the player" when the item is the episode loaded in the bar (a cued
    head, `normalizeUrl` match with `player.episode.url`), then the podcast title, then the duration in
    mono, or "resume m:ss" in mono when `resumeInfo(positions[normalizeUrl(episode_url)] ?? null,
    duration)` is not null, with the 3px bar under the meta line when its `fraction` is not null.
    `positions` is a `$derived(readAll(username))`, read once per render of the list, not once per item;
  - the label from `itemLabel`: "N cuts", "no cuts", "learning the podcast", "analysing", "waiting",
    "analysed when it is 3rd"; the text is always there, colour is never the only cue;
  - a "More for <title>" button opening the existing `EpisodeMenu` (`web/src/lib/components/EpisodeMenu.svelte`)
    with Play now, Play next (disabled for the first item), Move up (disabled first), Move down (disabled
    last), Remove. For the last two items the menu opens upwards: `EpisodeMenu` gains an optional `up`
    prop (default false) that swaps the panel's `top-full mt-1` for `bottom-full mb-1`, so the panel stays
    inside the scrolling body.
- **The item in the player.** A cued head stays in the bar whatever happens to the list: Remove, a move or
  Clear changes the list only, never the loaded episode. After a reload the restore brings it back (the
  cue wrote it as the last episode, like any load), and it is still listed until it is played.
- **Menu actions.** Play now: `player.play(username, ep)` with `ep = toPlayerEpisode(item)` (the item is
  playable, or its Play now is disabled); the start rule removes it, and if it is the cued head already in
  the bar, `play()` toggles it on and the `playing` rule removes it. Play next: `moveUpNext(i, 0)`. Move up
  and Move down: `moveUpNext(i, i ∓ 1)`. Remove: `removeUpNext(id)`.
- **Pointer drag.** `pointerdown` on the grip calls `setPointerCapture` and measures, once, the vertical
  midpoints of the other items (`getBoundingClientRect`, in viewport coordinates, as `clientY` is); the
  lifted item takes the lifted style (visual spec) and follows the pointer with `translateY`. On each
  `pointermove`, `to = dropIndex(others, e.clientY)`, and the items between `from` and `to` shift by the
  lifted item's height towards `from` to show the drop place, with a 150 ms `transform` transition that
  `prefers-reduced-motion: reduce` turns off. `pointerup` commits with `moveUpNext(from, to)` when
  `to !== from`; `pointercancel` or Escape puts it back. The list does not scroll during a drag (lists
  longer than the panel use the keyboard or the menu moves to cross the fold).
- **Keyboard drag on the grip.** Space or Enter lifts, ArrowUp and ArrowDown move the preview's `to` by
  one within `0..n-1`, Space or Enter drops and commits `moveUpNext(from, to)`, Escape or blur cancels.
- **Focus.** Items are keyed, so a moved item keeps its DOM node: after a drag the focus stays on its
  grip, after a menu move `EpisodeMenu` returns focus to its trigger (the item's More button). After
  Remove, focus goes to the grip of the item now at the removed index, else the last item's grip, else the
  Up next tab (`{idPrefix}-tab-upnext`); the component keeps the grips in a map keyed by `episode_id` with
  `bind:this`. After Clear, focus goes to the Up next tab.
- **Live region.** One visually hidden `aria-live="polite"` element announces "Lifted <title>, position i
  of n", "Moved to position i of n" (`movedMessage(to + 1, n)`, after every drop that moves, Move up, Move
  down, Play next), "Back at position i of n" (a drop on the same place or a cancel; no request),
  "Removed <title>",
  "Up next cleared".
- **Footer hint** (board text): "When this episode ends, the first one starts and leaves the list. The
  first three are analysed ahead, so their cuts are ready. Add episodes from any episode menu: **Play
  next** or **Add to Up next**." When no item has `analysis`, the second sentence is left out.

### Visual spec (from the boards)

Values are the board's; tokens are those of `web/src/app.css`, as Tailwind utilities where they exist.

| Element | Board values |
|---|---|
| Tablist | `flex gap-5 px-5 border-b border-rule` (gap 20px, padding 0 20px) |
| Tab, inactive | no border or background, `py-2.5` (10px), 14px, weight 600, `text-ink-2` |
| Tab, selected | weight 700, `text-ink`, a 2px `border-red` bottom border with `-mb-px`; the count in `font-mono text-brass` |
| List header | `flex items-center justify-between`, padding 12px 20px 6px; the summary in `font-mono text-xs font-semibold text-brass` ("4 episodes · 5:31:13"); "Clear" as a 13px underlined `text-ink-2` text button |
| `<ol>` | no list style, padding 0 8px 0 4px, fills the panel height and scrolls inside the panel body |
| Item | `flex items-center gap-2`, padding 8px 4px, `border-b border-rule` |
| Item, lifted | `bg-sunk`, `shadow-[var(--shadow)]`, `rounded-md` (6px) |
| Grip | 24 × 44 px, transparent, `text-ink-3`, `cursor-grab` (`cursor-grabbing` while lifted), `touch-action: none` |
| Artwork | 40 × 40 px, `rounded` (4px); fallback `bg-shell text-shell-ink`, 9px bold initials |
| Title | 14px, weight 600, line height 1.3, two lines at most (`line-clamp-2`) |
| Meta line | `flex items-center gap-2`, margin-top 3px, 12px, `text-ink-3`; durations and "resume m:ss" in `font-mono` |
| Label "N cuts" | `text-success`, a 7px round `bg-success` dot, gap 5px |
| Label "analysing" | `text-ink-2`, a 7px round dot with a 1.5px `border-ink-2` outline |
| Labels "no cuts", "learning the podcast", "waiting", "analysed when it is 3rd" | plain meta text, no dot |
| "in the player" | meta text, weight 600, `text-ink-2` |
| Resume bar | 3px high, margin-top 6px, track `bg-rule`, fill `bg-red` at `fraction` |
| More button | the existing `btn btn-quiet btn-icon` (36px) |
| Footer hint | margin 0 20px 20px, padding 12px 14px, `border border-rule rounded-md bg-sunk`, 13px, line height 1.5, `text-ink-2`; "Play next" and "Add to Up next" in bold `text-ink` |
| States (loading, empty, error) | 14px `text-ink-2`, padding 20px; Retry as `btn btn-quiet btn-sm` |
| Bar button | `btn btn-quiet` with the icon and the count in `font-mono`, same height as the panel toggle |

### Podcast page (`web/src/routes/discover/podcast/+page.svelte`)

The `EpisodeMenu` at lines 446-450 is rendered when the user is logged in, `isSubscribed` and
`isPlayable(ep)` (`playerLogic.ts:44`) or `ep.analysis` (today only with `ep.analysis && ep.url`). Items,
in order: "Play next" and "Add to Up next", when `isPlayable(ep)` and the episode is not the one loaded in
the player (`normalizeUrl` match); then the existing Analyse items when `ep.analysis`. They call
`addUpNext(dataUrl, ep.url, 'next' | 'end')`; results: `added` → toast "Added to Up next" (end) or "Plays
next" (next); `moved` → "Plays next"; `unchanged` → "Already in Up next"; `full` → error toast "Up next is
full (N episodes)" with `N = upNext.max`; `error` → `notifyError("Couldn't add to Up next")`.

## UX flow

1. A subscriber opens a podcast page, opens an episode's menu, picks "Add to Up next". `POST` with
   `at: "end"`; toast "Added to Up next". The bar's count goes up. If nothing is loaded and the bar was
   not closed on this page, the episode appears in the bar, paused.
2. "Play next" on another episode: `POST` with `at: "next"`; it becomes the first item.
3. The listener presses "Up next" in the bar: the panel opens on the Up next tab (below 1024 px, the
   sheet). They drag the third item to the top, or use Move up twice; each move announces "Moved to
   position 1 of 4" and `PUT`s the new order. A failed `PUT` shows an error toast and reloads the list.
4. The current episode ends: the first playable item starts, leaves the list, and the count drops. The
   first 3 items of the new list are queued for analysis on the server.
5. The last item ends with nothing playable left: the player stops with that episode loaded.
6. Reload: the restored episode is in the bar, the list unchanged. With no episode to restore, the head
   is loaded paused (still listed); pressing Play removes it from the list.
7. Close in the bar: the bar disappears and stays closed on this page even if items are added; playing any
   episode brings it back.

Requests per action: one `GET` on login and page load; one `POST`, `PUT` or `DELETE` per change, each
answered with the whole list.

## Auth & ownership

- Every route is in the `/api/2/me/*` group behind `require_auth_layer` (session cookie or Basic Auth;
  OAuth users arrive with a session). There is no `{username}` segment: the user is `auth_user.0.id`.
- Every query has `user_id = ?` from `AuthUser`. `DELETE /{episode_id}` deletes `WHERE user_id = ? AND
  episode_id = ?`, so another user's item cannot be touched by id. `PUT` ignores ids that are not in the
  caller's stored list (`up_next_order`), so it cannot add episodes or touch another user's.
- `POST` resolves the episode with `find_episode` (404 for a private feed the caller does not follow) and
  requires a subscription (403).
- The read hides items of podcasts the user no longer follows, so an unsubscribed private feed stops
  showing its titles and URLs in the list.

## gpodder compatibility

Nothing changes on `/api/2/*` endpoints that gpodder clients use. `/api/2/me/up-next` is rpodder-only,
like the other `/api/2/me/*` routes. Play actions uploaded by gpodder clients do not change the list. The
web player's own play actions are uploaded as before.

## Data & migrations

- Table `up_next` as above, migration `016_up_next` in both directories, idempotent (`CREATE TABLE IF NOT
  EXISTS`, `CREATE INDEX IF NOT EXISTS`), with `down.sql`. `compiled_migrations_match_the_migration_files`
  checks the registration; `migrations_down_then_up` gains the 016 down file.
- Cascades: deleting a user or an episode deletes its rows. `migrate_podcast` is used only to merge a
  fresh podcast with no episodes (`feed_updater.rs:226-257`), so items survive it.
- The primary key is `(user_id, episode_id)`; no id column.
- New trait `UpNextRepo` in `repo.rs`, impls in `postgres_upnext.rs` and `sqlite_upnext.rs`.
- No backfill.

## Privacy

- Nothing reaches the directory, toplist, search or suggestions.
- `podcast_url` is the caller's own subscription URL, never another user's tokenized URL of the same
  podcast. `episode_url` is the URL `episodes.json` already shows the subscriber.
- Logs carry `user_id`, `episode_id` and `podcast_id`, never titles, feed or enclosure URLs.
- `requested_by` on `queue` jobs is never returned; the `analysis` object shows the state only (G2).

## Build variants & footprint

- `--no-default-features` (no `web-ui`): the API and table work; nothing references `web_ui.rs`. With
  analysis off or the `audio-analysis` feature off, the list works without `analysis` and without
  queueing (PRD NFR "Build variants").
- Reads: one list query (bounded by the 500-row cap, without episode descriptions), one `find_by_id` per
  distinct podcast and, with analysis on, three or four indexed queries per distinct podcast
  (`analysis_views`) plus two for the head. A typical list (10-30 items, under 10 podcasts) is under 50
  indexed queries, within the PRD's 100 ms on a Pi 4. A list of 500 items from hundreds of podcasts is
  slower; batching the podcast and analysis reads is a follow-up.
- Writes: one or two statements, or one transaction of at most 500 updates for `PUT`.
- No new dependency, background task or in-memory cache. Web: one store with at most 500 items; no
  polling.

## Failure modes

| Case | API | User sees |
|---|---|---|
| Not logged in | 401 | The menu and button are not shown; a stale session goes to login (`sessionExpired`). |
| Unknown podcast or episode, private feed not followed | 404 | Error toast "Couldn't add to Up next". |
| Not subscribed | 403 | Not reachable from the UI (the menu needs a subscription); same toast otherwise. |
| Episode is a web page, not media | 422 | Not reachable from the UI (`isPlayable`); same toast otherwise. |
| List full (500 stored, none hidden) | 409 | Error toast "Up next is full (500 episodes)". |
| List at 500 with hidden items | 200 | Hidden items are deleted to make room; the add succeeds. |
| Bad JSON, missing or bad `at`, too many ids, bad UUID | 400 | Error toast (a client bug). |
| Network error or 5xx on a change | – | Error toast; the list reloads from the server once the queued writes are done. |
| `GET` fails | – | No bar button; the tab shows "Couldn't load Up next." with Retry. |
| Episode ends before the list loaded, or after a failed load | – | No auto-advance; the player stops. |
| Enqueueing the head fails | 200 | The list changes; the server logs a warning; the label shows the state as it stands. |
| Two tabs change the list | 200 | Last write wins (R12); each tab shows its last response. |
| Two concurrent adds of the same episode | 200 | One inserts, the other gets `unchanged` or `moved` (`ON CONFLICT DO NOTHING`). |
| Autoplay refused on advance | – | The next episode is loaded paused in the bar, already out of the list. |
| Next episode fails to load on advance | – | It has left the list; the bar shows today's load error; no further item starts. |
| A refresh of the list fails | – | The items stay as they were; one error toast "Couldn't refresh Up next". |
| The cued head is removed, moved or cleared | 200 | It stays loaded in the bar; only the list changes. |
| "Analyse" after many adds and removes | 429 | The jobs queued for Up next items count towards the 20 per user until they run. |
| Head episode already finished | – | The cue loads it from 0, paused. |
| Item whose URL is not http(s) | – | Skipped by auto-advance and the cue, Play now disabled; it stays listed until removed. |
| Analysis queue at 20 for the user | 200 | Items wait without a job; the label shows "analysed when it is 3rd" or nothing. |
| Bar closed, list not empty | – | No way to open the list until an episode is played or the page reloads (user decision). |
| Account switch on the same page | – | The new user's list loads; their head can be cued (bar not considered closed). |

## Verification criteria

The gate runs every Rust test on SQLite and the repo tests also on PostgreSQL (`RPODDER_TEST_PG_URL` set
to the gate's PostgreSQL container); the Docker E2E runs the real router on both backends.

Rust unit (`rpodder-core`): `up_next_order` (reorder, unknown ids, repeated ids, missing ids going to the
end, empty inputs); `JobOrigin::Queue` round trip; `request_and_queue_are_charged`.

Server unit: `primary_is_media` (enclosure, link-only item, item without link); metrics: queue bytes
and results appear under `origin="queue"`, copy bytes still under `origin="copy"`.

Repo tests (`crates/rpodder-db/tests/up_next_repo.rs`, with the `both!` pattern of `analysis_repo.rs`):

1. `End` appends, `Next` prepends; `Next` on a present item moves it to the top (`Moved`), on the first
   item `Unchanged`; `End` on a present item `Unchanged`; two rows forced to the same position: "first"
   is the earlier `added_at`.
2. `Full` at `max` stored rows (with `max` 3); at `max` with one row of an unsubscribed podcast, the add
   deletes that row and returns `Added`.
3. Read order is position, then `added_at`; items of an unsubscribed podcast are hidden and come back
   on a new subscription; `podcast_url` is the user's earliest `ref_url`, `episode_url` the lowest
   "order"; `description` is empty.
4. Reorder: the R12 cases; hidden items keep their relative place after the visible ones.
5. Remove and clear touch only the caller's rows; deleting an episode cascades.
6. Adding the same episode twice in a row returns `Added` then `Unchanged` without error (the conflict
   path).

Server tests (`crates/rpodder-server/src/tests/analysis/up_next.rs`; `TestApp` uses the real
`api_router`). Fixtures reuse the helpers of `crates/rpodder-server/src/tests/analysis.rs`: `podcast`
(line 45, a feed-read podcast), `episode`/`episodes` (lines 58/70, audio episodes with `media_url`),
`subscribe` (line 78), `job` (line 109) and the `FEED` and `PRIVATE_FEED` constants. The analysis-on
app is `TestApp::new()` (`tests/mod.rs:58`; analysis is on by default in tests built with the default
features, as `segments_enqueues_priority_one_and_starts_backfill` at `analysis.rs:243` relies on); the
analysis-off app is `TestApp::with_config(json!({"audio_analysis_enabled": false}))`, as
`segments_disabled_by_config` (line 174) does. Requests go through `app.get`, `app.post_json` and
`app.send_full` (`tests/mod.rs:141-187`) with the user's cookie from `app.create_user`. Existing jobs are inserted with `AnalysisRepo::enqueue`, as the `enqueue` helper of
`tests/analysis/requests.rs:64` does (copy it; it is private there).

1. 401 without auth on all five routes; GET with Basic Auth (`app.create_user` credentials in an
   `Authorization: Basic` header) returns the same list as with the cookie.
2. POST: 400 on invalid JSON, on a missing `at` and on `at: "top"`; 404 on an unknown episode and on a
   private feed the caller does not follow; 403 when not subscribed; 422 for a link-only episode; 409 when
   full (500 rows inserted through `up_next_add`); the three `result` values.
3. GET, PUT and DELETE return the list; PUT with 1001 ids → 400; PUT with a repeated id and another
   user's id → order applied to the caller's own items only, the other user's list unchanged; DELETE of
   another user's item leaves it.
4. Hidden items over HTTP: after the caller unsubscribes from one podcast, GET leaves its items out; a
   PUT naming only the visible items keeps the hidden ones stored (they come back after the caller
   subscribes again); DELETE of a hidden item's id returns 200 and it does not come back.

Tests 5 and 6 need the `audio-analysis` feature, so they sit under `#[cfg(feature = "audio-analysis")]`
like the gated modules of `crates/rpodder-server/src/tests/analysis.rs:7-14`; 1-4 and 7 run in every build.

5. Analysis on: after POSTs of four analysable episodes, the first 3 have jobs with origin `queue`,
   priority `PRIORITY_SOON`, `requested_by` the caller and `sort_rank` `REQUEST_RANK - i` for position
   `i`; the fourth has none. A queued backfill job of a head item is promoted to `PRIORITY_SOON` and
   keeps origin `backfill`; a done job is untouched; an item moved down keeps its job; with 20 queued jobs
   charged to the user nothing new is queued; the response's head items show `analysis.state ==
   "queued"`.
6. The first add of an episode of a podcast with no analysis starts its backfill (backfill jobs appear
   for its newest episodes, as `segments_enqueues_priority_one_and_starts_backfill` checks).
7. Analysis off (`TestApp::with_config`): no jobs, no `analysis` field.

Web unit (`upNextLogic.test.ts`): `moveItem` (up, down, same, ends); `dropIndex` with three items:
above all → 0, item 0 dragged between items 1 and 2 → 1, below all → 2, item 2 dragged above item 0 → 0;
`totalSeconds` with unknown durations; `indexOfUrl` with normalised URLs; `playableHead` (skips the
excepted and unsafe URLs, null when none); `itemLabel` for each state and index; `movedMessage`;
`toPlayerEpisode` (null on `javascript:`); `resumeInfo` (null, 0, finished, known and unknown total);
`cueTarget` (not
ready, other owner, player busy, closed, already cued key, a new head after the cued one, no playable
item); `advanceTarget` (list not ready, other owner, only the ended episode left, an unsafe head skipped).

Docker E2E `tests/docker/tests/19_up_next.sh` (SQLite and PostgreSQL, run with
`COMPOSE_PROJECT_NAME=rpodder-e2e`). It needs a feed with episodes, so it is skipped when the mock RSS
server is not running (like 18); only step 3 depends on analysis.

1. Subscribe `$RPODDER_USER` to `${MOCK_FEED_HOST}/feed/jingle-dai` on its own device `e2e-upnext`
   (idempotent if 12 already did on another device) and wait with `wait_until` until `episodes.json`
   lists 3 episodes; take the URLs of "Jingle DAI ep1" and "Jingle DAI ep2" by title, as `12_segments.sh`
   does (`episode_url`).
2. Clear; POST ep1 `end`, POST ep2 `next` → order ep2, ep1; POST ep1 `next` → `result` `moved`, order ep1,
   ep2; PUT `[ep2, ep1]` → that order; DELETE ep1 → only ep2; POST without `at` → 400.
3. When `/api/admin/analysis` says enabled: the head's `analysis.state` is one of queued, running, done,
   learning.
4. POST for a podcast URL the server does not know → 404.
5. Clear → empty list; unsubscribe device `e2e-upnext` so later tests see the state 12 left.

UI build: the Svelte work goes through the impeccable skill (`impeccable context` on the touched
components, `reference/craft-floor.md` before the edits, a polish pass at the end on the rendered panel,
sheet and bar at 1440 px and 390 px), from the visual spec above and the DESIGN.md tokens.

Browser (Claude in Chrome against the Vite dev server or a release build):

1. Add from the podcast page with "Add to Up next" and "Play next"; the count and the toasts.
2. Open the panel from the bar; tabs by mouse and by arrow keys; the sheet at 390 px and at 800 px.
3. Drag with the pointer; lift, move and drop with the keyboard; Escape cancels; Move up, Move down and
   Remove from the menu; the live region text; focus after Remove.
4. Auto-advance at the end of an episode (seek near the end) and after an outro skip; stop at the end of
   the list.
5. Reload with an episode loaded (restore wins, list unchanged) and with none (head loaded paused,
   removed on Play); Close, then add an item (bar stays closed).
6. Edge cases: empty list, an item of a podcast the user then unsubscribes from, a second user sees
   their own list, an offline change reloaded.

## Out-of-scope follow-ups

- FR-20 auto-add for serials (PRD phase 2).
- Removing items played on other gpodder clients, with R4's 24 h window.
- Episode menus on History, Library and search.
- Refreshing the list when the tab becomes visible again.
- Matching episodes by any of their URLs.
- Batched podcast and analysis reads (`PodcastRepo::find_by_ids`, a multi-podcast `analysis_views`) if
  long lists show up as slow.
