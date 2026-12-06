# Image cache: rpodder serves the covers itself (revision 11)

Revision 11 records what implementation found: the feed-rs 3 gaps under "Parser", `episode.json`'s `cover_url` for the episode page, `insert_setting_if_absent`'s `now`, decode limits on the reader, `external_covers` over a `Vec`, the generalised `SettingsPatch`, the always-shown Images section, the E2E file number, line citations refreshed against `eae770a`, and two pre-commit review fixes (the 302 rule without `Sec-Fetch-Dest`, and the backoff re-check in the fetch task).

## Why

On the :3011 test instance, YouTube's image CDN (`yt3.googleusercontent.com`) answered the browser 429 with an HTML body. Chrome blocked the logos with `ERR_BLOCKED_BY_ORB`, while curl from the same host got 200. Two podcast pages lost their logo, one of which had shown it before. `Cover.svelte` retries after 2 s and 8 s, which does not help against a 429.

Hotlinking is fragile, and it tells third-party CDNs who looks at which podcast. Owner decision, 2026-12-05: "Obviously everything that can be cached needs to be cached." Scope answers:
- podcast logos, episode covers and Podcast Index search results;
- always on, resized;
- add mygpo's `scaled_logo_url`;
- episode covers, which do not exist yet, are part of the same feature.

## Scope

In:
- **The cache and its route.** A server-side image cache with one public route, `GET /api/2/images/{mac}?u=<source>&w=<size>`.
  - It fetches the source once through the SSRF-safe `MediaFetcher`, re-encodes it at two sizes (160 and 600 px, never upscaled), stores both and serves them.
  - It stores on disk under `RPODDER_IMAGES_DIR` (default `./data/image-cache`), or in the episode cache's S3 bucket under `images/` when `RPODDER_CACHE_BACKEND=s3`.
- **Podcast logos everywhere the web shows them.**
  - Web-only structs carry rpodder's URL in place of the original.
  - The gpodder `PodcastResponse` keeps `logo_url` as is and gains two fields:
    - `scaled_logo_url`: absolute, 160 px, only when `RPODDER_BASE_URL` is set;
    - `cover_url`: a web field, relative.
- **Episode covers.**
  - The parser reads the item's image (rule under "Parser").
  - A new column `episodes.image_url`.
  - Web-only episode structs gain `cover_url`.
  - The player, the mini player, the episode details panel and Continue listening prefer the episode cover and fall back to the podcast cover.
  - Episode list rows and Up next rows keep showing the podcast cover, as today; neither renders a cover per episode.
- **Podcast Index results** (search, combined search and trending): `ExternalPodcast.logo_url` becomes rpodder's URL.
- **Limits.**
  - `images.max_mb` and `images.retention_days` in Server settings, with env defaults, and an hourly eviction loop.
  - A new "Images" card in Server settings shows the two limits and the usage.

The image cache is independent of the episode cache:
- the `cache.enabled` switch does not affect it;
- it runs when `RPODDER_CACHE_BACKEND` is `off`.

Out (follow-ups):
- prefetching covers from the feed updater;
- a backfill of episode covers for feeds that keep answering 304 (see "Episodes" under footprint);
- refreshing a cover whose publisher replaced the image at the same URL (it changes when the entry is evicted or expires, and a browser keeps the old one for up to 7 days);
- a Status-page lamp;
- decoding AVIF and SVG sources (they fail, and the route redirects the browser to the original);
- provider icons (already served by rpodder);
- chapter images;
- covers in gpodder episode JSON (mygpo has none);
- a per-host fetch budget;
- honouring mygpo's `scale_logo` parameter.

## Stored format

JPEG (quality 80) for opaque images and PNG for images with transparency, all pure Rust. This is the owner's decision of 2026-12-05. The alternatives were lossy WebP through libwebp, which needs a C build in the multi-arch image, and lossless WebP, which gives larger files than JPEG. A 600 px cover is about 40–80 KB, a 160 px one about 6–10 KB. Both variants of a source share one format.

## Configuration

| Env var | Default | Setting key (DB override) | Range |
|---|---|---|---|
| `RPODDER_IMAGES_DIR` | `./data/image-cache` | none | — |
| `RPODDER_IMAGES_MAX_MB` | `512` | `images.max_mb` | 16–100000 |
| `RPODDER_IMAGES_RETENTION_DAYS` | `90` | `images.retention_days` | 1–365 |

- MB means MiB (`1 << 20` bytes), as `GIB` is `1 << 30` in settings.rs:37.
- `config.rs` fields: `images_dir: String`, `images_max_mb: u64`, `images_retention_days: u32`.
- The two `Setting`s copy the shape of `cache.max_gb` (settings.rs:136: `key`, `min`, `max`, `get`, `set`).

Disk layout:
- `<RPODDER_IMAGES_DIR>/images/<hash>-<w>.<ext>` holds the variants. The disk store is rooted at `RPODDER_IMAGES_DIR` and the keys carry the `images/` prefix, the same keys as on S3.
- `<RPODDER_IMAGES_DIR>/tmp/` holds temp files, on the same filesystem so the disk store's rename works.

The temp folder is used on both backends and emptied at start-up.

`RPODDER_IMAGES_DIR` must not equal `RPODDER_CACHE_DIR`, because both start-up sweeps empty `<dir>/tmp`. A subdirectory such as `/app/data/cache/images` is fine.
- **The check** runs when `RPODDER_CACHE_BACKEND` is `disk` or `s3`, since the episode cache uses `<cache_dir>/tmp` on both.
- **The comparison** is lexical: `std::path::absolute` of each path, normalised by `components()`, so `./data/cache` and `data/cache/` match. Symlinks are not resolved.
- **A clash** is any of: the two paths are equal; the images dir is inside `<cache_dir>/tmp` (`Path::starts_with`); the cache dir is inside `<images_dir>/tmp`. Each start-up sweep would otherwise empty the other's files.
- **On a clash,** `from_config` returns no cache, with the problem "RPODDER_IMAGES_DIR must not equal RPODDER_CACHE_DIR or sit inside either one's tmp folder".

The disk backend assumes one replica, like the disk episode cache. The rows are shared through the database, but the files are not. With several replicas, use S3; each replica would otherwise refetch the files it lacks.

## Surfaces touched

- **New module `crates/rpodder-server/src/images/`:**
  - `mod.rs`: `ImageCache`, `from_config`, `new`, the URL helpers;
  - `fetch.rs`: fetch, decode, resize, encode, `ImageError`, and a `#[cfg(test)] pub(crate) panic_on_decode: AtomicBool` field on `ImageCache` (false from `new`), read before the blocking decode starts and checked at its start, for the panic test. A field, not a static, so parallel tests with their own caches never see it;
  - `evict.rs`: `run_eviction` and `spawn_eviction`.

  The handler goes in `routes/images.rs`.
- **`state.rs`:** `AppState.images: Option<Arc<ImageCache>>` and `AppState.images_problem: Option<String>`. Every `AppState { .. }` literal in the tests gets `images: None, images_problem: None`; the compiler lists them.
- **`cache/mod.rs`:** extract the backend choice from `EpisodeCache::from_config` (cache/mod.rs:227-276) into
  ```rust
  pub(crate) fn s3_store_from_config(cfg: &AppConfig) -> Result<Option<S3Store>, String>
  ```
  - It returns `Ok(None)` when the backend is not `s3`.
  - It returns `Err(problem)` with the existing `PROBLEM_S3` text when S3 settings are missing or invalid.
  - `EpisodeCache::from_config` keeps its behaviour by calling it.
- **`cache/store.rs`:**
  - `pub fn image_key(hash: &str, width: u32, ext: &str) -> String` returns `images/<hash>-<width>.<ext>`;
  - `pub async fn read_bytes(&self, key: &str, max: u64) -> anyhow::Result<Option<Vec<u8>>>`:
    - disk reads the file, and S3 does a GET;
    - `Ok(None)` when the object is missing (disk `NotFound`, S3 404);
    - `Err` past `max` bytes or on any other error;
    - unit tests next to the existing disk and S3 mock tests.
  - `check_key` already accepts the `images/` prefix.
  - The episode cache never lists the bucket or the directory: its sweeps are driven by DB rows (`cache/mod.rs:348`). So it never touches `images/` objects, and its usage is summed from its own rows.
- **`main.rs`:**
  - build `ImageCache::from_config` after `LiveSettings` and next to `EpisodeCache` (main.rs:229-237);
  - add the public route `GET /api/2/images/{mac}` outside every auth layer and outside the directory group, so `public_directory = false` does not hide it;
  - call `images.spawn_eviction()` when the cache is on.
- **`config.rs`:** the three fields above.
- **`settings.rs`:**
  - two `Setting`s, `images.max_mb` and `images.retention_days`;
  - `GROUPS: [&str; 3]` gains `"images"`, and `SETTINGS: [&Setting; 13]`; the existing `keys_are_unique_and_in_known_groups` test (settings.rs:442) covers the new keys, and any test that counts the settings or the groups moves with them;
  - an `ImageLimits { max_bytes: u64, retention_days: u32 }` carried by `Effective` and read with `LiveSettings::images()`, like `cache()`;
  - `state.*` rows are already skipped by `effective` (settings.rs:350-354), so the signing key never reaches the admin API.
