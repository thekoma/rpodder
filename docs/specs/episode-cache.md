# Design: shared episode cache, and instance settings in the database

Rev 6. It replaces `listener-copies.md` (revs 1–4). After the round 4 checks the model changed: the cache is shared between users, and the analysis both reads and fills it. The round 4 critic and readiness answers are folded in, and so is ponytail's rev 5 verdict (the matcher no longer enqueues analysis jobs; one `analysis_input` call). Decisions by the user on 2026-12-02 (quoted in Italian where they matter):

- **Option B** of the copy analysis: the server holds the copy the browser plays.
- **Shared:** "La cache deve essere comune agli utenti, quando un utente vuole ascoltare il podcast già scaricato per un altro utente lo riusa. Non ha senso rifare lo stesso lavoro per separare le caches." Seeing that an episode was already analysed for someone else is accepted ("un rischio nullo, anzi una feature").
- **When:** "Sempre": every listen in the web player goes through the cache.
- **Retention:** "Configurabile da admin, default 30 gg, 20gb". Below a configurable low-space threshold the oldest copies are deleted automatically, with a warning.
- **Storage:** a disk volume, or S3 object storage. That means rustfs at https://s3.k8s.one, bucket `rpodder-cache` (already created, private). Clients get time-limited presigned URLs.
- **Credentials:** a dedicated access key that the user creates in the rustfs console.
- **Settings in the database:** "Cache e analisi insieme". The cache settings and the existing `RPODDER_ANALYSIS_*` knobs become editable from `/admin`.
- **Admin UI:** the space used must be clear graphically. "Aggiungi un task di usare impeccable per la grafica delle impostazioni quando il codice é pronto" (step 9 of the plan).
- **Round 4 cap:** the user chose to fold the answers in and proceed ("Correggo e procedo").
- **The analysis fills the cache:** asked whether the analysis should keep its own downloads in the cache (new episodes and backfill), the user chose "Sì, tieni anche i file dell'analisi", over "only for new episodes" and "no". The file the analysis downloaded with the bot User-Agent then becomes the file people play; the user accepted that.

The fetch rules this follows are in the project memory `media-fetch-publisher-rules` (updated 2026-12-02):
- downloads the cache makes for a player use the listener User-Agent;
- analysis downloads keep the bot User-Agent, and when the cache is on their file is kept and played (user decision above);
- private feeds are for subscribers only;
- URLs never go in logs.

**Deployment assumption.** rpodder runs as one process per database, as the analysis worker, `CopyQueue` and `MATCH_LOCK` already assume. The cache queues, their progress, the matcher, the eviction loop and the settings snapshot all live in that process. The only writers of `instance_settings` are that process's admin PUT and its cache warning.

**Two kinds of "copy".**
- The existing *copy matching* (`analysis/copy_queue.rs`, `state.copies`, `episode_copies`) aligns the copy the browser downloaded from the publisher, identified by its URL. It stays for publisher playback, that is when the cache is off or the user plays from the publisher.
- The new *episode cache* (`cache_entries`, module `cache`, routes `/api/2/me/cache`) holds at most one file per episode, shared by every user who may play that episode.
  - Each entry stores its own alignment to the analysed copy.
  - It never writes `episode_copies` and never touches `primary_slots`.
  - The analysis reads an entry when one is ready, and otherwise adds the file it downloaded (Scope, steps 7 and 8). It never changes how the analysis computes segments.

## Why

**Markers disappear on episodes with dynamic ads (DAI).** The browser and the server get different ad sets. The player tries to tell the server which copy it has, but the probe fails. Podtrac-style redirect chains contain a hop without CORS headers (`pfx.vpixl.com`), so the browser cannot read the final URL. The server then re-downloads the episode, gets its analysed copy again and answers `different_copy` (crates/rpodder-server/src/analysis/copies.rs:192). The markers stay hidden.

**The fix.** The browser plays a file that the server holds and has aligned with the analysed copy. It asks for the segments of that file by id. Because the file is shared, the work is done once per episode, not once per listener.

**Settings.** The analysis limits are env-only today. The user asked on 2026-12-01 to edit them from `/admin` (memory `admin-config-in-db`), and the new cache limits need the same mechanism.

## Scope

**Part 1. Instance settings in the database.** A table holds the overrides. The configuration value (env, TOML or the built-in default) stays the default, and a database row overrides it.
- The admin API and the admin forms are part of it.
- The analysis code and the cache read the effective values at run time, with no restart.
- Admin-editable:
  - analysis: backfill episodes, episodes per podcast (keep), daily MB, per-user daily MB, max rate KB/s, max episode MB;
  - cache: retention days, max GB, low-space GB.
- Configuration-only, because they need a restart or carry secrets:
  - `RPODDER_AUDIO_ANALYSIS_ENABLED`, `RPODDER_ANALYSIS_WORKERS`, `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES`;
  - the `RPODDER_CACHE_*` backend settings.

**Part 2. Episode cache.**
1. When the cache is enabled, every play in the web player asks rpodder for the episode's cache entry. Two kinds of episode answer `off` and play directly, as today: those whose audio cannot be analysed, and those that did not come from a feed read.
2. If the episode has no entry, rpodder downloads it once, with the listener User-Agent, and stores it on disk or in S3. The file is playable as soon as it is stored. Every later play of that episode, by any user allowed to play it, uses the same file.
3. In the background, one matcher thread fingerprints the file and aligns it with the analysed copy. The alignment is stored on the entry.
4. The browser plays the file in one of two ways:
   - from disk, through an authenticated rpodder route with Range support;
   - from S3, through a presigned URL.

   It asks `/me/segments` for the segments of that entry by id. They appear once the match is done.
5. While the file downloads, the player shows progress and offers "Play from the publisher", which is today's direct playback. A second user who presses Play during that download joins it and sees the same progress.
6. Eviction:
   - entries unused for `retention_days`;
   - then, least recently used first, entries above `max_gb` and, on disk, entries until free space is back above `low_space_gb`, with a per-pass bound;
   - entries whose episode was deleted.

   Each automatic deletion for space leaves a warning for the admin.
7. When the analysis worker starts a job for an episode that has a ready entry, it fingerprints that file instead of downloading. The entry is then the analysed copy itself, so it is `identical` with no extra decode.
8. When the analysis downloads an episode itself (no ready entry), it keeps the file it downloaded and adds it to the cache as a ready, `identical` entry. That covers every job: new episodes, backfill, requests, re-analyses. A new episode is therefore ready to play at once, with exact markers and no download on first play. The download keeps the bot User-Agent, the analysis caps and the rate limit, exactly as today.

**Cache downloads and the analysis caps.** Cache downloads are made for a listener, like the browser's own download. They are not charged against `daily_mb` or `user_daily_mb`, and have no rate limit. These bound them instead:
- 2 downloads in flight started by one user;
- the queue bound;
- `max_gb`;
- one download per episode.

**Out of scope:**
- the PWA and offline playback (later, decided by the user);
- other clients (AntennaPod and others keep downloading from the publisher);
- translating gpodder positions between copies;
- per-user storage quotas;
- an admin "delete all copies" action;
- a separate public endpoint for presigned URLs. The browser must reach the S3 endpoint, over https when rpodder is served over https. Split-horizon setups (an internal endpoint for the server, a public one for the browser) are not supported;
- refreshing an entry when the publisher replaces the file (it is refreshed only after eviction);
- cache metrics beyond the admin card.

## Surfaces touched

Migrations:
- `migrations/{postgresql,sqlite}/014_instance_settings.{up,down}.sql`
- `migrations/{postgresql,sqlite}/015_cache_entries.{up,down}.sql`
- Both are appended to `MIGRATIONS` in `crates/rpodder-db/src/lib.rs` (the list ends at 013 today, lib.rs:318).
- The two SQLite down files go at the head of the `migrations_down_then_up` list, 015 first, then 014.
- `sqlite_migrate_is_idempotent` needs no change.

`rpodder-core`:
- `types.rs`:
  - `CacheEntry`, `CacheState`, `CacheMatch`, `CacheAlignment`, `ReadyFile`, `CacheUsage`, `ClaimOutcome`;
  - `translate_pieces`, a free function that holds today's body of `EpisodeCopy::translate` (types.rs:849). `EpisodeCopy::translate` calls it with `&self.pieces` and `self.duration_ms`, so its tests keep passing unchanged.
- `repo.rs`: `InstanceSettingsRepo` and `EpisodeCacheRepo`.
  - They use the existing style, `-> impl std::future::Future<Output = Result<..>> + Send`, with `chrono::…` written in full.
  - The trait count becomes 19. Both are implemented on `PgRepo` and `SqliteRepo`, so the per-module `with_repo!` macros need no change.

`rpodder-db`:
- the impls in `postgres.rs` and `sqlite.rs`;
- tests in `crates/rpodder-db/tests/analysis_repo.rs` through `both!`, with both traits added to its `Repo` supertrait.

`rpodder-feed`:
- `media.rs`: `listener_user_agent()`, which gives `rpodder/<version> (+https://github.com/thekoma/rpodder)`.
- `fetcher.rs`: the `TODO` repo URL in `FEED_USER_AGENT` is fixed to the same URL.

`rpodder-server`:
- `config.rs`: `cache_backend`, `cache_dir`, `cache_s3_endpoint`, `cache_s3_bucket`, `cache_s3_region`, `cache_s3_access_key`, `cache_s3_secret_key`, `cache_retention_days`, `cache_max_gb`, `cache_low_space_gb`.
- `settings.rs` (new): `LiveSettings`.
- `state.rs`: `AppState` (state.rs:9) gains:
  - `settings: Arc<LiveSettings>`;
  - `cache: Option<Arc<cache::EpisodeCache>>`, which is `None` when the backend is `off` or misconfigured;
  - `cache_status: cache::CacheStatus`, which gives the backend, the problem and the location for the admin card even when `cache` is `None`.

  `src/tests/mod.rs:62` (`TestApp`) builds the new fields. It also gains `TestApp::with_cache(dir)` for the disk backend.
