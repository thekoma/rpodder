# Design: analysis on request and fingerprints of old episodes (PRD phase 1a + 1b)

Status: rev 4, accepted 2026-12-01. The design check hit the 3-revision cap with readiness "implementation ready". The user chose "Override and proceed"; the critic's last 7 points are resolved in "Round 4 resolutions" at the end. Implements [PRD](../prds/analysis-on-request-up-next-2026-12-01.md) phase 1a (FR-1 to FR-8, FR-23 to FR-27 as they apply) and phase 1b (FR-9, FR-10). Decisions G1–G4, G12, G13, G15, G17, G18, R9–R11 apply. This design amends three PRD points; see "Deviations from the PRD".

## Why

Users cannot ask for an old episode to be analysed before playing it, and nothing on the podcast page says which episodes are analysed (PRD "Problem statement"). An old episode played today is compared with the newest 20 episodes of its podcast and stored nowhere (`crates/rpodder-server/src/analysis/worker.rs:435`), so a show whose jingles changed over the years gets no markers on its back catalogue.

## Deviations from the PRD

1. **R3 / FR-10, the comparison set.** The PRD says "newest 20 plus 10 nearest by date". This design uses the `keep` retained fingerprints nearest by release date, for matching and for derivation. `keep` is `RPODDER_ANALYSIS_EPISODES_PER_PODCAST`, default 20.
   - The jingle rule divides recurrences by the podcast's fingerprint count: `share = within / (podcast_episode_count − 1)`, with `jingle_share = 0.6` (`crates/rpodder-audio/src/segments.rs:189`, `matching.rs:126`). `podcast_episode_count` is `analysed_count`, which is `COUNT(*)` of the podcast's fingerprints (`crates/rpodder-db/src/sqlite_analysis.rs:1066`).
   - With 200 fingerprints, an intro used by fewer than 120 of them would stop being a jingle, new episodes included. The denominator must be the episode's peers.
   - Today every podcast has at most `keep` fingerprints, so its peers are all the others, and results do not change.
2. **R9, deferral.** Deferral is not a `not_before` date.
   - As with the instance cap (`worker.rs:256`), a deferred job stays `queued`, and the worker does not claim it until the UTC day changes.
   - Only jobs charged to a user who is over their cap are held this way.
3. **FR-25, metrics.** Phase 1 has no "ready at play" source to measure, so that counter moves to phase 2/3.

FR-5 polling re-fetches `episodes.json` instead of adding an endpoint.

## Scope

**In**
- An episode disclosure menu on the podcast page with "Analyse" and "Analyse this and the next 5". A row mark per episode, and toasts.
- `POST /api/2/me/analysis/requests`, plus an `analysis` object per episode in `episodes.json`.
- Per-user daily cap `RPODDER_ANALYSIS_USER_DAILY_MB`, counted in memory and applied when a job is claimed.
- Job `origin` and `requested_by`; priorities on five levels with "soon" at 2. Soon skips the start delay.
- Fingerprints beyond the newest `keep`: up to 200 per podcast, removed when unused for 20 days, with peer-based matching and derivation and a bounded recompute. The transient path is removed.
- Metric labels and one new counter, the mock feed for E2E, and docs.

**Out**
- Strategy, download hints, Up next (PRD phases 2 and 3).
- The ready-at-play metric.
- A per-host download limit. OQ3 is answered from the code: 429 is retried after 10, 30 and 90 min (`worker.rs:928`, `retry`); 403 fails without retry; the default is 1 worker. Documented, not built.
- Retrying a failed job by request. Failed is terminal, as today; only the admin requeue resets it.
- Moving the charge of a waiting job to a later requester. A per-second request throttle (the 20-job queue bound and the byte cap are enough).
- The menu in the history view and the player.

## Surfaces touched

- **Migrations** (`migrations/{postgresql,sqlite}/`, each an `.up`/`.down` pair):
  - `009_analysis_jobs_origin`, `010_analysis_jobs_requested_by` and `011_fingerprints_last_used` add one column each;
  - `012_analysis_requests_backfill` is an idempotent data fill;
  - all four pairs are added to `MIGRATIONS` (`crates/rpodder-db/src/lib.rs:277`).
- **Core:** `crates/rpodder-core/src/types.rs` (priorities :441–444, `JobOrigin`, `AnalysisJob` :447) and `crates/rpodder-core/src/repo.rs` (`AnalysisRepo`, `SegmentRepo::episodes_with_segments` :622).
- **DB:**
  - `crates/rpodder-db/src/{sqlite,postgres}_analysis.rs`, the job row mapping, and the `SegmentRepo` impls;
  - `list_for_podcast` tie-breakers in `crates/rpodder-db/src/sqlite.rs:1089` and `postgres.rs:996`;
  - `crates/rpodder-db/tests/analysis_repo.rs`, and the migration tests in `crates/rpodder-db/src/lib.rs`.
- **Server config:** `crates/rpodder-server/src/config.rs` and `analysis/mod.rs` (`AnalysisSettings`, constants).
- **Server analysis:**
  - new `analysis/budget.rs`;
  - `analysis/worker.rs`: `max_priority`, `run_once`, `account`, `finish`, `analyse`, `load_candidates`, `affected_after_prune`, `recompute`, `evidence_for`; `derive_transient` goes;
  - `analysis/scheduler.rs`: origins, plus cleanup in `full_pass`;
  - `analysis/copies.rs:142` (the `account` call) and `analysis/metrics.rs`.
- **Server routes:**
  - new `routes/analysis_requests.rs`;
  - `routes/segments.rs`: `find_episode`, `episode_is_analysable` and `start_backfill` become `pub(crate)`, and the origin goes on `enqueue`;
  - `routes/directory.rs`: the `analysis` field, using `segment_counts`;
  - the route in `main.rs:453`.
- **Tests:**
  - new `crates/rpodder-server/src/tests/analysis/requests.rs`, declared as a mod in `src/tests/analysis.rs`. `TestApp` drives the real `api_router` (`src/tests/mod.rs:1`), so no router copy changes;
  - new cases in `src/tests/analysis/worker.rs`;
  - updated `enqueue` callers in `crates/rpodder-db/tests/analysis_repo.rs`, `src/tests/analysis.rs:741`, `src/tests/analysis/copies.rs:338`, `src/tests/analysis/worker.rs:183`, `scheduler.rs:92, :118, :155` and `segments.rs:466`;
  - new `tests/docker/tests/13_analysis_requests.sh`, the `/feed/jingle-req` feed in `tests/docker/mock-rss.py`, the `RPODDER_ANALYSIS_USER_DAILY_MB` export in `tests/docker/run-integration.sh`, and its env line in `docker-compose.yml`;
  - the metric assertions at `analysis/metrics.rs:230` and `src/tests/analysis/worker.rs:272–274`.
- **Server auth:** `middleware/auth.rs` gains `session_user`, the cookie-only step of `authenticate`.
- **Copies:** `analysis/copies.rs:94` touches the analysed fingerprint it finds.
- **Web:**
  - `web/src/lib/api.ts`;
  - new `web/src/lib/analysisState.ts` and `analysisState.test.ts`;
  - new `web/src/lib/components/EpisodeMenu.svelte` and `AnalysisMark.svelte`;
  - `web/src/routes/discover/podcast/+page.svelte`.
- **Docs:** listed with their content under "Docs".

## Interfaces

### Core

