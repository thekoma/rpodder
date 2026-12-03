# Design: player phase D (listening stats on the History page)

Status: rev 6, 2026-12-02. Rev 2 was cut by ponytail (tab state from `page.url`, two queries, a smaller response). Rev 3 answered the first design check: no feed URL in the response (the `podcasts` table has none, and the mock's table has no links), the History views as links like Discover's, exact PostgreSQL SQL, exact web formats and test data. Rev 4 answers the second: dates after today are clamped to today, named Rust types for the response, tests that do not depend on the day they run, E2E figures that add up, exact docs text, and ponytail's cuts (`sinceNote` inlined, a plain request counter). Rev 5 settles the third check: the finished rule without a position, UTC day labels, the plural, one date per row, a floor for client clocks at zero, a `both!` repo test on PostgreSQL, a cap on bar heights, and more unit tests. Rev 6 answers the fourth check (negative `started`, `isAuthError`, test lookups that do not rely on row order, month name arrays) and takes ponytail's last two cuts (the server deleted-device test and the E2E `year` check, both covered by the repo test).

Implements phase D of the [player redesign brief](player-redesign-brief.md) (§2 "History page", §4 D, §5 "Stats"). The look comes from the approved mock board "Listening" in the Design canvas (https://claude.ai/artifact/GKNR6F6HRquLAD6aUwvdmn) and the DESIGN.md tokens. Phase A ([player-phase-a.md](player-phase-a.md)) already collects the skip counters this phase reads. The user kept the phase order A → D → B → C on 2026-12-02.

## Why

The brief's job list ends with "see how much time rpodder saves them" (§1). Phase A counts the seconds the web player skips, but nothing shows them. Users also cannot see how much they listen, though every gpodder client uploads play positions. The History page gets a "Listening" view with the audio hours from every device, the time of ads and intros/outros skipped in the browser, and a per-podcast breakdown.

## Scope

In:
- A read-only route, `GET /api/2/me/listening?period=30d|year|all`.
- A pure summary function in `rpodder-core` that turns grouped play actions and skip counters into totals, buckets and per-podcast rows.
- One repo method, `ListeningRepo::listening_data`, in PostgreSQL and SQLite.
- History page views "Plays" (today's list, unchanged) and "Listening" (new), the period selector, four stat cards, a bar chart and a per-podcast table, as in the mock.

Out:
- New tables, columns or migrations. The brief proposed an index on `(user_id, action, timestamp)`; this design uses the existing `idx_epactions_user_ts (user_id, timestamp)` (see Data & migrations).
- Feed URLs and links in the per-podcast table (the mock has none).
- Previous years beyond the current one (the selector has 30 days, the current year, all time).
- Buckets in the browser's time zone (all days are UTC, like the skip counters).
- Showing stats to other users, admins or other clients.
- Phase B (podcast page) and phase C (Up next).

## Surfaces touched

- `crates/rpodder-core/src/listening.rs` (new): input row types, `Period`, `Summary` and `summarize()`, with unit tests. `crates/rpodder-core/src/lib.rs`: `pub mod listening;`.
- `crates/rpodder-core/src/repo.rs`: `ListeningRepo` (line ~742) gains `listening_data`.
- `crates/rpodder-db/src/sqlite.rs` and `crates/rpodder-db/src/postgres.rs`: the impls, next to each `add_skips` (`sqlite.rs:1961`).
- `crates/rpodder-server/src/routes/listening.rs` (new), `routes/mod.rs` (`pub mod listening;`), `main.rs` (route next to `/api/2/me/skips`, line 499).
- `crates/rpodder-server/src/tests/listening.rs` (new) and `tests/mod.rs` (`mod listening;`).
- `crates/rpodder-db/tests/analysis_repo.rs`: one `both!` test; `EpisodeActionRepo` joins its `Repo` supertrait and blanket impl (lines 156-186).
- `web/src/lib/api.ts`: types and `getListening()`.
- `web/src/lib/listening.ts` (new, pure) and `web/src/lib/listening.test.ts` (new); `web/package.json` line 10 adds `src/lib/listening.test.ts` to the `test` script.
- `web/src/lib/components/ListeningStats.svelte` (new).
- `web/src/routes/history/+page.svelte`: the views.
- `tests/docker/tests/17_listening.sh` (new).
- Docs (text under "Docs text" below): `docs/API_REFERENCE.md` (a row after `/api/2/me/skips`, line 108), `docs/src/api/episodes.md` (a "Listening stats" section after "Counting skips", line 192), `docs/src/user-guide/web-ui.md` (the History bullet, line 13, and the "History" section, line 199). `CHANGELOG.md` is written at release time, not here.

## Interfaces

### `GET /api/2/me/listening`

Query: `period` is `30d`, `year` or `all`. Missing means `year`. Any other value is `400` with an empty body. A query string axum cannot decode at all is rejected by the `Query` extractor with its own `400` text body.

`200` body:

```json
{
  "from": "2026-01-01",
  "unit": "month",
  "buckets": [
    { "start": "2026-01-01", "listened_seconds": 111600, "ad_seconds": 1920 }
  ],
  "totals": {
    "listened_seconds": 1483200,
    "browser_seconds": 219600,
    "ad_seconds": 33900,
    "intro_outro_seconds": 7800,
    "skips": 1342,
    "finished_episodes": 318,
    "finished_podcasts": 27
  },
  "skips_since": "2026-12-02",
  "podcasts": [
    { "id": "0190…", "title": "Passa dal BSMT", "listened_seconds": 345600, "browser_seconds": 64800, "ad_seconds": 11100 }
  ]
}
```

- `from`: the first UTC day counted, `null` for `all`.
- `unit`: `day`, `month` or `year`. `buckets` lists every bucket of the period in order, zeros included; `start` is the bucket's first day (`YYYY-MM-DD`).
- `skips_since`: the user's first skip-counter day of all time, `null` if there is none.
- `podcasts`: sorted by `listened_seconds` descending, then `title.to_lowercase()` ascending (Rust string order, not locale collation; an empty title sorts first), then id. `title` can be empty, and is empty for a feed not fetched yet (its stored title is its URL, which can hold a private token; `shown_title` blanks a title starting with `http://` or `https://`, any case).
- Errors: `401` without credentials (auth layer); `500`, empty body, on a database error.
- No caching headers, like the other `/api/2/me/*` routes.

### Rules, `rpodder-core/src/listening.rs`

```rust
pub const WEB_DEVICE: &str = "rpodder-web";      // web/src/lib/webDevice.ts:17 WEB_DEVICE_ID
pub const MAX_STRETCH_SECONDS: i64 = 43_200;     // 12 h, as routes/skips.rs MAX_SECONDS
pub const FINISHED_SLACK_SECONDS: i64 = 30;      // brief §5 "Finished"
pub const MONTHS_BEFORE_YEARLY: u32 = 24;
/// 2005-01-01. Play actions dated before it come from a client clock at zero and are left out.
pub fn earliest_day() -> NaiveDate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period { Days30, Year, All }
impl Period {
    pub fn parse(s: &str) -> Option<Period>;                    // "30d" | "year" | "all"
    pub fn first_day(self, today: NaiveDate) -> Option<NaiveDate>;
    // Days30 → today − 29 days (30 days, today included); Year → 1 Jan of today's year; All → None
}

#[derive(Clone, Debug, PartialEq)]
pub struct PodcastRef { pub id: Uuid, pub title: String }

/// One listening stretch: the play actions of one (episode, device, started).
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub podcast: PodcastRef,
    pub episode_id: Uuid,
    pub first_at: DateTime<Utc>, // MIN(timestamp) of the stretch's rows from the lower bound on
    pub started: Option<i64>,
    pub position: Option<i64>,   // MAX(position)
    pub total: Option<i64>,      // MAX(total)
    pub web: bool,               // the device's device_id is WEB_DEVICE
}
/// One skip counter row, of all time (summarize filters by period).
#[derive(Clone, Debug, PartialEq)]
pub struct SkipRow { pub podcast: PodcastRef, pub day: NaiveDate, pub kind: SegmentKind, pub seconds: i64, pub skips: i64 }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListeningData { pub stretches: Vec<Stretch>, pub skips: Vec<SkipRow> }

// The response. chrono and uuid have the `serde` feature (Cargo.toml:35-36): a NaiveDate
// serializes as "YYYY-MM-DD", a Uuid as its string.
#[derive(Debug, PartialEq, Serialize)]
pub struct Summary {
    pub from: Option<NaiveDate>,
    pub unit: Unit,
    pub buckets: Vec<Bucket>,
    pub totals: Totals,
    pub skips_since: Option<NaiveDate>,
    pub podcasts: Vec<PodcastRow>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit { Day, Month, Year }
#[derive(Debug, PartialEq, Serialize)]
pub struct Bucket { pub start: NaiveDate, pub listened_seconds: i64, pub ad_seconds: i64 }
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Totals {
    pub listened_seconds: i64, pub browser_seconds: i64, pub ad_seconds: i64,
    pub intro_outro_seconds: i64, pub skips: i64, pub finished_episodes: i64, pub finished_podcasts: i64,
}
#[derive(Debug, PartialEq, Serialize)]
pub struct PodcastRow {
    pub id: Uuid, pub title: String,
    pub listened_seconds: i64, pub browser_seconds: i64, pub ad_seconds: i64,
}

fn stretch_seconds(s: &Stretch) -> i64;          // private; unit-tested in the module
fn is_finished(s: &Stretch) -> bool;             // private; unit-tested in the module
pub fn summarize(period: Period, today: NaiveDate, data: ListeningData) -> Summary;
```

`summarize` never reads the clock: `today` comes from the handler, so the unit tests pass a fixed day.

- `stretch_seconds`: `started` or `position` is `None`, or `started < 0` → 0. Otherwise `upper = min(position, total)` when the total is known (`known_total`: `total > FINISHED_SLACK_SECONDS`; a total of 30 s or less is a client placeholder), else `position`; the result is `upper − started` clamped to `0..=MAX_STRETCH_SECONDS`.
- These refine the brief's "highest position minus `started`, never below 0" (§5): the position is capped at a known total, so a client that reports past the end does not over-count, and at 12 h like a skip report.
- `is_finished`: a known total (as above), `position` not `None` and `position ≥ total − FINISHED_SLACK_SECONDS`; otherwise false.
- `summarize` ignores skip rows of any other kind entirely (the repo never returns them). `first_skip_day` (the response's `skips_since`) is the smallest `day` of the `Ad`, `Intro` and `Outro` rows of all time. Only rows with `day ≥ first_day` (all rows when it is `None`) count in the totals, buckets and podcast rows below.
- Totals:
  - `listened_seconds`: sum of `stretch_seconds` over all stretches.
  - `browser_seconds`: the same over stretches with `web` true and a date ≥ `first_skip_day`; 0 when `first_skip_day` is `None`. Browser time from before skips were counted would make the ads figures look smaller than they are.
  - `ad_seconds`: sum of `seconds` of `Ad` rows. `intro_outro_seconds`: of `Intro` and `Outro` rows. `skips`: sum of `skips` of all counted rows.
  - `finished_episodes`: distinct `episode_id` of finished stretches. `finished_podcasts`: distinct podcast id of those.
- Dates: a stretch's date is `first_at.date_naive().min(today)`, a skip row's is `day.min(today)`. A client clock ahead of the server therefore counts on today. Buckets, `first` and the `browser_seconds` comparison all use these dates (skip days are the server's, never after today, so clamping changes no comparison).
- Buckets:
  - `Days30`: unit `day`, the 30 days from `first_day` to `today`.
  - `Year`: unit `month`, January to December of today's year (future months are zero).
  - `All`: `first` is the earliest date of every stretch (zero-second ones included: they mark when a client was active) and every counted skip row. No rows → unit `month`, no buckets. If the months from `first`'s month to today's month, both included, number at most `MONTHS_BEFORE_YEARLY`, unit `month` from `first`'s month; otherwise unit `year` from `first`'s year to today's year.
  - A stretch goes to the bucket of its date with its `stretch_seconds`. A skip row goes to the bucket of its date and adds only `Ad` seconds to `ad_seconds`.
- `podcasts`: one row per podcast id that has a stretch with seconds > 0 or a counted skip row. `listened_seconds`, `browser_seconds` (same rule as the total) and `ad_seconds` are that podcast's sums; the title comes from any of its rows.

`Listened` is an estimate from what clients report (see Accepted limits), neither a strict upper nor lower bound.

### Repo

```rust
// ListeningRepo, rpodder-core/src/repo.rs
/// The user's play actions from `from` (UTC day, `None` = all time) grouped into
/// stretches, and all of the user's ad, intro and outro skip counters.
/// Read-only, two queries, no transaction.
fn listening_data(
    &self,
    user_id: Uuid,
    from: Option<chrono::NaiveDate>,
) -> impl std::future::Future<Output = Result<ListeningData>> + Send;
```

The lower bound is `from` at 00:00:00 UTC; `from = None` uses `listening::earliest_day()` (2005-01-01), so actions a client dated at its clock's zero (1970) never stretch the all-time chart over decades. There is no upper bound.

1. Stretches. SQLite:
   ```sql
   SELECT p.id AS podcast_id, p.title, ea.episode_id, MIN(ea.timestamp) AS first_at, ea.started,
          MAX(ea.position) AS position, MAX(ea.total) AS total,
          MAX(CASE WHEN d.device_id = ? THEN 1 ELSE 0 END) AS web
   FROM episode_actions ea
   JOIN episodes e ON e.id = ea.episode_id
   JOIN podcasts p ON p.id = e.podcast_id
   LEFT JOIN devices d ON d.id = ea.device_id
   WHERE ea.user_id = ? AND ea.action = 'play' AND ea.timestamp >= ?
   GROUP BY ea.episode_id, ea.device_id, ea.started, p.id, p.title
   ```
   PostgreSQL: the same text with `$1`, `$2`, `$3` for the three placeholders.
   - Binds, in order: `WEB_DEVICE`; the user (SQLite `uuid_str`, PostgreSQL `Uuid`); the lower bound (SQLite `lower.to_rfc3339()`, PostgreSQL `DateTime<Utc>`).
   - SQLite row: `podcast_id: String`, `title: String`, `episode_id: String`, `first_at: String` (parsed with `DateTime::parse_from_rfc3339`), `started: Option<i64>`, `position: Option<i64>`, `total: Option<i64>`, `web: i64`.
   - PostgreSQL row: `podcast_id: Uuid`, `title: String`, `episode_id: Uuid`, `first_at: DateTime<Utc>`, `started: Option<i32>`, `position: Option<i32>`, `total: Option<i32>` (all three INTEGER columns, widened to `i64`), `web: i32`.
   - SQLite text order: the only writer of `episode_actions.timestamp` is the insert at `sqlite.rs:1231`, which binds `DateTime<Utc>::to_rfc3339()` (`sqlite.rs:1252`), so every value has the `+00:00` offset and fractional seconds only when they are non-zero. Against a bound at exactly 00:00:00, text order is chronological (`.` sorts after `+`, and an earlier day differs in its date part).
   - Rows that do not parse (a SQLite id, timestamp or day): dropped, counted, and logged once per request with `tracing::warn!(dropped, "listening rows skipped: unreadable values")` when the count is above zero (no URL, no title).
   - `GROUP BY` puts actions whose device was deleted (`device_id` NULL after `ON DELETE SET NULL`) in one group per (episode, started), in both databases.
2. Skip rows, all time:
   ```sql
   SELECT p.id AS podcast_id, p.title, s.day, s.kind, s.seconds, s.skips
   FROM listening_skips s JOIN podcasts p ON p.id = s.podcast_id
   WHERE s.user_id = ?
   ```
   PostgreSQL uses `$1`. It reads the `listening_skips` primary key `(user_id, podcast_id, day, kind)` by its `user_id` prefix.
   - SQLite row: `podcast_id`, `title`, `day` (`YYYY-MM-DD`, parsed with `NaiveDate::parse_from_str(day, "%Y-%m-%d")`), `kind: String`, `seconds: i64`, `skips: i64`.
   - PostgreSQL row: `podcast_id: Uuid`, `title`, `day: NaiveDate`, `kind: String`, `seconds: i64`, `skips: i32`.
   - Only `ad`, `intro` and `outro` are kept (the table's CHECK allows nothing else); a row that does not parse is dropped and counted as above.
   - A user has one row per podcast, day and kind, a few thousand even for a heavy listener.

Both impls go inside the existing `impl repo::ListeningRepo for SqliteRepo` block (`sqlite.rs:1961`) and its PostgreSQL twin in `postgres.rs`, next to `add_skips`.

### Handler, `routes/listening.rs`

```rust
#[derive(Deserialize)]
pub struct ListeningQuery { period: Option<String> }

/// GET /api/2/me/listening
pub async fn listening(
    State(state): State<AppState>,
    Extension(auth_user): Extension<AuthUser>,
    Query(q): Query<ListeningQuery>,
) -> Result<Json<Summary>, StatusCode>
```

- `q.period`: `None` → `Period::Year`; `Some(s)` → `Period::parse(&s)`, unknown → `Err(StatusCode::BAD_REQUEST)`.
- `today = Utc::now().date_naive()`; `listening_data(auth_user.0.id, period.first_day(today))` through a local `with_repo!` macro, a copy of `routes/skips.rs:19-32` (each route file defines its own).
- A repo error → `tracing::warn!(error = %e, "listening stats failed")` and `Err(StatusCode::INTERNAL_SERVER_ERROR)`. The error text holds no URL.
- `Ok(Json(summarize(period, today, data)))`.

Route: `.route("/api/2/me/listening", get(routes::listening::listening))` in `api_router`, in the same block as `/api/2/me/skips` (main.rs:499), so it sits behind `require_auth_layer`.

### Web: `api.ts`

```ts
export type ListeningPeriod = '30d' | 'year' | 'all';
export type ListeningUnit = 'day' | 'month' | 'year';
export interface ListeningBucket { start: string; listened_seconds: number; ad_seconds: number }
export interface ListeningPodcast { id: string; title: string; listened_seconds: number; browser_seconds: number; ad_seconds: number }
export interface ListeningSummary {
  from: string | null; unit: ListeningUnit;
  buckets: ListeningBucket[];
  totals: { listened_seconds: number; browser_seconds: number; ad_seconds: number; intro_outro_seconds: number; skips: number; finished_episodes: number; finished_podcasts: number };
  skips_since: string | null;
  podcasts: ListeningPodcast[];
}
export async function getListening(period: ListeningPeriod): Promise<ListeningSummary> {
  return strictJson<ListeningSummary>(`/api/2/me/listening?period=${period}`);
}
```

`strictJson` throws `ApiError(status)` on network errors (status 0) and non-2xx (api.ts:507-525).

### Web: `listening.ts` (pure, no Svelte state)

Dates are `YYYY-MM-DD` strings read as UTC (`new Date(start + 'T00:00:00Z')`, `getUTC*`). Month names come from two fixed English arrays (brief §6 "Copy"): `MONTHS_SHORT` ("Jan"…"Dec") for labels and `formatDay`, `MONTHS_LONG` ("January"…"December") for month titles.

- `formatHours(secs)`: 0 → `"0 h"`; 1–59 → `"<1 m"`; under 3600 → `"25 m"` (floor of minutes); under 100 h → `"9 h 25 m"`, `"3 h 05 m"` (floor; minutes padded to 2); from 100 h → `"412 h"` (floor).
- `adsPerHour(adSecs, browserSecs)`: `browserSecs` 0 → `"—"`; `adSecs` 0 → `"none skipped"`; else `per = Math.round(adSecs * 3600 / browserSecs)`: 0 → `"<1 s"`, under 60 → `"12 s"`, else `"2 m 52 s"` (seconds padded to 2).
- `bucketLabel(start, unit, index, count)`:
  - `day`: the day of the month for index 0, every index divisible by 5 and the last (`count − 1`); `""` otherwise.
  - `month`: `"Jan"`…`"Dec"`, except index 0 and every January, which add the two-digit year: `"Jan ’26"`, `"Oct ’25"`.
  - `year`: `"2025"`.
- `phoneMonthLabels(starts)`: which month labels a phone shows. Up to 12 starts, all; past that, index 0 unless index 1 is a January (a first December gives way to it), every January, and any other label whose left neighbour is hidden and whose right neighbour is not a January. Labels can wrap (`"Jan"` over `"’26"`) under a narrow bar.
- `formatDay(day)`: `"2 Dec 2026"`, from the UTC date parts and the fixed month names, never the browser's zone (a bare `YYYY-MM-DD` read by `new Date` is UTC midnight, which `formatDate` would show as the previous day west of UTC).
- `bucketTitle(b, unit)`: `"{when}: {listened}"`, plus `", {ads} of ads skipped"` when `ad_seconds > 0`. `{when}` is `formatDay(start)` (day), `"January 2026"` (month) or `"2025"` (year). `{listened}` is `"{formatHours} listened"`, or `"nothing listened"` at 0. Example: `"2 Dec 2026: 1 h 05 m listened, 3 m of ads skipped"`.
- `barParts(b, max, heightPx)` returns `{ listenedPx, adPx }`: `listenedPx = Math.round(b.listened_seconds / max * heightPx)`, `adPx = Math.round(b.ad_seconds / max * heightPx)`; a part whose seconds are non-zero is at least 1 px; if the two then add up to more than `heightPx`, the larger part (the listened part on a tie) gives up the excess; `max` 0 → both 0. `max` is the largest `listened_seconds + ad_seconds` among the buckets (DESIGN.md "True Scale Rule"). The component passes `heightPx = 200`: the bar area alone, labels are a separate row.

### Web: `ListeningStats.svelte` (no props)

Rendered only when `auth.username` is set (the page redirects otherwise).

State: `period = $state<ListeningPeriod>('year')`, `summary = $state<ListeningSummary | null>(null)`, `loading = $state(true)`, `failed = $state(false)`, and a plain `let seq = 0` (not `$state`: incrementing a `$state` inside the effect would make the effect depend on itself and loop). Each mount starts on the current year; the period is not kept in the URL (ponytail's rev 1 cut), so Back from another page shows the year again.

```ts
function load(p: ListeningPeriod) {
  const mine = ++seq;
  loading = true;
  failed = false;
  getListening(p)
    .then((s) => { if (mine === seq) summary = s; })
    .catch((e) => {
      if (mine !== seq) return;
      if (isAuthError(e)) { sessionExpired(auth.username); return; }
      failed = true;
    })
    .finally(() => { if (mine === seq) loading = false; });
}
$effect(() => { if (!browser) return; load(period); });
```

A slow response for an earlier period never overwrites a later one. `isAuthError` (401 or 403, auth.svelte.ts:112) and `sessionExpired` (auth.svelte.ts:106) are what the player uses. "Try again" calls `load(period)`.

Markup, top to bottom, following the mock:
- Period group, right-aligned: `<div role="group" aria-label="Period" class="inline-flex rounded-[4px] border border-rule-strong overflow-hidden">` with three `<button type="button" aria-pressed>`: "30 days", the current year (`new Date().getUTCFullYear()`), "All time". Each button: `px-3 py-1.5 text-[0.8125rem]`; pressed `bg-primary text-primary-ink font-semibold`; not pressed `bg-panel text-ink-2 hover:text-ink`.
- `<dl class="grid grid-cols-2 lg:grid-cols-4 gap-4">` of four cards. Each card: `<dt class="text-sm text-ink-2">`, `<dd>` with the figure in `data text-[2rem] font-semibold text-brass`, and a `<dd class="text-[0.8125rem] text-ink-3">` sub-line.
  1. "Listened", a `catalog-card` (the 3 px red top rule); the others are `panel`. Figure `formatHours(listened)`; sub-line "audio hours, from every device that syncs plays".
  2. "Ads skipped": `formatHours(ad)`; sub-line "none skipped yet" when `skips_since` is null, else "in {formatHours(browser)} played in the browser", followed by " since {formatDay(skips_since)}" when `from` is null or `skips_since > from` (`YYYY-MM-DD` strings compare chronologically).
  3. "Intros and outros skipped": `formatHours(intro_outro)`; sub-line "{skips} cuts in all" (`skips.toLocaleString('en')`).
  4. "Episodes finished": the count; sub-line "across {plural(n, 'podcast')}" (format.ts:119 includes the number: "across 27 podcasts", "across 1 podcast").
- Chart `panel`: `<h2>` "By day" / "By month" / "By year" by `unit`. Legend: a 12 px `bg-primary` square "listened" and a 12 px hatched square "ads skipped in the browser". The bars: `<ol aria-label="Audio hours by {unit}" class="grid items-end h-[200px] gap-[2px] sm:gap-2 border-b border-rule-strong" style="grid-template-columns: repeat({buckets.length}, minmax(0, 1fr))">`. Each `<li class="flex flex-col justify-end h-full min-w-0">` has `title` and `aria-label` from `bucketTitle` and holds two `<div>`s, top to bottom: the ad part (`style="height: {adPx}px"`, class `hatch-ad`) and the listened part (`style="height: {listenedPx}px"`, class `bg-primary`). `.hatch-ad` is a local style with exactly the SeekBar hatch, `background: repeating-linear-gradient(135deg, var(--seg-ad) 0 3px, transparent 3px 6px)` (SeekBar.svelte:263; `--seg-ad` is app.css:49). Under the bars, an `aria-hidden` grid with the same columns shows `bucketLabel` in `data text-xs leading-tight text-ink-3 text-center`; with `unit` month, a label `phoneMonthLabels` leaves out gets `max-sm:invisible` (it keeps its column).
- Per-podcast table `panel` inside `overflow-x-auto`, a CSS grid with `min-w-[36rem]` and columns `minmax(0,1fr) 7.5rem 8.75rem 10rem`: Podcast, Listened, Ads skipped, Ads per hour heard. Header row `text-xs text-ink-3`. Rows: title `font-semibold`, plain text (no link), "Untitled podcast" when empty; figures right-aligned `data`; "Ads per hour heard" `text-brass`, or `text-ink-3` for "—" and "none skipped".
- Footnote, `text-sm text-ink-3`: "Listening time is estimated from the play positions your apps sync, in audio time; apps that don't report where playback started count nothing. Only this browser skips cuts, so skipped time and ads per hour come from it."

States (brief §5 "Stats"), below the period group, which always shows. In this order:
- `failed`: "Couldn't load your listening stats." with a "Try again" button (`btn btn-secondary btn-sm`). It replaces the cards even when an older summary exists, since that summary belongs to another period. A new load clears it.
- No summary yet: four `skeleton h-[7.5rem]` blocks in the cards grid and one `skeleton h-[16rem]` block, inside a wrapper with `aria-busy="true"`.
- No data in the period, i.e. `totals.listened_seconds === 0 && totals.skips === 0 && totals.finished_episodes === 0`: a `catalog-card` "Nothing to count in this period" / "Listening time comes from the play positions your apps sync, and skips from playing here in the browser." It wins over a chart of zero buckets (an `All` period whose only stretches count 0 s). An app that never reports where playback started leads here too; the copy says what is counted rather than promising a figure.
- Otherwise the cards, chart, table and footnote; while another period loads they stay at `opacity-60` with `aria-busy="true"`.
- Hours but no skips: the cards show the hours, and the Ads card reads "none skipped yet".

### Web: History page

- The view comes from the URL: `let view = $derived(route.url.searchParams.get('tab') === 'listening' ? 'listening' : 'plays')`, with `import { page as route } from '$app/state'` (the alias keeps clear of `loadPage(page: number)`, history/+page.svelte:25), as `login/+page.svelte:16` reads `expired`. The page keeps `browser` from `$app/env` (history/+page.svelte:6).
- Under the h1, a nav that copies the Discover section nav (`discover/+layout.svelte:41-50`): `<nav aria-label="History views" class="flex items-center gap-1 border-b border-rule">` with two links, "Plays" → `/history` and "Listening" → `/history?tab=listening`. The active one has `aria-current="page"`, `text-ink` and the red underline span (`absolute left-3 right-3 -bottom-px h-[3px] bg-red rounded-t-[2px]`); the other is `text-ink-2 hover:text-ink`. Being links, they push history entries, so Back returns to the previous view, and the shell bar's History link opens Plays.
- The subtitle `<p>` (history/+page.svelte:61) reads, for Plays, today's text ("Every play, download and delete your apps reported, newest first."), and for Listening, "How long you listened and what rpodder skipped for you."
- Effects: one `$effect` (browser guard) redirects to `/login` when `auth.username` is missing, whatever the view. The Plays load moves to its own `$effect`: `if (!browser || view !== 'plays' || playsLoaded || !auth.username) return; playsLoaded = true; loadPage(0);`. `loaded` (history/+page.svelte:13) becomes a plain `let playsLoaded = false`, not `$state`, so the effect does not re-run on its own write. Going Plays → Listening → Plays keeps the list and its page (its state lives in the page script); `loadPage` and its `scrollTo` run only on the first Plays view or a page change.
- Markup: `{#if view === 'plays'}` the current list markup, unchanged `{:else if auth.username}` `<ListeningStats />` `{/if}`. Leaving Listening unmounts the component; coming back fetches again.

### Copy changes from the approved mock

Each one corrects a statement the real data would make false; they were shown to the user with rev 2.
- Chart legend "skipped in the browser" → "ads skipped in the browser": the bars carry only ad time, because hatching is for ads only (brief §3).
- Table "none found" → "none skipped": 0 also means ad skipping is off or the podcast is not analysed.
- The Listened sub-line becomes "audio hours, from every device that syncs plays" (brief §4 D: hours are labelled "audio hours").

## UX flow

1. The user opens History: Plays, as today.
2. They click "Listening": the URL becomes `/history?tab=listening`, the component fetches `period=year` and shows the cards, the 12 monthly bars and the table.
3. "30 days": a new request, 30 daily bars. "All time": monthly bars since the first activity, or yearly bars when that is more than 24 months back.
4. Hovering a bar shows its title; screen readers read the same text from each list item. Touch gets no tooltip: the cards and the table carry the figures.
5. Reload keeps the view (from the URL); the period goes back to the current year. Back returns to Plays.

## Auth & ownership

The route joins the authenticated block of `api_router` (`require_auth_layer`: Basic Auth or session cookie; OAuth users arrive with a session). It takes no username and no id: both queries filter on `auth_user.0.id`, so a user can only read their own actions and counters. There is no admin view. In the browser, a signed-out visitor is sent to `/login` by the page, and a session that expires while the view is open goes through `sessionExpired`.

## gpodder compatibility

No gpodder endpoint changes. The route reads `episode_actions` as clients uploaded them, whatever lenient form they used (bare array or `{"actions":…}`, string or integer timestamps): the upload handler already stored them as rows. Play actions without `started` count 0 seconds (accepted limit).

## Data & migrations

None. The stretch query uses `idx_epactions_user_ts (user_id, timestamp)` (both databases, `001_initial`) for the user and the lower bound; `action = 'play'` is checked on the rows it reads. The brief's `(user_id, action, timestamp)` index would only skip download, delete and new actions, a minority of the rows; it can be added later if a profile shows the need. The skip query is a prefix scan of the `listening_skips` primary key.

## Privacy

The data are the user's own and stay with them. The response carries podcast titles and ids, no feed or episode URL. Nothing reaches the directory, toplist, search or suggestions. No URL is logged.

## Build variants & footprint

- Pure Rust and SQL; no `web-ui` code in the server part, so `--no-default-features` builds.
- Each request runs two indexed queries. A heavy listener (400 audio hours a year, stretches of about 20 minutes) has about 1 200 stretches a year; all time, a few thousand to tens of thousands of action rows are grouped into fewer stretches. The summary holds them in memory once (well under 1 MB on a Raspberry Pi). No background task, no cache. `podcasts` has one row per podcast the user played or skipped in the period, tens to a few hundred even for a heavy listener, so the table has no cap.
- Without the `audio-analysis` feature or with analysis off, there are no skip rows: the Ads card reads "none skipped yet" and the hours still work (brief §5).

## Failure modes

- Database error: `500`; the view shows the error state with Try again.
- Network error: `strictJson` throws `ApiError(0)`; error state. Expired session: `ApiError(401 or 403)` → `sessionExpired`.
- Signed out: the page redirects to `/login` before the component mounts.
- Unknown `period`: `400` (only a hand-written URL can send one; the UI sends the three values).
- A client clock in the future: its stretches and skips count on today (dates are clamped).
- A timestamp or day text SQLite cannot parse: that row is dropped.
- A deleted podcast: its episodes, actions and skip rows go with it (`ON DELETE CASCADE`), so it stops counting.
- A deleted device (`DELETE /api/2/devices/{user}/{device}.json`, routes/devices.rs:149): its actions keep counting, grouped under a NULL device (`ON DELETE SET NULL`, SQLite foreign keys on at rpodder-db/src/lib.rs:415).

## Accepted limits

- Days and months are UTC, like the skip counters; a stretch played at 00:30 in Italy on the 1st counts in the previous month.
- A stretch counts in the bucket of its first action from the lower bound on, even if it continues on later days. A client that keeps the same `started` across days merges those days into one stretch.
- A stretch that began before the period start counts its full `position − started` when one of its rows falls in the period. Its date is then its first row inside the period, so the same stretch can sit in a different bucket, or on the other side of the first skip day, depending on the period.
- Clients that never send `started` count 0. Clients that seek forward inside one stretch count up to the furthest position. A client that always sends `started` 0 counts each episode once, up to its furthest position. Listening again from the same `started` on the same device merges into one stretch and counts once.
- The web player starts a new stretch at every seek and skip (player.svelte.ts:760-770): skipped time is not counted, audio heard again after seeking back counts again, and undoing a skip starts a new stretch where the skip began.
- `browser_seconds` starts on the first skip-counter day, including browser time earlier that same day.
- The 2005 floor only stops clocks at zero: a device whose clock reset to a date between 2005 and today still stretches the all-time chart back to that year.
- Hours are audio time: at 1.5× speed an hour of audio counts one hour (the brief's "audio hours").
- A podcast's ads per hour divides by all its browser time, including time with skipping off or before its analysis; that lowers the figure.
- Deleting the `rpodder-web` device turns past browser stretches into ordinary ones, so `browser_seconds` drops and ads per hour rises; the player recreates the device on its next upload, so only past figures change.

## Verification criteria

Rust unit tests in `rpodder-core/src/listening.rs`, all with a fixed `today`:
- `stretch_seconds_needs_started_and_clamps`: `started` None → 0; `started` −5 → 0; `position < started` → 0; position 2000 with total 1800 and started 0 → 1800; no total and position 10⁹ → 43 200; total 10 (a placeholder) with position 900 → 900.
- `finished_is_within_30_seconds_of_a_known_total`: total 1800: position 1770 → finished, 1769 → not, None → not; total None → not; total 10 with position 10 → not; total 31 with position 1 → finished.
- `buckets_cover_the_period`, with `today` 2026-12-02 unless stated:
  - `Days30` → 30 `day` buckets from 2026-11-03 to 2026-12-02;
  - `Year` → 12 `month` buckets from 2026-01-01;
  - `All` with one stretch on 2026-09-15 → 4 `month` buckets from 2026-09-01; with one on 2024-05-01 → `year` buckets 2024, 2025, 2026; no rows → unit `month`, no buckets;
  - clamping: `today` 2026-06-15, `Year`, a 600 s stretch dated 2026-09-01 → the June bucket (index 5) holds 600; `All` with only a stretch dated 2027-01-10 (today 2026-12-02) → one `month` bucket, 2026-12-01.
- `browser_seconds_start_at_the_first_skip_day`, period `All`, today 2026-12-02: web stretches of 300 s on 2026-11-30 and of 200 s on 2026-12-02, an ad skip row on 2026-12-02 → `browser_seconds` 200 in the totals and in the podcast row, and `skips_since` 2026-12-02; the same without the skip row → 0 and `None`.
- `skip_rows_follow_the_period`, `Days30`, today 2026-12-02: an ad row of 40 s on 2026-10-01, an intro row of 20 s on 2026-12-01, an ad row of 30 s dated 2026-12-05 → `ad_seconds` 30 (in the last bucket), `intro_outro_seconds` 20 (no bucket `ad_seconds` from it), `skips` 2, `skips_since` 2026-10-01, and the podcast row's `ad_seconds` 30.
- `finished_counts_distinct_episodes_and_podcasts`: total 1800, finished stretches: two of episode E1 (podcast P1, devices phone and tablet), one of E2 (P1), one of E3 (P2) → `finished_episodes` 3, `finished_podcasts` 2.
- `podcasts_sort_by_listened_and_keep_skip_only_rows`, period `All`: podcast A ("Alpha") with a 600 s stretch, B ("beta") with 1200 s, C ("Gamma") with only an ad skip row of 90 s, D ("delta") with 600 s → order B, A, D, C (A and D tie at 600 and sort by title, case-insensitive); C has `listened_seconds` 0 and `ad_seconds` 90.

Repo test `listening_data_reads_stretches_and_skips` in `crates/rpodder-db/tests/analysis_repo.rs`, through its `both!` harness. It runs on SQLite always, and on PostgreSQL when `RPODDER_TEST_PG_URL` is set; the pre-commit gate sets it to a throwaway `postgres` container, as for phase A.
- Setup with the file's helpers: `user(r, false)`, `podcast(r, 1)`, `episode(r, p.id, None)`.
  - Devices `phone` and `rpodder-web` through `DeviceRepo::upsert`.
  - Actions through `EpisodeActionRepo::create`, `total` 1800, with `base` = 2026-06-10T12:00:00Z:
    - phone (started 0, position 60, base), (0, 300, base + 1 min), (0, 50, 2026-01-05T08:00:00Z);
    - rpodder-web (300, 600, base + 2 min);
    - phone (started None, position 100, base + 3 min);
    - a phone `download` action at base + 4 min (not a play);
    - a phone play (0, 900) dated 1970-01-01T00:00:10Z;
    - boundary plays on the phone: (started 10, position 70) at 2026-06-01T00:00:00Z, (20, 80) at 2026-05-31T23:59:59Z, (30, 90) at 2026-06-01T00:00:00.500Z.
  - Skips: `add_skips(u, p.id, 2026-06-10, &[(Ad, 15)])`.
- The test finds each stretch by (`web`, `started`), never by its index: neither query has an `ORDER BY`.
- `listening_data(u, Some(2026-06-01))` → five stretches: the boundary plays at `started` 10 and 30 are in, the one at 20 is out, plus these three:
  - phone/0 with position 300, total 1800, `first_at` base, `web` false;
  - rpodder-web/300 with `web` true;
  - phone/None.

  The skips hold one row: kind `Ad`, 15 s, 1 skip, the podcast's title.
- `listening_data(u, None)` → six stretches (the boundary play at 20 is back; the 1970 play is below the floor). Phone/0 now has `first_at` 2026-01-05T08:00:00Z.
- Delete the phone device row with the `Raw` helper's `exec` and a quoted UUID literal, as the file's `podcast` helper does (line 343); that SQL is valid on both backends. Still six stretches with the same positions: the phone rows now have a NULL device, and started 0 and None stay apart.
- A second user gets no stretches and no skips.

Server tests in `crates/rpodder-server/src/tests/listening.rs` (real `api_router` through `TestApp`, in-memory SQLite):
- Setup: `TestApp::new()`, `create_user("alice")`. Play actions go through `app.post_json(&alice.cookie, "/api/2/episodes/alice.json", json!([...]))`. Each action has `podcast` `http://example.com/listening.xml`, `episode` `http://media.example/listening-1.mp3`, `device`, `action: "play"`, `started`, `position`, `total: 1800` and an integer `timestamp`. The upload creates the podcast, the episode and the device (routes/episodes.rs:183-208) and stores the timestamp as sent, future ones included (episodes.rs:243-246).
- Timestamps are `t = Utc::now().timestamp()` read when the actions are built, then `t + 1`, `t + 2`, …, distinct per action. Unless a test is about periods, the GET uses `?period=all`, so no assertion depends on the day the test runs.
- Skip reports go through `app.post_json(&alice.cookie, "/api/2/me/skips", json!({"podcast": FEED, "episode": EPISODE, "skipped": [...]}))` and expect `204`. The episode exists by then because an upload created it.
- `groups_play_actions_by_stretch`:
  - device `phone`: (started 0, position 60, t), (0, 120, t + 1), (0, 300, t + 2);
  - device `rpodder-web`: (300, 600, t + 3);
  - expected: `listened_seconds` 600, `podcasts[0].listened_seconds` 600, `browser_seconds` 0, `skips_since` null, `finished_episodes` 0.
- `counts_skips_since_the_first_day`:
  - steps: upload the phone actions above; post the skips `[{"kind":"ad","seconds":90},{"kind":"intro","seconds":20}]`; then read `t` again and upload the `rpodder-web` action (300, 600, t), so its day is never before the skip day;
  - expected: `ad_seconds` 90, `intro_outro_seconds` 20, `skips` 2, `skips_since` not null, `browser_seconds` 300, `podcasts[0].ad_seconds` 90, `podcasts[0].browser_seconds` 300.
- `filters_by_period`: one phone action (0, 1000, now − 730 days) → `listened_seconds` 1000 for `all`, 0 for `year` and `30d`; with no `period` the response matches `year` (`unit` `month`, `from` 1 January of this year).
- `rejects_an_unknown_period`: `?period=week` and `?period=` → `400`.
- `needs_auth`: `app.get("", "/api/2/me/listening")` → `401`.
- `is_per_user`: after alice's uploads, `create_user("bob")` → bob gets `listened_seconds` 0 and `podcasts` `[]`.

Docker E2E, `tests/docker/tests/17_listening.sh`, on SQLite and PostgreSQL:
- Setup as `15_skips.sh` (lines 1-40): subscribe the mock static feed with device `e2e-listening`, refresh it, wait for its two episodes, cookie login. Use the second episode (`[1]`); `15_skips.sh` uses the first. No other script uploads actions from `e2e-listening` or `rpodder-web` (checked with grep), and the `started` values below are this script's own.
- Other scripts write actions and skips for the same user, so the script reads `period=all` before and asserts differences after. Like the other scripts it assumes the fresh instance `run-integration.sh` starts (`down -v` first); a second run against the same instance finds the stretches already there.
- Steps:
  1. Post a skip report of 90 s of `ad` for the episode (expect `204`).
  2. Read `T=$(date +%s)` after the report. Upload, with `total` 1800:
     - device `e2e-listening`: (started 0, position 100, T), (0, 400, T + 1), and (500, 1500, T − 400 days);
     - device `rpodder-web`: (1000, 1300, T + 2).
- Expected for `period=all`: `listened_seconds` +1700 (the stretches at `started` 0, 500 and 1000 count 400, 1000 and 300), `browser_seconds` +300, `ad_seconds` +90, `skips_since` not null.
- The `browser_seconds` figure holds on any day: `T` is read after this script's skip report, so the web action's day is on or after that report's day, which is on or after the first skip day, whatever earlier scripts did. It is the one end-to-end check of the route and the upload path on PostgreSQL.
- This checks the PostgreSQL SQL: the timestamptz bound, the `i32` columns, the `web` flag and the `DATE` day. `30d`, `year`, `400` and `401` are covered by the server tests; the NULL device and the PostgreSQL bound and types by the repo test.

Web unit tests, `web/src/lib/listening.test.ts` (`node --test`, as the other `src/lib/*.test.ts`):
- `formatDay`: "2026-12-02" → "2 Dec 2026"; "2026-03-01" → "1 Mar 2026".
- `formatHours`: 0 → "0 h"; 30 → "<1 m"; 1500 → "25 m"; 11 100 → "3 h 05 m"; 33 900 → "9 h 25 m"; 1 483 200 → "412 h".
- `adsPerHour`:
  - (100, 0) → "—";
  - (0, 3600) → "none skipped";
  - (11 100, 345 600) → "1 m 56 s";
  - (120, 36 000) → "12 s";
  - (1, 36 000) → "<1 s".
- `bucketLabel`:
  - day ("2026-11-03", index 0 of 30) → "3"; ("2026-11-04", 1 of 30) → ""; ("2026-11-08", 5 of 30) → "8"; ("2026-12-02", 29 of 30) → "2";
  - month ("2026-01-01", 0 of 12) → "Jan ’26"; ("2026-02-01", 1 of 12) → "Feb"; ("2025-10-01", 0 of 15) → "Oct ’25"; ("2026-01-01", 3 of 15) → "Jan ’26";
  - year ("2025-01-01", 1 of 3) → "2025".
- `phoneMonthLabels`, shown as x and hidden as .: 12 months from Jan 2026 → all; 14 from Nov 2025 → `x.x.x.x.x.x.x.`; 14 from Dec 2024 → `.x.x.x.x.x.x.x`; 15 from Feb 2025 → `x.x.x.x.x..x.x.`.
- `bucketTitle`:
  - ({start "2026-12-02", listened 3900, ad 180}, day) → "2 Dec 2026: 1 h 05 m listened, 3 m of ads skipped";
  - ({start "2026-01-01", listened 0, ad 0}, month) → "January 2026: nothing listened";
  - ({start "2025-01-01", listened 7200, ad 0}, year) → "2025: 2 h 00 m listened".
- `barParts` with `heightPx` 200:
  - ({listened 3600, ad 0}, max 7200) → {listenedPx 100, adPx 0};
  - ({listened 5000, ad 2200}, max 7200) → {139, 61};
  - ({listened 1, ad 1}, max 7200) → {1, 1};
  - ({listened 7199, ad 1}, max 7200) → {199, 1} (the cap);
  - any bucket with max 0 → {0, 0}.

Browser walkthrough (rebuilt image on its own port, no extra infrastructure), with play actions uploaded over several months and one episode played in the browser to create skips:
- Plays → Listening and back, the URL, reload and Back; the three periods; bar titles.
- Empty state with a fresh user; the error state with the backend stopped.
- Phone width (390 px): cards 2×2, the table scrolls in its box.
- Light and dark themes.

## Docs text

- `docs/API_REFERENCE.md`, after the `/api/2/me/skips` row:
  `| GET | `/api/2/me/listening?period=30d\|year\|all` | Your listening stats: audio hours from your synced play actions, ad and intro/outro time skipped in the browser, buckets by day, month or year, and one row per podcast (authenticated; `period` defaults to `year`, others → `400`) |`
- `docs/src/api/episodes.md`, a "### Listening stats" section after "Counting skips". It gives the request, the response example from Interfaces and these rules:
  - a stretch is the play actions of one episode, device and `started`, worth `min(position, total) − started` seconds (0 without `started`, at most 12 h; a total of 30 s or less counts as unknown);
  - an episode is finished within 30 s of its known total;
  - days are UTC;
  - `skips_since` is the first day skips were counted;
  - `browser_seconds` counts browser time from that day, which is what "ads per hour heard" divides by.
- `docs/src/user-guide/web-ui.md`:
  - the bullet at line 13 becomes "**History**: every play, download and delete your apps reported, and how long you listened";
  - the "History" section (line 199) gains a paragraph: "The Listening view adds up the audio hours your apps synced, by day for 30 days, by month for this year, or for all time. It also shows how much ad, intro and outro time the browser player skipped for you, and a table per podcast. Only the browser skips cuts, so ads per hour heard compares skipped ads with the time you played in the browser."

## Out-of-scope follow-ups

- The brief's `(user_id, action, timestamp)` index, if a profile asks for it.
- Choosing a past year; local-time buckets.
- A link from each table row to its podcast page (needs the user's own feed URL; phase B may add it).
- Phase B (podcast page) and phase C (Up next).