- `cache/` (new module, built with or without `audio-analysis`):
  - `mod.rs`: `EpisodeCache`, with the API below, the download queue, progress, the matcher, eviction and the startup sweep;
  - `store.rs`: `Store`, an enum over `Disk` and `S3`, with plain async methods;
  - `s3.rs`: the SigV4 signing, PUT, HEAD, GET, DELETE and the presigned GET, built on the existing reqwest plus `hmac` and `sha2`;
  - `mime.rs`: `safe_mime`.
- Analysis code:
  - `analysis/mod.rs`:
    - `analysis::start(db, settings: Arc<LiveSettings>, cache: Option<Arc<EpisodeCache>>, …)` replaces the `AnalysisSettings` value (main.rs:195);
    - `scheduler::run` takes `Arc<LiveSettings>` and reads `analysis()` at each pass (analysis/mod.rs:220).
  - `analysis/worker.rs`:
    - reads `settings.analysis()` at each claim and each download;
    - asks `cache.analysis_input(episode_id, tmp)` first (Scope, step 7);
    - otherwise downloads with `keep = Some(cache.analysis_tmp(job_id))` when the cache is on;
    - when a job ends `done`, calls `cache.analysed_from(entry_id, storage_key, duration_ms)` if it used an entry, or `cache.adopt(…)` with the kept file (Scope, step 8); a job that does not end `done` removes the kept file. Details under "The analysis and the cache".
  - `analysis/pipeline.rs`:
    - extracts the decode half of `download_and_fingerprint` into `fingerprint_reader(thread, reader, mime, ext)`, used by both the download and the new `fingerprint_file`;
    - `download_and_fingerprint` gains `keep: Option<&Path>`, and `Downloaded` gains `content_type: Option<String>` and `kept: Option<PathBuf>` (below). `copies.rs:150` passes `None`;
    - adds `download_to_file` (below), which needs no `audio-analysis`.
  - These readers of `AnalysisSettings::from` switch to `state.settings.analysis()`. This is every server site, found with a grep:
    - `routes/segments.rs:434` (including `scheduler::ensure_jobs_for_podcast`);
    - `routes/directory.rs:490`;
    - `routes/analysis_requests.rs:134`;
    - `routes/analysis_admin.rs:127`.
  - The CLI (`main.rs:268` `recompute`) and `tests/analysis.rs:142` keep `AnalysisSettings::from(&cfg)`, because the CLI uses configuration defaults by design.
- Routes:
  - `routes/cache.rs` (new): the user routes.
  - `routes/admin_settings.rs` (new): `/api/admin/settings` and `/api/admin/cache`.
  - `routes/segments.rs`:
    - the `cache` parameter;
    - `episode_access(state, user_id, episode_id) -> Result<(Podcast, Episode), StatusCode>`, a new helper. It loads both by id and applies the private check: `analysis::podcast_is_private(db, podcast_id)` (analysis/mod.rs:157) plus `SubscriptionRepo::is_subscribed`. A missing episode or a refused private feed gives 404;
    - `translate_with(pieces: &[CopyPiece], copy_slots: &[CopySlot], duration_ms: i64, segments, states) -> Vec<SegmentView>`, which holds today's body of `translated_views` (segments.rs:230). It calls `translate_pieces(pieces, duration_ms, …)`. `translated_views(copy, …)` becomes `translate_with(&copy.pieces, &copy.copy_slots, copy.duration_ms, …)`.
  - `routes/admin.rs`, the `/api/2/me` response (around line 742): gains `"episode_cache": bool`, true when `state.cache` is `Some`.
  - Wiring in `main.rs` (`api_router`, main.rs:389):
    - the user routes go in the `require_auth_layer` group, next to `/api/2/me/skips`;
    - the admin routes go in the `require_admin_layer` group.

    Any test that lists the routes of a group gets the new paths.
  - User deletion is unchanged: entries are shared, and `requested_by` is set to NULL.
- Manifests:
  - root `Cargo.toml`: add `fs` to the workspace `tower-http` features (`ServeFile`).
  - `crates/rpodder-server/Cargo.toml`:
    - `hmac = "0.12"` and `sha2 = "0.10"`, the versions already in Cargo.lock;
    - `libc` becomes a plain non-optional dependency, and `dep:libc` leaves the `audio-analysis` feature. `Store::free_bytes` uses `statvfs` under `#[cfg(unix)]` and returns `None` elsewhere.
  - `api_router` applies no compression layer today. A future one must exclude `audio/*`.

Web:
- `web/src/lib/api.ts` (signatures below).
- `web/src/lib/auth.svelte.ts`: keeps `episodeCache` from `/api/2/me`.
- `web/src/lib/cacheLogic.ts` (new, pure) and `cacheLogic.test.ts`, added to the `test` script.
- `web/src/lib/player.svelte.ts`, `web/src/lib/components/MiniPlayer.svelte`.
- `web/src/routes/admin/+page.svelte`: the analysis limits form and the Episode cache card.

Tests:
- `crates/rpodder-server/src/tests/episode_cache.rs` and `admin_settings.rs`;
- `cache/s3.rs` unit tests against a local fake S3;
- `cache/mime.rs` unit tests;
- `tests/docker/tests/16_episode_cache.sh`.

Docs:
- `CLAUDE.md`: the configuration table and the repo trait count;
- `docs/src/getting-started/configuration.md`;
- `docs/src/admin-guide/episode-cache.md` (new), plus `audio-analysis.md` for the limits that are now editable from the admin page. The guide says that an analysed episode enters the cache with `last_used_at` set to its analysis time. At `max_gb`, files listened to long ago therefore go before freshly analysed files nobody has played yet;
- `docs/API_REFERENCE.md` and `docs/src/api/episodes.md`;
- `docs/src/user-guide/web-ui.md`.

## Configuration

| Setting | Default | Admin-editable | Meaning |
|---|---|---|---|
| `RPODDER_CACHE_BACKEND` | `off` | no | `off`, `disk` or `s3` |
| `RPODDER_CACHE_DIR` | `./data/cache` (relative to the working directory; `/app/data/cache` in the image, inside the existing data volume) | no | Disk backend: files under `episodes/`. Both backends: `tmp/` for downloads in progress, and for S3 files waiting to be matched |
| `RPODDER_CACHE_S3_ENDPOINT` | | no | e.g. `https://s3.k8s.one`, path-style. The browser loads the presigned URLs from it |
| `RPODDER_CACHE_S3_BUCKET` | | no | e.g. `rpodder-cache` |
| `RPODDER_CACHE_S3_REGION` | `us-east-1` | no | SigV4 region |
| `RPODDER_CACHE_S3_ACCESS_KEY`, `RPODDER_CACHE_S3_SECRET_KEY` | | no | Dedicated key; never logged, never returned by any API |
| `RPODDER_CACHE_RETENTION_DAYS` | `30` | yes | Delete an entry unused for this long (1–365) |
| `RPODDER_CACHE_MAX_GB` | `20` | yes | Total size cap in GiB (1–100000) |
| `RPODDER_CACHE_LOW_SPACE_GB` | `2` | yes | Disk backend: keep at least this much free on the cache directory's filesystem, in GiB; `0` = off. Ignored for S3 |

Constants, each marked `shortcut:` in the code:
- presigned URLs last 360 minutes;
- cache downloads run 2 at a time;
- one user can have at most 2 entries `preparing` that their own requests started;
- the download queue holds at most 50 jobs;
- the matcher queue holds at most 4 jobs;
- low-space eviction deletes at most 20 entries per pass;
- the maximum episode size is the analysis setting `max_episode_mb`.

At startup, the cache logs an error and runs off (`cache: None`) in two cases:
- the backend is `s3` and the endpoint, the bucket or the key is missing;
- the cache directory cannot be created or written.

`cache_status.problem` says why.

Units: GiB and MiB (2^30 and 2^20 bytes), labelled "GB" and "MB" in the UI. The existing analysis MB settings use the same convention.

## Interfaces

### Part 1: settings

Migration 014, PostgreSQL:
```sql
CREATE TABLE IF NOT EXISTS instance_settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,              -- JSON text on both databases
    updated_at TIMESTAMPTZ NOT NULL,
    updated_by UUID REFERENCES users(id) ON DELETE SET NULL   -- NULL for the cache warning
);
```
SQLite: `key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, updated_at TEXT NOT NULL, updated_by TEXT REFERENCES users(id) ON DELETE SET NULL`. Down: `DROP TABLE IF EXISTS instance_settings;`

Keys are stored as `<group>.<name>`. The API uses the group, then the short name. The `field` of an error uses the dotted form.

Editable keys, with the `min` and `max` that GET returns and PUT enforces:

| Key | min | max | Special values |
|---|---|---|---|
| `analysis.backfill_episodes` | 1 | 50 | |
| `analysis.episodes_per_podcast` | 3 | 200 | |
| `analysis.daily_mb` | -1 | 1000000 | `-1` and `0` = no cap, as for the env var today |
| `analysis.user_daily_mb` | -1 | 1000000 | `-1` and `0` = no cap |
| `analysis.max_rate_kb` | 0 | 1000000 | `0` = no limit |
| `analysis.max_episode_mb` | 1 | 4096 | |
| `cache.retention_days` | 1 | 365 | |
| `cache.max_gb` | 1 | 100000 | |
| `cache.low_space_gb` | 0 | 100000 | `0` = off |

Validation is a plain range check, so every special value is inside its range.

Internal key: `state.cache_warning`, written by the cache module through `apply_settings` with `by = None`. `LiveSettings` ignores `state.*` keys silently, PUT rejects them, and GET settings does not list them.

```rust
pub trait InstanceSettingsRepo: Send + Sync {
    fn all_settings(&self) -> impl std::future::Future<Output = Result<Vec<(String, String)>>> + Send;   // (key, JSON text)
    /// One transaction: upsert every (key, JSON) in `sets`, delete every key in `removes`.
    fn apply_settings(&self, sets: &[(String, String)], removes: &[String], by: Option<Uuid>, now: chrono::DateTime<chrono::Utc>)
        -> impl std::future::Future<Output = Result<()>> + Send;
}
```