```rust
// types.rs, replacing :441–444
pub const PRIORITY_PLAYING: i16 = 1;
pub const PRIORITY_SOON: i16 = 2;      // explicit "Analyse" (later: Up next head)
pub const PRIORITY_NEW: i16 = 3;
pub const PRIORITY_BACKFILL: i16 = 4;  // also "the next 5"
pub const PRIORITY_LOW: i16 = 5;
/// sort_rank of requested jobs: above any subscriber count, so a request runs before
/// automatic backfill at the same priority; minus the index keeps "the next 5" in order.
pub const REQUEST_RANK: i64 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobOrigin { Playing, Request, New, Backfill, Requeue }
impl JobOrigin {
    pub const ALL: [JobOrigin; 5] = [Self::Playing, Self::Request, Self::New, Self::Backfill, Self::Requeue];
    pub fn as_str(self) -> &'static str;          // "playing" | "request" | "new" | "backfill" | "requeue"
    pub fn parse(s: &str) -> Option<JobOrigin>;
    pub fn charged(self) -> bool;                 // Request only
}

pub struct AnalysisJob {
    // existing fields, plus:
    pub origin: JobOrigin,            // row mapping: JobOrigin::parse(..).unwrap_or(Requeue), tracing::warn! on unknown or NULL
    pub requested_by: Option<Uuid>,   // never serialised to any client
}
```

`AnalysisRepo`. Each method is implemented in `sqlite_analysis.rs` and in `postgres_analysis.rs`.

| Method | Contract |
|---|---|
| `enqueue(episode_id, podcast_id, priority, sort_rank, origin: JobOrigin, requested_by: Option<Uuid>, now) -> bool` | Two new arguments. Still inserts only when the episode has no job. |
| `claim_next(now, lease_until, max_priority, excluded_users: &[Uuid])` | Adds `AND (priority = ? OR requested_by IS NULL OR requested_by NOT IN (…))`, binding `PRIORITY_PLAYING`, so a job promoted to playing is never held. SQLite: `NOT IN (SELECT value FROM json_each(?))` with a JSON array of `uuid_str` strings, bound after the existing parameters. PG: the claim statement keeps `$1` now, `$2` lease_until, `$3` max_priority (`postgres_analysis.rs:189–202`), adds `$4` = `PRIORITY_PLAYING` and `$5::uuid[]` = the excluded users, as `AND (priority = $4 OR requested_by IS NULL OR requested_by <> ALL($5::uuid[]))` (an empty array matches every row). |
| `finish_job` | When `outcome.status` is Done, Failed or Unsupported, the same `UPDATE` sets `requested_by = NULL`. A Queued outcome (retry) keeps it. |
| `requeue_outdated`, `requeue` | Also set `origin = 'requeue'`, `requested_by = NULL`. They keep binding `PRIORITY_LOW` and `PRIORITY_BACKFILL` (`sqlite_analysis.rs:396, 917`), whose values become 5 and 4. |
| `jobs_for_episodes(ids: &[Uuid]) -> Vec<AnalysisJob>` | New, one query. |
| `episodes_after(podcast_id, episode_id, limit) -> Vec<EpisodeCandidate>` | New. Returns the episodes newer than the given one in the newest order, nearest first. In SQL: rows whose `(julianday(released), julianday(created_at), id)` tuple (PG: `(released, created_at, id)`) is greater than the given episode's tuple, `released IS NOT NULL`, filtered with `FROM_FEED_SQL` as `episode_candidates` is, ordered by that tuple `ASC`, `LIMIT limit`, with the primary URL subquery `episode_candidates` uses. Empty when the given episode's `released` is NULL. Episodes that already have a job are returned; the handler skips them and does not look further (they count toward the 5). |
| `peer_fingerprints(podcast_id, episode_id, limit) -> Vec<FingerprintMeta>` | New. Retained fingerprints of the podcast, except the given episode's, joined to `episodes e`, with `t` = the given episode's row. Order: `(e.released IS NULL)`, then `CASE WHEN t.released IS NULL THEN 0 ELSE` absolute distance `END`, then the backend's `newest_order!()`. Distance in SQLite is `ABS(julianday(e.released) − julianday(t.released))`; in PG it is `abs(extract(epoch from e.released − t.released))`. Then `LIMIT limit`. With an undated target this is today's newest-first order. |
| `touch_fingerprints(ids: &[i64], now)` | New. Sets `last_used_at`. |
| `store_fingerprint` | Also sets `last_used_at = now`. |
| `prune_fingerprints(podcast_id: Option<Uuid>, keep, max, unused_before: DateTime<Utc>) -> (deleted, partners)` | Changed; it also replaces the PRD's separate `prune_unused`. Within each podcast (one, or all when `None`), rank by `newest_order!()` (`rn`, `PARTITION BY f.podcast_id`). Among `rn > keep`, rank again by `last_used_at DESC NULLS LAST, id DESC` (`lru`). Doomed rows are `rn > keep AND (lru > max(max − keep, 0) OR last_used_at < unused_before)`. Partners are computed as today (`sqlite_analysis.rs:801`): matched fingerprints of any podcast, minus the doomed. Then delete, in one transaction. Fewer than `keep` rows delete nothing. |
| `newer_retained_count` | Removed; its only caller goes. |

`SegmentRepo::episodes_with_segments(ids) -> HashSet<Uuid>` becomes `segment_counts(ids) -> HashMap<Uuid, i64>`; episodes without segments are absent. Its only caller is `directory.rs:444`.

`EpisodeRepo::list_for_podcast` gets the same order as `episodes_after`, reversed, so "the next 5" are the rows above:
- SQLite (`sqlite.rs:1089`): `ORDER BY (released IS NULL), julianday(released) DESC, julianday(created_at) DESC, id DESC`, which is the `newest_order!()` key. The table holds mixed timestamp formats (`sqlite_analysis.rs:24`), so it must not compare text.
- PG (`postgres.rs:996`): `ORDER BY released DESC NULLS LAST, created_at DESC, id DESC`.

`AnalysisRepo::queued_requests_for(user_id) -> i64` is new: the count of `queued` jobs with `requested_by = user_id`. SQLite compares `uuid_str(user_id)`, the hyphenated lowercase form the column stores; the JSON array for `claim_next` uses the same form.

### Server

- **Config:** `config.rs` gains `analysis_user_daily_mb: u64`, with serde default 512 and env `RPODDER_ANALYSIS_USER_DAILY_MB`.
- **`AnalysisSettings`** gains `user_cap_bytes: Option<i64>` (MiB × 1024², `None` when 0), next to the existing `daily_cap_bytes: Option<i64>`.
- **Constants** in `analysis/mod.rs`:
  - `MAX_FINGERPRINTS_PER_PODCAST: i64 = 200`;
  - `FINGERPRINT_UNUSED_DAYS: i64 = 20`;
  - `REQUEST_QUEUE_MAX: i64 = 20`, the most queued requested jobs one user may have.
- **"Used"** for a fingerprint means loaded as a match candidate, or loaded by a copy request (`copies.rs:94`, which also calls `touch_fingerprints` on the analysed fingerprint it finds). Plays do not count. G13 keeps fingerprints for re-use in matching, and DAI copies need the analysed fingerprint. A fingerprint just stored has `last_used_at = now`, so it always survives the prune that follows.
- **`keep`** keeps its env var. Its meaning becomes: the newest fingerprints always kept, and the peers of each comparison.

`analysis/budget.rs` is new. It is not feature-gated and follows the style of `limiter.rs`:

```rust
static USED: LazyLock<Mutex<HashMap<Uuid, (NaiveDate, i64)>>>;
/// Add bytes to the user's count for `day`; an entry for any other day is replaced.
pub fn add(user: Uuid, day: NaiveDate, bytes: i64);
/// Bytes counted for the user on `day`; 0 when the entry is for another day or absent.
pub fn used(user: Uuid, day: NaiveDate) -> i64;
/// Users whose count for `day` is >= cap (bytes). Drops entries of other days.
pub fn over_cap(day: NaiveDate, cap: i64) -> Vec<Uuid>;
#[cfg(test)] pub fn reset_for_tests();
```

Worker (`analysis/worker.rs`, feature `audio-analysis`):

