# Configuration

rpodder is configured through environment variables (prefixed with `RPODDER_`) or a TOML config file. Environment variables take precedence over the config file.

## Config file

```bash
rpodder -c /path/to/config.toml serve
```

Example config file:

```toml
database_url = "sqlite:///var/lib/rpodder/rpodder.db"
host = "0.0.0.0"
port = 3005
run_migrations = true
registration = "open"
base_url = "https://podcast.example.com"
```

## Environment variables

All settings use the `RPODDER_` prefix. The prefix is stripped and the remainder becomes the key.

### Core

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_DATABASE_URL` | `sqlite://rpodder.db` | Database connection string. Use `postgres://user:pass@host:5432/db` for PostgreSQL or `sqlite:///path/to/file.db` for SQLite |
| `RPODDER_HOST` | `0.0.0.0` | Bind address. Use `127.0.0.1` to restrict to localhost only |
| `RPODDER_PORT` | `3005` | Bind port |
| `RPODDER_RUN_MIGRATIONS` | `true` | Automatically run database migrations on startup. The migrations are built into the binary |
| `RPODDER_BASE_URL` | | Public URL for OAuth callbacks, email links and provider feed links (e.g. `https://podcast.example.com`). [Provider plugins](../admin-guide/providers.md) need it, and once provider podcasts exist rpodder refuses to start if it changes; see [Provider plugins](#provider-plugins) |

### Sessions

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_SESSION_DURATION_DAYS` | `90` | How long login sessions (both regular and SSO) remain valid, in days |

### Registration

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_REGISTRATION` | `open` | Registration mode: `open` (anyone can register), `closed` (admin creates users), `invite` (email activation required) |
| `RPODDER_PUBLIC_DIRECTORY` | `true` | Let anyone browse and search the podcasts this server's users subscribe to, as on gpodder.net. Set `false` on a private instance: the directory, search, toplist, tag and podcast-data endpoints then answer only a logged-in user (`401` otherwise), and the web UI sends logged-out visitors to the login page |

!!! note "Podcast apps and a private directory"
    With `RPODDER_PUBLIC_DIRECTORY=false`, an app that searches or opens the toplist without sending its credentials gets `401`. Syncing is unaffected, since it always authenticates.

!!! note "First user exception"
    If no active users exist in the database, registration is always allowed regardless of this setting. The first user automatically becomes an admin.

### SMTP (email)

Required for `invite` registration mode, password reset emails, and admin-triggered password resets.

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_SMTP_HOST` | | SMTP server hostname |
| `RPODDER_SMTP_PORT` | `25` | SMTP port |
| `RPODDER_SMTP_USER` | | SMTP username (optional) |
| `RPODDER_SMTP_PASSWORD` | | SMTP password (optional) |
| `RPODDER_SMTP_FROM` | `rpodder@{smtp_host}` | From address for emails |
| `RPODDER_SMTP_SECURITY` | `none` | `none`, `starttls`, or `tls` |

### OAuth2 / OIDC (SSO)

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_OAUTH_ISSUER_URL` | | OIDC issuer URL (e.g. `https://sso.example.com/application/o/rpodder/`) |
| `RPODDER_OAUTH_CLIENT_ID` | | OAuth2 client ID |
| `RPODDER_OAUTH_CLIENT_SECRET` | | OAuth2 client secret |
| `RPODDER_OAUTH_PROVIDER_NAME` | `SSO` | Display name for the login button (e.g. `Authentik`, `Google`) |
| `RPODDER_OAUTH_ADMIN_GROUP` | | OIDC group name that grants admin role. Users in this group are automatically made admin on every SSO login |

### Feed fetching

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_ALLOW_PRIVATE_FEEDS` | `false` | Let feed and website fetches reach loopback, private (RFC 1918, ULA), link-local and other non-public addresses, including host names that resolve to them. Turn it on only if you subscribe to feeds hosted on your own network. While it is off, fetches ignore a proxy set with `HTTP_PROXY`, `HTTPS_PROXY` or `ALL_PROXY`: the proxy would resolve host names itself, past this check. |

!!! warning
    Feed URLs come from users, from redirects and from feeds themselves. With this on, any user who can add a feed can make rpodder send GET requests to services on its network.

### Metrics

rpodder can expose Prometheus-compatible metrics on a **dedicated port**, separate from the main API. This prevents metrics from being exposed to public traffic — in Kubernetes, only create a `Service` for the metrics port internally.

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_METRICS_ENABLED` | `false` | Enable the dedicated metrics server |
| `RPODDER_METRICS_HOST` | `0.0.0.0` | Metrics server bind address |
| `RPODDER_METRICS_PORT` | `9091` | Metrics server bind port |

Exposed metrics include:

- **Business**: `rpodder_users_total`, `rpodder_podcasts_total`, `rpodder_episodes_total`, `rpodder_subscriptions_total`, `rpodder_episode_actions_total`, `rpodder_devices_total`
- **Build info**: `rpodder_build_info` (labels: version, tag, sha, database)
- **Process**: `rpodder_uptime_seconds`, `rpodder_available_cpus`, `process_resident_memory_bytes`, `process_virtual_memory_bytes`, `process_open_fds`, `process_max_fds`
- **DB pool**: `rpodder_db_pool_size`, `rpodder_db_pool_idle`
- **Features**: `rpodder_feature_state{feature,state}`, one series per feature and state, exactly one of them 1 (see [Server status](../admin-guide/server-status.md#the-metric))

### Audio analysis

rpodder can find recurring segments (intro and outro jingles, repeated sponsor reads) by downloading episode audio and comparing fingerprints. Nothing is stored or re-served except the fingerprints. See [Audio analysis](../admin-guide/audio-analysis.md) for what it does and what it costs.

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_AUDIO_ANALYSIS_ENABLED` | `true` | Turn audio analysis on or off for the whole instance. Builds made with `--no-default-features` don't include it |
| `RPODDER_ANALYSIS_WORKERS` | `1` | Episodes downloaded and decoded at the same time (1 to 8). Leave it at 1 on a Raspberry Pi |
| `RPODDER_ANALYSIS_BACKFILL_EPISODES` | `10` | Newest episodes queued when a podcast starts being analysed. Podcasts already in analysis keep what they have |
| `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` | `20` | Newest fingerprints always kept per podcast, and how many neighbours each episode is compared with (minimum 3). Older ones are kept too, up to 200, until unused for 20 days |
| `RPODDER_ANALYSIS_DAILY_MB` | `-1` | Most it downloads per UTC day, in MB. `-1` (the default) or `0` means no cap. Once reached, only the episode someone is playing is analysed until midnight |
| `RPODDER_ANALYSIS_USER_DAILY_MB` | `-1` | Most one user's analysis requests may download per UTC day, in MB. `-1` (the default) or `0` means no cap. Requests over it wait for the next day. Counted in memory, so a restart resets it |
| `RPODDER_ANALYSIS_MAX_RATE_KB` | `2048` | Download speed per transfer, in KB/s. `0` removes the limit |
| `RPODDER_ANALYSIS_MAX_EPISODE_MB` | `512` | An episode larger than this is given up on |
| `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES` | `60` | After a start, background analysis waits 10 seconds plus a random delay of up to this many minutes, so restarts and upgrades don't all start downloading at once. The episode being played is analysed at once |

!!! note "Editable in Server settings"
    The analysis limits above, except the on/off switch, the worker count and the start delay, can be changed by an administrator in **Server settings** (the gear in the top bar) without a restart. The environment variable (or config file value) stays the default; a value saved there is stored in the database and overrides it until you reset it with the ↺ button next to the field.

### Episode cache

An optional shared cache of episode files for the web player. See [Episode cache](../admin-guide/episode-cache.md) for what it does and how to set up S3.

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_CACHE_BACKEND` | `off` | `off`, `disk` or `s3` |
| `RPODDER_CACHE_ENABLED` | `true` | With a backend set: play episodes from the cache and keep new ones. `false`: nothing is read from or stored in the cache, and stored episodes are deleted as they expire. Editable in **Server settings** (the gear in the top bar) |
| `RPODDER_CACHE_DIR` | `./data/cache` (`/app/data/cache` in the Docker image) | Disk backend: cached files under `episodes/`. Both backends: `tmp/` for downloads in progress |
| `RPODDER_CACHE_S3_ENDPOINT` | | S3 endpoint, path-style, for example `https://s3.example.com`. The browser loads presigned URLs from it, so it must be reachable from the browser |
| `RPODDER_CACHE_S3_BUCKET` | | Bucket name |
| `RPODDER_CACHE_S3_REGION` | `us-east-1` | Signing region |
| `RPODDER_CACHE_S3_ACCESS_KEY`, `RPODDER_CACHE_S3_SECRET_KEY` | | Access key limited to the bucket. Never logged and never returned by an API |
| `RPODDER_CACHE_RETENTION_DAYS` | `30` | Delete a file unused for this many days (1 to 365). Editable in **Server settings** (the gear in the top bar) |
| `RPODDER_CACHE_MAX_GB` | `20` | Total size cap in GB (1 to 100000). Editable in **Server settings** (the gear in the top bar) |
| `RPODDER_CACHE_LOW_SPACE_GB` | `2` | Disk backend: keep at least this much free space on the cache directory's disk, in GB; `0` turns it off. Ignored for S3. Editable in **Server settings** (the gear in the top bar) |
| `RPODDER_CACHE_PREFETCH_EPISODES` | `3` | For plugins that fetch the audio themselves (episodes without a public link): how many of the newest episodes of each followed podcast are downloaded ahead, one at a time, while the cache is otherwise idle (0 to 50; `0` = only when someone plays them). These downloads count toward `RPODDER_ANALYSIS_DAILY_MB`. Editable in **Server settings** (the gear in the top bar) |

GB and MB mean 2^30 and 2^20 bytes. If the backend is `s3` and a setting is missing, or the cache directory can't be written, the server logs an error and runs with the cache off; **Server settings** shows why, and so does the [Status](../admin-guide/server-status.md) page.

### Image cache

rpodder serves podcast logos and episode covers itself: it fetches each image once, stores it at 600 and 160 px, and the web interface loads it from this server instead of the publisher's CDN. It is always on and does not depend on the episode cache. See [Image cache](../admin-guide/images.md).

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_IMAGES_DIR` | `./data/image-cache` (`/app/data/image-cache` in the Docker image) | Stored covers under `images/`, and `tmp/` for images being processed. When `RPODDER_CACHE_BACKEND=s3`, the covers go to the episode cache's bucket under `images/` and only `tmp/` stays here. Must not be the same folder as `RPODDER_CACHE_DIR`; a subfolder such as `/app/data/cache/images` is fine |
| `RPODDER_IMAGES_MAX_MB` | `512` | Size cap in MB (16 to 100000). Above it, the least recently viewed covers are deleted. Editable in **Server settings** (the gear in the top bar) |
| `RPODDER_IMAGES_RETENTION_DAYS` | `90` | Delete a cover nobody viewed for this many days (1 to 365). Editable in **Server settings** |

Set `RPODDER_BASE_URL` too: gpodder clients then get `scaled_logo_url`, a 160 px copy of each logo served by rpodder.

### Provider plugins

Plugins that turn podcasts published behind a login into feeds for the users you choose. Il Post is built in; other plugins are executable files in the providers directory, installed from a GitHub release or placed by hand. See [Provider plugins](../admin-guide/providers.md).

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_PROVIDERS_DIR` | `./data/providers` (`/app/data/providers` in the Docker image) | External plugin files and their state. Created at startup when missing. Keep it on persistent storage (a volume, or the Helm chart's PVC, where the chart sets `/data/providers`), or installed plugins are lost when the container is recreated. Under systemd it must be inside a `ReadWritePaths=` directory (`/var/lib/rpodder` in `config/rpodder.service`) |
| `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS` | `12` | How often rpodder looks for new releases of plugins installed from GitHub, in hours (1 to 168) |
| `RPODDER_PROVIDERS_GITHUB_API` | `https://api.github.com` | The GitHub API the installer calls. Meant for tests; leave it unset |
| `RPODDER_GITHUB_TOKEN` | | Optional GitHub token for installing plugins and checking for updates. It raises GitHub's rate limit; a token without any permission is enough. A token saved in the Providers section of **Settings → Server** takes its place. It is never logged or shown. With Docker Compose, put it in `.env`; with Helm, take it from a Secret |

`RPODDER_BASE_URL` is required for provider feeds. Without it the plugins load and can be configured in the Admin page, but nothing is synced and the feeds answer `404`. Once provider podcasts exist, keep it the same: rpodder refuses to start when it is emptied or changed, and `rpodder providers rebase` moves the feeds to a new address (see [Keeping the address stable](../admin-guide/providers.md#keeping-the-address-stable)).

None of these can be changed in **Settings → Server**, except the GitHub token: a token saved in the Providers section there takes the place of `RPODDER_GITHUB_TOKEN`, and clearing it goes back to the variable.

A plugin that fetches the audio itself (episodes without a public link, such as a YouTube channel) needs the episode cache: with the cache off (`RPODDER_CACHE_BACKEND=off`, or switched off in **Server settings**) its episodes are skipped, and users cannot add its pages from **Add feed**. `RPODDER_CACHE_PREFETCH_EPISODES` sets how many of them are downloaded ahead.

### Podcast Index

[Podcast Index](https://podcastindex.org/) is an open, free podcast database with over 4 million podcasts. It powers rpodder's external search and trending charts, giving your users access to the entire podcast ecosystem — not just what's already indexed locally.

Get your **free** API key and secret at [api.podcastindex.org](https://api.podcastindex.org/) (takes 30 seconds, no credit card needed).

| Variable | Default | Description |
|----------|---------|-------------|
| `RPODDER_PODCASTINDEX_KEY` | | Podcast Index API key |
| `RPODDER_PODCASTINDEX_SECRET` | | Podcast Index API secret |

!!! tip "Highly recommended"
    Without Podcast Index, search only returns podcasts already subscribed to by users on your instance. With it, users can discover any podcast in existence and subscribe directly from the search results. rpodder fetches and indexes the feed automatically.

!!! warning "Dollar signs in secrets"
    If your Podcast Index secret contains `$`, escape it as `$$` in `.env` files used by Docker Compose. For example: `RPODDER_PODCASTINDEX_SECRET=abc$$def` will be read as `abc$def`.

## Database choice

### SQLite

- **Use when**: personal use, 1-5 users, Raspberry Pi, simplest setup
- **Connection string**: `sqlite:///path/to/rpodder.db` or `sqlite://rpodder.db` (relative)
- **Features**: WAL mode enabled automatically, foreign keys enforced, FTS5 for search

### PostgreSQL

- **Use when**: multiple users, thousands of podcasts, production deployment
- **Connection string**: `postgres://user:password@host:5432/database`
- **Features**: full-text search with `tsvector`, connection pooling (20 max connections)

Both databases support the exact same feature set. All 20 repository traits are implemented for both backends.