`settings.rs`:
```rust
pub struct LiveSettings { inner: std::sync::RwLock<Effective>, defaults: Defaults /* from AppConfig */ }
#[derive(Clone)] pub struct Effective { pub analysis: AnalysisSettings, pub cache: CacheLimits, pub overridden: BTreeSet<&'static str> }
#[derive(Clone, Copy)] pub struct CacheLimits { pub retention_days: i64, pub max_bytes: i64, pub low_space_bytes: i64 }
pub struct SettingsError { pub field: Option<String>, pub message: String }
impl LiveSettings {
    pub async fn load(cfg: &AppConfig, db: &Db) -> anyhow::Result<Arc<Self>>;
    pub fn analysis(&self) -> AnalysisSettings;   // clone
    pub fn cache(&self) -> CacheLimits;
    /// `patch`: {"analysis": {name: int|null}, "cache": {name: int|null}}; both groups optional.
    pub async fn update(&self, db: &Db, patch: &serde_json::Value, by: Uuid, now: chrono::DateTime<chrono::Utc>) -> Result<(), SettingsError>;
}
```
- `load` applies each stored value over the configuration defaults and clamps exactly as `From<&AppConfig>` does: `episodes_per_podcast` is at least 3, `-1` and 0 mean no cap, and MB become bytes. A stored value that fails to parse or is out of range is skipped, with a `warn!` naming the key.
- `update`:
  1. Validate every entry. Each of these gives a `SettingsError` with `field`:
     - a top-level key other than `analysis` and `cache`;
     - an unknown name;
     - a value that is neither an integer nor null, such as `1.5`;
     - a value outside the table's range.
  2. Call `apply_settings`, which is one transaction.
  3. Rebuild the snapshot from `all_settings`.

  An empty patch writes nothing and succeeds. There is no periodic reload.
- The admin UI shows the source as `admin` when a row exists and `config` otherwise.

`GET /api/admin/settings` (admin):
```json
{ "analysis": { "backfill_episodes": {"value": 10, "config": 10, "source": "config", "min": 1, "max": 50}, "episodes_per_podcast": {…}, "daily_mb": {…}, "user_daily_mb": {…}, "max_rate_kb": {…}, "max_episode_mb": {…} },
  "cache":    { "retention_days": {…}, "max_gb": {…}, "low_space_gb": {…} },
  "fixed":    { "analysis_enabled": true, "analysis_workers": 1, "analysis_start_delay_max_minutes": 60, "cache_backend": "s3" } }
```
Values are in the units of their name (MB, KB/s, GB, days). `-1` and 0 are shown as stored, and the UI explains them.

`PUT /api/admin/settings`:
- the body is parsed from `Bytes` as JSON; a parse error gives 400 `{"error": "invalid body"}`;
- a `SettingsError` gives 400 `{"error": "<message>", "field": "cache.max_gb"}`, and nothing is written;
- a database error gives 500;
- success gives 200 with the GET shape.

### Part 2: episode cache

Migration 015, PostgreSQL:
```sql
CREATE TABLE IF NOT EXISTS cache_entries (
    id             UUID PRIMARY KEY,
    episode_id     UUID REFERENCES episodes(id) ON DELETE SET NULL,   -- NULL: episode deleted, the next eviction pass removes the entry
    requested_by   UUID REFERENCES users(id) ON DELETE SET NULL,      -- the user whose request started the current download
    state          TEXT NOT NULL CHECK (state IN ('preparing', 'ready', 'failed')),
    match_kind     TEXT NOT NULL DEFAULT 'pending' CHECK (match_kind IN ('pending', 'identical', 'aligned', 'unmatched')),
    alignment      TEXT,                   -- JSON CacheAlignment when match_kind = 'aligned'
    storage_key    TEXT NOT NULL,          -- "episodes/<uuid>.<ext>", a fresh UUID v7 per download
    mime           TEXT,                   -- safe_mime output, never the raw Content-Type
    bytes          BIGINT NOT NULL DEFAULT 0,
    duration_ms    BIGINT,
    etag           TEXT,
    content_length BIGINT,
    error          TEXT,
    created_at     TIMESTAMPTZ NOT NULL,
    last_used_at   TIMESTAMPTZ NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS cache_entries_episode ON cache_entries (episode_id);
CREATE INDEX IF NOT EXISTS cache_entries_last_used ON cache_entries (last_used_at);
CREATE INDEX IF NOT EXISTS cache_entries_requested_by ON cache_entries (requested_by) WHERE state = 'preparing';
```
SQLite uses the same columns, with `TEXT` for UUIDs and timestamps and `INTEGER` for `BIGINT`. The `CHECK` constraints and the indexes are the same; SQLite supports partial indexes. Down: `DROP TABLE IF EXISTS cache_entries;`

How the rows behave:
- **One entry per episode.** The unique index allows several NULL `episode_id` values on both databases, so orphaned rows do not collide.
- **Episode deleted.** When pruning or a podcast delete removes the episode, the row is kept with `episode_id` NULL. The next eviction pass deletes the object, then the row.
- **User deleted.** The row is kept, with `requested_by` set to NULL.

Types (core):
```rust
pub enum CacheState { Preparing, Ready, Failed }
pub enum CacheMatch { Pending, Identical, Aligned, Unmatched }
#[derive(Serialize, Deserialize)] pub struct CacheAlignment { pub pieces: Vec<CopyPiece>, pub copy_slots: Vec<CopySlot> }  // existing CopyPiece and CopySlot
pub struct CacheEntry { pub id: Uuid, pub episode_id: Option<Uuid>, pub requested_by: Option<Uuid>, pub state: CacheState,
  pub match_kind: CacheMatch, pub alignment: Option<CacheAlignment>, pub storage_key: String, pub mime: Option<String>, pub bytes: i64,
  pub duration_ms: Option<i64>, pub etag: Option<String>, pub content_length: Option<i64>, pub error: Option<String>,
  pub created_at: chrono::DateTime<chrono::Utc>, pub last_used_at: chrono::DateTime<chrono::Utc> }
pub struct ReadyFile { pub bytes: i64, pub mime: Option<String>, pub etag: Option<String>, pub content_length: Option<i64> }
pub struct CacheUsage { pub entries: i64, pub bytes: i64, pub preparing: i64, pub oldest_used: Option<chrono::DateTime<chrono::Utc>> }
pub enum ClaimOutcome { Claimed { entry: CacheEntry, started: bool }, LimitReached }
/// Today's body of EpisodeCopy::translate, over explicit pieces and duration.
pub fn translate_pieces(pieces: &[CopyPiece], duration_ms: i64, start_ms: i64, end_ms: i64, min_ms: i64) -> Option<(i64, i64)>;
```

```rust
pub trait EpisodeCacheRepo: Send + Sync {
    fn entry_for_episode(&self, episode_id: Uuid) -> impl std::future::Future<Output = Result<Option<CacheEntry>>> + Send;
    fn entry_by_id(&self, id: Uuid) -> impl std::future::Future<Output = Result<Option<CacheEntry>>> + Send;
    /// One transaction (a plain `pool.begin()`; the SQLite pool has one connection, lib.rs:373, so it is serialised):
    /// 1. SELECT the episode's row.
    /// 2. No row: if the caller's `preparing` rows (requested_by = user) number `max_preparing` or more, `LimitReached`.
    ///    Otherwise INSERT … ON CONFLICT (episode_id) DO NOTHING with state 'preparing', then SELECT the row again.
    /// 3. A `failed` row, or a `ready` row with `reset_ready`: the same limit check, then
    ///    UPDATE … SET state='preparing', requested_by=$user, error=NULL, match_kind='pending', alignment=NULL,
    ///    duration_ms=NULL, bytes=0, storage_key=$new_key WHERE id=$id AND state=$seen_state AND storage_key=$seen_key.
    /// started = the INSERT inserted, or the UPDATE changed 1 row. A `ready` row without `reset_ready`, and a
    /// `preparing` row (whoever started it), give started = false with no limit check. On PostgreSQL two concurrent
    /// claims by one user for different episodes may both pass the count (at most 3 preparing): accepted.
    fn claim_entry(&self, user_id: Uuid, episode_id: Uuid, new_id: Uuid, new_key: &str, reset_ready: bool, max_preparing: i64,
        now: chrono::DateTime<chrono::Utc>) -> impl std::future::Future<Output = Result<ClaimOutcome>> + Send;
    /// The analysis adds its file. One transaction: no row → INSERT a row with state 'ready', match_kind 'identical',
    /// requested_by NULL, last_used_at = now (ON CONFLICT (episode_id) DO NOTHING); a `failed` row → UPDATE it to the
    /// same values WHERE id AND state='failed'. A `preparing` or `ready` row is left alone. Returns whether the file
    /// was adopted; on false the caller deletes the object it stored under `key`.
    fn adopt_entry(&self, new_id: Uuid, episode_id: Uuid, key: &str, ready: &ReadyFile, duration_ms: i64,
        now: chrono::DateTime<chrono::Utc>) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn preparing_entries(&self) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Ready entries whose match_kind is 'pending'.
    fn pending_matches(&self) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Sets ready (bytes, mime, etag, content_length) only WHERE id=$id AND state='preparing' AND storage_key=$key.
    /// Returns false otherwise; the caller then deletes the object it stored under `key`.
    fn entry_ready(&self, id: Uuid, key: &str, ready: &ReadyFile) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn entry_failed(&self, id: Uuid, key: &str, error: &str) -> impl std::future::Future<Output = Result<()>> + Send;   // same guard
    /// Writes the match only WHERE id=$id AND state='ready' AND storage_key=$key. Returns whether a row changed.
    fn entry_matched(&self, id: Uuid, key: &str, m: CacheMatch, duration_ms: Option<i64>, alignment: Option<&CacheAlignment>)
        -> impl std::future::Future<Output = Result<bool>> + Send;
    fn touch_entry(&self, id: Uuid, now: chrono::DateTime<chrono::Utc>) -> impl std::future::Future<Output = Result<()>> + Send;
    fn delete_entry(&self, id: Uuid, key: &str) -> impl std::future::Future<Output = Result<()>> + Send;   // WHERE id AND storage_key
    /// Ready entries used before `used_before`, least recently used first, at most `limit`.
    fn evictable_entries(&self, used_before: chrono::DateTime<chrono::Utc>, limit: i64) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Ready entries with last_used_at before `before`, plus every row whose episode_id is NULL.
    fn entries_to_expire(&self, before: chrono::DateTime<chrono::Utc>) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Failed rows whose last_used_at is before `before` (claim_entry sets last_used_at when it restarts a row).
    fn delete_failed_entries(&self, before: chrono::DateTime<chrono::Utc>) -> impl std::future::Future<Output = Result<u64>> + Send;
    fn cache_usage(&self) -> impl std::future::Future<Output = Result<CacheUsage>> + Send;   // bytes and oldest over ready rows
}
```
- **Storage keys.** The extension comes from `url_extension(primary_url)` (analysis/pipeline.rs, at most 5 ASCII alphanumerics), or `bin` when there is none. `url_extension` becomes `pub(crate)`. A key is built only from a fresh UUID v7 and that extension, so every download gets a new key.
- **The `storage_key` guard.** It makes every write after a download conditional on the row still describing that download. A reset or a re-download therefore never receives a stale result.