- **`routes/admin_settings.rs`:**
  - `AdminSettings` (admin_settings.rs:51) gains `pub images: Group`. `view()` (admin_settings.rs:72) gets a third vector and routes by group with `"cache" => cache, "images" => images, _ => analysis`; without the new arm the two image settings would land in the Analysis card. `GET /api/admin/settings` therefore returns `images: {max_mb: {value, config, source, min, max}, retention_days: {…}}`, and the card's limits, defaults and Reset come from there, as for the other cards.
  - The PUT (admin_settings.rs:115) accepts `{"images": {"max_mb": int|null, "retention_days": int|null}}`; its doc comment names the new group. The existing patch loop already resolves a key through `SETTINGS` by group and name, so only the comment and the tests change.
  - `GET /api/admin/images` returns only what the settings endpoint lacks: `{"on": bool, "problem": string|null, "backend": "disk"|"s3"|null, "where": string|null, "usage": {"images": i64, "bytes": i64}}`.
    - `on` is `state.images.is_some()`;
    - `backend` and `where` come from the running cache and are `null` when it is off: `where` is `RPODDER_IMAGES_DIR` on disk, or `<endpoint>/<bucket>/images/` on S3, built the way `AdminCache.where` is (admin_settings.rs:166); never a key;
    - `problem` is `state.images_problem`;
    - `usage` comes from `image_usage()` either way (a DB error gives 500, as the cache card's endpoint does);
    - when `on` is false, the card shows the problem above the limits, which stay editable, as the cache card does.
  - `usage.images` counts ready sources, and `usage.bytes` sums `bytes` over every row that still has files (see "Data").
  - `src/tests/admin_settings.rs` gains the images group in its GET shape and PUT round-trip.
- **`rpodder-core`:**
  - `Episode.image_url: Option<String>`. Every other place that builds an `Episode` (providers sync, tests) sets `None`; the compiler lists them.
  - `compute_content_hash` (types.rs:50) appends, after `self.mimetype.hash(&mut h)`, `if let Some(u) = &self.image_url { u.hash(&mut h); }`. Episodes without an item image feed the hasher exactly as before and keep their stored hash.
  - `LatestPlay.episode_image_url: Option<String>`.
  - In `types.rs`, `ImageSource` and `ImageUsage`, as defined under "Data".
  - A new `ImageRepo` trait in `repo.rs`, which makes 22 traits (the base already had 21; CLAUDE.md said 20).
  - `InstanceSettingsRepo::insert_setting_if_absent`.
  - `own_feeds.rs`: `FeedBase::as_str` and `FeedBase::serves`, defined under "Construction", with unit tests next to the existing `FeedBase` tests.
- **`rpodder-db`:**
  - `ImageRepo` and `insert_setting_if_absent` in `postgres.rs` and `sqlite.rs`.
  - `e.image_url` added to every episode SELECT column list and row struct, and to both `EpisodeRepo::update` statements:
    - SQLite: sqlite.rs:997, 1133, 1151, 1219, 1914 (favorites) and `sqlite_upnext.rs:25`;
    - PostgreSQL: postgres.rs:926, 995, 1034, 1052, 1113, 1827 (favorites) and `postgres_upnext.rs:25`;
    - every other `FROM episodes` list a grep finds. The analysis queries (`*_analysis.rs`) map into `EpisodeCandidate`, not `Episode`, and need no change.

    A missed list fails at run time with a missing column, which the repo tests catch on SQLite and the E2E on PostgreSQL.
  - `latest_plays` (lib.rs:363):
    - `e.image_url AS episode_image_url` in the inner select and `episode_image_url` in the outer `SELECT` list;
    - `SqliteLatestPlayRow` (sqlite.rs:1422) and its mapper (sqlite.rs:1405);
    - the PostgreSQL mapper (postgres.rs:1300).
  - `020_images` and `021_episode_image` appended to `MIGRATIONS` (lib.rs:441), and their SQLite down files added at the top of `migrations_down_then_up` (lib.rs:761).
  - **Numbering.** The numbers are fixed when `am/image-cache` is branched: the next two free numbers after the highest file in `migrations/` at that point (020 and 021 today). If another branch lands the same number first, rename this branch's files and their `MIGRATIONS` entries before merging. A migration that has shipped in a release is never renamed or edited.
- **Migrations:** `migrations/{postgresql,sqlite}/020_images.{up,down}.sql` and `021_episode_image.{up,down}.sql`.
- **`rpodder-feed/src/parser.rs`:** `ParsedEpisode.image_url: Option<String>`.
- **`feed_updater.rs:540-565`** (where parsed episodes are copied onto `Episode` before `EpisodeRepo::update`; the `mimetype` copy is line 552): copy `image_url`.
- **Response builders:**
  - `routes/directory.rs:1058`: `podcast_to_response(p, url_hint, images: Option<&ImageCache>)` sets `cover_url` and `scaled_logo_url`.
    - Its four callers pass `state.images.as_deref()`: directory.rs:365, 604 and 1113 (inside `podcasts_to_responses`), and subscriptions.rs:700.
    - The struct-update literals at directory.rs:363 and 602 and subscriptions.rs:723 (which swaps in the tokened link on `add`) inherit both fields through `..`.
    - No other code sets them.
  - `EpisodeListItem` (directory.rs:381, built from `Episode` rows at directory.rs:580) gains `cover_url`.
  - `EpisodeResponse` (directory.rs:77, `episode.json`) gains `cover_url` too, for the episode page: `episode_row` (directory.rs:697) adds `e.image_url` to both SELECTs and `EpRow` (directory.rs:685) gains a ninth field.
  - `routes/episodes.rs:480` (`PlayItem`): `impl From<LatestPlay> for PlayItem` (episodes.rs:493) becomes `fn play_item(p: LatestPlay, images: Option<&ImageCache>) -> PlayItem`, which sets `podcast_logo_url = cover_for(images, p.podcast_logo_url.as_deref())` and `cover_url = cover_for(images, p.episode_image_url.as_deref())`. Its two callers (episodes.rs:526 and 553) pass `state.images.as_deref()`.
  - `routes/up_next.rs:214` (`UpNextItem`): the closure at up_next.rs:209 already has `state`; it sets `podcast_logo_url` through `cover_for` and gains `cover_url = cover_for(images, e.episode.image_url.as_deref())`.
  - The provider RSS generator (`providers/feed.rs:429`) keeps the original `logo_url`: a feed sent to podcast clients points at the publisher's image.
  - `routes/providers.rs`: every `logo_url` at lines 94/143, 129 (the strip), 187/264 and 457/487.
  - `ExternalPodcast`, through one helper, `external_covers(images: Option<&ImageCache>, list: Vec<ExternalPodcast>) -> Vec<ExternalPodcast>` (it takes and returns the list, which fits the handlers' `map` chains). It is called by:
    - the `trending` handler (directory.rs:151);
    - `search_all`, on `CombinedSearchResponse.external` (directory.rs:175, handler at 181);
    - `search_external` (directory.rs:160).

    In each, it runs on the final list, just before the response is built.

    The `podcast_index.rs` client stays stateless.
  - Unchanged, because they carry URLs only: `/subscriptions/*` (JSON, OPML, txt), `/api/2/subscriptions/*` and episode actions.
- **Dependencies (rpodder-server):** one new direct dependency, `image = { version = "0.25.2", default-features = false, features = ["jpeg", "png", "gif", "webp"] }`. 0.25.2 is the first release with `ImageDecoder::orientation`; Cargo picks the latest 0.25 patch.
  - `hmac`, `sha2`, `rand` and `urlencoding` are already direct dependencies.
  - Hex encoding is a five-line `to_hex` in `images/mod.rs`, with no `hex` crate.
  - Single-flight uses `tokio::sync::watch`, so no `futures` crate is needed.
- **Web:**
  - `api.ts`:
    - `PodcastInfo` (the TypeScript `PodcastResponse`) gains `cover_url?: string`;
    - `EpisodeListItem` and `PlayItem` gain `cover_url?: string`;
    - the up next item type gains `cover_url?: string`;
    - `AdminSettings` (api.ts:1186) gains `images: Record<string, SettingField>`, `SettingsGroup` (api.ts:1191) becomes `'analysis' | 'cache' | 'images'`, `SettingsPatch` becomes `Partial<Record<SettingsGroup, Record<string, number | null>>>` so the save code needs no per-group branch, and `isAdminSettings` checks the new key;
    - `getAdminImages()` for `GET /api/admin/images`.
  - `Cover.svelte`: `w` from its size, `apiUrl` (api.ts:8) applied to rpodder URLs, and a third retry for them (see "UX flow").
  - The `<Cover>` call sites, file by file:

    | File | Today | After |
    |---|---|---|
    | `routes/+page.svelte:97`, `routes/discover/+page.svelte:152,222,243`, `discover/toplist/+page.svelte:33`, `discover/tag/[tag]/+page.svelte:67`, `discover/podcast/+page.svelte:366` | `podcast.logo_url` (`PodcastInfo`) | `podcast.cover_url` |
    | `routes/subscriptions/+page.svelte:275` | `sub.info?.logo_url` | `sub.info?.cover_url` |
    | `routes/discover/+page.svelte:122` (`SearchProviderPodcast`), `:172` and `discover/trending/+page.svelte:102` (`ExternalPodcast`) | `podcast.logo_url` | unchanged: the field is rewritten by the server |
    | `ProviderCard.svelte:244,314` | `row.logo_url` | unchanged: rewritten by the server |
    | `UpNextList.svelte:252` | `item.podcast_logo_url` | unchanged: rewritten by the server |
    | `ContinueListening.svelte:61` | `r.item.podcast_logo_url` | `r.item.cover_url ?? r.item.podcast_logo_url` |
    | `EpisodeDetails.svelte:69`, `MiniPlayer.svelte:164,179,298` | `ep.imageUrl` | unchanged: `imageUrl` now prefers the episode cover |

    The rule behind the table is the type of the `{#each}` source: `PodcastInfo` moves to `cover_url`, and every other type keeps its field. After the change, no markup reads `PodcastInfo.logo_url`.
  - **`imageUrl`.** The places that set it:
    - `upNextLogic.ts:51` and `ContinueListening.svelte:81` set `item.cover_url ?? item.podcast_logo_url`.
    - `routes/discover/podcast/+page.svelte:469` (the Play button) sets `ep.cover_url ?? podcast.cover_url`.
    - The episode page, `routes/discover/episode/+page.svelte`, applies the same rule: its cover (line 162) and its Play button (line 183) use `episode.cover_url ?? info?.cover_url`.
    - `player.svelte.ts:732` and `playerLogic.ts:124` only copy or store it and need no edit, apart from the MediaSession line below.
    - `positions.ts:61`, the reverse mapping into a local `PlayItem`, is unchanged: it puts `imageUrl` into `podcast_logo_url` and leaves `cover_url` undefined. So Continue listening shows the same image the player had.
    - A stored `imageUrl` (`playerLogic.ts:124`) may be an old hotlink or a URL signed with a rotated key. Both fall back to Cover's retries and the letter tile, and the next play from a list stores a fresh URL. This is accepted.
  - **MediaSession** (`player.svelte.ts:805`): absolutize first with `new URL(apiUrl(ep.imageUrl), location.origin).href` when `imageUrl` starts with `/`, then apply `isSafeMediaUrl`, which calls `new URL(url)` and would reject a relative URL. The artwork keeps the 600 px URL (no `w`).
  - `ServerSettings.svelte`: the Images card, built with `limitsForm` like the analysis and cache cards, from the approved board.
  - `/api` is already proxied by `vite.config.ts`.
- **Docs:**
  - `CLAUDE.md` (config table, a "Image cache" design note, and "20 traits" becomes 22: the base already had 21);
  - `CHANGELOG.md`, an "Unreleased" entry;
  - `docs/ARCHITECTURE.md` (the same count);
  - `docs/src/getting-started/configuration.md`;
  - `docs/src/api/directory.md` (`scaled_logo_url`, `cover_url`);
  - `docs/src/api/admin.md` (`/api/admin/images`);
  - `docs/API_REFERENCE.md`;
  - a new page `docs/src/admin-guide/images.md`, added to `mkdocs.yml`;
  - `docs/src/admin-guide/server-status.md`, which describes Server settings (line 5): one sentence naming the Images section and linking to `images.md`;
  - `deploy/helm/rpodder/values.yaml`, a comment for `RPODDER_IMAGES_DIR`:
    - with the data volume on, images persist under `/app/data/image-cache`;
    - with it off (PostgreSQL), they are refetched after a restart;
    - `/app/data/cache/images` shares the cache volume.
- **E2E:**
  - `tests/docker/mock-rss.py`:
    - serves `/logo.png` and `/logo-broken` (always 429);
    - `/feed/static` points its channel `<itunes:image>` and its first item's `<itunes:image>` at `/logo.png`;
    - a new `/feed/broken-logo` has one episode and a channel `<itunes:image>` at `/logo-broken`;
    - a new `/feed/image-later` has one episode with no item image, until `POST /image-later/on` is called; from then on the same item carries an `<itunes:image>` at `/logo.png`. `/reset` turns it back off. The switch is explicit, so a background update between the test's steps cannot flip it early;
    - `/stats` counts `logo` and `logo_broken`.
  - A new `tests/docker/tests/23_images.sh` (the highest on the base is `22_episode_page.sh`).

## Interfaces

### Construction

```rust
pub struct ImageCacheParts {
    pub db: Arc<Db>,
    pub settings: Arc<LiveSettings>,
    pub store: Store,
    pub dir: PathBuf,             // RPODDER_IMAGES_DIR; tmp/ lives here
    pub fetcher: MediaFetcher,
    pub key: [u8; 32],
    pub base: Option<FeedBase>,   // AppState.feed_base: one normalisation of RPODDER_BASE_URL
}

impl ImageCache {
    /// Empties <dir>/tmp (creating it) and checks it is writable.
    pub async fn new(parts: ImageCacheParts) -> anyhow::Result<Arc<Self>>;
    /// The cache, or None plus the reason (also logged at error) when the S3
    /// settings are broken, the dir equals cache_dir, the key cannot be read
    /// or written, or `new` fails. The reason names the setting, never a value.
    pub async fn from_config(cfg: &AppConfig, db: Arc<Db>, settings: Arc<LiveSettings>, base: Option<FeedBase>) -> (Option<Arc<Self>>, Option<String>);
}
```

`AppState` gains `images: Option<Arc<ImageCache>>` and `images_problem: Option<String>`. `FeedBase` (own_feeds.rs:24) gains two methods:

```rust
/// The base without a trailing '/', e.g. "https://rp.example.com" or "https://h/rp".
pub fn as_str(&self) -> &str;
/// True when `url` parses and has the base's scheme, host and port, and its path
/// equals the base path or starts with the base path followed by '/'.
/// A base path of "/" matches every path on that origin.
pub fn serves(&self, url: &str) -> bool;
```

`serves` compares parsed URLs, so `https://rp.example.com.evil.net/x.png` and `http://host.docker.internal:30051/x` do not match a base of `https://rp.example.com` or `http://host.docker.internal:3005`. The pass-through rule uses `serves`, and `scaled_logo_url` uses `as_str`.

`from_config` takes these steps:
1. **Store.** `s3_store_from_config(cfg)`: on `Ok(Some(s3))`, a `Store::S3`; on `Ok(None)`, `Store::Disk(DiskStore::new(&cfg.images_dir))`; on `Err`, `None`. There is no fallback to disk.
2. **Key.** The signing key, as below.
3. **Fetcher.** `MediaFetcher::new(&listener_user_agent())`. It follows the global `RPODDER_ALLOW_PRIVATE_FEEDS` switch, which the E2E compose sets to reach mock-rss.
4. **Build.** `new`.

Tests call `new` directly with a `DiskStore` in a tempdir, `MediaFetcher::with_private(ua, true|false)` and a fixed key.

### Signing key

`from_config` first calls `insert_setting_if_absent("state.image_key", "\"<64 hex chars>\"", now)` with 32 random bytes from `rand`, then reads the row back through `all_settings` and decodes the hex. Every replica therefore shares the first key written, and a restart keeps it. The key is never logged or returned.

```rust
/// Inserts the row only when the key is absent; never overwrites.
fn insert_setting_if_absent(&self, key: &str, value: &str, now: DateTime<Utc>) -> impl Future<Output = Result<()>> + Send;
```
- `now` binds `updated_at` on both backends, as `set_setting` does, so the repo stays clock-free.
- PostgreSQL: `INSERT INTO instance_settings (key, value, updated_at, updated_by) VALUES ($1, $2, $3, NULL) ON CONFLICT (key) DO NOTHING`.
- SQLite: `INSERT OR IGNORE INTO instance_settings (key, value, updated_at, updated_by) VALUES (?, ?, ?, NULL)`.

Deleting the row rotates the key on the next start. URLs already in browser caches then stop working until the next page load.

### URL helpers

- **`mac`** = `hex(HMAC-SHA256(key, source_url))[..32]`, 128 bits.
- **`ImageCache::cover_url(&self, source: &str) -> String`** returns `/api/2/images/{mac}?u={urlencoding::encode(source)}`.
  - `urlencoding::encode` encodes everything except `A-Z a-z 0-9 - . _ ~`, so every reserved character, including `+`, `&`, `#`, `=` and `%`, is encoded. The route's `Query` decodes it back to the exact string that was signed.
  - It returns the source unchanged when the source:
    - does not parse with `Url::parse`, or its scheme is not `http` or `https` (this covers `data:` URIs);
    - is longer than 1024 characters, which keeps the encoded URL under about 3 KB and well inside the 8 KB request-line limit of common reverse proxies;
    - is served by rpodder itself, `base.serves(source)`.
- **`cover_for(images: Option<&ImageCache>, source: Option<&str>) -> Option<String>`** is the free helper the builders call:
  - `None` for an empty or missing source;
  - the source unchanged when `images` is `None`.
- **`scaled_logo_for(images, source) -> Option<String>`** returns `base.as_str()` + `cover_url(source)` + `&w=160`. It returns `Some` only when the cache has a base and `cover_url` produced one of our URLs; otherwise the field is omitted.

### Route `GET /api/2/images/{mac}?u=&w=` (HEAD too)

The route is registered even when `state.images` is `None`; it then answers **404** with `Cache-Control: no-store`. The query is read as `Query<HashMap<String, String>>`, so a missing parameter never becomes an extractor 400. The checks run in this order:

1. **Signature.** When `u` is missing, longer than 1024 characters, or its HMAC is not `mac` (constant-time compare, `hmac::Mac::verify_truncated_left`), the answer is **404** with `Cache-Control: no-store`, no body and no fetch. The route is not a fetcher for URLs rpodder never emitted, and a bad `w` cannot be probed without a valid signature.
2. **Width.** A missing `w` means 600. Any value other than `160` or `600` gives **400** with `Cache-Control: no-store`.
3. **Lookup.** It computes `hash = hex(sha256(u))` and reads the `ImageSource` row.
   - A database error gives **503** with `Cache-Control: no-store`.
   - A failed `touch_image` (steps 4 and 5) is logged at `warn` and does not change the answer.
4. **A ready row.** It reads `image_key(hash, w, ext)` with `read_bytes(key, 2 MiB)`.
   - **`Some(bytes)`:** **200** with:
     - `Content-Type`: `image/jpeg` or `image/png`, from `ext`;
     - `Content-Length`;
     - `Cache-Control: public, max-age=604800, stale-while-revalidate=86400`;
     - `X-Content-Type-Options: nosniff`.

     There is no ETag and no 304. HEAD is the same without the body; axum serves HEAD from the GET route.
   - **`None` (the object is missing, for example a wiped disk or another replica's file):** the request continues as "absent" (step 6). The fetch's upsert overwrites the row.
   - **`Err`:** **503** with `Cache-Control: no-store`, and the row stays. The 2 MiB cap cannot cut off one of our own files: the largest output is a 600×600 RGBA PNG, at most 600 × (600 × 4 + 1) bytes plus headers, about 1.45 MB. So `Err` means a store failure (or a foreign object under `images/`, which expiry removes), not a file that needs refetching.
   - On the `Some` path, `last_used_at` is touched when it is older than one hour. The `None` path needs no touch: the fetch's `image_ready` or `image_failed` sets `last_used_at`.
5. **A failed row with `next_attempt_at` in the future:** **302** with `Location: <u>` and `Cache-Control: public, max-age=300`, no body. The browser then loads the publisher's image itself, as it did before this feature. Its `last_used_at` is touched when it is older than one hour.
   - This is the owner's decision of 2026-12-06: a cover the server cannot fetch (429, SVG, AVIF, over 4096 px or 10 MiB, a private address) falls back to the hotlink instead of the letter tile. Only those covers reveal the viewer to the publisher's CDN.
   - **Only for image loads.** The 302 is sent only when the request carries `Sec-Fetch-Dest: image`, or has no `Sec-Fetch-Dest` and an `Accept` that contains `image/` but not `text/html`. Browsers send `Sec-Fetch-*` only to trustworthy origins, so on a plain-HTTP instance a tab opened on the link has none, and its navigation `Accept` (`text/html,…,image/avif,image/webp,…`) names image types too; it always names `text/html`, which an image load's `Accept` never does (found in the pre-commit review). Any other request (a link opened in a tab, `curl` without such an `Accept`) gets **404** with `Cache-Control: public, max-age=300`. Anyone who can add a feed can get a signed URL for any http(s) address, so without this rule the route would be a redirector on the instance's own domain, usable for phishing; an `<img>` cannot navigate the page. Every response of the route carries `Vary: Sec-Fetch-Dest, Accept` so a shared cache does not mix the two answers.
   - **`Location`** is `Url::parse(u)` serialised (the `url` crate percent-encodes or drops what a header cannot carry), so it equals `u` for an ordinary URL. `cover_url` signs only http(s) sources of at most 1024 characters without control characters (a source with one is passed through unsigned). If `HeaderValue::from_str` still fails, the answer is 404 `no-store`.
   - A gpodder client following `scaled_logo_url` usually sends neither header and gets the 404; it falls back to `logo_url`, which it already has.
   - When the original fails in the browser too, Cover shows the letter tile as today.
6. **The row is absent, or failed and due.** The request joins or starts the fetch for `hash` (below) and waits for it for at most **3 s**. The wait is short because a browser on HTTP/1.1 (a Raspberry Pi on plain `:3005`) has about 6 connections per origin, and every waiting cover holds one that the page's own API calls need.
   - The fetch task reads the row again before fetching and returns at once when the source is backing off: a request that read "absent" just before another fetch of the same source failed would otherwise fetch it a second time inside the backoff. A ready row is fetched again, since that is how a missing object is refetched.
   - Done and ready: serve as in step 4, once. If that read is `None` again (another replica's disk, or eviction racing the serve), the answer is **503** with `Retry-After: 2` and `Cache-Control: no-store`, with no second fetch.
   - Done and failed: answer as in step 5 (302 to the original).
   - Still running after 3 s, or not started because the queue is full: **503** with `Retry-After: 2` and `Cache-Control: no-store`.

HEAD follows the same steps, so a HEAD on a cold source also starts its fetch.

**Single-flight and queue.** `inflight: std::sync::Mutex<HashMap<String, watch::Receiver<bool>>>` is keyed by `hash`.
- The first request for a hash inserts a channel and starts the fetch with `tokio::spawn`, unless 64 fetches are already in the map; then it answers 503 without starting one.
- The fetch belongs to the cache, not to the request, so a client that disconnects does not cancel it.
- A drop guard in the task sends `true` and removes the entry, however the task ends, including a panic.
- Waiters `timeout(3 s, rx.wait_for(|done| *done))` and then re-read the row.
- Two replicas may both fetch. This is harmless: the keys are deterministic and the upsert is by `source_hash`.

**Load.** Covers share the global `ConcurrencyLimitLayer::new(200)` (main.rs:795). That layer makes requests wait, it does not reject them, so a second waiting layer inside it would not protect the rest of the API.
- `ImageCache` holds `serving: Arc<Semaphore>` with 32 permits. The handler's first step, before the signature check, is `serving.clone().try_acquire_owned()`. When no permit is free it answers **503** at once, with `Retry-After: 2` and `Cache-Control: no-store`. The permit lives until the response is built.
- Cover requests therefore hold at most 32 of the 200 global slots, each for at most about 3 s, and a cold page cannot starve `/api/*` or `/health`.
- The 64-entry queue bounds the spawned work.
- Cover's retries pick up a cover that answered 503 once its fetch is done.
- When `state.images` is `None`, the handler answers 404 without a semaphore.

### Fetch, decode, encode (`images/fetch.rs`)

```rust
pub enum ImageError { TooLarge, Unsupported, NotImage, Forbidden, Status(u16), Timeout, Network, Internal }
```

`ImageError::code()` gives `too_large`, `unsupported`, `not_image`, `forbidden`, `http_429`/`http_4xx`/`http_5xx`, `timeout`, `network` or `internal`. Codes are what the logs and the `error` column hold.

`rpodder_feed::media::FetchError` maps as follows:
- `Forbidden(..)`, including a URL that `check_url` refuses (a private address, or a redirect to one), becomes `Forbidden`;
- `Status(s)` becomes `Status(s)`;
- `Http(e)` becomes `Timeout` when `e.is_timeout()`, else `Network`.

The 20 s outer timeout also gives `Timeout`.

- **Fetch.**
  - It waits for a permit of `Semaphore(4)`. The 20 s `tokio::time::timeout` starts after the permit, so queueing alone never fails a fetch.
  - The body is streamed and capped at 10 MiB; past that the code is `too_large`.
  - The `Content-Type` is a hint only. `not_image` is given when it starts with `text/` or is `application/json`, `application/xml` or `application/xhtml+xml` (an error page). Anything else, including `application/octet-stream` and `binary/octet-stream`, which S3 and some CDNs send for covers, goes to the decoder, and the sniffed format decides.
- **Decode.**
  - It waits for a permit of `Semaphore(1)` (an `OwnedSemaphorePermit`), then runs in `spawn_blocking`. The permit and the body move into the blocking closure, so they are released when the closure returns or unwinds, even if the async task that spawned it was dropped.
  - The decode has no timeout of its own. A `spawn_blocking` task cannot be cancelled, so a timeout would free only the waiter, which the 3 s wait already does. The size limits below bound the work: a 4096×4096 decode takes a few seconds on a Raspberry Pi.
  - A panic (`JoinError`) maps to `internal`.
  - The reader is `ImageReader::new(Cursor).with_guessed_format()`, then `reader.limits(Limits { max_image_width: Some(4096), max_image_height: Some(4096), max_alloc: Some(96 MiB) })`, then `into_decoder()`, which applies the limits as soon as the header is read (`ImageDecoder::set_limits` is a trait method a decoder may ignore, so the limits go on the reader); the 10000×10000 test proves the limits are applied. A 4096×4096 RGBA8 image is 64 MiB. A 16-bit image near the size cap reaches `max_alloc` (16-bit RGB at 4096×4096 is exactly 96 MiB, plus the decoder's row buffers) and may give `too_large`; that is accepted, as such covers are rare.
  - `LimitsExceeded` gives `too_large`. An unknown format, such as SVG, AVIF or HTML, gives `unsupported`.
  - The EXIF orientation is read with `decoder.orientation()` before `DynamicImage::from_decoder`.
  - An animated GIF uses its first frame, which is what `decode()` returns. An animated WebP is expected to do the same through `image-webp`; the animated-WebP fixture test pins it, and if the pinned version cannot decode it, the result is `unsupported` (lasting) and the letter tile.
  - 16-bit, grayscale and CMYK inputs are converted by `image`.
  - **Memory order.** The full-size image is used once: `thumbnail(600, 600)` is taken from it, `thumbnail(160, 160)` from the 600 result, and the full-size image and the body are dropped. Orientation (`apply_orientation`), the alpha scan and the `to_rgb8`/`to_rgba8` conversions then run on the two small images only. The peak is the decoded image (at most 64 MiB) plus the body (at most 10 MiB); everything after it is under 2 MiB. `imageops::thumbnail` writes the output directly, with no full-size intermediate.
- **Alpha.** The image has alpha when its colour type carries an alpha channel and at least one pixel of the 600 px variant has alpha below 255 (the scan runs on the 600 px image). A PNG whose alpha is fully opaque therefore becomes a JPEG. Both variants use the extension chosen this way.
- **Resize.**
  - `DynamicImage::thumbnail(w, w)`, keeping the aspect ratio, in the order given under "Memory order". The box is square, so a rotation applied afterwards keeps both sides within `w`.
  - When the longer side is already at most `w`, the image keeps its size.
  - The small result is converted with `to_rgb8` (JPEG) or `to_rgba8` (PNG).
- **Encode.** JPEG quality 80 (`JpegEncoder::new_with_quality`), or PNG with default compression.
- **Store.**
  1. Write each variant to `<dir>/tmp/<uuid>`.
  2. Call `Store::put_file(image_key(hash, w, ext), tmp, mime)`.
  3. Call `image_ready(hash, ext, total_bytes, now)`.
  4. A drop guard deletes every temp file that is still there, on success, on error, and when the task is dropped. The disk store has renamed its temp files by then; the S3 store leaves its temp files for the guard to delete.
- **Failure.** The fetch task gets `prev_attempts` from the row the route read, which is 0 when there was no row. It computes `next_attempt_at = now + backoff(class, prev_attempts + 1)` and calls `image_failed(hash, code, next_attempt_at, now)`. The returned `attempts` is used only for the log line; a concurrent fetch on another replica can make the two differ by one, which is harmless. The backoff depends on the code:
  - transient (`http_429`, `http_5xx`, `timeout`, `network`): 5 min, 15 min, 1 h, then 6 h;
  - lasting (`too_large`, `unsupported`, `not_image`, `forbidden`, `http_4xx`, `internal`): 6 h, 24 h, then 72 h.
- **Privacy.**
  - Log lines carry `hash` and the code only.
  - A `MediaFetcher` error is logged by its code, never with `{}` on the request or the URL.
  - The source URL is not stored in the database.

### Parser

feed-rs 3 puts an item's `<itunes:image href>` into `entry.media[*].thumbnails` (feed-rs `parser/itunes.rs:44`), next to MediaRSS `<media:thumbnail>`. `ParsedEpisode.image_url` is, in order:
1. the first `entry.media[*].thumbnails[*].image.uri` that is http(s), walking `entry.media` and then each object's `thumbnails` in the order feed-rs returns them. An item with both `<itunes:image>` and `<media:thumbnail>` gets whichever feed-rs lists first; both are the publisher's cover for that item, so no further rule is needed, and the test pins the order feed-rs 3 gives;
2. the first `entry.media[*].content[*]` with an `image/*` content type and an http(s) URL that is not the item's `media_url`;
3. `None`.

An image-only item, whose image became its `media_url` (parser.rs:76-100), gets no cover from that same image.

**What feed-rs 3 drops** (found while writing the tests; rev 10 assumed every tag lands in `thumbnails`):
- It emits an item's iTunes media object only when that object is not empty: it needs an `<itunes:title>`, `<itunes:summary>` or similar text beside `<itunes:image>`; `<itunes:duration>` does not count. A bare `<itunes:image>` on an item is lost.
- It keeps an item-level `<media:thumbnail>` only when the item also has a `<media:content>`. A thumbnail beside a plain `<enclosure>` is lost.
- Measured on 100 chart feeds (the ad eval corpus list, fetched live on 2026-12-05): 96.7% of the items that carry an image tag get a cover; 6 feeds lose all their item covers, and their episodes show the podcast cover, as before this feature.
- The tests pin both gaps (`a_bare_itunes_image_is_dropped_by_feed_rs`), so a feed-rs upgrade that fixes them shows up. A raw-XML fallback pass is a follow-up, not part of this change.
- The E2E mock therefore puts an `<itunes:title>` beside each item's `<itunes:image>`.

The real-feed check: parse `https://feeds.megaphone.fm/RCS6570791877` in an ignored test (`megaphone_real_feed`), which prints the number of episodes, how many have media, audio and `image_url`, and the image hosts (never a full URL). The expected result is the same episode count and media URLs as before the change. The `image_url` count is printed, not asserted, because it depends on the publisher. On 2026-12-06: 3109 episodes, 3109 with audio, 200 with `image_url`.

### Data

Migration `020_images` creates `image_sources`, one row per source URL (SQLite types in brackets):

| column | type | notes |
|---|---|---|
| `id` | UUID PK [TEXT] | v7 |
| `source_hash` | TEXT NOT NULL UNIQUE | sha256 hex of the source URL |
| `state` | TEXT NOT NULL | `ready` or `failed` |
| `ext` | TEXT | `jpg` or `png`, set when ready |
| `bytes` | BIGINT NOT NULL DEFAULT 0 [INTEGER] | both variants together |
| `error` | TEXT | error code, never a URL |
| `attempts` | INTEGER NOT NULL DEFAULT 0 | |
| `next_attempt_at` | TIMESTAMPTZ [TEXT] | |
| `fetched_at` | TIMESTAMPTZ [TEXT] | null until the first success |
| `last_used_at` | TIMESTAMPTZ NOT NULL [TEXT] | |
| `created_at` | TIMESTAMPTZ NOT NULL [TEXT] | |

- An index on `(last_used_at)`.
- Everything uses `IF NOT EXISTS`, and the down migration does `DROP TABLE IF EXISTS image_sources`.

Migration `021_episode_image` adds `episodes.image_url TEXT`:
- PostgreSQL: `DO $$ BEGIN ALTER TABLE episodes ADD COLUMN image_url TEXT; EXCEPTION WHEN duplicate_column THEN NULL; END $$;`
- SQLite: `ALTER TABLE episodes ADD COLUMN image_url TEXT;`. The runner already ignores "duplicate column" errors (rpodder-db/src/lib.rs:528-531).
- Down: `ALTER TABLE episodes DROP COLUMN IF EXISTS image_url` on PostgreSQL and `ALTER TABLE episodes DROP COLUMN image_url` on SQLite, as `002`–`004` already do.

In `rpodder-core/src/types.rs`:

```rust
pub struct ImageSource {
    pub id: Uuid,
    pub source_hash: String,
    pub state: String,              // "ready" | "failed"
    pub ext: Option<String>,        // Some when ready
    pub bytes: i64,
    pub error: Option<String>,
    pub attempts: i32,
    pub next_attempt_at: Option<DateTime<Utc>>,
    pub fetched_at: Option<DateTime<Utc>>,
    pub last_used_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}
pub struct ImageUsage { pub images: i64, pub bytes: i64 }  // images: ready rows; bytes: rows with ext set
```

`ImageRepo` is async like every other trait (`fn … -> impl Future<Output = Result<…>> + Send`), with both impls. Its SQL keeps the same text on both backends except for placeholders and timestamp binding.
- Timestamps bind as `DateTime<Utc>` on PostgreSQL and as `ts(now)` text on SQLite, as `sqlite_cache.rs` does, so the `last_used_at < ?` comparisons and `ORDER BY last_used_at` sort correctly as strings.
- `image_failed` is, on both backends (placeholders aside): `INSERT INTO image_sources (id, source_hash, state, bytes, error, attempts, next_attempt_at, last_used_at, created_at) VALUES ($1, $2, 'failed', 0, $3, 1, $4, $5, $5) ON CONFLICT (source_hash) DO UPDATE SET state = 'failed', attempts = image_sources.attempts + 1, error = excluded.error, next_attempt_at = excluded.next_attempt_at, last_used_at = excluded.last_used_at RETURNING attempts`. `image_ready` has the same shape, with `state = 'ready', ext = excluded.ext, bytes = excluded.bytes, attempts = 0, error = NULL, next_attempt_at = NULL, fetched_at = excluded.fetched_at, last_used_at = excluded.last_used_at` and no `RETURNING`. SQLite has `RETURNING` from 3.35; the SQLite bundled by sqlx is newer.
- A refetch whose result changes the extension (a ready `png` row whose object went missing, refetched after the publisher swapped in an opaque image at the same URL) overwrites `ext`, and any `png` file left behind is no longer referenced by a row; like any object without a row, it is accepted.
- `insert_setting_if_absent` writes `NULL` as a literal in the SQL for `updated_by`, so no typed bind is needed.

```rust
async fn image(&self, source_hash: &str) -> Result<Option<ImageSource>>;
/// Upsert ON CONFLICT (source_hash): state ready, ext, bytes, attempts 0, error null,
/// next_attempt_at null, fetched_at = last_used_at = now (id v7 on insert).
async fn image_ready(&self, source_hash: &str, ext: &str, bytes: i64, now: DateTime<Utc>) -> Result<()>;
/// Upsert ON CONFLICT (source_hash): state failed, attempts = attempts + 1, error = code,
/// next_attempt_at; ext and bytes are kept (null and 0 on insert), so eviction can still
/// delete the files a formerly ready row left; last_used_at = now. Returns the new attempts.
async fn image_failed(&self, source_hash: &str, code: &str, next_attempt_at: DateTime<Utc>, now: DateTime<Utc>) -> Result<i32>;
async fn touch_image(&self, source_hash: &str, now: DateTime<Utc>) -> Result<()>;
/// Rows of either state with last_used_at < before, oldest first.
async fn images_to_expire(&self, before: DateTime<Utc>, limit: i64) -> Result<Vec<ImageSource>>;
/// Rows with ext set (either state), least recently used first.
async fn evictable_images(&self, limit: i64) -> Result<Vec<ImageSource>>;
/// DELETE WHERE source_hash = ?; deleting a missing row is not an error.
async fn delete_image(&self, source_hash: &str) -> Result<()>;
async fn image_usage(&self) -> Result<ImageUsage>;
```

A failed fetch of a source whose files existed (step 4's missing object) turns the row into `failed` but keeps `ext`. Any file that remains is then deleted by expiry or size eviction, or overwritten by the next success, because the keys are deterministic. While the row is failed the route does not serve those files, even if one is still readable: the row says the source could not be fetched, and serving a half-present pair would be inconsistent. This is intended.
- `image_usage` returns `images` = the count of ready rows and `bytes` = the sum of `bytes` over all rows with `ext` set, in either state, so leftover files count against the cap.
- `evictable_images` returns rows with `ext` set, in either state, least recently used first.

### Eviction (`evict.rs`)

```rust
impl ImageCache {
    /// One pass, reading the limits from LiveSettings::images().
    pub(crate) async fn run_eviction(&self, now: DateTime<Utc>);
    /// Every hour, first run 10 minutes after start, like cache/evict.rs.
    pub fn spawn_eviction(self: &Arc<Self>);
}
```

`run_eviction` takes two steps; every replica runs it:
1. **Expiry.** Rows unused for `retention_days`, in batches of 100 from `images_to_expire(now - retention_days)`. For a row with `ext` set, in either state, delete both objects (`image_key(hash, 160|600, ext)`), then the row. For a row without `ext`, delete the row.
2. **Size.** Read `image_usage()` once. While `bytes` is above `max_bytes`, take a batch of 100 from `evictable_images`, delete the objects and rows, and subtract their `bytes`.

Error handling:
- The pass stops at the first object or row deletion that fails (logged), so a broken store cannot spin it. The next hourly pass retries.
- Deleting a missing object or a missing row is not an error, so two replicas can run the pass at once.

## API fields

- **`PodcastResponse` (gpodder):** gains `scaled_logo_url` and `cover_url`, both `Option<String>` and skipped when `None`. `logo_url` is unchanged. The change is additive; mygpo clients ignore unknown fields. mygpo's own scaled logo is 64 px; ours is 160 px.
- **Web-only fields replaced in place:** `PlayItem.podcast_logo_url`, `UpNextItem.podcast_logo_url`, the provider structs' `logo_url`, and `ExternalPodcast.logo_url`.
- **Episode covers:** `EpisodeListItem`, `PlayItem` and `UpNextItem` gain `cover_url`.

## UX flow

- **Viewing covers.** Every cover loads from `/api/2/images/…`. A new cover's first view waits for the server fetch, which usually takes under a second. If it takes more than 3 s, the route answers 503 and Cover retries. After that the browser serves the cover from its cache for 7 days.
- **Cover retries.**
  - Any other `src` keeps today's retries after 2 s and 8 s.
  - A `src` that starts with `/api/2/images/` retries after 2 s, 8 s, 30 s and 60 s, because a cold grid of 100 on a Raspberry Pi can take 30–60 s, and a request refused for lack of a serving permit starts no fetch until it retries.
  - In `Cover.svelte`, `RETRY_DELAYS_MS` (Cover.svelte:14) becomes a value derived from the original `src`: `[2000, 8000, 30000, 60000]` for rpodder URLs, `[2000, 8000]` otherwise.
  - The order in Cover is: test the original `src` for the `/api/2/images/` prefix, add `&w=160` when the size calls for it and the URL has no `w=`, then pass it through `apiUrl`.
  - A URL signed with a rotated key gets 404 `no-store` on each retry, four cheap requests before the letter tile; this is accepted.
  - A 302 within its 5 minutes is answered from the browser cache, so the retries cost nothing on rpodder.
  - After the last retry, Cover shows the letter tile.
- **When the server can't fetch a cover** (429, unsupported, too large, private address), the route redirects to the original, so the browser shows what the hotlink showed before. The server retries a transient failure after 5 minutes, and a lasting one after 6 hours.
- **Cover sizes.** Cover adds `&w=160` to a `src` that starts with `/api/2/images/` and has no `w=`, at sizes `xs`, `list`, `sm` and `md`. At `panel`, `lg` and `fill` it leaves the URL alone (600).
  - The boxes (Cover.svelte:32-39): `md` is 56 px, so 160 covers it up to a 2.85× screen; `panel` is 96 px (192 at 2×) and `lg` 144–160 px, which 160 would blur; `fill` is as wide as its column.
  - The grids (discover, tag, trending, subscriptions, provider rows) are `md`, so a cold grid of 100 loads about 1 MB, not about 6 MB. `panel` and `lg` show one cover per page.
  - Then Cover passes the result through `apiUrl` (api.ts:8), so a build with `VITE_API_BASE` loads covers from the API origin like every other call.
  - Any other `src` (a `data:` URI, or an original URL when the cache is off) is used unchanged.
- **Relative URLs.** The web gets relative `/api/2/images/` URLs in `cover_url` and in the rewritten fields, because every call in api.ts is root-relative plus `API_BASE`; the web is served at the root and does not support a path prefix today. A non-web consumer that needs an absolute URL uses `scaled_logo_url`, which carries `RPODDER_BASE_URL` including any path prefix, like the provider feed URLs.
- **Player.** It shows the episode cover, else the podcast cover. MediaSession artwork gets the absolute URL (`new URL(apiUrl(rel), location.origin)`) of the 600 px variant, which meets the usual MediaSession and PWA guidance of at least 512×512. The PWA PRD lives untracked in the `am/rpodder` worktree (docs/prds/rpodder-pwa-offline-episodes-2026-11-30.md) and has no service worker yet; how a future service worker caches `/api/2/images/` is a follow-up.
- **Server settings → Images**, a new section between Episode cache and Audio analysis, approved by the owner on 2026-12-06: boards `ImagesSettings` and `ImagesStates` on https://claude.ai/artifact/HMXR67urguST5SmSM3uxyR. It copies the Episode cache section of `ServerSettings.svelte`:
  - Title "Images" and the line "Podcast and episode covers this server keeps, so browsers never load them from other sites."
  - The storage line: the `HardDrive` icon and "Disk", or `Cloud` and "S3 object storage", then `where` in mono.
  - "Space used", then `formatSize(usage.bytes)` of `formatSize(max_mb × 2^20)` and the percentage, over a meter. The meter turns `--warning` at 100% or more, as the cache meter does (the cap is enforced hourly, so usage can pass it for a while). The meter's fill stops at full, but the percentage is not capped, so a card over the cap reads, say, "112%"; a non-zero usage under 1% reads "<1%".
  - The count: `usage.images` in brass mono followed by "image"/"images"; at zero, "No images yet".
  - The limits, through `limitsForm` with group `images`: "Keep unused images" (days, "An image nobody viewed for this long is deleted.") and "Maximum size" (MB, "Above it, the least recently viewed images are deleted."), with ↺ and "Set here; configuration: N." as for the other groups.
  - With `on: false`: the `problem` in a danger notice, then the limits; no storage line, meter or count.
  - When `GET /api/admin/images` fails: the storage line, meter and count are left out, and the limits still show.
  - The section is always shown: the outer `{#if showCache || showAnalysis}` wrapper of the settings sections goes, because the image cache is built into every binary and has no feature switch.
- **Without `RPODDER_BASE_URL`,** gpodder clients get no `scaled_logo_url`; the web is unaffected.

## Auth and ownership

- **The image route is public on purpose.** A browser `<img>` and the image loaders of gpodder clients send no Basic credentials.
- **The HMAC is the guard.** It makes URLs unguessable and limits the route to sources rpodder put in a response.
  - A failed source redirects to itself (step 5), only for image loads, so the route never sends a browser anywhere a response had not already linked as `logo_url`, and it cannot be used to navigate a page elsewhere.
  - Those sources come from feeds, and on a server with open registration any user can add a feed. So any user can make rpodder fetch and re-encode a public image of their choice, and anyone holding the cover URL can then load it without logging in.
  - This is accepted. The bounds that cap the abuse are:
    - 4 fetches and 1 decode at a time;
    - 10 MiB and 4096 px per image;
    - the 64-entry queue;
    - the size cap with LRU eviction;
    - one fetch per source until it expires.
  - A per-host budget is a follow-up.
- **Anonymous callers can start fetches too.** `trending`, `search_external` and `search_all` (directory.rs:151, 160, 181) are in the directory group, which is public unless `public_directory = false`. Every Podcast Index result gets a signed URL, so an unauthenticated caller can search, load the covers and make rpodder fetch and store them, which can push real covers out of the cache.
  - This is accepted, under the same bounds as above. An evicted cover costs one refetch on its next view.
  - An instance that does not want this sets `public_directory = false`, which puts those routes behind login.
  - Fetching external covers only for logged-in callers would need optional auth on the directory group; it is a follow-up if the abuse shows up.
- **SSRF.** `MediaFetcher`'s guard still applies: private addresses are blocked and every redirect hop is checked.
- **A URL reveals only `u`,** which the same response already shows as `logo_url`.
- **Admin routes.** `GET /api/admin/images` sits behind `require_admin_layer`, and the settings PUT is the existing admin route.

## gpodder compatibility

The change is additive only: `scaled_logo_url` (mygpo's name) and `cover_url`. `logo_url` keeps the publisher's URL. No path, status code or format changes. The `scale_logo` search parameter stays accepted and ignored.

## Privacy

- **Private feeds.** A private feed's logo gets a cover URL only in responses that already include the podcast, and private podcasts never reach the public directory, toplist or search. Whoever holds a cover URL can load that image without logging in. This is by design, since browsers send no credentials for images, and the image is the one the feed shows publicly to its subscribers.
- **Tokens in image URLs.** If a source image URL itself carries a token, it shows in `u`.
  - rpodder neither logs nor stores it. The `TraceLayer` logs the path only (main.rs:810).
  - It can appear in browser history and in a reverse proxy's access log, which are places `logo_url` did not reach before. The token is the publisher's image token, not a feed token.
- **Who fetches.** The server fetches from the publisher with an honest UA and no forwarded headers, and browsers stop contacting third-party CDNs, except for the covers the server could not fetch, which redirect to the original (route step 5).

## Build variants and footprint

- **Build variants.** Nothing depends on `web-ui`, so `--no-default-features` builds the route; the CI's existing `--no-default-features` build covers it.
- **Binary.** `image` with 4 codecs, pure Rust, adds about 1–2 MB.
- **Memory.**
  - The peak is one decoded image of at most 64 MiB (4096×4096 RGBA8) plus its body of at most 10 MiB, about 74 MiB, because orientation and conversions run after the downscale ("Memory order"). A typical 3000×3000 RGB cover peaks at about 26 MB plus its body.
  - Up to 4 bodies are being downloaded at once (40 MiB at worst), and the queue holds at most 64 fetch tasks, most of them waiting for a permit with no body yet.
- **Storage.** About 58 KB per source (both variants).
  - Podcast logos: 10,000 podcasts take about 600 MB.
  - Episode covers are fetched only when someone opens the player, the mini player, the details panel or Continue listening for that episode, so they add a few per active listener.
  - The default cap is 512 MiB, with LRU eviction.
- **Raspberry Pi.** One decode and four fetches at a time. A cold grid of 100 logos takes about 30–60 s to fill on a Pi; Cover's retries and the letter tile cover the gap. The eviction query is hourly and indexed.
- **PostgreSQL at scale.** Each image request costs one indexed lookup by `source_hash`. The HMAC costs microseconds per response item.
- **Episodes.**
  - When a feed answers 200, every item is parsed again, and an item that has an image gets a new hash and one update. So existing episodes gain their cover the next time their feed changes, usually with the next new episode. A feed that keeps answering 304 shows no episode covers until then (backfill is a follow-up).
  - The first 200 after the upgrade therefore updates every episode of that feed whose item has an image, once (new hash, one `UPDATE` each, `updated_at` bumped). The updater handles one feed at a time with its 500 ms pause between feeds, so this spreads across the normal update cycles; on a large PostgreSQL install it is one burst of updates per feed, spread over the next day or so.
  - Nothing reads `episodes.updated_at` in a sync or `since` query, so clients see no change.

## Failure modes

| What breaks | User sees | API |
|---|---|---|
| S3 settings broken, `images_dir` not writable or clashing with `cache_dir`, key row unreadable at start | covers hotlink as today; error log; the Images card shows the reason | helpers return the originals; the image route answers 404; `/api/admin/images` has `on: false` and `problem` |
| Source 429/5xx/timeout | the original, loaded by the browser (letter tile if that fails too); fetched again after 5 min, 15 min, 1 h, 6 h | 302 to `u`, `max-age=300` |
| Source SVG/AVIF/HTML | the original, loaded by the browser (an HTML page gives the letter tile) | 302 to `u` (`unsupported`/`not_image`), backoff up to 72 h |
| Source > 10 MiB or > 4096 px | the original, loaded by the browser | 302 to `u` (`too_large`) |
| Fetch slower than 3 s, 64 fetches queued, or 32 cover requests in flight | Cover's retry shows it | 503, `Retry-After: 2`, `no-store` |
| Object missing (wiped disk, another replica's disk) | a short wait on that cover | fetched again |
| S3 or disk read error on serve | letter tile after retries | 503 `no-store`; the row stays |
| Forged `mac` or missing `u` | n/a | 404 `no-store`, no fetch |
| Valid `mac`, `w` not 160/600 | n/a | 400 |
| Store deletion fails during eviction | nothing | the pass stops; the next hour retries |
| Cap reached | nothing | the next hourly pass evicts; serving never waits |

## Verification criteria

- **Unit (`images/`):**
  - `cover_url`:
    - pass-through of `data:`, non-http, base-URL and over-1024-character sources;
    - a source with `+`, `&`, `#`, `=`, `%` and non-ASCII round-trips through the encoder and the decoder to the same mac;
  - mac checks: wrong, truncated, missing `u`;
  - `FeedBase::serves`: the base itself, a path under it, a near-miss host (`rp.example.com.evil.net`), a near-miss port (`:30051` against `:3005`), a sibling path (`/rpx` against `/rp`), another scheme;
  - check order: a bad mac with `w=300` gives 404, not 400;
  - `w` parsing: missing means 600;
  - decode, resize and encode on generated fixtures:
    - a 1000×500 PNG with real alpha gives PNG at 600×300 and 160×80;
    - a 1000×500 PNG with fully opaque alpha gives JPEG;
    - a 300×300 JPEG gives JPEG at 300×300 for both widths (no upscale);
    - a two-frame GIF uses its first frame;
    - a two-frame animated WebP uses its first frame (or gives `unsupported`, as stated under "Decode", if the pinned `image-webp` cannot decode it; the test records which);
    - a 4096×4096 PNG decodes, and a 4097×1 PNG gives `too_large`;
    - a JPEG with EXIF orientation 6 comes out rotated;
    - SVG bytes give `unsupported`;
    - a PNG header claiming 10000×10000 gives `too_large` without allocating;
  - the backoff sequences, transient and lasting;
  - temp files are gone after a success and after a decode failure.
- **Store:** `read_bytes` on disk and on the S3 mock gives the bytes, `None` for a missing object, and `Err` past `max`.
- **Parser:**
  - an item with only `itunes:image` gets it; an item with only `media:thumbnail` gets it;
  - an item with both gets the first in feed-rs's `entry.media` order, and the test asserts which one feed-rs 3 returns for an item listing `<itunes:image>` before `<media:thumbnail>`;
  - an image `media:content` is used only when there is no thumbnail;
  - non-http values are ignored;
  - an image-only item gets no cover from its own media URL;
  - the ignored Megaphone test described under "Parser".
- **Repo (SQLite in memory):**
  - every `ImageRepo` method, and `insert_setting_if_absent` never overwrites;
  - one row per source;
  - `image_failed` after `image_ready` gives `failed` with attempts 1, and `image_ready` resets it;
  - expiry returns both states; LRU order; usage counts ready rows and sums the bytes of rows with `ext`;
  - `delete_image` on a missing row is `Ok`;
  - `images_to_expire` returns rows of both states, oldest first, and respects `limit` (a batch of 2 out of 3);
  - `evictable_images` skips rows without `ext` and includes a failed row that kept `ext`;
  - `image_failed` returns 1, then 2;
  - `latest_plays` returns `episode_image_url`;
  - an episode round-trips `image_url` through `update` and the episode reads;
  - `migrations_down_then_up` runs with the 020 and 021 downs.
- **HTTP integration (`src/tests/images.rs`, through `crate::api_router`):** the state gets `ImageCache::new` with a disk store in a tempdir, `MediaFetcher::with_private(ua, true)`, and a mock server serving a PNG, a 429 source and a redirect.
  - The first GET gives 200 `image/png` with the headers above, without credentials and with `public_directory = false`.
  - The second GET does not fetch again (mock counter), and HEAD gives no body.
  - Two concurrent GETs for one cold source make one fetch (mock counter 1), and both get 200.
  - With 64 fetches held open by a slow mock, a 65th source gets 503 with `Retry-After` and no fetch.
  - A decode that panics (a test hook in `fetch.rs` behind `#[cfg(test)]`) leaves no `inflight` entry, and the row is `failed` with `internal`.
  - A DB error on lookup gives 503 `no-store`. The test builds `TestApp::new()` (src/tests/mod.rs:70) and closes its SQLite pool with `if let Db::Sqlite(pool) = &*app.state.db { pool.close().await }`, as `tests/features/plugins.rs:232` does.
  - With the 32 serving permits held by requests to a slow mock, a 33rd cover request gets 503 at once, and `GET /health` and `GET /api/2/devices/{user}.json` still answer 200.
  - `/api/2/updates` `add[]` keeps the original `logo_url` and gains `cover_url`.
  - A bad mac gives 404 with no fetch.
  - The 429 source gives 302 with `Location` equal to the source and `max-age=300` for a GET with `Sec-Fetch-Dest: image`, 302 for a GET with only `Accept: image/avif,image/webp,*/*`, and 404 for a GET with `Sec-Fetch-Dest: document`; a repeat GET within the backoff does not fetch again.
  - A source with a newline or control character is passed through by `cover_url` unsigned.
  - `w=300` gives 400.
  - A redirect chain to the PNG works.
  - Deleting the object file makes the next GET fetch again and give 200.
  - A cache built with `with_private(ua, false)`:
    - a `127.0.0.1` source gives 302 to itself for an image load, and the row's error is `forbidden`;
    - a public-looking URL that redirects to `127.0.0.1` is blocked the same way: covered in `rpodder-feed` by `media_redirect_to_private_is_forbidden`, since `MediaFetcher` checks each hop and the in-process mock cannot be both public and private.
  - With `state.images = None`, the route gives 404 and `PodcastResponse.cover_url` equals `logo_url`.
  - `PodcastResponse` carries `cover_url`, and `scaled_logo_url` when a base URL is set.
  - `PlayItem`'s logo is rewritten and carries `cover_url`.
  - A feed served by a local router whose second item carries `<itunes:title>` and `<itunes:image>`: `episodes.json` and `episode.json` give that episode a `cover_url` and the other none (`a_feed_item_image_becomes_the_episode_cover`).
  - Trending's and combined search's external results are rewritten: the handlers call Podcast Index, which the in-process tests cannot reach, so `external_covers` is tested directly on a list (`external_results_get_covers_and_keep_the_rest`).
  - `GET /api/admin/images` gives 401 without credentials, 403 for a non-admin and 200 for an admin.
  - `run_eviction` with `max_mb` below the usage deletes the least recently used rows and their files, and with a 1-day retention it deletes an old failed row.
- **Settings:** `images.max_mb` and `images.retention_days` round-trip through the PUT, out-of-range values give 400, and `GET /api/admin/images` reports the usage.
- **Docker E2E (`23_images.sh`, `sqlite` and `postgres`, with `COMPOSE_PROJECT_NAME=rpodder-e2e`):**
  - mock-rss builds `/logo.png` at start-up with the standard library (`zlib` + `struct`): an 800×800 RGB image of deterministic pseudo-random noise (a fixed-seed LCG). It is opaque, and its JPEG size grows with the pixel count, so the 160 px file is reliably smaller than the 600 px one.
  - Subscribe to `$MOCK/feed/static`, then `wait_until` `GET /api/2/data/podcast.json?url=<feed>` has `cover_url`.
  - `GET $RPODDER_URL<cover_url>` gives 200 with `image/jpeg`, and a second GET leaves `/stats` `logo` at 1.
  - `GET $RPODDER_URL<cover_url>&w=160` is smaller than the 600 response.
  - `curl -I` on the cover URL gives 200 and `image/jpeg` (the empty body is checked by the in-process HEAD test).
  - The cover URL with its `mac` changed by one character gives 404, and `/stats` `logo` stays at 1.
  - `scaled_logo_url` in `/api/2/data/podcast.json?url=<feed>` starts with the `RPODDER_BASE_URL` that compose.e2e.yml sets and ends with `&w=160`, and a GET on the same path under `$RPODDER_URL` gives 200 `image/jpeg`.
  - `GET /api/2/data/podcast/episodes.json?url=<feed>` has `cover_url` on the first item.
  - Subscribe to `$MOCK/feed/broken-logo`. Its `cover_url`, fetched with `-H 'Sec-Fetch-Dest: image'` and without following redirects, gets 302 with `Location: $MOCK/logo-broken` (and 404 without the header), and a repeat GET leaves `/stats` `logo_broken` at 1. This exercises `image_failed`'s upsert on PostgreSQL.
  - Subscribe to `$MOCK/feed/image-later`, and check that its episode has no `cover_url`. Then `POST $MOCK/image-later/on` and `POST /api/admin/feeds/update/single?url=<feed>`, as `14_preroll.sh:57` does, and `wait_until` the episode has `cover_url`. This covers the existing-episode update through the real feed updater and the PostgreSQL SELECT lists.
  - `GET /api/2/updates/...` for the test device still carries the original `logo_url` in `add[]`.
  - As admin, `GET /api/admin/images` has `on: true` and `usage.images` ≥ 1, and `GET /api/admin/settings` has an `images` group with `max_mb` and `retention_days`. This runs `image_usage` and the settings group on PostgreSQL.
  - The cache-off case (`images = None`) is covered by the in-process HTTP test only.
- **Accepted risks:**
  - The eviction SQL (`images_to_expire`, `evictable_images`, `delete_image`), `touch_image`, `ready` after `failed`, and `insert_setting_if_absent`'s `ON CONFLICT DO NOTHING` are covered on SQLite only, or hit only incidentally on PostgreSQL. They are plain `SELECT … ORDER BY … LIMIT`, `UPDATE`, `DELETE … WHERE source_hash` and upserts, kept textually identical apart from placeholders. A restart in the E2E to prove the key survives is not worth its cost; the repo test covers the never-overwrite rule.
  - The S3 image backend is covered by the S3 mock unit tests only, as the episode cache's S3 path is.
- **Browser** (:5173, or a throwaway instance):
  - the YouTube channels `UC_x5XG1OV2P6uZZ5FSM9Ttw` and `UCt6_a1T9u5Bj1g5OnrSaTGQ` (the two from the bug) show their logos;
  - a scripted check: after the subscriptions and discover pages load, `list_network_requests` (Chrome DevTools MCP) lists no request to `yt3.googleusercontent.com` or to any other host than the instance, except a request that follows a 302 from `/api/2/images/` (a cover the server could not fetch), and each such 302 is listed;
  - the player shows the episode cover for an episode whose item has an image;
  - the Images card saves and resets its limits.

## Order of work

1. The Images card mock: done, approved on 2026-12-06 (see "UX flow → Server settings → Images").
2. Migrations, repo, `s3_store_from_config`, the `images/` module, the route, settings, response fields, tests.
3. Parser and episode cover.
4. Web: Cover, call sites, player, Images card.
5. Docs and E2E.

Branch: `am/image-cache`, from `am/providers-status` once that branch's pending work (the GitHub-token change) is committed, so its draft PR stays focused. Fast-forwarded to `eae770a` (the episode page and the web unit tests in CI) before the commit; the line citations in this spec refer to that base.

## Out-of-scope follow-ups

- Prefetch from the feed updater, and an episode-cover backfill for 304 feeds.
- Refreshing a cover replaced at the same URL.
- A Status-page lamp.
- Lossy WebP or AVIF output.
- SVG rasterising.
- A per-host fetch budget.
- Provider SDK items with an episode image (the SDK's `ProviderEpisode` has no image field, so provider episodes keep `image_url: None`).
- A raw-XML pass for the item images feed-rs 3 drops (see "Parser").
- Honouring `scale_logo`.
- How a future service worker (PWA PRD) caches `/api/2/images/`: cache-first fits, given the 7-day `max-age` and the 5-minute 302.
- External covers only for logged-in callers.
