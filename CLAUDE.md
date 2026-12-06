# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What is rpodder

rpodder is a modern, scalable, Rust-based replacement for [gpodder.net](https://gpodder.net) (mygpo). It implements the [gpodder API](https://gpoddernet.readthedocs.io/en/latest/api/index.html) for syncing podcast subscriptions and episode actions across devices. Target: multi-user with tens of thousands of indexed podcasts, but also self-hostable on a Raspberry Pi.

## Working with Claude Code (slash commands)

Five slash commands in [.claude/commands/](.claude/commands/) wrap an "elephant/goldfish" workflow inspired by [this article](https://drensin.medium.com/elephants-goldfish-and-the-new-golden-age-of-software-engineering-c33641a48874): the "elephant" is the working session with full context (this CLAUDE.md, repo state, conversation history); the "goldfish" is a fresh subagent with no prior context. For implementation work the goldfish stress-tests a problem/design doc or a diff. For brainstorming and PRD writing, multiple goldfish run in parallel with different lenses to generate divergent ideas or research findings the elephant synthesizes.

| Command | When to use |
|---|---|
| `/eg-brainstorm <rough idea>` | Early-stage concept design. Multiple goldfish in parallel (technical / business / UX / contrarian / market research), web search optional, elephant synthesizes a concepts brief. All questions via `AskUserQuestion`. Hands off to `/eg-prd` or `/eg-new-feature` if you pick a direction. Briefs save to `docs/eg-brainstorms/`. |
| `/eg-prd <idea \| feature description>` | Build a thorough PRD: codebase grounding → structured gap-filling via `AskUserQuestion` → deep research with parallel goldfish (web + optional Chrome MCP for logged-in sources) → synthesized PRD. Saves to `docs/prds/`, persists durable nuggets to memory, and/or hands off to `/eg-new-feature`. |
| `/eg-fix-bug <description \| #issue \| URL>` | Bug fix flow: problem doc → goldfish diagnosis check → failing test → fix → `/eg-precommit-review` → test gate. Skips ceremony for trivial diffs. |
| `/eg-new-feature <description \| #issue \| URL>` | Feature flow: scope confirm → design doc (saved to `docs/specs/` when substantial) → three-goldfish design check (comprehension + critic + readiness) → implement → `/eg-precommit-review` → test gate. The design rubric covers both DB backends (idempotent PG + SQLite migrations, repo trait + both impls), gpodder client compatibility, auth/ownership on new endpoints, privacy of tokenized feed URLs, the `--no-default-features` build, the Svelte 5 `$effect` + `browser` pattern, and the Raspberry Pi footprint. |
| `/eg-precommit-review` | Local independent-review loop on the pending diff (`cargo fmt` + `clippy -D warnings` + `cargo test` + `--no-default-features` build + `bun run build`, plus the Docker E2E on SQLite/PostgreSQL when API, migrations or repo impls change). Replaces back-and-forth with PR bots — by the time the PR opens, the substantive review is already settled. |

You give a one-liner; Claude writes the doc back at you. You don't author docs by hand. Examples:

```
/eg-brainstorm what if new episodes reached clients in minutes instead of waiting for the 30-minute feed poll
/eg-prd importing users, subscriptions and episode actions from an existing mygpo database
/eg-fix-bug AntennaPod shows the same podcast twice after it was added with and without a trailing slash
/eg-fix-bug #123
/eg-new-feature group the audio and video feeds of the same show into one podcast in the directory
/eg-precommit-review
```

Browser validation: use the Claude in Chrome MCP (`mcp__Claude_in_Chrome__*`) pointed at the Vite dev server on `http://localhost:5173` (or the embedded build on `http://localhost:3005`). Start it with `cd web && bun run dev` if it isn't already running; it proxies the API to a backend on `:3006` (`docker compose --profile dev up -d`, or `RPODDER_PORT=3006 cargo run -p rpodder-server -- serve`). `./tests/docker/run-integration.sh` runs `docker compose … down -v`, so the commands ask before running it.

Each command stops short of committing. Authorize the commit explicitly when ready. Commits use Conventional Commits (`feat: …`, `fix: …`, `chore(deps): …`), and a push to `main` cuts a release (see `AGENTS.md`).

**These commands are interactive by design.** `AskUserQuestion` gates inside `/eg-brainstorm`, `/eg-prd`, `/eg-fix-bug`, `/eg-new-feature`, and `/eg-precommit-review` are part of the skill's protocol and run even when a `<system-reminder>` or other directive asks Claude to work autonomously without clarifying questions. If you want a fully autonomous pass on a specific run, say "skip the framing questions and use defaults" in the same turn that invokes the command; each command documents which gates remain non-negotiable.

## Project Status

**Functional.** All core gpodder API endpoints implemented, web UI working, tested with Kasts client, SSO via Authentik working. See `docs/TODO.md` for remaining items (mostly nice-to-haves). See `docs/ARCHITECTURE.md` for design decisions. See `CHANGELOG.md` for release notes.

## Build & Test

```bash
cargo build                          # build all crates (includes web UI)
cargo build --no-default-features    # API-only, no embedded web UI
cargo test                           # run all tests (~105 unit/integration tests)
cargo test -p rpodder-core           # test single crate
cargo clippy --workspace -- -D warnings  # lint (CI enforces this)
cargo fmt --all -- --check           # check formatting

# Web UI (Svelte)
cd web && bun install && bun run build  # build frontend → web/dist/
cd web && bun run dev                   # dev server on :5173, proxies API to :3006
```

**Important**: The CI workflow needs `web/dist/` to exist for rust-embed. The CI creates a placeholder automatically. For local builds, run `bun run build` in `web/` first, or use `--no-default-features`.

## Integration Tests (Docker)

End-to-end API tests run inside a Docker container against a live rpodder instance. Tests cover: health, auth, devices, subscriptions, episodes, directory.

```bash
# Quick run — all-in-one script (builds image, starts rpodder, runs tests, cleans up):
./tests/docker/run-integration.sh sqlite     # test against SQLite
./tests/docker/run-integration.sh postgres   # test against PostgreSQL
./tests/docker/run-integration.sh all        # both profiles

# Manual run (if rpodder is already running on localhost:3005):
docker build -t rpodder-tests tests/docker/
docker run --rm --add-host=host.docker.internal:host-gateway \
  -e RPODDER_URL=http://host.docker.internal:3005 rpodder-tests
```

**Adding new tests**: Create `tests/docker/tests/NN_name.sh` (numbered for ordering). The test script is sourced by `entrypoint.sh` and has access to helpers: `assert_status`, `assert_json`, `assert_json_len`, `http_status`, `http_body`, `http_post_status`, `http_post_body`, `wait_until`, `wait_mock_stat`, `pass`, `fail`, `skip`. Auth via `$AUTH_HEADER` (user:pass). Use `wait_until` instead of `sleep` for async operations — it polls with incremental backoff (max 60s). See existing test files for examples.

**Mock RSS server**: `tests/docker/mock-rss.py` serves fake RSS feeds for testing the feed updater. Runs as `mock-rss` service in docker-compose (profile: `test`). Endpoints: `/feed/static` (2 episodes, supports ETag/304), `/feed/dynamic` (adds 1 episode per request), `/stats` (fetch counters), `/reset`.

## Docker & Dev Environment

```bash
# PostgreSQL + release build (recommended for testing):
docker compose --profile release up -d postgres rpodder-release

# Self-hosted SQLite mode:
docker compose --profile sqlite up -d rpodder-sqlite

# Create a user:
docker compose --profile sqlite exec rpodder-sqlite rpodder user create myuser mypass

```

- `Dockerfile` — Multi-stage: `oven/bun` (frontend) → `rust:bookworm` (backend) → `debian:bookworm-slim` (runtime)
- `Dockerfile.dev` — cargo-watch for live reload
- `docker-compose.yml` — Profiles: dev (PG + cargo-watch), release (PG + release build), sqlite, test (mock RSS for the E2E suite). rpodder serves the web UI itself; there is no separate frontend container
- `.env.oauth` — OAuth2 config (gitignored), loaded by release profile

**NEVER destroy Docker volumes** (`-v` flag) without asking — the user's podcast data persists there.

## Workspace Structure

```
crates/
  rpodder-core/     Domain types, error types, repo traits, URL normalization, privacy detection
  rpodder-db/       sqlx implementations for PostgreSQL + SQLite (all 22 repo traits)
  rpodder-feed/     Feed fetching (reqwest + retry) & parsing (feed-rs), plus the media fetcher for audio analysis
  rpodder-audio/    Audio analysis: decode, Chromaprint fingerprints, matcher, recurring-segment derivation
  rpodder-server/   axum HTTP server, route handlers, auth, CLI, email, OAuth, web UI embed
                    src/features/: feature catalogue (state rules), Test probes, recipes compiled from deploy/
web/                Svelte 5 + SvelteKit + Tailwind v4 (adapter-static → dist/)
migrations/
  postgresql/       Idempotent SQL migrations (IF NOT EXISTS, DO blocks)
  sqlite/           Idempotent SQL migrations (IF NOT EXISTS)
tests/docker/        Integration test harness (Dockerfile + shell test scripts)
config/             Example config, systemd service
.github/workflows/  CI (test/clippy/fmt/integration) + Release (build+push to ghcr.io)
```

**Provider plugins** live in their own repos: [`rpodder-provider-sdk`](https://github.com/thekoma/rpodder-provider-sdk) (the contract, the stdio protocol, the process host) and [`rpodder-provider-ilpost`](https://github.com/thekoma/rpodder-provider-ilpost) (compiled in behind the `provider-ilpost` feature). `crates/rpodder-server/Cargo.toml` takes both as git dependencies pinned to a tag (see `docs/specs/provider-plugins.md`). To change them, change, test and tag in their repo, then move the tag here.

## Key Design Decisions

- **Repo trait pattern**: `rpodder-core/src/repo.rs` defines 22 async traits. `rpodder-db` implements them for PG + SQLite.
- **Multi-DB via sqlx**: Raw queries with `query_as::<_, Row>()` + `FromRow`. No compile-time macros (no DATABASE_URL needed).
- **UUID v7**: all entity IDs, time-sorted.
- **Auth**: HTTP Basic Auth + session cookies (gpodder compat) + OAuth2/OIDC SSO. Admin/user roles with `is_admin` flag.
- **User roles**: Admin middleware on `/api/admin/*`. First registered user auto-admin. SSO group mapping via `RPODDER_OAUTH_ADMIN_GROUP`.
- **Privacy**: URLs with detected tokens are hidden from public directory but visible to subscribed users.
- **Web UI**: Svelte 5 SPA embedded via rust-embed, `ssr=false` + `prerender=false` globally, `$effect` for data loading (not `onMount`).
- **Feed updater**: Background loop every 30min. Each feed's next check follows its publishing rhythm (a quarter of the median gap between recent episodes, 1–24h; at most 6h from 10 subscribers, 1h from 100; weekly when nobody subscribes), retry with backoff, skips private feeds. Opening a podcast page (`episodes.json` page 0) re-reads a feed not checked for an hour (`feed_updater::refresh_if_stale`).
- **Episode actions**: Accepts both `{"actions":[...]}` and bare `[...]` array (Kasts compat). Timestamp as string or integer.
- **AppState**: `{ db: Arc<Db>, config: Arc<AppConfig> }`.
- **Feature map**: `/status` (ex `/admin`, which redirects) lists the ten optional features from `crates/rpodder-server/src/features/` with a lamp (Off, On, Attention, Failing, Not in this build), requirements, a Test button where a probe exists, and recipes (Helm, compose, Env). Server settings (`/settings`, behind the gear in the bar, admins only) holds the limits by feature and the Users list; personal settings are `/account`. A brass count badge on the Status tab counts features in Attention or Failing (`attention` in `/api/2/me`, admins only), and `rpodder_feature_state{feature,state}` exports the same. The Helm and compose recipes are `include_str!`ed from `deploy/helm/rpodder/ci/` and `deploy/compose/`, so a change there is a binary change. Spec: `docs/specs/server-status-settings.md`.
- **Image cache**: covers (podcast logos, episode covers from the item's `<itunes:image>`/`<media:thumbnail>`, Podcast Index results) are fetched once through `MediaFetcher`, resized to 600 and 160 px (JPEG q80, PNG with alpha) and served from `GET /api/2/images/{mac}?u=&w=` (HMAC-signed, public, always on, independent of the episode cache). Web structs carry `cover_url` (relative); gpodder `logo_url` stays the publisher's URL and gains `scaled_logo_url` (absolute, 160 px, only with `RPODDER_BASE_URL`). Code in `crates/rpodder-server/src/images/`. Spec: `docs/specs/image-cache.md`.

## Configuration

All via `RPODDER_*` env vars or TOML config file (`-c config.toml`):

| Env var | Default | Description |
|---------|---------|-------------|
| `RPODDER_DATABASE_URL` | `sqlite://rpodder.db` | PG or SQLite |
| `RPODDER_HOST` | `0.0.0.0` | Bind address |
| `RPODDER_PORT` | `3005` | Bind port |
| `RPODDER_RUN_MIGRATIONS` | `true` | Auto-migrate on start |
| `RPODDER_SESSION_DURATION_DAYS` | `90` | Session lifetime in days (regular + SSO) |
| `RPODDER_REGISTRATION` | `open` | `open`/`closed`/`invite` |
| `RPODDER_SMTP_HOST` | | SMTP server for email activation |
| `RPODDER_OAUTH_ISSUER_URL` | | OIDC issuer (e.g. Authentik) |
| `RPODDER_OAUTH_CLIENT_ID` | | OAuth2 client ID |
| `RPODDER_OAUTH_CLIENT_SECRET` | | OAuth2 client secret |
| `RPODDER_OAUTH_ADMIN_GROUP` | | OIDC group name for admin role (e.g. `admins`) |
| `RPODDER_BASE_URL` | | Public URL for callbacks and provider feed links; needed for provider feeds. Once provider podcasts exist, `serve` refuses to start if it changes (`rpodder providers rebase` moves them) |
| `RPODDER_PODCASTINDEX_KEY` | | Podcast Index API key (free, from podcastindex.org) |
| `RPODDER_PODCASTINDEX_SECRET` | | Podcast Index API secret |
| `RPODDER_METRICS_ENABLED` | `false` | Enable dedicated metrics server |
| `RPODDER_METRICS_HOST` | `0.0.0.0` | Metrics server bind address |
| `RPODDER_METRICS_PORT` | `9091` | Metrics server bind port |
| `RPODDER_AUDIO_ANALYSIS_ENABLED` | `true` | Instance switch for recurring-segment analysis (needs the `audio-analysis` Cargo feature, on by default) |
| `RPODDER_ANALYSIS_WORKERS` | `1` | Concurrent downloads and decodes (1-8) |
| `RPODDER_ANALYSIS_BACKFILL_EPISODES` | `10` | Newest analysable episodes queued when a podcast enters analysis |
| `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` | `20` | Newest fingerprints always kept per podcast, and how many neighbours each episode is compared with (minimum 3) |
| `RPODDER_ANALYSIS_DAILY_MB` | `-1` | Daily download cap in MB (UTC day); `-1` or `0` = no cap |
| `RPODDER_ANALYSIS_USER_DAILY_MB` | `-1` | Daily download cap per user, in MB, for analyses that user requested (UTC day, counted in memory); `-1` or `0` = no cap |
| `RPODDER_ANALYSIS_MAX_RATE_KB` | `2048` | Per-transfer download rate in KB/s; `0` = no limit |
| `RPODDER_ANALYSIS_MAX_EPISODE_MB` | `512` | Abort an episode download above this size |
| `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES` | `60` | Background analysis starts 10 s plus a random 0..N minutes after startup |
| `RPODDER_CACHE_BACKEND` | `off` | Shared episode cache: `off`, `disk` or `s3` |
| `RPODDER_CACHE_ENABLED` | `true` | Episode cache switch: off reads and stores nothing, and eviction drains it; editable in Server settings |
| `RPODDER_CACHE_DIR` | `./data/cache` | Disk backend: cached files; both backends: temporary downloads |
| `RPODDER_CACHE_S3_ENDPOINT` | | S3 endpoint, path-style (e.g. `https://s3.example.com`); the browser loads presigned URLs from it |
| `RPODDER_CACHE_S3_BUCKET` | | S3 bucket |
| `RPODDER_CACHE_S3_REGION` | `us-east-1` | S3 signing region |
| `RPODDER_CACHE_S3_ACCESS_KEY`, `RPODDER_CACHE_S3_SECRET_KEY` | | S3 key, dedicated to the bucket; never logged or returned by an API |
| `RPODDER_CACHE_RETENTION_DAYS` | `30` | Delete an entry unused for this many days (1-365); editable in Server settings |
| `RPODDER_CACHE_MAX_GB` | `20` | Cache size cap in GiB (1-100000); editable in Server settings |
| `RPODDER_CACHE_LOW_SPACE_GB` | `2` | Disk backend: keep this much free space in GiB, `0` = off; editable in Server settings |
| `RPODDER_CACHE_PREFETCH_EPISODES` | `3` | Newest episodes of each followed plugin podcast without a public audio link downloaded ahead into the cache (0-50, `0` = only on play); counts in `ANALYSIS_DAILY_MB`; editable in Server settings |
| `RPODDER_IMAGES_DIR` | `./data/image-cache` | Image cache: resized covers served from `/api/2/images/…` (always on; in the episode cache's S3 bucket under `images/` when `RPODDER_CACHE_BACKEND=s3`); `tmp/` lives here on both backends; must not equal `RPODDER_CACHE_DIR` |
| `RPODDER_IMAGES_MAX_MB` | `512` | Image cache size cap in MiB (16-100000); editable in Server settings |
| `RPODDER_IMAGES_RETENTION_DAYS` | `90` | Delete a cover nobody viewed for this many days (1-365); editable in Server settings |
| `RPODDER_PROVIDERS_DIR` | `./data/providers` | External provider plugin files and their `.state/`; `/app/data/providers` in the image and the Helm chart (on `sqlite-data` or `providers-data`) |
| `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS` | `12` | Check GitHub for new releases of installed plugins every N hours (1-168); env or config file only |
| `RPODDER_PROVIDERS_GITHUB_API` | `https://api.github.com` | GitHub API for the plugin installer; tests point it at a mock |
| `RPODDER_GITHUB_TOKEN` | | GitHub token for plugin installs and update checks (raises the API rate limit); a token saved in Server settings → Providers takes its place; never logged or returned by an API |

The analysis limits (`BACKFILL_EPISODES`, `EPISODES_PER_PODCAST`, `DAILY_MB`, `USER_DAILY_MB`, `MAX_RATE_KB`, `MAX_EPISODE_MB`), the four cache limits (retention, size, low space, prefetch) the cache switch and the two image limits (size, retention) can be overridden in Server settings (the gear in the bar, admins only; /status links there); the env var is the default and a row in `instance_settings` overrides it.

## Gotchas / Known Issues

- **axum route params**: `{param}` must be entire segment. `{id}.json` doesn't work — capture whole segment, strip suffix in handler.
- **Svelte 5 + adapter-static**: Must use `$effect` with `browser` guard, NOT `onMount`, for data fetching. `ssr=false` in `+layout.ts`.
- **PG migrations**: No `CREATE TRIGGER IF NOT EXISTS` — use `DROP IF EXISTS` + `CREATE`. No `ADD COLUMN IF NOT EXISTS` — use `DO $$ BEGIN ... EXCEPTION WHEN duplicate_column`.
- **Docker build cache**: Frontend changes may not invalidate Rust layer. Use `--no-cache` when UI changes don't appear.
- **Kasts episode format**: Sends bare `[...]` not `{"actions":[...]}`. Handler tries both.
- **feed-rs date parsing**: Fails on `<pubDate>` with trailing whitespace — feed producer bug, not ours.
- **Config env parsing**: Uses `prefix_separator("_")` — the prefix `RPODDER_` is stripped, remainder is the key name (e.g. `DATABASE_URL`).