**Safe MIME** (`cache/mime.rs`): `safe_mime(content_type: Option<&str>, ext: &str) -> &'static str`.
1. A `Content-Type` whose essence is `audio/*` or `video/*` is kept, mapped to a fixed set: `audio/mpeg`, `audio/mp4`, `audio/aac`, `audio/ogg`, `audio/opus`, `audio/wav`, `audio/flac`, `audio/webm`, `video/mp4`, `video/webm`, `video/quicktime`.
2. Otherwise the extension decides: mp3, m4a, mp4, aac, ogg, oga, opus, wav, flac, webm, mov.
3. Otherwise the result is `application/octet-stream`.

A publisher that answers `text/html` or `image/svg+xml` therefore never has that served from rpodder's origin.

**Store** (`cache/store.rs`):
```rust
pub enum Store { Disk(DiskStore), S3(S3Store) }
pub enum Playback { Local { path: PathBuf, mime: String }, Url { url: String, expires_at: chrono::DateTime<chrono::Utc> } }
pub enum Presence { Present, Absent, Unknown }   // Unknown: the check itself failed
impl Store {
    pub fn location(&self) -> String;                                      // disk: the cache dir as configured; S3: "<endpoint>/<bucket>"
    pub fn is_disk(&self) -> bool;
    /// Disk: rename tmp → <cache dir>/<key> (creating parents). S3: PUT from tmp; tmp is kept for the matcher.
    pub async fn put_file(&self, key: &str, tmp: &Path, mime: &str) -> anyhow::Result<()>;
    pub fn local_path(&self, key: &str) -> Option<PathBuf>;                // disk only: <cache dir>/<key>
    /// Disk: metadata (NotFound → Absent, other errors → Unknown). S3: HEAD (200 → Present, 404 → Absent,
    /// anything else or a network error, after the retry → Unknown).
    pub async fn presence(&self, key: &str) -> Presence;
    pub async fn delete(&self, key: &str) -> anyhow::Result<()>;            // absent = Ok
    pub async fn read_to_temp(&self, key: &str, tmp: &Path) -> anyhow::Result<()>;   // S3: analysis or re-match input
    pub fn playback(&self, key: &str, mime: &str, now: chrono::DateTime<chrono::Utc>) -> anyhow::Result<Playback>;
    pub fn free_bytes(&self) -> Option<u64>;                                // disk on unix: statvfs of the cache dir; S3 and elsewhere: None
}
```
- `Unknown` counts as present everywhere. A file is only re-downloaded after a definite `Absent`. A transient S3 outage therefore never resets ready entries or orphans objects. The outage shows up as a media error in the player instead (Failure modes).
- Every S3 request:
  - is signed with SigV4 for the configured region and service `s3`, path-style (`<endpoint>/<bucket>/<key>`);
  - encodes the canonical URI one path segment at a time, keeping RFC 3986 unreserved characters and the `/` between segments;
  - sorts the canonical query by name, encoding names and values the same way;
  - signs the headers `host;x-amz-content-sha256;x-amz-date`, with `x-amz-content-sha256: UNSIGNED-PAYLOAD`.
- The S3 operations:
  - `put_file` streams the file with `Content-Length` and `Content-Type: mime`;
  - `presence` is a HEAD;
  - `delete` is a DELETE, where 204 and 404 count as Ok;
  - `read_to_temp` is a GET streamed to the file.
- The S3 presigned GET:
  - carries the `X-Amz-*` query: Algorithm, Credential, Date, Expires=21600, SignedHeaders=host;
  - signs `host` as its only header, with the payload `UNSIGNED-PAYLOAD`;
  - is signed for the endpoint's host.
- Errors: a 5xx or a network error is retried once, reopening the file when there is one. Errors are logged with the entry id only (`reqwest::Error::without_url()`).

**Downloads** (`analysis/pipeline.rs`, built without `audio-analysis` too):
```rust
pub struct FileDownload { pub bytes: u64, pub etag: Option<String>, pub content_length: Option<u64>, pub content_type: Option<String> }
/// GET `url`, stream the whole body to `sink`. TooLarge above `max_bytes` (declared or received); a truncation error when
/// fewer bytes than Content-Length arrive. `progress(received, total)` after each chunk.
pub async fn download_to_file(fetcher: &MediaFetcher, url: &str, max_bytes: u64, sink: &Path,
    progress: &(dyn Fn(u64, Option<u64>) + Send + Sync)) -> Result<FileDownload, PipelineError>;
/// Behind audio-analysis: fingerprint a file on `thread` through the extracted `fingerprint_reader`.
pub async fn fingerprint_file(thread: &AnalysisThread, path: &Path, mime: Option<&str>, ext: Option<&str>) -> Result<Fingerprinted, PipelineError>;
/// Existing, extended: with `keep`, `pump` also writes each chunk to that file before it goes to the decoder.
pub async fn download_and_fingerprint(fetcher: &MediaFetcher, thread: &AnalysisThread, url: &str, mime: Option<&str>,
    s: &AnalysisSettings, keep: Option<&Path>) -> Downloaded;
// Downloaded gains: content_type: Option<String> (the response header), and kept: Option<PathBuf>.
```
How `keep` works:
- `pump` opens the file with `tokio::fs::File::create` and writes each chunk before forwarding it. A create or write error drops the sink with a `warn!` (entry id and error only), and the analysis carries on unchanged.
- `pump` reports whether the body ended normally (`Ok(None)` from `response.chunk()`). It does not when the decoder closed the channel early (for example at `MAX_AUDIO_SECONDS`), or on any download-side error.
- `kept` is `Some(path)` only when the body ended normally, every write succeeded, and the result is `Ok`. In every other case `download_and_fingerprint` removes the file before it returns, so the caller only cleans up a `kept` path.
- Bytes, the rate limit and `max_episode_bytes` are counted exactly as today, because the same `pump` loop does it.

**`EpisodeCache`** (`cache/mod.rs`):
```rust
pub struct CacheStatus { pub backend: &'static str, pub problem: Option<String>, pub location: Option<String> }
pub struct Progress { pub received: u64, pub total: Option<u64> }
pub enum EnqueueError { Busy }
impl EpisodeCache {
    /// Builds its own MediaFetcher (listener_user_agent(), the global private-address policy), and behind audio-analysis
    /// exactly one AnalysisThread ("rpodder-cache"). Starts the 2 download workers, the matcher task and the eviction loop,
    /// and runs the startup sweep.
    pub async fn new(db: Arc<Db>, settings: Arc<LiveSettings>, store: Store) -> anyhow::Result<Arc<Self>>;
    pub fn store(&self) -> &Store;
    pub fn enqueue(&self, entry_id: Uuid) -> Result<(), EnqueueError>;     // try_send on the download queue; adds to `active`
    pub fn is_active(&self, entry_id: Uuid) -> bool;                       // queued or running
    pub fn progress(&self, entry_id: Uuid) -> Option<Progress>;
    pub fn throttle(&self, entry_id: Uuid, now: std::time::Instant) -> bool; // true at most once a minute per entry
    /// The episode's ready entry and a local path to read it: disk, the stored file; S3, `read_to_temp` into `tmp`.
    /// None when there is no ready entry, or the read fails (logged); the worker then downloads.
    pub async fn analysis_input(&self, episode_id: Uuid, tmp: &Path) -> Option<(CacheEntry, PathBuf)>;
    /// Where the analysis keeps its download: <cache dir>/tmp/analysis-<job_id>.
    pub fn analysis_tmp(&self, job_id: Uuid) -> PathBuf;
    /// The analysis used this entry as its input: entry_matched(id, key, Identical, Some(duration_ms), None).
    pub async fn analysed_from(&self, entry_id: Uuid, storage_key: &str, duration_ms: i64);
    /// The analysis ended `done` from its own download, kept at `file`: store it under a fresh key, then `adopt_entry`.
    /// When adoption returns false (a `preparing` or `ready` entry exists), delete the stored object, then
    /// `match_episode(episode_id)`. Always consumes `file` (renamed on disk, removed after the PUT on S3, removed on error).
    pub async fn adopt(&self, episode_id: Uuid, file: &Path, url: &str, content_type: Option<&str>, etag: Option<&str>,
        content_length: Option<i64>, bytes: i64, duration_ms: i64);
    /// Spawns a task that sends the episode's ready entry, if any, to the matcher queue. Never blocks the caller.
    pub fn match_episode(&self, episode_id: Uuid);
    pub(crate) async fn run_eviction(&self, now: chrono::DateTime<chrono::Utc>);   // also called by tests
}
```
`main.rs` builds the store from configuration, then calls `EpisodeCache::new`, whose startup sweep therefore runs before any analysis job. On a problem it uses `None` and records the `problem`. It passes `Some(cache)` to `analysis::start`. Tests set `DiskStore`'s free space with a `#[cfg(test)] set_free_bytes(Option<u64>)`.

### User routes (`routes/cache.rs`, `require_auth_layer`)

