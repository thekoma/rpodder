# Architecture

## Overview

rpodder is a gpodder.net-compatible podcast sync server written in Rust. It aims for feature parity with [mygpo](https://github.com/gpodder/mygpo) while being modern, fast, and easy to self-host.

## Crate Dependency Graph

```
rpodder-server
  ├── rpodder-core   (domain types, repo traits)
  ├── rpodder-db     (sqlx repo implementations)
  │     └── rpodder-core
  └── rpodder-feed   (feed fetching/parsing)
        └── rpodder-core
```

## rpodder-core

Zero infrastructure dependencies. Contains:

- **`types.rs`** — All domain structs: Podcast, Episode, User, Device, Subscription, SubscriptionChange, EpisodeAction, UserSettings, SyncGroup, Tag, PodcastList, Chapter, FavoriteEpisode, Category, Session.
- **`repo.rs`** — Async repository traits (one per aggregate root): UserRepo, DeviceRepo, SubscriptionRepo, EpisodeActionRepo, PodcastRepo, EpisodeRepo, SessionRepo, SettingsRepo, SyncGroupRepo, TagRepo, PodcastListRepo, ChapterRepo, FavoriteRepo, UpNextRepo (and the analysis, cache, image cache and settings repos).
- **`error.rs`** — AppError enum covering NotFound, Unauthorized, BadRequest, Conflict, Internal.

All types use `Uuid` (v7) for IDs and `chrono::DateTime<Utc>` for timestamps.

## rpodder-db

Implements repo traits for PostgreSQL and SQLite via sqlx. Each backend has its own migration files in `migrations/{postgresql,sqlite}/`.

Key considerations:
- PostgreSQL uses `tsvector` for full-text search. SQLite uses FTS5.
- Subscription change history is append-only (no updates, no deletes).
- Episode actions are append-only with deduplication.

## rpodder-feed

Handles:
- Fetching podcast RSS/Atom feeds with conditional GET (ETag, Last-Modified).
- Parsing via feed-rs into rpodder-core types.
- Scheduling periodic updates based on `update_interval_hours`.
- Respecting rate limits and retries.

## rpodder-server

axum-based HTTP server. Structure:

```
src/
  main.rs          CLI (clap) + server bootstrap
  routes/          Route handler modules per API area
    auth.rs        POST login/logout
    subscriptions.rs  Simple + Advanced subscriptions API
    episodes.rs    Episode actions API
    devices.rs     Device CRUD + sync
    directory.rs   Search, toplist, tags, podcast/episode info
    settings.rs    Settings API
    lists.rs       Podcast lists API
    chapters.rs    Chapters API
    favorites.rs   Favorites API
  middleware/
    auth.rs        HTTP Basic Auth + session token extraction
  state.rs         App state (holds DB pool, config)
  config.rs        Configuration loading
```

## Audio analysis

Optional subsystem (Cargo feature `audio-analysis`, on by default; `RPODDER_AUDIO_ANALYSIS_ENABLED`) that finds recurring segments. Design: [specs/skip-segments-phase1.md](specs/skip-segments-phase1.md). Operator view: [Audio analysis](src/admin-guide/audio-analysis.md).

- **Crate `rpodder-audio`**: pure functions with no I/O. Decodes with symphonia from an unseekable reader, downmixes and resamples to 11,025 Hz mono, computes Chromaprint fingerprints (`rusty-chromaprint`) and a per-hop energy track, matches fingerprints (`match_pair`, posting-based `cross_candidates` and `verify_at_offset`) and turns the evidence into segments (`derive_segments`: intro, outro, ad, unknown). A `testkit` feature generates synthetic audio for tests.
- **Fetching**: `rpodder-feed::media::MediaFetcher` downloads enclosures with the `rpodder-skipbot` User-Agent, `Accept-Encoding: identity` and the same SSRF checks as the feed fetcher (every redirect hop and DNS answer must be public unless `RPODDER_ALLOW_PRIVATE_FEEDS`).
- **Queue**: `analysis_jobs` is a persistent table. `claim_next` takes the best job by priority (1 playing, 2 soon, 3 new episode, 4 backfill, 5 low) under a renewable lease. Each job has an origin (`playing`, `request`, `new`, `backfill`, `requeue`) and, for requests, the requesting user, kept only while it waits; requested jobs count against `RPODDER_ANALYSIS_USER_DAILY_MB` (in-memory per user and UTC day), and a user over it is excluded at claim time, so the job stays queued until the next UTC day. Failures retry with backoff (3 attempts), and a job that keeps crashing ends as `failed`. `AnalysisRepo` and `SegmentRepo` (in `rpodder-core`) are implemented for both PostgreSQL and SQLite.
- **Scheduler** (`analysis/scheduler.rs`): enqueues the backfill when a podcast gains its first subscriber, enqueues new episodes after a feed update, tops up podcasts that stay under 3 analysed episodes, and drops queued work for podcasts nobody subscribes to. A full pass runs every 30 minutes.
- **Workers** (`analysis/worker.rs`): `RPODDER_ANALYSIS_WORKERS` tasks, each with a dedicated low-priority OS thread for decoding. The download is streamed through a bounded channel into the decoder, rate-limited and capped by size and by the daily byte ledger. Matching and segment writes run under one process-wide lock; downloads don't.
- **Storage** (migration `006_audio_analysis`): `episode_fingerprints` (raw `u32` fingerprint and energy blobs), `fingerprint_postings` (sampled keys for cross-podcast lookup), `fingerprint_matches`, `episode_segments`, plus `analysis_jobs`, `analysis_podcasts` and `analysis_usage`. The newest `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` fingerprints per podcast are always kept; older ones stay up to 200 per podcast until unused for 20 days (`last_used_at`, cleaned by the scheduler's full pass). Each episode is compared with its `keep` neighbours nearest by release date (`peer_fingerprints`), and the jingle share is computed over those peers. No audio is stored.
- **Copies** (migration `008_segment_copies`; design: [specs/skip-segments-dai-copies.md](specs/skip-segments-dai-copies.md)): when a listener's file differs in length from the analysed one, `GET /api/2/me/segments` can queue a copy request. The queue (`analysis/copy_queue.rs`) is in memory: at most 20 requests queued or running, one per episode and length, and a one-hour memory of failures of server-chosen URLs. `Worker::run_once` takes a copy request before the analysis claim (`analysis/copies.rs`): it downloads the copy (the player's URL after a same-directory check, else the episode's own URL), fingerprints it and `rpodder-audio::copies::align_copies` matches it to the analysed fingerprint into pieces (shared stretches with a time offset) and slots (inserted ads). `episode_copies` stores pieces and slots as JSON per copy, cascading with the analysed fingerprint, at most 4 per episode. The route translates the analysed segments onto the copy through the pieces. Ads found only in the analysed copy (slots of a copy fetched from the server's own URL) are merged into its stored segments by `merge_slots`; slots only in the listener's copy are served to that copy and are not reportable.
- **Privacy**: private-looking feeds are analysed, but their segments are returned only to subscribers (`/api/2/me/segments`, chapters mirror, `has_segments`), and their fingerprints are excluded from cross-podcast evidence for other podcasts.
- **Surfaces**: `GET /api/2/me/segments`, `has_segments` in `episodes.json`, segments mirrored into the chapters API, `/api/admin/analysis*`, the `rpodder analysis` CLI, Prometheus metrics (`rpodder_analysis_*`, `rpodder_segments`, `rpodder_segment_reports`) and the web player's seek-bar markers.
- **Reports** (migration `007_segment_reports`): `POST`/`DELETE /api/2/me/segments/report` record one report per user and segment. A segment reported by 2 users or an admin is suppressed for everyone. `replace_for_episode` updates rows whose id a recompute reuses instead of deleting them, so reports follow segment identity and cascade away with segments that change.

## Provider plugins

Plugins read podcasts from services behind a login and rpodder serves them as RSS under `/feeds/{provider}/…`. Design: [specs/provider-plugins.md](specs/provider-plugins.md). Operator view: [Provider plugins](src/admin-guide/providers.md).

- **Media** (design: [specs/provider-media.md](specs/provider-media.md)): a plugin whose `describe` sets `media: true` downloads the audio of episodes without a public link. The feed points their enclosures to `/feeds/{provider}/{podcast}/media/{episode}`, and the file goes through the shared episode cache: the media route claims a cache entry for a follower, the cache worker calls the plugin's `media` with a destination file, the size limit and the rate, and a `file` answer of an audio type and the announced size becomes a ready entry served like any cached episode (a `url` answer fails the download for now) (key `episodes/<uuid>.bin`, served name from the mime type). With the cache off these episodes are skipped.
- **Prefetch** (`cache/prefetch.rs`): while the cache has no listener download running, it claims one entry at a time for the newest `RPODDER_CACHE_PREFETCH_EPISODES` episodes of followed podcasts of running media plugins, ordered by followers, then by rank across podcasts. It counts toward the daily analysis cap and pauses while the plugin's health is `auth`, `blocked` or `limited`.
- **Resolve** (`providers/resolve.rs`): `POST /api/2/me/providers/resolve` picks the plugin that lists the page's host in `describe.sources`, calls its `resolve`, stores the podcast as `resolved` (kept by the sync while someone follows it, up to 2000 per plugin) and syncs its episodes under the plugin's sync lock.
- **Catalogues** (`routes/providers.rs`, `filing.rs`): `/providers` shows one card per plugin from `GET /api/2/me/providers` (counts, followed podcasts, a cover strip) and pages each catalogue through `GET /api/2/me/providers/{id}/podcasts`, sorted and filed by letter in Rust on every request, with no cache. A plugin may declare a PNG or WebP icon in `describe`, parsed once at registration (`providers/icon.rs`) and served by `GET /api/2/me/providers/{id}/icon`. Design: [specs/providers-tessere.md](specs/providers-tessere.md).
- **Calls outside the main process** (`providers/plugin_call.rs`): `media` and `resolve` of an external plugin run on a fresh process started for that call, with a timeout that kills its process group, so a long download never blocks syncs.
- **Credentials**: a `media` or `resolve` answer `auth` sets the plugin's health to `auth`, which stops syncs, downloads and resolve until an admin saves new settings.

## Authentication Flow

gpodder clients use HTTP Basic Auth. The flow:

1. Client sends `POST /api/2/auth/{username}/login.json` with Basic Auth header
2. Server validates credentials, creates a session, returns session cookie
3. Subsequent requests use either the session cookie OR Basic Auth
4. `POST /api/2/auth/{username}/logout.json` destroys the session

## Data Model Notes

### Subscription Sync (delta protocol)

The Advanced Subscriptions API uses a delta sync protocol:
- Client sends `{add: [...urls], remove: [...urls]}`
- Server responds with `{timestamp: N}`
- On next sync, client sends `since=N` to get changes since that timestamp
- Server responds with `{add: [...], remove: [...], timestamp: M}`

This requires maintaining a `subscription_changes` history table alongside the current `subscriptions` table.

### Episode Actions

Episode actions are events reported by clients:
- `download` — episode was downloaded
- `play` — episode was played (includes `started`, `position`, `total` seconds)
- `delete` — episode was deleted
- `new` — episode was marked as new

Actions are append-only. The `play` action is the most important — it enables cross-device playback position sync. Deduplication prevents storing the same action twice.

### Device Sync

Devices can be grouped for synchronization. When devices are synced, subscriptions on one device propagate to all devices in the group. The sync status API returns `{synchronized: [[dev1, dev2], [dev3, dev4]], not-synchronized: [dev5]}`.

### Multi-URL Support

Both podcasts and episodes can have multiple URLs (due to feed URL changes, redirects, etc.). The URL with `order=0` is canonical. When a client references a URL, the server normalizes it and looks up across all known URLs.

## Development Environment

### Docker Setup

Two Dockerfiles serve different purposes:

- **`Dockerfile`** — Production multi-stage build. Stage 1 compiles with `rust:1.86-bookworm`, caching dependency builds by copying `Cargo.toml`/`Cargo.lock` first with dummy sources. Stage 2 copies only the release binary into `debian:bookworm-slim` (~80MB final image).
- **`Dockerfile.dev`** — Dev container with `cargo-watch`. Source is bind-mounted (not copied), so changes on the host trigger automatic recompilation.

### docker-compose.yml

Services and profiles:

| Service | Profile | Purpose |
|---------|---------|---------|
| `postgres` | (default) | PostgreSQL 17, port 5432, healthchecked |
| `rpodder` | (default) | Dev server with cargo-watch, live reload, port 3005 |
| `rpodder-release` | `release` | Production image, port 3006 |
| `rpodder-sqlite` | `sqlite` | Self-hosted mode with SQLite volume, port 3007 |

Named volumes:
- `pgdata` — PostgreSQL data (persistent)
- `cargo-cache` — Cargo registry cache (speeds up rebuilds across container restarts)
- `target-cache` — Rust build cache (avoids recompiling everything on restart)
- `sqlite-data` — SQLite database file

### Skaffold

Skaffold provides a continuous build loop for development. It watches source files and triggers Docker rebuilds + redeploy via docker-compose. No Kubernetes cluster is needed — it uses the `docker` deployer with `useCompose: true`.

- `skaffold dev` — default profile, uses `Dockerfile.dev`, file sync for `.rs` files
- `skaffold dev -p release` — builds production `Dockerfile`, full rebuild on changes
- `skaffold build` — one-shot image build
- `skaffold run` / `skaffold delete` — deploy / tear down

The `sync.manual` block allows Skaffold to copy changed `.rs` files into the running container without a full image rebuild, where cargo-watch picks them up.