- **`claim_ceiling(before_start: bool, capped: bool) -> i16`** is a new pure function: `PRIORITY_PLAYING` when capped, else `PRIORITY_SOON` before the start delay, else `PRIORITY_LOW`. `max_priority` computes the two flags as today and calls it.
- **`run_once`:**
  - passes `excluded = user_cap_bytes.map(|c| budget::over_cap(today, c)).unwrap_or_default()` to `claim_next`;
  - `today` is `now.date_naive()`, the same as the instance cap.
- **`account(&self, d, origin: Option<JobOrigin>, requested_by: Option<Uuid>, clock)`:**
  - the bytes metric is labelled `origin.map_or("copy", as_str)`;
  - `budget::add(user, today, d.bytes)` is called when `origin` is charged and `requested_by` is `Some`;
  - `process` passes `Some(job.origin)` and `job.requested_by`, and `copies.rs:142` passes `None, None`.
- **`finish`:** when an outcome is applied, it calls `metrics::record_result(status, job.origin)`.
- **Held jobs:** a job held by the user cap is claimed by the first claim after 00:00 UTC (the worker's `IDLE_POLL` or the next wake). No extra timer.
- **`analyse`:**
  - The `newer >= keep` branch and `derive_transient` are deleted, so every analysed episode is stored.
  - `load_candidates` uses `peer_fingerprints(podcast, episode, keep)` instead of `fingerprints_for_podcast`.
  - The cross-podcast part is unchanged.
  - `touch_fingerprints` runs on the ids of all loaded candidates, still under `MATCH_LOCK`.
- **`affected_after_prune`:**
  - calls `prune_fingerprints(Some(podcast), keep, MAX_FINGERPRINTS_PER_PODCAST, now − 20 days)`;
  - the affected set is the new fingerprint, plus its same-podcast candidates, plus the cross partners (unless private, as today), plus the partners of deleted fingerprints, minus the deleted ones. It no longer includes every retained fingerprint.
- **`recompute`:**
  - For each fingerprint, `peer_fingerprints(podcast, episode, keep)` gives its peers.
  - `podcast_episode_count` is `peers.len() + 1`. The minimum of 3 episodes inside `derive_segments` still applies.
  - Evidence comes from a new pure helper, `fn peer_evidence(meta: &FingerprintMeta, views: &[MatchView], peers: &HashSet<Uuid>) -> Vec<Evidence>`:
    - `views` is `AnalysisRepo::matches_for(fp_id)`, as `recompute` loads it now (`worker.rs:719`);
    - `peers` are the peers' episode ids;
    - `Evidence` is the existing worker type;
    - it is `evidence_for(meta, views)` (`worker.rs:821`) restricted to views where `v.other_podcast != meta.podcast_id || peers.contains(&v.other_episode)`.
  - The per-podcast `analysed_count` lookup inside `recompute` goes. The API's "learning" status still uses `analysed_count`, which cleanup cannot push below `keep` (≥ 3).

Scheduler (`analysis/scheduler.rs`):
- `enqueue_all` gains an `origin: JobOrigin` argument and passes `None` as `requested_by`. Its three callers, all reached from `ensure_jobs_for_podcast` (including through `start_backfill`), pass:
  - `backfill` (:92): `Backfill`;
  - `queue_new` (:118): `New`;
  - `top_up` (:155): `Backfill`.
- `full_pass` ends with `cleanup_fingerprints` (feature `audio-analysis`). It takes `MATCH_LOCK` and calls `prune_fingerprints(None, keep, MAX, now − 20 days)`.
- Cleanup does not recompute partners. Their segments stay as last derived until a neighbour is analysed.

Segments route (`routes/segments.rs`):
- `pub(crate) async fn find_episode(state, user_id, podcast: &str, episode: &str)`: it normalises both for the lookups, and passes the raw `podcast` to `feed_is_private`, as now.
- `me_segments` calls it with `&params.podcast, &params.episode`.
- `episode_is_analysable` and `start_backfill` become `pub(crate)`.
- `status_without_job` enqueues with `JobOrigin::Playing` and `None`. The priority is `PRIORITY_PLAYING`, or `PRIORITY_LOW` (now 5) when the hourly limiter refuses, as today (`segments.rs:462–465`).

New route `routes/analysis_requests.rs`. It is wired in `main.rs` right after `/api/2/me/segments`, inside the `require_auth_layer` router.

```
POST /api/2/me/analysis/requests
{"podcast": "<feed url>", "episode": "<episode url>", "following": 5}     // following optional, default 0

200 {"result": "queued" | "already" | "unsupported",
     "queued": <jobs inserted>,
     "deferred": null | {"reason": "user_cap" | "instance_cap", "resumes_at": "<RFC 3339, next 00:00 UTC>"}}
400 body is not a JSON object with string "podcast" and "episode", or "following" is not an integer in 0..=5
401 not authenticated (layer)
403 public feed the user is not subscribed to
404 analysis off, unknown podcast or episode, private feed the user is not subscribed to
429 the user already has REQUEST_QUEUE_MAX (20) queued requested jobs; nothing is queued
```

The handler takes `body: Bytes` and parses it with `serde_json::from_slice` into `struct RequestBody { podcast: String, episode: String, #[serde(default)] following: u8 }`. Any parse error, or `following > 5`, gives 400 with an empty body, as `segment_reports.rs:48` does. `following` accepts JSON integers only: `5.0`, `"5"` and `-1` fail `u8` deserialisation. This follows `segment_reports.rs:48`, and the `Content-Type` header is ignored there too. Cross-site requests cannot ride the session cookie, because it is `SameSite=Lax` (`routes/auth.rs:60`).

The handler builds `let s = AnalysisSettings::from(&*state.config)`, as `start_backfill` does (`segments.rs:433`), and takes `today = Utc::now().date_naive()`. The views helper gets `s` and `today` as arguments.

Steps:
1. If `analysis::enabled` is false, return 404.
2. Call `find_episode`.
3. If `SubscriptionRepo::is_subscribed(user, podcast)` is false, return 403. A private feed has already given 404 in step 2.
4. If `queued_requests_for(user) >= REQUEST_QUEUE_MAX`, return 429. This bounds the rows and the "soon" jobs one account can put ahead of new episodes.
   - The bound is soft: check then act, without a transaction. A request that would cross it is still accepted whole (up to 5 more), and concurrent requests can add more.
5. Call `start_backfill(podcast)`.
6. Analysable means `analysis::episode_analysable(podcast, episode, primary)`. This is a new shared helper, `from_feed(podcast, episode) && is_analysable(episode.mimetype.as_deref(), primary)`.
   - `primary` is the episode's primary URL from `EpisodeRepo::primary_urls(&[episode.id])`, with no fallback.
   - `analysis_views` uses the same helper. `me_segments` keeps its `episode_is_analysable`, which falls back to the URL the player sent.
   - A clicked episode with no job that is analysable is enqueued at `PRIORITY_SOON`, `REQUEST_RANK`, `Request`, `Some(user)`.
   - A clicked episode that already has a job, in any state, is left alone. It is **not promoted**: a queued job will run anyway, and playing it promotes it to priority 1. Without promotion, a user cannot move other people's or automatic jobs to "soon" without paying for them.
7. For `(i, c)` in `episodes_after(podcast, episode, following)`: if `c` has no job, `c.url` is `Some`, and `is_analysable(c.mimetype.as_deref(), c.url.as_deref())` holds, enqueue it at `PRIORITY_BACKFILL`, `REQUEST_RANK − 1 − i`, `Request`, `Some(user)`. A candidate without a URL is skipped. `episodes_after` already applies the from-feed rule.
8. `queued` is the count of inserts. If it is above 0, call `analysis::notify_work()`.
9. `result`:
   - `queued` when `queued > 0`;
   - else `unsupported` when the clicked episode has no job and is not analysable;
   - else `already`.
10. `deferred` is set only when `result` is `queued`. Instance first, which is the precedence everywhere, matching the worker (the instance cap stops claims before the user exclusion):
   - `instance_cap` when `s.daily_cap_bytes` is `Some(c)` and `usage_for(today) >= c`; both are bytes;
   - else `user_cap` when `s.user_cap_bytes` is `Some(c)` and `budget::used(user, today) >= c`;
   - else null.

   Under the cap at request time but close to it, the batch starts and stalls once the cap is crossed, and the remaining rows then show `waiting`. Accepted.
11. `rpodder_analysis_requests_total{result}` is incremented with `queued`, `deferred` (instead of `queued` when deferred), `already`, `unsupported` or `limited` (the 429).
12. Info log: user id, podcast id, episode id, result, queued. No URL, no title.

Analysis views: one helper in `routes/analysis_requests.rs`, also used by `directory.rs`.

```rust
#[derive(Serialize)]
pub struct AnalysisView {
    pub state: &'static str,   // none | queued | running | waiting | learning | done | failed | unsupported
    pub analysable: bool,      // analysis::from_feed && is_analysable(mimetype, primary url)
    #[serde(skip_serializing_if = "Option::is_none")] pub segments: Option<i64>,      // learning, done
    #[serde(skip_serializing_if = "Option::is_none")] pub reason: Option<String>,     // AnalysisJob.reason for failed/unsupported; "user_cap" | "instance_cap" for waiting
    #[serde(skip_serializing_if = "Option::is_none")] pub resumes_at: Option<String>, // waiting
}
/// `episodes`: each episode with its primary URL (the `url` that `episodes.json` lists,
/// from `EpisodeRepo::primary_urls`); `analysable` uses `episode.mimetype` and that URL.
pub async fn analysis_views(state: &AppState, s: &AnalysisSettings, today: NaiveDate, podcast: &Podcast,
    episodes: &[(&Episode, Option<&str>)]) -> Result<HashMap<Uuid, AnalysisView>, StatusCode>;
```

The helper runs four queries for the list: `jobs_for_episodes`, `segment_counts`, `analysed_count(podcast)`, and `usage_for(today)` only when some job is queued. Mapping:
- no job: `none`;
- queued with priority > `PRIORITY_PLAYING`: `waiting` with `resumes_at` when either of these holds, checked in this order:
  1. `instance_cap`: `s.daily_cap_bytes` is `Some(c)` and `usage_for(today) >= c`;
  2. `user_cap`: `s.user_cap_bytes` is `Some(c)` and `requested_by` is in `budget::over_cap(today, c)`.
  With a cap of `None`, that reason never applies;
  When the instance cap is reached, every queued job above priority 1 shows `waiting`, matching `max_priority`;
- any other queued job, including one waiting for a retry (`not_before` in the future): `queued`;
- running, even with an expired lease: `running`;
- done: `learning` when `analysed_count < LEARNING_EPISODES`, else `done`; `segments` is the count, or 0;
- failed and unsupported: as stored, with `reason`.

`episodes.json` (`routes/directory.rs`):
- `EpisodeListItem` gains `#[serde(skip_serializing_if = "Option::is_none")] analysis: Option<AnalysisView>`.
- It is filled only when analysis is enabled, a caller is known, and `is_subscribed(caller, podcast)` holds. The caller is:
  - the `AuthUser` extension, when the route runs behind `require_auth_layer` (`public_directory = false`). The handler takes `Option<Extension<AuthUser>>`. Basic Auth works there, because the layer already paid for it;
  - otherwise the session cookie user, from a new `pub async fn session_user(state, headers) -> Option<User>` in `middleware/auth.rs`. That is step 1 of `authenticate` (same `resolve_session` filters, which `authenticate` then calls), so Basic Auth on the public route is ignored for this field. gpodder clients pay no password check; a missing or bad cookie only omits the field, with no lockout or counter.
- So a Basic Auth caller on a public directory can see `has_segments` (`authenticate`, as today) without `analysis`. That is intended: the field exists for the web UI.
- `has_segments` is derived from `segment_counts` with today's visibility rules.

Metrics (`analysis/metrics.rs`):
- `rpodder_analysis_episodes_total{result}`, the existing ended-jobs counter, gains `origin`.
  - Storage: `static EPISODES: [[AtomicU64; 5]; 3]`, indexed by result (done, failed, unsupported) and `JobOrigin` (in `ALL` order).
  - Signature: `record_result(status: JobStatus, origin: JobOrigin)`.
  - `render` writes one line per pair, zeros included, for example `rpodder_analysis_episodes_total{result="done",origin="request"} 0`.
- `rpodder_analysis_bytes_total`, the existing counter, gains `origin`.
  - Storage: `static BYTES: [AtomicU64; 6]`, the 5 origins plus `copy`.
  - Signature: `add_bytes(bytes: i64, origin: Option<JobOrigin>)`; `None` is `copy`. `account` passes its `origin` argument through.
- New: `rpodder_analysis_requests_total{result}`, with `result` one of queued, deferred, already, unsupported, limited.
  - Storage: `static REQUESTS: [AtomicU64; 5]` in that order.
  - Signature: `record_request(result: &str)`; an unknown value is not counted, as `record_copy_result` does.
  - `render` writes all five lines, zeros included.
- The tests that assert the old unlabelled lines change with them: `analysis/metrics.rs:230` and `src/tests/analysis/worker.rs:272–274`.
- The `rpodder_analysis_jobs{status}` gauge is unchanged.
- Nothing in `deploy/`, `config/` or `docs/src/` refers to the series, so only the admin docs change. A `sum()` over the labelled series gives the old value.

### Web

`web/src/lib/api.ts`:

```ts
export type AnalysisState = 'none' | 'queued' | 'running' | 'waiting' | 'learning' | 'done' | 'failed' | 'unsupported';
export interface EpisodeAnalysis { state: AnalysisState; analysable: boolean; segments?: number; reason?: string; resumes_at?: string }
// EpisodeListItem gains: has_segments?: boolean; analysis?: EpisodeAnalysis
export interface AnalysisRequestResult {
  result: 'queued' | 'already' | 'unsupported';
  queued: number;
  deferred: { reason: 'user_cap' | 'instance_cap'; resumes_at: string } | null;
}
export type AnalysisRequestOutcome = { ok: true; body: AnalysisRequestResult } | { ok: false; status: number };  // network error: status 0
export async function requestAnalysis(podcast: string, episode: string, following: 0 | 5): Promise<AnalysisRequestOutcome>;
```

`web/src/lib/analysisState.ts` is pure and tested with `bun test`. `clock` formats an RFC 3339 instant as local `HH:MM`. The default is `new Intl.DateTimeFormat(undefined, {hour: '2-digit', minute: '2-digit'})`; tests pass a fixed formatter.

```ts
export type RowMark =
  | { kind: 'working' | 'waiting' | 'error'; label: string }
  | { kind: 'segments'; count: number; learning: boolean; label: string };
export function rowMark(a: EpisodeAnalysis | undefined, clock?: (iso: string) => string): RowMark | null;  // null for undefined, 'none'
export function menuItems(a: EpisodeAnalysis, hasNewer: boolean, dated: boolean):
  { analyse: { label: string; enabled: boolean }; analyseNext: { label: string; enabled: boolean } | null };
export function requestToast(r: AnalysisRequestOutcome, clicked: EpisodeAnalysis | undefined,
  clock?: (iso: string) => string): { text: string; error: boolean };
export function shouldRefresh(episodes: { analysis?: EpisodeAnalysis }[]): boolean;   // any queued or running
```

Row marks. The label is both the `title` tooltip and the accessible name.

| State | Mark | Label |
|---|---|---|
| none | — | — |
| queued | working | "Queued for analysis" |
| running | working | "Analysing" |
| waiting `user_cap` | waiting | "Waiting: your daily analysis budget is used up. Resumes at {clock}" |
| waiting `instance_cap` | waiting | "Waiting: the server's daily download budget is used up. Resumes at {clock}" |
| learning | segments, learning | "Learning this podcast: segments appear once 3 episodes are analysed" |
| done, N > 0 | segments, N | "{N} recurring segment found" / "{N} recurring segments found" |
| done, 0 | segments, 0 | "Analysed: no recurring segments" |
| failed | error | "Analysis failed" + " ({reason})" when present |
| unsupported | error | "This episode can't be analysed" |

Menu items:
- "Analyse" is enabled only for `none` when `analysable`. Otherwise it is disabled, labelled "Analysing…" (queued, running, waiting), "Analysed" (done, learning) or "Can't analyse" (failed, unsupported, not analysable).
- "Analyse this and the next 5" is present only when `hasNewer && dated`. It is enabled even when this episode is done or not analysable, because the newer ones may be analysable. An undated episode has no "next" (`episodes_after` returns nothing).
- "The next 5" means the next 5 dated feed episodes (`episodes_after`). They are usually the 5 rows above. Rows without a date, or known only from a client's episode actions (not from the feed), are skipped, and the user guide says so.

Toasts (`requestToast`). `clicked` is the clicked row's state after the re-fetch below. `notify` is for ok, `notifyError` for error. The first matching row wins, top to bottom.

| Case | Text | Error |
|---|---|---|
| status 403 | "Subscribe to this podcast to request analysis" | yes |
| status 429 | "You already have 20 episodes waiting for analysis" | yes |
| any other failure (not ok) | "Couldn't request the analysis" | yes |
| `unsupported` | "This episode can't be analysed" | yes |
| already, clicked done or learning | "Already analysed" | no |
| already, clicked failed | "Analysis of this episode failed earlier" | yes |
| already, clicked unsupported or not `analysable` | "This episode can't be analysed" | yes |
| already, otherwise | "Already in the analysis queue" | no |
| queued, deferred `instance_cap` | "Queued for after {clock}: the server's daily download budget is used up" | no |
| queued, deferred `user_cap` | "Queued for after {clock}: your daily analysis budget is used up" | no |
| queued, clicked unsupported or not `analysable` | "This episode can't be analysed; {queued} newer episodes requested" | no |
| queued, `queued` = 1 | "Analysis requested" | no |
| queued, `queued` > 1 | "Analysis requested for {queued} episodes" | no |

`EpisodeMenu.svelte` is a disclosure following the `SkipPopover.svelte` pattern, not an ARIA menu. Props: `label: string` and `items: { label: string; disabled?: boolean; onSelect: () => void }[]`.
- The trigger is a `btn btn-quiet btn-sm btn-icon` button with the lucide `Ellipsis` icon, `aria-label={label}`, `aria-expanded` and `aria-controls`.
- The panel is a `role="group"` with `aria-label={label}`: a vertical list of ordinary buttons, reached with Tab. Opening it focuses the first button.
- A disabled item has `aria-disabled="true"`, stays focusable so its label is read, and its click does nothing.
- Escape closes the panel and returns focus to the trigger. A click outside or Tab out of the group closes it.
- Selecting an enabled item closes the panel, returns focus to the trigger, and calls `onSelect`.

`AnalysisMark.svelte` (prop `mark: RowMark | null`):
- `working`, `waiting` and `error` render `<span class="status-led status-led-inline status-led-{working|hidden|error}" role="img" aria-label={label} title={label}>`.
- `segments` renders an inline-flex `<span role="img" aria-label title>` with the lucide `Scissors` icon at 14 px and the count in the `data` class, or `–` while learning.
- `null` renders nothing.
- The classes exist in `web/src/app.css`. Visual polish goes through Impeccable during implementation, inside this structure.

`+page.svelte`:
- **Title row:** an `EpisodeMenu` sits before the download/open link when `ep.analysis` and `ep.url` are present.
  - Its label is "More actions for {ep.title}".
  - Items come from `menuItems(ep.analysis, r.n > 1, !!ep.released)`. `r.n` is 1-based across pages (line 210).
- **Meta line:** `<AnalysisMark mark={rowMark(ep.analysis)} />` follows the played or "min left" stamp.
- **On select:**
  - Add `ep.url` to a `pending` set, which disables that row's items.
  - `const r = await requestAnalysis(dataUrl, ep.url, following)`.
  - If `r.ok`, re-fetch the current page (`refreshPage()`).
  - Then call `requestToast(r, clicked)`. `clicked` is the clicked row's `analysis` from the new data; if the re-fetch failed, it is the state the row had before the request.
  - Then call `startRefresh()`.
  - Finally remove the URL from `pending`.
- **Fetch ordering:**
  - A page-level `fetchSeq` counter. The existing `loadData` and `recheckFeed`, and the new `refreshPage`, each take `const seq = ++fetchSeq`.
  - Each applies its response only when `seq === fetchSeq` and the URL and page still match, so the fetch started last wins.
  - `refreshPage()` is new: `getPodcastEpisodes(dataUrl, currentPage)`, then replace `data`. `startRefresh()` is also new.
- **Refresh:**
  - `startRefresh()` does nothing if a timer is running. Otherwise it sets `refreshStarted = Date.now()` and a `POLL_MS` timeout.
  - The timeout calls `refreshPage()`, then reschedules while `shouldRefresh(data.episodes)` holds and `Date.now() − refreshStarted < POLL_MAX_MS`. Both constants come from `segments.ts`.
  - It is also started after `loadData` when `shouldRefresh` holds, and cleared next to `recheckTimer` on URL change, page change and teardown.
  - `waiting` rows and jobs waiting for a retry are not polled after that; they update on the next page load.
- **Subscribe:** after a successful `toggleSubscribe`, call `loadData(currentPage)` so the `analysis` field (and the menu) appears or disappears.

## UX flow

1. A subscribed user opens a podcast page. Rows with a job show their mark.
2. On an old episode, the user opens "⋯" and picks "Analyse this and the next 5".
3. The page re-fetches and the toast confirms, for example "Analysis requested for 6 episodes". The rows breathe, and the page re-fetches every 15 s.
4. The clicked episode runs first (soon), even before the start delay ends. The next ones run at backfill level, ahead of automatic backfill and in publication order.
5. Finished rows show scissors with a count, or "–" while the podcast is still learning.
6. Over the daily budget, the toast and the row (hollow ring) say when the analysis resumes. After 00:00 UTC the worker claims the job, and the row updates on the next page load.

Requests: `POST /api/2/me/analysis/requests`, then `GET /api/2/data/podcast/episodes.json?url=…&page=N&per_page=30` right away, then every 15 s while a row is queued or running, for at most 15 min.

## Auth and ownership

- The route is in the `require_auth_layer` router (session cookie or Basic Auth; OAuth users arrive with a session). There is no `{username}` segment; the user comes from `Extension<AuthUser>`.
- Requests need a subscription (G1). A private feed gives 404 to non-subscribers, so its existence stays hidden.
- `requested_by` never leaves the server and is cleared when the job ends. The `user_cap` reason says that some requester's budget is used up, never whose.
- Jobs are per episode and shared by design (G2). No id in the API lets one user act on another user's data.

## gpodder compatibility

No gpodder endpoint changes. `episodes.json` is an rpodder extension used by the web UI. The new field is optional and absent for anonymous callers, non-subscribers and instances with analysis off. Ties in its order are now deterministic. The new route is rpodder-only.

## Data and migrations

`migrate()` runs every file on every start. On SQLite, a "duplicate column" error skips the rest of that file (`crates/rpodder-db/src/lib.rs:352`). So each column gets its own file, with the `ALTER` as the first statement, and the data fill is a separate file that is idempotent on its own. A crash can no longer leave a file half-applied in a way a rerun would skip.

| File | SQLite | PostgreSQL |
|---|---|---|
| `009_analysis_jobs_origin` | `ALTER TABLE analysis_jobs ADD COLUMN origin TEXT;` | the same, `TEXT`, inside `DO $$ BEGIN … EXCEPTION WHEN duplicate_column THEN NULL; END $$;` |
| `010_analysis_jobs_requested_by` | `ALTER TABLE analysis_jobs ADD COLUMN requested_by TEXT;` | `UUID`, same `DO` block |
| `011_fingerprints_last_used` | `ALTER TABLE episode_fingerprints ADD COLUMN last_used_at TEXT;` | `TIMESTAMPTZ`, same `DO` block |

PG row structs read `requested_by` as `Option<Uuid>` and `last_used_at` as `Option<DateTime<Utc>>`. SQLite reads both as `Option<String>`, parsed as the existing `uuid_str`/`ts` columns are.

- All three columns are nullable.
- `requested_by` has no `REFERENCES`: SQLite refuses `DROP COLUMN` on a column with a foreign key. A stale id is harmless, because it is cleared when the job ends and only matched against the in-memory budget.

`012_analysis_requests_backfill.up.sql`, the same SQL in both backends, safe to run on every start:

```sql
UPDATE analysis_jobs
   SET origin = CASE priority WHEN 1 THEN 'playing' WHEN 2 THEN 'new' WHEN 3 THEN 'backfill' ELSE 'requeue' END,
       priority = CASE WHEN priority >= 2 THEN priority + 1 ELSE priority END
 WHERE origin IS NULL;
UPDATE episode_fingerprints SET last_used_at = analysed_at WHERE last_used_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_episode_fingerprints_last_used ON episode_fingerprints (last_used_at);
```

The index lives here, not in 011, so it is created even if a crash left 011's `ALTER` applied and a rerun skips the rest of that file.

- Both SET expressions read the old `priority`.
- A row is touched only while its `origin` is NULL, which means it was created before 009. New code always writes `origin` and sets `last_used_at` in `store_fingerprint`.
- Old priority-4 rows (requeued, or playing requests over the limiter) become `requeue`; that only affects metrics.
- The Rust row mapping treats a NULL `origin` as `Requeue` and logs a warning.
- During a rolling deploy on a shared PostgreSQL, an old binary still writing old-scale priorities with a NULL origin after 012 has run has those rows shifted at the next start of a new binary. Until then they sit one level higher. Accepted: rpodder runs as one instance.

Down files (not run by `migrate()`, kept for manual rollback):
- `012.down`: `DROP INDEX IF EXISTS idx_episode_fingerprints_last_used;`, then `UPDATE analysis_jobs SET priority = CASE WHEN priority >= 3 THEN priority - 1 ELSE priority END, origin = NULL`. Clearing `origin` lets a later `012.up` shift the rows again (ponytail).
- `011.down`: drop `last_used_at`.
- `010.down` and `009.down`: drop `requested_by` and `origin`.
- SQLite uses `ALTER TABLE … DROP COLUMN` (SQLite ≥ 3.35; `libsqlite3-sys` 0.37 bundles a newer one). PG uses `DROP COLUMN IF EXISTS`.

No new table.

## Privacy

- No URL or title is logged (FR-26).
- The new field reaches only authenticated subscribers, so private-feed episodes stay subscriber-only.
- The directory, toplist, search and suggestions are untouched.
- Per-user usage lives in memory. `requested_by` is cleared when the job ends.
- Shared states reveal that an episode was analysed, never by whom (G2).

## Build variants and footprint

- **`--no-default-features`** turns off `web-ui` and `audio-analysis` (`crates/rpodder-server/Cargo.toml:45`). `budget.rs`, the route and the views compile anyway. The route answers 404 and `episodes.json` omits `analysis`. The worker and the cleanup stay behind the feature. Unused helpers get `cfg_attr(not(feature = "audio-analysis"), allow(dead_code))`, as in `metrics.rs`.
- **Memory:** one map entry per user who used analysis budget today. Entries for other days are dropped on every claim.
- **Queries:**
  - a request costs at most 6 inserts and about 5 reads;
  - `episodes.json` adds 4 reads plus one subscription check, for authenticated callers only;
  - `peer_fingerprints` uses `idx_episode_fingerprints_podcast` and the episodes primary key;
  - the cleanup is one ranked query plus deletes every 30 min, and only rows past `keep` are candidates.
- **CPU per analysis:** `keep` same-podcast comparisons (20; today up to 19), and a recompute of about `keep` plus cross partners (as today).
- **Disk:** at most 200 × about 0.27 MB ≈ 53 MB per podcast, reached only for podcasts whose back catalogue users request.
- **Copy requests:** `copies.rs:94` loads the podcast's fingerprint metadata (`fingerprints_for_podcast`, no blobs) to find one episode. That becomes up to 200 small rows per copy request, at most one per listener per episode. Left as is.
- **Request rate:** at most 20 queued requested jobs per user (429 beyond), plus the byte cap. Each call is bounded at about 5 reads and 6 inserts. There is no per-second throttle, because the queue bound makes repeated calls cheap no-ops (`already`).

## Failure modes

| Situation | Behaviour |
|---|---|
| POST fails (network, 5xx) | "Couldn't request the analysis"; the row's items are enabled again. |
| 403 / 404 / 400 | Error toast; nothing queued. |
| The clicked episode is not audio or not in the feed | `result: unsupported`; the following episodes are still queued, and the toast says so through `queued`. |
| No newer episodes, or the clicked one is undated | Only the clicked one is handled. |
| User over the daily budget | Jobs stay queued and are not claimed until 00:00 UTC, unless promoted to playing. |
| Another user plays an episode a capped user requested | The segments route promotes it to priority 1, which claims it despite the cap (`priority = 1` exemption). The bytes still go to the requester. |
| Several workers | The byte count is charged after each download and the exclusion is checked at claim. With N workers, up to N requested jobs of one user can start under the cap: at most N × `RPODDER_ANALYSIS_MAX_EPISODE_MB` over it. Accepted; the default is 1 worker. |
| A single old episode is requested while only the newest `keep` are stored | Its peers are the closest stored episodes, possibly years newer, so a changed jingle is not found. Cross-podcast ads still are. The row shows scissors with 0. The user guide says to use "Analyse this and the next 5" on old episodes, so that they get neighbours from the same period. |
| Server restart | Today's per-user counts reset (R11, accepted). Queued jobs persist, and capped jobs can run after a restart. |
| Requester deleted | The job keeps a stale id, runs uncharged (no budget entry), and is cleared at the end. |
| Instance cap reached | Rows show `waiting` / `instance_cap`, except for jobs at priority 1, which still run. |
| Start delay after a restart | Soon jobs run; new, backfill and low wait. |
| Migrations run again | 009–011 add nothing; 012 matches no rows. A test covers this. |
| Cleanup removes a fingerprint while a job matches | Cannot happen: both hold `MATCH_LOCK`. |
| Peer sets are not symmetric (shortcut) | Episode O can count M as a peer although the pair was never compared (M was analysed before O, against other neighbours), and only matching pairs are stored. O's share is then understated, so jingles are missed rather than invented. In forward order (new episodes) every pair within `keep` was compared. Episodes whose peer set gains the new fingerprint without being among its own peers are recomputed on their next analysis or neighbour. |
| A fingerprint removed by cleanup had a DAI copy in use | Copy requests touch the fingerprint, so one in use is not removed. One unused for 20 days goes with its copies, and a later copy request answers `failed`, as for an episode never analysed (markers hidden on that copy). |
| Cleanup leaves partners' segments derived from evidence that is gone | Accepted. They are recomputed when a neighbour is next analysed; until then the segments stay as last derived. |
| An episode loses its peers to cleanup | Its segments stay as last derived (segments do not cascade from fingerprints). Its own fingerprint, outside the newest `keep`, may go too. Then it can never be recomputed, and a new request answers `already` (accepted). |
| A pruned fingerprint had copies | Its `episode_copies` rows cascade, as on today's prune. |
| Polling hits 15 min | The refresh stops; a reload shows the latest state. |

## Verification criteria

**Rust unit tests**
- `rpodder-core`: `job_origin_round_trip`, `only_request_is_charged`.
- `analysis/budget.rs`: `add_then_used`, `other_day_is_zero_and_replaced`, `over_cap_lists_at_or_above_and_drops_old_days`.
- `analysis/worker.rs`:
  - `claim_ceiling_soon_before_start`;
  - `claim_ceiling_playing_when_capped`;
  - `peer_evidence_keeps_cross_and_peer_matches_only`.

**Repo tests** (`crates/rpodder-db/tests/analysis_repo.rs`, SQLite in memory)
- `enqueue_stores_origin_and_requester`.
- `claim_next_skips_excluded_users_except_playing`.
- `finish_job_clears_requester_on_terminal_only`.
- `requeue_sets_origin_requeue`.
- `jobs_for_episodes_returns_listed`.
- `episodes_after_ascending_ties_and_undated`: same `released` broken by `created_at`; undated target returns empty.
- `peer_fingerprints_nearest_by_release`.
- `peer_fingerprints_undated_target_newest_first`.
- `prune_keeps_newest_then_recently_used`.
- `prune_removes_unused_outside_newest`.
- `prune_all_podcasts_when_none`.
- `segment_counts_counts_per_episode`.
- `list_for_podcast_breaks_ties_by_created_at`: three episodes with the same `released`, read with `limit 2` across two pages, give each episode once, in `created_at DESC` order.

**Migration tests** (`crates/rpodder-db/src/lib.rs` tests)
These live in the existing `#[cfg(test)] mod tests` of `crates/rpodder-db/src/lib.rs`, which can see `MIGRATIONS` and build a `Db::Sqlite` on `sqlite::memory:` as the existing idempotency test does.

- `migrations_shift_priorities_once`:
  - Run `sqlx::raw_sql(m.sqlite)` for each `MIGRATIONS` entry `m` whose name sorts before `009`.
  - Raw inserts, with ids from `uuid_str(Uuid::now_v7())` and times from `ts(now)`:
    - `INSERT INTO podcasts (id) VALUES (?)` (every other column has a default or is nullable);
    - `INSERT INTO episodes (id, podcast_id) VALUES (?, ?)`, four times;
    - `INSERT INTO analysis_jobs (episode_id, podcast_id, status, priority, not_before, enqueued_at, updated_at) VALUES (?, ?, 'queued', ?, ?, ?, ?)` for priorities 1 to 4;
    - `INSERT INTO episode_fingerprints (episode_id, podcast_id, algo_version, duration_ms, fingerprint, energy, analysed_at) VALUES (?, ?, 1, 1000, x'00', x'00', ?)` for one episode.
  - Call `Db::migrate()` twice.
  - Assert priorities 1, 3, 4, 5 with origins playing, new, backfill, requeue, and `last_used_at` equal to `analysed_at` on a pre-seeded fingerprint row.
- `migrations_down_then_up`: on a migrated database, run the `.down.sql` files of 012, 011, 010 and 009 in that order. Read them with `include_str!` in the test. Then call `migrate()` and assert that the three columns exist (`pragma_table_info`) and that priorities are shifted once.

**Server tests** (`crates/rpodder-server/src/tests/analysis/requests.rs`, real router)
- `request_requires_auth` (401).
- `request_unknown_episode_404`.
- `request_disabled_404`.
- `request_not_subscribed_403`.
- `request_private_not_subscribed_404`.
- `request_bad_body_400`: non-JSON; a missing field; `following` as 6, -1, "5" or 1.5.
- `request_queues_soon_with_origin_requester_and_rank`.
- `request_again_is_already`.
- `request_on_queued_job_is_already_and_not_promoted`: a backfill job stays at `PRIORITY_BACKFILL` with `requested_by` NULL.
- `request_following_queues_next_at_backfill_in_order`: rank decreasing; skips existing jobs; stops at the newest.
- `request_unsupported_still_queues_following`.
- `request_reports_user_cap_deferral`: `TestApp::with_config(json!({"analysis_user_daily_mb": 1}))` plus `budget::add`.
- `request_reports_instance_cap_deferral`.
- `request_over_queue_limit_429`: seed 20 queued jobs with `requested_by = user`.
- `episodes_json_analysis_ignores_basic_auth`: on a public directory, Basic Auth alone gives no `analysis` field.
- `episodes_json_analysis_with_private_directory`: with `public_directory = false`, Basic Auth through the layer gives the field.
- `request_bad_body_400` also covers `following: 5.0`.
- `episodes_json_analysis_states`: none, queued, waiting `user_cap` and `instance_cap`, running, learning, done with a count, failed with reason, unsupported.
- `episodes_json_analysis_hidden_for_anonymous_non_subscriber_and_disabled`.

**Worker tests** (`src/tests/analysis/worker.rs`, existing harness and `Worker::new` with a chosen `start_at`)
- `soon_job_claimed_before_start_delay`.
- `capped_user_jobs_not_claimed_others_are`.
- `charged_bytes_counted_uncharged_not`.
- `old_episode_is_stored_not_transient`.
- `recompute_uses_peer_count`:
  - Settings with `keep = 5`. Seed 25 fingerprints of one podcast through the repo (`store_fingerprint`, consecutive `released` dates). Seed matches (`replace_matches`) covering the same intro range only among the 5 newest.
  - Call `recompute` on the newest. With the global denominator the share would be 4/24 ≈ 0.17 (no intro). With 5 peers it is 4/5 = 0.8, so an `intro` segment is expected.
  - The same setup with 200 fingerprints and `keep = 20` checks the 200 case.
- `copy_request_touches_analysed_fingerprint`.
- `full_pass_cleanup_prunes_unused_old_fingerprints`.

**Docker E2E** (`tests/docker/tests/13_analysis_requests.sh`, SQLite and PostgreSQL with `COMPOSE_PROJECT_NAME=rpodder-e2e`)
- **Mock feed.** `mock-rss.py` serves `/feed/jingle-req`, with 6 episodes of 150 s at 8 kHz, 16-bit mono (`JINGLE_RATE`, `setsampwidth(2)`): 2.4 MB each, over 1 MiB.
  - `JINGLE_EPISODES` gains, in the existing `(feed, n): {params}` format:
    - `("req", 1): {"seed": 401, "lead": 0.2, "ad": 40.0}`
    - `("req", 2): {"seed": 402, "lead": 0.3, "ad": 52.0}`
    - `("req", 3): {"seed": 403, "lead": 0.4, "ad": 31.0}`
    - `("req", 4): {"seed": 404, "lead": 0.5, "spot2": 80.0}`
    - `("req", 5): {"seed": 405, "lead": 0.3, "ad": 45.0}`
    - `("req", 6): {"seed": 406, "lead": 0.4, "ad": 60.0}`
  - The feed regex `/feed/jingle-(a|b|c|dai)` and the media regex `/media/jingle-(a|b|c)-(\d+)\.wav` gain `req`.
  - `make_jingle_feed` (`mock-rss.py:225`) also reads `JINGLE_FEED_EPISODES` and `JINGLE_FEED_TITLES`. They gain `"req": 6` (episodes 1 to 6) and `"req": "Jingle Requests"`.
- **Run settings.** `run-integration.sh` exports `RPODDER_ANALYSIS_BACKFILL_EPISODES=4` and `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES=0` (already), plus a new `RPODDER_ANALYSIS_USER_DAILY_MB=1`. `docker-compose.yml` passes it to `rpodder-release` and `rpodder-sqlite` as `${RPODDER_ANALYSIS_USER_DAILY_MB:-512}`. Earlier tests charge nothing (playing and copies are uncharged), so they are unaffected.
- **Flow** (one worker, the default; the order below relies on it):
  - Log in for a cookie, as `10_session_revocation.sh` does: `POST /api/2/auth/$USER/login.json` with `-c "$JAR"`. A local helper `cookie_body URL` (`curl -s -b "$JAR"`) reads `episodes.json`. The existing helpers stay on Basic Auth for the POSTs.
  - Subscribe the user to `jingle-req`. The automatic backfill takes the newest 4, so episodes 1 and 2 have no job.
  - POST episode 1 with `following: 1`. Expect 200, `result: queued`, `queued: 2`.
  - Right after, `episodes.json` shows both rows as `queued`, `running` or later, never `none`.
  - `wait_until` episode 1 is `learning` or `done`. Its 2.4 MB put the user over the 1 MB cap.
  - Then `wait_until` episode 2 shows `waiting` with `reason: user_cap` while the backfill jobs keep finishing. This exercises the non-empty exclusion array on both databases.
  - A new POST on episode 2 returns `already`.
  - POST without auth: 401. POST an unknown episode: 404. `episodes.json` without a cookie: no `analysis`.
- **PostgreSQL coverage.** On PostgreSQL this runs the migrations, `enqueue` with an origin, `claim_next` with both empty and non-empty exclusions, `finish_job`, `peer_fingerprints` and the per-podcast `prune_fingerprints`.
- **Not covered by E2E.** The skip of the start delay (unit and worker tests cover it), and the PG prune deleting rows. The latter needs more than `keep` fingerprints. Its SQL has the same shape as today's PG prune, a `ROW_NUMBER()` window (`postgres_analysis.rs`), and it gets one manual run against the dev PostgreSQL before commit.

**Web**
- `analysisState.test.ts`: every row of the three tables, with a fixed `clock`, plus `shouldRefresh`.
- `bun run build`.

**Browser walkthrough** (Playwright in Docker against a release-candidate build; desktop 1280 and phone 390, light and dark)
- Keyboard only: Tab to "⋯", Enter, Tab to "Analyse this and the next 5", Enter. Expect the toast, then breathing marks, then scissors after the refresh.
- Check the accessible names of the trigger, items and marks.
- A non-subscriber sees no menu. Subscribing makes it appear.
- With `RPODDER_ANALYSIS_USER_DAILY_MB=1` after one analysis, the toast and the hollow ring show the resume time.

**Builds:** `cargo fmt`, `clippy -D warnings`, `cargo test`, `cargo build --no-default-features`.

## Docs

- **CLAUDE.md config table:**
  - a new row `RPODDER_ANALYSIS_USER_DAILY_MB | 512 | Daily download cap per user, in MB, for analyses that user requested (UTC day, counted in memory); 0 = no cap`;
  - the `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` description becomes "Newest fingerprints always kept per podcast, and how many neighbours each episode is compared with (minimum 3)".
- **`docs/src/getting-started/configuration.md`:** the same two rows.
- **`config/rpodder.example.toml`:** `analysis_user_daily_mb = 512`, with a one-line comment.
- **`deploy/helm/rpodder/values.yaml`:** the env var, next to `RPODDER_ANALYSIS_DAILY_MB`.
- **`docs/src/admin-guide/audio-analysis.md`:**
  - "Requests from the podcast page": who can request, the soon and backfill priorities, the per-user cap and how it holds jobs, and the restart caveat;
  - a priority table (1 to 5) with the origins;
  - "Fingerprints of old episodes": up to 200, 20 days unused, comparison with the `keep` nearest by date, cleanup every 30 min;
  - the metric labels and `rpodder_analysis_requests_total`;
  - the SQL query for wasted analyses, for the PRD metric;
  - the OQ3 note (429 backoff, 403 terminal, no per-host limit).
- **Web UI user guide** (`docs/src/user-guide/web-ui.md`): "Analysing episodes from the podcast page", with:
  - the menu, the row marks table and what the toasts mean;
  - which episodes "the next 5" are (dated feed episodes);
  - the tip to analyse old episodes in runs.
- **`docs/API_REFERENCE.md` and the mdBook page `docs/src/api/episodes.md`:**
  - the POST route (body, response, status codes including 429);
  - the `analysis` field of `episodes.json`;
  - the priority scale where `/me/segments` describes it (`episodes.md:141, :214`).
- **`docs/ARCHITECTURE.md`** (the analysis queue paragraph at :74): the five priorities, the origins, peers by date, and retention.
- **PRD:** under "Decisions taken", a line "Design changes (phase 1)" naming the three deviations above.

## Out-of-scope follow-ups

- Retrying a failed episode by request.
- Moving the charge of a waiting job to a later requester.
- The ready-at-play metric (phase 2/3).
- A per-host limit with several workers.
- The menu in the history view and the player.
- Strategy and download hints (phase 2), and Up next (phase 3).

## Round 4 resolutions

These override the sections above where they disagree.

1. **List order on SQLite.** `list_for_podcast` keeps the indexed `ORDER BY released DESC` (served by `idx_episodes_podcast_released`) and gains the tie-breakers `, created_at DESC, id DESC`. It does not switch to `julianday()`, so a page load or a poll never sorts a whole back catalogue. If a feed mixes timestamp formats, the list and `episodes_after` (which uses `julianday`) may differ on rare rows; accepted. `list_for_podcast` has only the `episodes.json` caller.
2. **First request on a new podcast.** The handler enqueues the clicked and following episodes **before** `start_backfill`, so the first request gets "soon" and is charged even when its episodes are among the newest. When `start_backfill` returns early (`last_update` is `None` or no subscribers), the feed was never read, so `from_feed` fails and the result is `unsupported`.
3. **Unsubscribing.** The worker deletes queued jobs of a podcast with no subscribers (`worker.rs:347`), requested ones included, so the rows go back to `none`. Accepted; `requested_by` goes with the row.
4. **Fairness.** One user can have up to 20 queued requested jobs (soft), and the soon ones run ahead of new episodes. Across accounts, the instance daily cap is the defence: requests can use it up before new-episode analysis, which then waits for the next UTC day. Accepted for the household persona, and written in the admin guide.
5. **Done episodes whose fingerprint was removed** keep `done` with their stored segment count (0 if none), and a new request answers `already`. Accepted.
6. **PG prune** is covered by the repo tests run on PostgreSQL 16 (`RPODDER_TEST_PG_URL`). The four prune tests delete rows and check the deleted ids, so they replace the manual check.
7. **Minor:**
   - A `waiting` row with an unknown reason gets the label "Waiting for the daily download budget. Resumes at {clock}".
   - `following = 0` skips `episodes_after`.
   - `idx_episode_fingerprints_last_used` is dropped from 012 and its down file. The cleanup scans the table every 30 min anyway, and the index would cost a write on every touch.
   - Add a unit test `analysis_views_instance_cap_wins`.

## After implementation

- 2026-12-01, user decision ("per default metti il limite a -1"): `RPODDER_ANALYSIS_DAILY_MB` and `RPODDER_ANALYSIS_USER_DAILY_MB` default to `-1`, meaning no cap. `0` still means no cap. Both fields are now `i64`. The per-user cap stays available for shared instances, but it is off by default. This also lifts the Chromaprint PRD's 2 GB brake (R1) by default: the remaining brakes are the newest-3 backfill, the 2 MB/s transfer rate, the start delay and the per-user queue bound.