`POST /api/2/me/cache`:
1. Parse the body `{"podcast": "<feed URL>", "episode": "<episode URL>"}` from `Bytes`. Any parse error gives 400 `{"error": "invalid body"}`.
2. Call `routes::segments::find_episode(&state, user_id, &podcast, &episode)` (segments.rs:373). It normalises both URLs. It gives 404 `{"error": "not found"}` when the episode is unknown, or when the feed is private and the caller does not subscribe.
3. Answer 200 `{"state": "off"}` in any of these cases:
   - `state.cache` is `None`;
   - `!analysis::from_feed(podcast, episode)`;
   - `!episode_is_analysable(&state, &episode, &episode_url)` (segments.rs:407), where `episode_url` is the client's episode URL from the body.
4. Claim the entry:
   - load `existing = entry_for_episode(episode.id)`;
   - set `reset_ready = existing is ready && store.presence(key) == Absent`;
   - call `claim_entry(user, …, max_preparing = 2)`. `LimitReached` gives 429 `{"error": "too many downloads in progress"}`.
5. Enqueue the entry with `cache.enqueue(id)` when `started`, or when the row is `preparing` and `!cache.is_active(id)`. On `Busy`, call `entry_failed(id, key, "busy")`, then answer 503 `{"error": "busy"}`.
6. Answer:
   - `ready`: call `touch_entry`, then answer 200 with the ready view;
   - `preparing`: answer 202 with the preparing view, whoever started the download;
   - `failed` without a restart: not reachable, because a failed row always restarts in step 4.

`GET /api/2/me/cache?podcast=&episode=` is a read-only lookup for the restore after a reload. It never starts a download.
- The episode is resolved as in POST step 2.
- The `off` cases of step 3 give `{"state": "off"}`.
- Otherwise the answer is 200 with the view of the episode's row, or `{"state": "none"}`.
- A ready row whose `presence` is `Absent` also gives `none`; `Unknown` gives the ready view.

`GET /api/2/me/cache/{id}`:
- A malformed or unknown id gives 404 `{"error": "not found"}`.
- A row whose `episode_id` is NULL gives 404.
- `episode_access(state, user, episode_id)` must pass. A private feed the caller does not subscribe to gives 404. The entry stays, because other subscribers may use it.
- Otherwise the answer is 200 with the view (ready, preparing or failed).
  - A ready entry is touched.
  - A `preparing` row that is not active is re-enqueued.

Views:
```json
{"state": "ready", "id": "…", "url": "/api/2/me/cache/…/audio" | "https://s3…?X-Amz-…", "expires_at": "…" | null,
 "match": "identical" | "aligned" | "unmatched" | "pending"}
{"state": "preparing", "id": "…", "received": 12000000, "total": 36355497 | null}
{"state": "failed", "id": "…", "error": "too_large" | "download" | "store" | "busy"}
```
`received` is 0 while the job waits in the queue. Views never carry the publisher URL or `requested_by`.

`GET /api/2/me/cache/{id}/audio`, disk backend only (S3 gives 404):
- the access check is that of `GET /api/2/me/cache/{id}`; a malformed, unknown or refused id gives 404;
- the response is `ServeFile::new_with_mime(local_path, mime)`, with Range, `Accept-Ranges` and `Content-Length`, plus these headers:
  - `Cache-Control: private, max-age=0`;
  - `X-Content-Type-Options: nosniff`;
  - `Content-Security-Policy: sandbox`;
  - `Content-Disposition: inline; filename="episode.<ext>"`;
- a missing file gives 404;
- the access check runs on every request (it is two indexed reads). `touch_entry` runs only when `cache.throttle(id, now)` is true.

Basic Auth and the session cookie both pass `require_auth_layer`. The browser's `<audio>` sends the cookie, because the URL is same-origin.

### Segments by cache entry (`routes/segments.rs`)

`GET /api/2/me/segments` gains an optional `cache=<entry id>`.
- The handler runs as today for the episode: `find_episode`, the backfill, `ensure_jobs_for_podcast` and the job `status`.
- The entry is **used** when it is ready and belongs to this episode. The caller already passed `find_episode` for that episode, so access is checked. Then only the segments, `copy` and `analysed_duration_ms` change, and `SegmentsResponse` gains `cache_entry: true`. That field is serialised only when the entry was used.
  - `identical`: the analysed segments, `copy: {"status": "matched", "reason": null}`, and `analysed_duration_ms` = the entry's `duration_ms`.
  - `aligned`: the segments through `translate_with(&alignment.pieces, &alignment.copy_slots, entry.duration_ms, …)`, with the same `copy` and `analysed_duration_ms`.
  - `pending`: no segments, and `copy: {"status": "pending", "reason": null}`. The client's `shouldPoll` (segments.ts:15) polls on `copy.status === 'pending'` until `POLL_MAX_MS`.
  - `unmatched`: no segments, and `copy: {"status": "unavailable", "reason": "not_aligned"}`.
- The entry is **ignored** when the id is malformed or unknown, the entry is not ready, or it belongs to another episode. The response is then exactly today's response for the same request, with no `cache_entry` field. The contract is that a missing `cache_entry` means the id was not used.
- With analysis disabled, the response is today's `disabled`, whatever the entry.

### Preparing and matching (`cache/mod.rs`)

The download queue is a bounded `mpsc` (50) of entry ids, read by 2 workers. The progress map is a `Mutex<HashMap<Uuid, Progress>>`, with an entry from the start of a job to its end.

A download job:
1. **Load the row.** A missing row, or one not `preparing`, ends the job. Remember its `storage_key` as `key`.
2. **Resolve.** Load the episode, its podcast and its primary URL (`EpisodeRepo::primary_urls`). A missing episode or URL gives `failed: download`.
3. **Download.** `download_to_file` into `<cache dir>/tmp/<entry_id>`, with `max_bytes = settings.analysis().max_episode_bytes` and a 2-hour overall timeout.
   - `TooLarge` gives `failed: too_large`.
   - Any other error gives `failed: download`.
   - In both cases the temp file is removed.
4. **Re-check.** If the row is gone, no longer `preparing`, or has another key, remove the temp file and stop.
5. **Store.** Set `mime = safe_mime(content_type, ext)`, then call `store.put_file(key, tmp, mime)`. A store error gives `failed: store`, and the temp file is removed.
6. **Mark ready.** Call `entry_ready(id, key, {bytes, mime, etag, content_length})`. If it returns false (the row was deleted or reset meanwhile), delete the object under `key` and the temp file, and stop. The file is playable from here.
7. **Hand over.** Send `{entry_id, key, local: path}` to the matcher queue, which is bounded to 4; the download worker waits when it is full. `path` is the stored file on disk, or the kept temp file for S3. Then wake the eviction loop.

The matcher is one task. It is the only writer of matches, except `analysed_from` and `adopt`, which only ever write `identical` for the file the analysis itself read.
- It takes jobs `{entry_id, key, local: Option<PathBuf>}` from its queue, from the download workers and from `match_episode`.
- Behind `audio-analysis`, it runs on the cache's single `AnalysisThread`. Without it, the matcher only removes S3 temp files and leaves the entry `pending`.

For each job:
0. **Check.** Reload the row. If it is not `ready` with this `key`, remove any temp file and skip. Get the file from `local`, or else the stored file on disk, or `read_to_temp` into `tmp/match-<entry_id>` on S3. A read error gives `unmatched`.
1. **Fingerprint.** `fingerprint_file(path, mime, ext)`. An error gives `entry_matched(unmatched)`.
2. **Find the analysed fingerprint**, as copies.rs:93-120 does (`fingerprints_for_podcast`, `load_fingerprint`).
3. **No fingerprint.** The matcher never enqueues an analysis job. Once the entry is ready the player calls `/me/segments?cache=<id>`, and that request already runs `status_without_job` for the episode (segments.rs:447). The matcher reads the episode's job (`AnalysisRepo::job_for_episode`, as segments.rs:165 does):
   - a `queued` or `running` job: `entry_matched(pending, Some(duration_ms), None)`. When the job ends, it calls `analysed_from` or `match_episode`;
   - anything else (no job, `done` with its fingerprint pruned, `failed`, `unsupported`, or analysis disabled): `entry_matched(unmatched, Some(duration_ms), None)`.

   `unmatched` is not terminal. `entry_matched` checks only state and key, so a job created a moment later by the segments request still upgrades the entry when it ends. Nothing stays `pending` without a live job, so the startup sweep stays bounded.
4. **A fingerprint exists:** `align_copies(&CopyInput{analysed}, &CopyInput{entry}, &P)`.
   - `None` gives `unmatched`.
   - `is_identity()` gives `identical`.
   - Otherwise the entry is `aligned`, with `alignment = {pieces, copy_slots}`, mapped from the `CopyAlignment` as `new_copy` (copies.rs:240) maps them.

   Nothing is written to `episode_copies`, and `primary_slots` are never computed.
5. **Clean up.** For S3, remove the temp file.

All match writes go through `entry_matched(id, key, …)`. That write applies only to a ready row with the same key. The matcher's jobs are sequential, so the post-download match and a later `match_episode` never overwrite each other. A stale result (a reset, a re-download) is dropped.

An entry left `unmatched` by a transient fingerprint or read error stays `unmatched` until the next analysis of that episode ends, or until it is downloaded again after eviction. That is accepted: the file still plays, without markers.

**Worst case.** A 4-hour episode (about 230 MB at 128 kbit/s) must be downloaded and stored in full before playback starts. That takes roughly 10–60 s on a home connection, and "Play from the publisher" is always offered. The match runs after playback has started. On a Raspberry Pi it can take minutes for a long episode, and the markers appear when it ends.

**Startup sweep.**
1. Every file in `<cache dir>/tmp/` is removed.
2. `preparing` rows are re-enqueued; a row that does not fit is marked `failed: busy`.
3. `pending_matches()` rows (ready, still `pending`) are sent to the matcher queue one at a time, behind its bound. On disk they are read from their stored file, on S3 through `read_to_temp`.

**The analysis and the cache** (Scope, steps 7 and 8). In `worker.rs` `process`, after `load_target`:
1. **Read an entry.** With the cache on, call `cache.analysis_input(episode_id, tmp/analysis-in-<job_id>)`. If it returns `(entry, path)`, fingerprint `path` with `fingerprint_file` instead of downloading.
   - The claim, its budget gate and the private-feed rules are unchanged. The entry belongs to the same podcast row as the job, so it never crosses feeds. Only the download is replaced.
   - The job's `content_length` and `etag` come from the row. No bytes are accounted.
   - On S3 the read-back is one transfer of at most `max_episode_mb` into `tmp/`, on the analysis worker's existing slot. It replaces the publisher download of the same size, and the temp file is removed after the fingerprint.
   - When the job ends `done`, call `analysed_from(entry.id, &entry.storage_key, duration_ms)`.
2. **Or download and keep.** Otherwise call `download_and_fingerprint(…, keep)`, with `keep = Some(cache.analysis_tmp(job.id))` when the cache is on and `None` when it is off. Byte accounting is unchanged.
   - When the job ends `done` and `kept` is `Some`, call `cache.adopt(episode_id, kept, &target.url, content_type, etag, content_length, bytes, duration_ms)`. The extension comes from `url_extension(&target.url)`, and the MIME from `safe_mime`.
   - When the job ends `done` without a kept file, call `cache.match_episode(episode_id)` when the cache is on.
   - Any other end (a failure, a retry, results dropped as no longer current) removes the kept file.
3. **Adopt.** `adopt` stores the file under a fresh key and calls `adopt_entry`.
   - Adopted: the entry is ready and `identical`, with `requested_by` NULL, then the eviction loop is woken.
   - Not adopted, because a player's download is `preparing` or an entry is already `ready`: the stored object is deleted, then `match_episode` re-matches the existing entry against the new analysis. A `preparing` entry is matched by its own download job when it ends.
   - A store error is logged with the episode id, the kept file is removed, and nothing else changes.

Space in flight for the analysis is at most one kept file per analysis worker (`RPODDER_ANALYSIS_WORKERS`), each up to `max_episode_mb`, in `tmp/`. The startup sweep removes leftovers.

### Eviction (`cache/mod.rs`)

One pass runs at a time (a `tokio::sync::Mutex`). A pass runs every 15 minutes, when woken after a ready entry, and through `run_eviction(now)` in tests.

The guard: an entry used in the last 10 minutes is never deleted for space. The player touches its entry every 5 minutes while it plays.

1. **Expire.** Delete `entries_to_expire(now − retention_days)`: entries unused past retention, plus rows whose episode was deleted.
2. **Space.** Loop over `evictable_entries(now − 10 min, 100)`, least recently used first. Delete one entry while either condition holds:
   - the total `bytes` exceeds `max_bytes`;
   - `free_bytes()` is `Some` and below `low_space_bytes` (which is > 0), and fewer than 20 entries were deleted for low space in this pass.

   The loop stops when neither holds, or when no evictable entry is left.
3. **Warning.** If step 2 deleted anything, write `state.cache_warning`: `{"at": rfc3339, "deleted": n, "freed_bytes": n, "reason": "max_gb" | "low_space", "still_low": bool}`.
   - The reason is the condition that triggered the first deletion.
   - It also logs a `warn!` with the counts.
   - A pass that deletes nothing leaves the warning alone.
4. **Failed rows.** `delete_failed_entries(now − 1 day)`. Failed rows have no object.

Deleting an entry deletes the object first, then the row (`delete_entry(id, key)`). A failed object delete keeps the row for the next pass.

When something other than the cache fills the disk, low-space eviction keeps giving space back, 20 entries per pass, until the cache is empty. That is the cache's purpose, and the warning shows `still_low`.

Space in flight is not counted against `max_gb`. That is at most 2 downloads, plus up to 4 S3 temp files waiting for the matcher, each up to `max_episode_mb`. On disk the stored file is renamed, not copied, so a file never occupies twice its size.

### Web

`api.ts`:
```ts
export type CacheView = { state: 'off' } | { state: 'none' } | { state: 'ready'; id: string; url: string; expires_at: string | null; match: 'identical' | 'aligned' | 'unmatched' | 'pending' }
  | { state: 'preparing'; id: string; received: number; total: number | null } | { state: 'failed'; id: string; error: string };
export async function prepareCached(podcastUrl: string, episodeUrl: string): Promise<CacheView | { state: 'busy' } | null>;  // POST; 429/503 → busy; other errors → null
export async function findCached(podcastUrl: string, episodeUrl: string): Promise<CacheView | null>;                        // GET lookup
export async function getCached(id: string): Promise<CacheView | null>;                                                     // 404 or error → null
export interface SettingField { value: number; config: number; source: 'config' | 'admin'; min: number; max: number }
export interface AdminSettings { analysis: Record<string, SettingField>; cache: Record<string, SettingField>; fixed: Record<string, string | number | boolean> }
export async function getAdminSettings(): Promise<AdminSettings | null>;
export async function putAdminSettings(patch: { analysis?: Record<string, number | null>; cache?: Record<string, number | null> }): Promise<{ ok: true; settings: AdminSettings } | { ok: false; field?: string; error: string }>;
export interface AdminCache { backend: 'off' | 'disk' | 's3'; problem: string | null; where: string | null; entries: number; bytes: number;
  preparing: number; oldest_used: string | null; free_bytes: number | null; limits: { retention_days: number; max_bytes: number; low_space_bytes: number };
  warning: { at: string; deleted: number; freed_bytes: number; reason: 'max_gb' | 'low_space'; still_low: boolean } | null }
export async function getAdminCache(): Promise<AdminCache | null>;
// getSegments(podcastUrl, episodeUrl, durationS = 0, probe = null, cacheId: string | null = null) adds &cache=
// SegmentsResponse gains `cache_entry?: true`.
```

`GET /api/admin/cache` returns `AdminCache`.
- `backend`, `problem` and `where` come from `state.cache_status`.
- The counts are zero when `cache` is `None`.
- `free_bytes` is null for S3.
- `problem` is null or one of:
  - `"S3 settings incomplete: endpoint, bucket, access key and secret key are required"`;
  - `"The cache directory cannot be created or written"`;
  - `"Unknown cache backend"`.

`cacheLogic.ts` (pure, tested):
- `progressText(v)`:
  - with a total: `"Preparing the episode · N%"`, where N = floor(received·100/total), clamped to 0–99;
  - without a total: `"Preparing the episode · X MB"`, where X = round(received/2^20);
  - with nothing received: `"Preparing the episode"`.
- `needsRefresh(v, now)`: true only for a ready view with a non-null `expires_at` within 2 minutes of now.
- `nextPollMs(elapsedMs)`: 1000 for the first 30 s, then 3000.
- `CACHE_GIVE_UP_MS`: 20 minutes.

`player.svelte.ts`:
- New reactive fields: `preparing: { received: number; total: number | null } | null` and `cacheError: string | null`.
- New private fields: `#cacheId: string | null`, `#wantPlay: boolean`, the poll timer and the heartbeat timer.
- `reset()` and `close()` clear the timers and the fields. Every timer callback checks the load generation (`#gen`).

`#wantPlay` is the play intent while the file is not loaded yet:
- `#load` sets it from `opts.autoplay`;
- `toggle()` flips it while `preparing` is set (Space or the keyboard; the button is replaced by the ring);
- `playFromPublisher()`, `reset()` and `close()` clear it.

When `auth.episodeCache` is true:
1. **Unlock audio in the gesture.** This applies inside the user gesture, with autoplay only:
   - call the existing `#mute()` (player.svelte.ts:551), set `a.src = SILENT_MP3`, then `a.play().catch(() => {})`;
   - this unlocks the element in WebKit without contacting the publisher;
   - the element stays muted through `#positionMuted` until the existing `#finishPositioning` (player.svelte.ts:612) calls `#restoreVolume`. Every path below ends in today's positioning, so the volume comes back on each one: the cached file, the publisher, and `off`.
   - `SILENT_MP3` is a 50 ms silent MP3 `data:` URI. It is generated once with ffmpeg in Docker (`-f lavfi -i anullsrc=r=44100:cl=mono -t 0.05 -c:a libmp3lame -b:a 32k`) and embedded as a base64 constant. Any valid short MP3 works.
   - A restore (autoplay off) skips this step.
   - The web UI has no CSP today, so `data:` and the S3 origin load in `<audio>`. The player never sets `crossOrigin`.
   - Verified in Chrome; the user checks WebKit by hand on Safari and iOS.
2. **Ask for the entry.** Call `prepareCached(ep.podcastUrl, ep.url)`:
   - `off` or null: today's path (`chooseSource`, the publisher URL), assigned in place of the silent clip;
   - `ready`:
     - set `#cacheId`, then `a.src = view.url` and `this.#src = a.src`;
     - if `#wantPlay`, call `#mute()` and `a.play()`; the element was unlocked by step 1;
     - continue with today's positioning (the lookup race, `#startAt`);
     - fetch the segments with `cacheId`;
   - `preparing`: set `preparing = { received, total }`, then poll `getCached` on the `nextPollMs` schedule. When the entry is ready, continue as for `ready`;
   - `failed`, or polling for longer than `CACHE_GIVE_UP_MS`: set `cacheError = error`;
   - `busy`: set `cacheError = 'busy'`.
3. **The publisher escape.** `playFromPublisher()` cancels the polling, clears `#cacheId`, and runs today's path for this load. It is shown while preparing and on an error. "Try again" calls `#load` again. Up next and autoplay go through the same `#load`.
4. **Restore after a reload.** Call `findCached`:
   - `ready`: load the file, paused;
   - anything else: today's publisher path, paused. The next Play goes through step 2.
5. **Heartbeat.** While a cached file plays, `getCached(#cacheId)` runs every 5 minutes.
   - A ready answer touches the entry.
   - With `needsRefresh`, the player also sets the fresh URL and seeks back to the position.
   - A null answer is ignored, and playback goes on.
6. **Media error while playing a cached file.** Call `prepareCached`, a POST that re-checks the object:
   - `ready`: set the URL, seek to the last position, and resume if it was playing;
   - `preparing`: show the preparing state, and resume at the position when it is ready;
   - anything else: today's error row.

   A second media error on the same entry shows the error row. `<audio>` exposes no HTTP status.
7. **Markers.**
   - While `#cacheId` is set, `#maybeAskCopy` (player.svelte.ts:502) returns false at once. The publisher-copy report (`/me/copies`, probe, `shouldAskCopy`) never runs for a cached file.
   - A response with `cache_entry: true` bypasses `durationMatches`. This covers a browser that estimates the length of a VBR MP3 differently.
   - A response without `cache_entry` while `#cacheId` is set means the server ignored the id (for example after eviction and a re-download). The markers then follow today's `durationMatches` check, with no copy report.
   - While `copy.status` is `pending`, the existing `shouldPoll` loop keeps polling `/me/segments`.

Rapid episode switching can leave downloads running on the server for skipped episodes.
- Each download holds one of its starter's 2 slots until it ends, so a third switch within that time gives "busy" and the publisher escape. This is accepted.
- Joining another user's download takes no slot.

`MiniPlayer.svelte`:
- **Preparing:** a ring with `role="progressbar"` replaces the play button. It carries `aria-valuenow` and `aria-valuemax` when there is a total, and is otherwise indeterminate. The title line reads `progressText`, and a "Play from the publisher" text button follows.
- **Failed:** "Couldn't prepare the episode", "Try again", "Play from the publisher".

The seek bar stays disabled (`loading`) while preparing.

### Admin page (`web/src/routes/admin/+page.svelte`)

Data loads in the existing `$effect` with a `browser` guard, alongside `getAnalysisAdmin`.

**Audio analysis card.** It gains a "Limits" form with one number input per analysis name:
- each input has its label, `min` and `max` from GET, a hint for its special values, a "set here" or "from configuration" note, and a Reset link that sends `null`;
- a Save button sends the changed names;
- a 400 shows its message under the named field.

**"Episode cache" card** (new):
- the backend and `where`, or `problem`;
- a usage bar, `bytes` against `limits.max_bytes`;
- the entry count, the number preparing, the oldest use, and the free disk space (disk only);
- the `warning`, when present, as a notice: "Deleted N episodes (X GB) on <date> because <the size limit was exceeded | the disk was almost full>", plus ", and the disk is still almost full" when `still_low`;
- the limits form, with the same pattern; low space is hidden for S3.

This is functional markup in the existing classes. The graphics get the impeccable pass (step 9). `bun run build` must stay clean.

## UX flow

1. **Play, already cached.** The user presses Play. The element is unlocked silently, POST answers ready, playback starts from the cached file, and the segments come by entry id. This is the usual case for new episodes, because their analysis already added the file, and for anything another user has played.
2. **Play, first time on the instance** (an old episode never analysed or played, or one evicted since).
   - POST answers preparing, and the ring fills: "Preparing the episode · 35%". This takes a few seconds for a typical episode, and up to about a minute for a 4-hour one.
   - Playback starts as soon as the file is stored.
   - The markers appear when the match ends: seconds later, or minutes on a Pi for a long episode.
   - "Play from the publisher" plays at once, as today.
3. **Another user during the download.** Their POST answers preparing with the same progress, and their playback starts when the file is stored.
4. **Reload.** The restore looks the entry up. It is ready, so the player shows paused at −5 s, as in phase A.
5. **The admin.** The admin opens `/admin` and sees, for example, 12.4 GB of 20 GB and 38 episodes. Changing the max to 40 GB and saving takes effect at the next pass: within 15 minutes, or at the next ready entry.
6. **Low space.** Free space falls below 2 GB. The next pass deletes up to 20 of the least recently used entries, and the card shows the warning.

## Auth & ownership

- `/api/2/me/cache*` sits in `require_auth_layer`.
- Entries have no owner. Access is the access to the episode:
  - any authenticated user may use an entry of a public podcast, which keeps "Sempre" true for previews;
  - for a private feed, only subscribers may use an entry;
  - the check runs on POST and on the lookup (`find_episode`), and on every GET by id and every audio request (`episode_access`);
  - an unknown, malformed or refused id gives 404.
- A private feed's podcast row is its exact feed URL. Users with different tokens have different podcast rows, and so different entries. An entry is therefore shared only among subscribers of the same feed URL.
- An S3 presigned URL already handed out stays valid for up to 6 hours after an unsubscribe. This is accepted.
- A presigned URL is a bearer link for 6 hours. It can end up in the browser history of the user who received it.
- `/api/admin/settings` and `/api/admin/cache` sit in `require_admin_layer`. `problem` and `where` never carry keys.
- The disk audio route serves only a safe audio or video MIME type, with `Content-Security-Policy: sandbox` and `nosniff`, so a hostile enclosure cannot run script on rpodder's origin.
- One user's plays can evict entries others use least recently. The instance targets 1–10 trusted users, and per-user quotas are out of scope.

## gpodder compatibility

- No gpodder route changes.
- `/api/2/me/segments` gains an optional parameter, and existing calls behave as before.
- Episode actions are unchanged. The web player's positions refer to the cached file, as each client's positions refer to the copy that client downloaded. After an eviction, a re-downloaded file may be a different ad variant, so a saved position can be off by the difference. That is already the case today for DAI feeds.

## Data & migrations

- Migrations 014 and 015 run on both databases. They are idempotent (`IF NOT EXISTS`) and have `.down.sql` files.
- No backfill.
- Dropping the tables in a down migration orphans any stored objects. That is accepted for development.

## Privacy

- Object keys carry only a UUID and an extension.
- The bucket is private, and each presigned URL names one object.
- Feed, enclosure and S3 URLs never reach logs. Errors use `without_url()` and the entry id, and request traces log only rpodder's own paths.
- Nothing reaches the public directory, toplists, search or suggestions.
- The views never say who started a download.
- Analysis results already show to every subscriber of a podcast, and the user accepted that an analysis can now come from a file someone else played.

## Build variants & footprint

- **No web UI:** with `--no-default-features` the cache module builds; it does not touch `web_ui.rs`.
- **No audio analysis:** without `audio-analysis`, files are downloaded, stored and played, and stay `pending`, so there are no markers.
- **Dependencies:** `hmac` and `sha2` (already in the lockfile), `libc`, and the tower-http `fs` feature. There is no S3 SDK.
- **Raspberry Pi:**
  - the analysis downloads exactly what it downloads today, and with the cache on it also writes that file to `tmp/` while decoding (disk) or uploads it afterwards (S3);
  - the cache fills with every analysed episode (new episodes and backfill), bounded by `max_gb`, retention and low space. An analysed episode nobody plays is among the first evicted, because its `last_used_at` is its analysis time;
  - one streaming download per episode on a first play that the analysis did not cover, then one decode on the single cache thread after playback has started;
  - on disk, no second copy of the file;
  - when the analysis uses an entry, no download and no second decode;
  - `match_episode` decodes at most one entry per analysed episode.
- **Queries:** the eviction queries and the per-user preparing count are indexed. `cache_usage` is an aggregate over the entries table, run once per admin page load, which is accepted for this scale.

## Failure modes

| What breaks | What the user sees | API |
|---|---|---|
| Cache off or misconfigured; episode not analysable or not from a feed | Today's direct playback; the admin card shows the problem | `{"state":"off"}` |
| 2 downloads already started by this user | "Couldn't prepare the episode" (busy) + Play from the publisher | 429 |
| Queue full | Same | 503 |
| Download fails / too large | "Couldn't prepare the episode" + Try again / Play from the publisher | `failed` view |
| S3 unreachable on upload | Same, `failed: store`; the temp file is removed | |
| S3 unreachable on the presence check | Treated as present; if the object really is gone, the player gets a media error, and its POST re-checks | |
| Presigned URL near expiry | The heartbeat refreshes it ahead of time | GET |
| Object missing (evicted while paused, cache wiped) | On the media error, POST re-prepares; the player resumes at the position | POST |
| Server restart or job lost while preparing | The startup sweep or the next POST/GET re-enqueues; the player keeps polling for up to 20 minutes | |
| Episode not analysed yet | Plays the file; the markers appear after the analysis, which uses this file | `match: pending` |
| The analysis cannot keep its file (write error, S3 PUT fails, decoder stopped early) | Nothing visible: the analysis result stands, and the first play downloads the file | |
| The analysis and a player's download race on one episode | The player's entry wins; the analysis's object is deleted and the entry is matched | |
| No analysis possible (pruned, failed, disabled, unsubscribed podcast) | Plays the file, markers hidden | `match: unmatched` |
| Alignment fails, or a transient read error during the match | Plays the file, markers hidden until the next analysis or re-download | `match: unmatched` |
| Stale or foreign entry id on `/me/segments` | Today's duration-matched markers; no copy report | no `cache_entry` |
| Episode or podcast deleted | The entry is removed at the next pass | |
| Unsubscribed from a private feed | 404 for that user; the entry stays for other subscribers (a handed-out S3 URL lasts up to 6 h) | 404 |
| Publisher sends a non-audio Content-Type | The file is served as `application/octet-stream` (or the type from its extension), never as HTML | |
| Invalid admin value | Error under that field, nothing saved | 400 with `field` |
| Low disk space | Up to 20 least recently used entries deleted per pass; admin warning, flagged if still low | |

## Verification criteria

**Rust, repos.** `both!` tests in `analysis_repo.rs`, run on SQLite always and on PostgreSQL with `RPODDER_TEST_PG_URL`:
- `instance_settings_apply_and_list`: sets and removes in one call; a failing call (a bad user id in `by`) writes nothing. SQLite runs with foreign keys on (lib.rs:364).
- `cache_entry_claim`:
  - an insert gives started;
  - a second claim by another user gives not started, with no limit check;
  - `failed`, then claim, gives started, with `requested_by` the new user;
  - `ready` with `reset_ready` gives started and a new key;
  - `ready` without it gives not started;
  - concurrent claims of the same episode give exactly one started;
  - on SQLite only: a third episode while the user has 2 preparing gives `LimitReached`, while another user's claim of the same third episode succeeds.
- `cache_entry_guards`:
  - `entry_ready`, `entry_failed`, `entry_matched` and `delete_entry` with a stale key change nothing (`entry_ready` and `entry_matched` return false);
  - `entry_matched` moves an `unmatched` entry to `identical`;
  - the alignment JSON round-trips.
- `cache_entry_adopt`: no row gives true, with ready, `identical` and `requested_by` NULL; a `failed` row gives true and is replaced; a `preparing` or `ready` row gives false and is unchanged.
- `cache_eviction_queries_and_usage`:
  - `evictable_entries` order and limit;
  - `entries_to_expire`: the state filter, and that it includes a NULL episode;
  - `delete_failed_entries`;
  - an episode delete sets `episode_id` NULL, and a user delete sets `requested_by` NULL;
  - two rows with a NULL episode coexist.

**Rust, `src/tests/admin_settings.rs`:**
- `settings_config_then_admin_override_then_reset`;
- `settings_put_validates_all_or_nothing`: a `state.*` key, an unknown group, `1.5`, an out-of-range value; `-1` and `0` accepted for `daily_mb`; an empty patch gives 200 with no write;
- `analysis_worker_reads_live_settings`: a PUT of `daily_mb` changes the cap the next claim checks;
- non-admin 403, anonymous 401.

**Rust, `src/tests/episode_cache.rs`.**

Setup:
- `TestApp::with_cache(tempdir)`: the disk backend, and a site served like `tests/analysis/worker.rs` `serve_site`;
- audio from `rpodder_audio::testkit`: the episode from `podcast_a()`, and a variant made with `insert_clip(wav, 60.0, &melody(9, 20.0))`.

Preparing and sharing:
- POST gives 202, then polling gives ready;
- concurrent POSTs give one download (the site's request counter);
- a second user's POST on a ready entry gives the same id and no download;
- a second user's POST during the download gives preparing with the same id and takes no slot;
- the lookup GET returns `none`, then the ready view, without starting a download;
- `/me` reports `episode_cache: true`, and false without the cache.

Audio route:
- a Range request gives 206 with `Content-Security-Policy: sandbox` and `nosniff`;
- anonymous gives 401; a malformed id gives 404; a deleted file gives 404;
- a site that answers `Content-Type: text/html` for the enclosure gives a file served as `audio/wav`, from its `.wav` extension.

Access:
- a private feed without a subscription: POST, GET by id and audio all give 404;
- after unsubscribing, GET by id gives 404 for that user, and the entry still serves a remaining subscriber.

Limits and failures:
- too large gives `failed: too_large`, and a POST after a failure gives started again;
- a third episode while the user has 2 preparing gives 429;
- the cache off gives `{"state":"off"}`;
- a presence check that fails (a `#[cfg(test)]` hook making `presence` return `Unknown`) keeps the entry ready and starts no download.

Recovery:
- a ready row whose file was deleted: POST re-prepares, with a new key;
- a stale preparing row (not active): GET re-enqueues;
- the startup sweep re-enqueues `preparing`, re-matches a `ready` `pending` entry, and clears `tmp/`;
- a row deleted during the download: no object is left.

The analysis fills the cache:
- an episode analysed with the cache on: an entry exists, ready and `identical`, with `requested_by` NULL; a POST answers ready with no new fetch (by the counter), and `/me/segments?cache=` gives the analysed segments with `cache_entry: true`;
- with the cache off, the analysis keeps nothing and `tmp/` stays empty;
- a job that fails (a 404 enclosure) or whose results are dropped leaves nothing in `tmp/` and no entry;
- a player's entry already `ready` when the analysis ends: no second entry, the analysis's object is deleted, and the existing entry is re-matched;
- `pump` with `keep`: a body that ends normally keeps the file byte for byte; a decoder that closes the channel early, or a truncated body, keeps nothing (unit tests in `pipeline.rs`).

Matching:
- an unanalysed episode played first: the entry is ready and, with the job the segments request created, `pending`; the analysis then reads it (no second download, by the counter), and the entry becomes `identical` through `analysed_from`, with no matcher decode;
- an episode analysed before the cache was on (its fingerprint stored, no entry) and the variant as the enclosure: the player's download becomes `aligned`, and `/me/segments?cache=<id>` returns the translated segments with `cache_entry: true`. The episode's analysed segments and its `episode_copies` rows are unchanged;
- a done job with its fingerprint removed: the entry becomes `unmatched`;
- no job at all: the entry becomes `unmatched`; after a segments request creates the job and it ends, the entry becomes `identical` or `aligned`;
- a stale result is dropped: a matcher job for an old key after a re-prepare writes nothing;
- `/me/segments?cache=` with an unknown id, or an entry of another episode, returns exactly the response without the parameter, with no `cache_entry` field.

Eviction, through `run_eviction(now)`:
- retention;
- an episode deleted;
- `max_gb`, with LRU order and the 10-minute guard;
- low space with `set_free_bytes`, the cap of 20 per pass, and `still_low`;
- the warning is written only when something was deleted;
- failed rows are cleaned.

**Rust, `cache/s3.rs` and `cache/mime.rs`:**
- S3, against an in-test fake S3 (an axum router):
  - PUT, HEAD (200, 404, and 500 twice giving `Unknown`), DELETE (204 and 404), and GET to a file;
  - the retry once on 500;
  - the presigned URL carries the expected `X-Amz-*` parameters and verifies against an independent SigV4 recomputation in the test, with the same key and date.
- `safe_mime`: audio and video kept; `text/html` and `image/svg+xml` replaced; the extension fallback; `application/octet-stream` otherwise.
- A key with a hostile extension cannot leave the cache dir: the extension is at most 5 alphanumerics and the path is built from a UUID.

**Rust, core.** `translate_pieces` is covered by the existing `copy_tests`, which now go through `EpisodeCopy::translate`.

**Web.** `cacheLogic.test.ts` covers `progressText` (with and without a total, received 0, the clamp to 99), `needsRefresh` (null `expires_at`, the 2-minute boundary) and `nextPollMs`.

**Docker E2E, `tests/docker/tests/16_episode_cache.sh`.**

Setup:
- `docker-compose.yml` adds `RPODDER_CACHE_BACKEND: ${RPODDER_CACHE_BACKEND:-off}` to the sqlite and release services, and `run-integration.sh` exports `RPODDER_CACHE_BACKEND=disk`;
- the cache dir is `/app/data/cache`, inside the existing data volume, which the project-scoped `down -v` already removes;
- `RPODDER_ALLOW_PRIVATE_FEEDS` is already true there, and `MediaFetcher::new` follows the same global private-address setting as the feed fetcher;
- a second user comes from the admin API, as `10_session_revocation.sh` does.

The run, against `/feed/jingle-dai` (WAV, Range):
1. Subscribe, and wait until ep1 is analysed. Read the mock's `/stats` fetch count.
2. POST the entry: it is already ready, with `match: identical`, because the analysis added its file. `/stats` shows no new fetch.
3. `/me/segments?cache=<id>` returns segments with `cache_entry: true`.
4. A Range GET of `/audio` gives 206.
5. The second user's POST gives the same id, ready, and `/stats` still shows no new fetch.
6. Check the admin cache numbers (one entry, its bytes).
7. A settings PUT, then GET; a bad value gives 400.

The `aligned` path (a DAI variant downloaded for a player) is covered by the in-crate tests; the E2E cannot remove a stored file from inside the test container.

Both profiles run, with `COMPOSE_PROJECT_NAME=rpodder-e2e`. The postgres profile, plus the `both!` tests with `RPODDER_TEST_PG_URL`, is the gate for the new SQL on PostgreSQL.

**S3 against rustfs, manual, with the dedicated key:**
- an analysed episode lands in `rpodder-cache` on its own;
- an old episode played for the first time is prepared and stored;
- the presigned URL plays in the browser, and anonymous access gives 403;
- a heartbeat refresh works;
- a second user plays the same object.

**Browser walkthrough (Chrome MCP), on The Daily, a DAI feed:**
- a new, analysed episode plays at once from the cache, with its markers;
- an old episode: the preparing ring, playback, then the markers once matched;
- a reload restores from the cached file, with no download started;
- a second account plays it at once;
- "Play from the publisher" works;
- the admin card numbers, warning and limits form.

## Plan

1. Migrations 014 and 015 on both databases, plus the lists in `rpodder-db/src/lib.rs`.
2. The core types, `translate_pieces`, the 2 traits, the impls on both databases, and the repo tests.
3. `settings.rs`, its wiring, and the analysis readers (worker, scheduler, routes) on live settings; the admin settings routes and tests.
4. `rpodder-feed`: the listener User-Agent, and the TODO URL fix.
5. `cache/`:
   - the store (disk, and S3 with the fake-S3 tests) and `safe_mime`;
   - `download_to_file`, `fingerprint_file` through the extracted `fingerprint_reader`, and `keep` in `download_and_fingerprint`;
   - the download queue, the matcher, `adopt`, the startup sweep and eviction.
6. The routes and their wiring, with the in-crate tests:
   - the user routes, `segments?cache=` with `translate_with` and `episode_access`;
   - the admin cache route and the `/me` flag;
   - the analysis worker: `analysis_input`, the kept download, then `analysed_from`, `adopt` or `match_episode`.
7. Web: `api.ts`, `auth` (the flag), `cacheLogic.ts` with tests, the player and MiniPlayer, and the admin forms and card (functional).
8. The E2E `16_episode_cache.sh` and the compose env; the docs and the CLAUDE.md table.
9. **Impeccable pass** on the admin settings forms, the Episode cache card and the player's preparing and failed states, once the code works (the user's request).
10. `/eg-precommit-review` with ponytail on every round; the E2E; the rustfs check with the dedicated key; the browser walkthrough.

## Out-of-scope follow-ups

- The PWA and offline playback.
- Per-user quotas.
- An admin "delete all copies" action.
- A public endpoint for presigned URLs.
- Refreshing entries when the publisher replaces a file.
- Prefetching entries for Up next (phase C).
- `RPODDER_ANALYSIS_WORKERS` and the start delay as run-time settings.
