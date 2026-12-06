# Changelog

## 2026.12.1-rc.3 — 2026-12-06

### Added
- **An episode page** — every episode title (podcast page, History, Continue listening, Up next, the player) opens `/discover/episode`, with the cover, date, length, your progress, **Play** or **Resume**, **Up next**, the download or web page link, and the full show notes. Show notes are rendered by rpodder's own allowlist (paragraphs, headings, lists, http(s) links), never as raw HTML. Podcast rows and the episode page gain an **Up next** button next to the menu.
- **Check for updates** — a button on the Providers section of Server settings checks every plugin for a new release now instead of waiting for the next periodic check.
- **Covers served by rpodder** — podcast logos, Podcast Index results and, new, episode covers (the item's own `<itunes:image>` or `<media:thumbnail>`) are fetched once, stored at 600 and 160 px and served from `GET /api/2/images/…`, so a publisher CDN that blocks browsers no longer breaks them and no longer sees who looks at which podcast. The player, the mini player, the episode page and Continue listening show an episode's own cover when it has one. Server settings has an **Images** section with the space used and two limits (`RPODDER_IMAGES_MAX_MB`, 512 MB; `RPODDER_IMAGES_RETENTION_DAYS`, 90 days); covers live in `RPODDER_IMAGES_DIR` (`./data/image-cache`), or in the episode cache's S3 bucket. gpodder clients keep the publisher's `logo_url` and gain `scaled_logo_url` when `RPODDER_BASE_URL` is set.

### Changed
- **The GitHub token is a server setting** — `RPODDER_GITHUB_TOKEN` gives plugin installs and update checks their token, and a token saved in Server settings overrides it until you clear it. The API says only where the token comes from, never its value.
- Links in a plugin's help text are clickable (http and https only).
- `episode.json` returns the episode's primary `url` plus `media`, `link` and `cover_url`; History rows carry `episode_url`.
- Database migrations 020–021 run at startup on PostgreSQL and SQLite.

## 2026.12.1-rc.2 — 2026-12-05

### Changed
- **The Providers page, one card per service** — each service shows its icon, or its first letter, and how many podcasts it has. The podcasts you follow sit on top; the whole catalogue opens behind **All N podcasts**, 20 at a time and filed A to Z, with a letter bar to jump. A filter above the cards looks through every service by title or author. A service whose plugin takes page addresses (YouTube, with the yt-dlp plugin) has its own **Add from …** box. A catalogue of thousands no longer loads in one piece: `GET /api/2/me/providers` now returns one summary per service (`total`, `followed`, `strip`) instead of every podcast, and `GET /api/2/me/providers/{id}/podcasts` returns the pages.
- **Plugin icons** — a plugin can declare a PNG or WebP icon ([rpodder-provider-sdk](https://github.com/thekoma/rpodder-provider-sdk) 0.3.0), served by `GET /api/2/me/providers/{id}/icon`; the Il Post plugin 0.3.0 has one. In the Library the icon follows the title, and the podcast page reads "From Il Post", a link to its card. `podcast.json` and `episodes.json` name the plugin of a provider podcast in `provider`.
- Discover lists provider matches in the same A to Z order.

## 2026.12.1-rc.1 — 2026-12-04

### Added
- **Provider plugins** — a plugin brings the podcasts of a service without a public feed to the users you choose: everyone, or named users, per plugin. Il Post is built in (Cargo feature `provider-ilpost`); other plugins are executable files in `RPODDER_PROVIDERS_DIR`, installed from a GitHub release or placed by hand, and speak JSON over stdin/stdout (the contract lives in [rpodder-provider-sdk](https://github.com/thekoma/rpodder-provider-sdk)). Admins set them up in Server settings: settings (secrets are never shown back), access, **Sync now**, **Update**, **Remove**, and a notice when a new release is out.
- **Providers page and personal feed links** — users see the plugin podcasts they may read: **Subscribe** in rpodder, or **Copy feed link** for AntennaPod, Kasts or any podcast app. The link carries a personal key; **Reset my feed link** replaces it.
- **Find provider podcasts in Discover** — search in Discover also lists the podcasts of the provider plugins you can use, matched by title or author, in a group named after the service ("From Il Post"). On the Providers page, a podcast opens its page before you subscribe. Only your browser session sees them; the public search, top list and suggestions still leave them out.
- **Plugins that fetch their own audio** — when a plugin episode has no public audio link, rpodder asks the plugin for the file on first play, keeps it in the shared episode cache and serves it with Range requests; until the file is ready, podcast apps get 503 with `Retry-After`. The newest `RPODDER_CACHE_PREFETCH_EPISODES` (default 3) episodes of each followed plugin podcast download ahead, within the daily download cap and the cache limits. These episodes need the episode cache on.
- **Add feed for a page** — paste the address of a page a plugin supports, such as a YouTube channel with the [yt-dlp plugin](https://github.com/thekoma/rpodder-provider-ytdlp), and rpodder turns it into a podcast that everyone with access to the plugin can follow (`POST /api/2/me/providers/resolve`, 20 pages an hour per user).
- **Provider plugins on the Status page** — a lamp that says whether plugins work, what they need (a public base URL, a writable directory, a volume) and the Helm values. Chart 0.3.0 adds `persistence.plugins` for setups without the data volume. Saving a plugin's settings now clears its update notice even when you leave it off.

### Changed
- **`RPODDER_BASE_URL` is required for provider feeds and must stay the same once provider podcasts exist** — rpodder refuses to start when it is emptied or changed; `rpodder providers rebase` moves the feeds to a new address.
- Database migrations 018–019 run at startup on PostgreSQL and SQLite.

### Fixed
- **Il Post titles with apostrophes** — the Il Post plugin 0.2.1 decodes HTML entities, so a title shows "L’importanza" instead of "L&#8217;importanza". Titles stored before are corrected at the first full read of the next UTC day, or right away with **Sync now** on the plugin's card.
- **A cover that fails to load tries again** — after 2 s and 8 s, before the letter stays; before, one failed load kept the letter until the page was reloaded.

## 2026.12.0 — 2026-12-04

### Added
- **The web player skips intros, outros and recurring ads** — the server listens to each episode once (Chromaprint fingerprints, pure Rust, no ffmpeg) and finds the jingles and ad spots that come back across episodes, or in another podcast. The web player skips them and shows a toast with **Undo**; after you seek it offers a skip button instead. **Skip jingles** and **Skip ads** are on by default, in Settings and per podcast. The cuts show on the seek bar and in the chapters API. rpodder never edits the audio: it plays the publisher's file and jumps.
- **Hosts with dynamic ads** — when the player's copy has other ads than the one the server analysed (more than 2 s apart), the server aligns the player's copy to it, so the cuts still land in the right place. A host whose redirect chain has a hop without CORS (The Daily) can't be matched.
- **Report a wrong cut** — **Don't skip this** in the Now playing panel, or `POST /api/2/me/segments/report`. A cut reported by 2 users or 1 admin is no longer skipped for anyone.
- **Analysis on request** — the episode menu on the podcast page has **Analyse** and **Analyse this and the next 5**, and every row shows its analysis state. A per-user daily cap is available.
- **A new player** — one full-width seek bar that shows the cuts and seeks by click, drag or keyboard; a Now playing panel from 1024 px with the episode's description and its cuts; after a reload the last episode comes back paused 5 s before where it stopped (Play or Space resumes, never autoplay).
- **Up next** — a listening queue in the Now playing panel and the phone sheet: **Play next** and **Add to Up next** from the episode menu, drag or keyboard to reorder, and the next episode starts when one ends. The first three are analysed ahead.
- **Cuts on the podcast page** — a summary of what analysis found for the podcast, with its own skip settings.
- **Listening stats** — History → Listening shows the hours heard on every synced device, the ad and jingle time the web player skipped, and a table per podcast.
- **An optional shared episode cache** — `RPODDER_CACHE_BACKEND=disk` or `s3` (off by default): the web player plays rpodder's copy of the publisher's file, one copy per episode shared by every user who may play it, so the cuts fit shows with dynamic ads. Old copies leave by retention, maximum size and free disk space. Admins can switch it off and on in Server settings without a restart; switched off, it stores nothing new and empties itself.
- **A Status page** — `/status` (`/admin` redirects there) lists every optional feature (episode cache, audio analysis, single sign-on, email, registration, public directory, Podcast Index search, metrics, web UI) with a lamp (Off, On, Attention, Failing), what it needs, and recipes for turning it on in Helm, compose or plain environment variables. Episode cache, single sign-on, email and Podcast Index have a **Test** button. A brass count on the Status tab shows how many features need attention or are failing, and the metric `rpodder_feature_state{feature,state}` reports the same.
- **Server settings behind a gear** — administrators edit the analysis and cache limits, grouped by feature, in the page behind the gear in the top bar (`/settings`); the environment stays the default, and a value set there can be reset. The Users list is at the bottom of it. Status keeps the totals, the feed refresh and the analysis queue.
- **Account** — your own settings (profile, theme, web player, skip preferences, export, password) moved to `/account`.

### Changed
- **Audio analysis is on by default** — the server downloads the new episodes of every podcast with at least one subscriber, private feeds included (their cuts show only to subscribers), and the 10 newest when a podcast is added. It sends the User-Agent `rpodder-skipbot`, at most 2 MB/s, and starts 10 s to 60 min after startup. Turn it off with `RPODDER_AUDIO_ANALYSIS_ENABLED=false`, or build without the `audio-analysis` feature.
- **Database migrations 006–017** run at startup on PostgreSQL and SQLite.
- **Request logs record paths without query strings.**
- **The standalone frontend compose profile is gone** (`web/Dockerfile`, `web/nginx.conf`): rpodder serves the web UI itself. The API-only build (`--no-default-features`) stays.

- **Helm chart 0.2.0 mounts the data volume at `/app/data`** — **breaking for values files written for 0.1.0.** The chart now has one volume per feature (data, and cache when the disk cache is on), and rejects wrong combinations at install time with a message saying what to change. A values file that sets `sqlite:///data/…` fails: change it to `sqlite:///app/data/rpodder.db`. The volume itself is unchanged, so the database stays where it was. See the Kubernetes guide.

### Security
- **SSO accounts follow the provider's identity** — rpodder links an account to the provider's `sub` at its first SSO login and finds it by `sub` afterwards. A provider user named like an existing account no longer logs into it: that account is linked only from a session of it in the same browser; otherwise the login is refused with a page that explains how to link. SSO logins use PKCE and a nonce, and the ID token's issuer, audience, expiry and nonce are checked. **Upgrading:** an SSO account with an unexpired SSO session at the upgrade is linked at its next SSO login, even after a logout, until that session would expire; after that, an admin sets a password, the user signs in with it once and then uses SSO in the same browser (see the SSO guide).
- **HTTP Basic credentials win over a session cookie** — a request with Basic Auth for another user, or with a wrong password, no longer authenticates as the user of the cookie it also carries. A reverse proxy that adds its own HTTP Basic auth and forwards the `Authorization` header must use the rpodder account's credentials, or stop forwarding the header.

### Fixed
- **Device, podcast and episode settings are kept per object** — `/api/2/settings/{username}/{scope}.json` reads `?device=`, `?podcast=` and `?episode=` as gpodder.net does, instead of keeping one set of values per scope. Values saved under these scopes before are not carried over.
- **`/api/2/updates` returns gpodder.net's shape** — `add` holds podcast objects, `updates` the new episodes of the device's podcasts with the user's status for each, and the removed URLs come under both `remove` and `rem`.

## 2026.11.1 — 2026-11-03

### Changed
- **Dependency updates** — tokio 1.54, uuid 1.29 and encoding_rs 0.8.44, all compatible releases; no configuration or behaviour changes (#27).

## 2026.11.0 — 2026-11-03

### Added
- **Keep the directory behind login** — the directory, search, toplist, trending, tag and podcast-data endpoints are public, as on gpodder.net, so on a private instance anyone could see which podcasts its users follow. Set `RPODDER_PUBLIC_DIRECTORY=false` and they answer only a logged-in user (`401` otherwise); the web UI then sends logged-out visitors from the landing page and Discover to the login page. Syncing is unaffected; a podcast app that searches without sending its credentials gets `401`. Requested by Peter Gille.

### Fixed
- **Release binaries needed the repo's `migrations/` directory** — `rpodder migrate` and `rpodder serve` read the SQL migrations from disk, so a downloaded binary failed with "No such file or directory" outside a checkout. The migrations are now built into the binary and `RPODDER_MIGRATIONS_DIR` is gone; a leftover setting is ignored, and systemd installs no longer need `/usr/share/rpodder/migrations`. Reported by Frans de Jonge.
- **Login page while logged in** — opening `/login` with a live session now goes to your subscriptions, and a session that ended while the tab was closed sends you to the login page with the "session expired" notice instead of showing empty lists.

## 2026.10.7 — 2026-10-29

### Security
- **Opening many new podcasts at once could still exhaust memory** — since 2026.10.6 only a logged-in user makes rpodder read a feed it doesn't know yet, but nothing limited how many of those reads ran together, and each can hold a feed of up to 32 MB in memory while it is parsed. With open registration anyone can sign up, so one account opening dozens of new podcasts at once could still get the process killed. Now at most two of these first reads run at a time across the server; a request waits up to 10 seconds for its turn, then answers as if the feed couldn't be read. A read also finishes when the client hangs up, so the podcast created for a URL that doesn't work is always removed again.
- **A proxy from the environment could reach the server's own network** — with `HTTP_PROXY`, `HTTPS_PROXY` or `ALL_PROXY` set, the proxy resolved feed host names itself, past the check that keeps fetches off internal addresses. Feed, website and icon fetches now ignore these variables unless `RPODDER_ALLOW_PRIVATE_FEEDS=true`, and rpodder logs a warning at startup when they are set.
- **More non-public address ranges are refused** — multicast, IPv6 site-local (`fec0::/10`), local-use NAT64 (`64:ff9b:1::/48`), Teredo (`2001::/32`), the 6to4 relay (`192.88.99.0/24`), and 6to4 addresses (`2002::/16`) that carry a private IPv4 address.

## 2026.10.6 — 2026-10-29

### Security
- **Anonymous requests could make the server fetch any URL** — `GET /api/2/data/podcast.json` and `/api/2/data/podcast/episodes.json` are public, and for an unknown URL they created a podcast and fetched the URL right away. Anyone could make rpodder request internal or loopback addresses (SSRF), fill the database, or point it at a huge feed that got the process OOM-killed and, because the URL stayed in the database for the updater, kept it in a crash loop. These endpoints now fetch a new URL only for a logged-in user; an anonymous request for an unknown podcast gets `404`. Reported by Peter Gille.
- **Fetches no longer reach the server's own network** — feed, website and icon fetches refuse loopback, private, link-local and other non-public addresses, whether given as an IP or as a host name that resolves to one, on the first request and on every redirect; only `http` and `https` are fetched. Set `RPODDER_ALLOW_PRIVATE_FEEDS=true` if you subscribe to feeds hosted on your LAN.
- **A URL whose first read fails is not kept** — the podcast created for it is removed again (unless someone subscribed meanwhile), so the background updater doesn't retry it every cycle.
- **First open of an unknown feed waits at most 10 seconds** — one try instead of three 30-second tries.
- **Feed size and episode count are capped** — a feed body larger than 32 MB is refused instead of read into memory, and a read stores at most the newest 5,000 episodes. This also covers feeds a logged-in user subscribes to.

## 2026.10.5 — 2026-10-27

### Fixed
- **Subscribe did nothing on a podcast your devices already held under another address** — a feed can be known by several URLs (Radio Capital's GR as `…/833`, `…/833.rss` and an older address). The podcast page and the Library compared URLs as text, so a page opened on one address showed **Subscribe** although your devices held the feed under another, and clicking it changed nothing. Subscriptions are now matched by podcast: the page shows **Subscribed** with every device that holds it, and **Unsubscribe** removes it from all of them. New `GET /api/2/me/holdings`.

## 2026.10.4 — 2026-10-27

### Added
- **Cover art and website for feeds that have none** — when a feed carries no image, rpodder now looks on the podcast's website, in order, for an `apple-touch-icon`, the schema.org logo in the page's JSON-LD, `og:image`, the largest declared icon, then `/favicon.ico`. It looks at most once a day per podcast (**Refresh feed** looks again right away), keeps the cover it has if nothing turns up, never lets a favicon replace a real cover, and only fetches http(s) pages on the feed's own host or a public host — never loopback, private or link-local addresses or LAN names. Radio Capital's GR, for one, now shows the station's logo.

### Fixed
- **Website pointing at the feed itself** — some feeds put their own address in `<link>` (Radio Capital's echoes whatever URL it was requested with). rpodder now uses the root of the feed's site instead, without path or query, so a token in a private feed's URL never shows up as the website.
- **Adding a feed pasted from an OPML file** — text such as `…/833" type="rss" text="…"` (or its percent-encoded form `…/833%22%20type=…`) is cut back to the feed address in **Add feed** and Discover.

## 2026.10.3 — 2026-10-13

### Fixed
- **New episodes of most podcasts stopped appearing (2026.10.1–2026.10.2)** — with feed-rs 3, an item's iTunes tags come before its `<enclosure>` as a separate media object, and rpodder only looked at the first one: items without a `<link>` were skipped, items with one were stored under their web page (not playable). The parser now looks through all media objects, preferring audio/video; the next read of each feed restores the missing episodes and removes the copies stored under the web page.
- **Refresh feed did nothing visible** — it started the update in the background and reloaded the list after 3 seconds, often too early. It now downloads the feed in full (ignoring ETag/Last-Modified), waits for the result (up to 25 seconds) and reports how many new episodes it found, or the error.

### Added
- **Volume and mute in the web player**, on the player bar and the phone's Now playing screen, remembered in the browser. (iOS only allows muting.)

## 2026.10.2 — 2026-10-13

### Added
- **Feeds are checked at their own publishing rhythm** — after each read, rpodder schedules the next check at a quarter of the typical gap between recent episodes, between 1 and 24 hours: a news show with three editions a day is checked hourly, a daily show every 6 hours, a weekly show daily. A show that stops publishing drifts back to daily checks; feeds nobody subscribes to stay weekly. Before, a feed with one subscriber was checked every 12–24 hours, so a morning news edition could show up only in the afternoon.
- **Opening a podcast re-reads a stale feed** — if a feed hasn't been checked for an hour, opening its page reads it first (up to 4 seconds; slower feeds finish in the background and the page reloads the episode list once). `episodes.json` reports `"refreshing": true` while that happens.

### Fixed
- A feed update could overwrite a podcast's subscriber count with the value it read before downloading the feed.
- A podcast whose feed has an empty description was downloaded again on every visit to its page.

## 2026.10.1 — 2026-10-13

### Changed
- **Dependency updates** — argon2 0.6 (existing password hashes keep working), feed-rs 3, tower-http 0.7, base64 0.23 and the rest of the Rust tree; the web UI moves to SvelteKit 3 and adapter-static 4; the Helm chart's `common` library goes to 5.3.0. TypeScript stays on 6 until SvelteKit supports TypeScript 7.

## 2026.10.0 — 2026-10-13

### Added
- **Web player** — play episodes in the browser from a podcast's page or from **Continue listening**, with a player bar that keeps playing while you browse and a full-screen *Now playing* view on phones. The player is a sync device (`rpodder-web`): with **Sync listening positions** on it resumes where your phone stopped (and vice versa); it can also join a device sync group from Settings. `episodes.json` items now carry the episode's `url` and `media` URL; new `GET /api/2/me/in-progress` and `GET /api/2/me/positions`.
- **Add a feed by URL** — subscribe to any RSS/Atom address from the Library or by pasting it into Discover, private tokenized feeds included.
- **OPML export from the web UI** — for the whole account (Library, Settings → Your data) or a single device (Devices). Outlines now carry the podcast title, and the download gets a proper file name (`Content-Disposition`).
- **Per-episode download** button on the podcast page, plus played / minutes-left stamps.
- **Light theme** — the interface follows the system theme, or pick Light/Dark in the account menu or Settings → Appearance.

### Changed
- **Redesigned web interface** — the Library is the home page once signed in (subscriptions filed by letter, which devices hold each podcast, last played, filter), the podcast page opens with a catalog card (feed address with copy, devices, listeners), History is grouped by day, Devices has a reworked sync-group editor, and phones get a bottom tab bar. Fonts and icons are bundled: no requests to outside services except podcast artwork and audio.
- **Refresh feed** is shown to administrators only (it always required admin rights).
- History timestamps from PostgreSQL are ISO 8601, like SQLite's.

### Fixed
- **Episode actions uploaded late never reached other devices** — `since` now filters on the time the server received an action instead of the client's timestamp, updated positions are delivered again, and returned cursors no longer skip rows committed during a read. The 1000-action cap is gone, `aggregated=true` returns the latest action per episode, unknown devices are auto-created on upload, and unknown `device`/`podcast` filters return nothing instead of everything.
- **Subscription deltas could list the same URL in both `add` and `remove`.**
- **Duplicate untitled episodes** when two feed fetches ran at once — creating a podcast or episode by URL is now atomic on both databases.

### Security
- **SSO login CSRF** — the OAuth `state` is now bound to the browser that started the login, and logins started on another host are redirected to `RPODDER_BASE_URL` first.
- **Password reset and activation links worked as session cookies** — they are now rejected as logins.
- **Sessions are revoked on credential changes** — password reset, admin set-password, your own password change and deactivation sign out the user's other sessions. A login that was being verified against the old password (or before the deactivation) can no longer slip a session in after the revocation.
- Changing your password without the current one is allowed only from an SSO session.
- Session and one-time tokens use a 64-character random generator.
- Deactivated users' session cookies are rejected; the SSO callback escapes the username it embeds (XSS).

## 2026.5.4 — 2026-05-30

### Fixed
- **Self-registration failed with "Username already exists or registration failed"** — the registration page posted to the admin-only `/api/admin/users` endpoint (which returns 401 for anonymous visitors) instead of the public `/api/2/register` endpoint. New users can now register again.

### Changed
- **Calendar versioning is now unpadded (`YYYY.M.N`)** — the month no longer carries a leading zero (e.g. `2026.5.4`, not `2026.05.4`). This makes the version a valid SemVer string, so the git tag, Docker image tag, `Cargo.toml` and `package.json` versions all match exactly. Historical `2026.0M.x` tags are unaffected.

### Docs
- **Helm charts document every setting** — the packaged `deploy/helm/rpodder/` chart now lists all `RPODDER_*` environment variables (database, SMTP, OAuth/OIDC, Podcast Index, metrics) as commented examples in `values.yaml`, so the full feature surface is discoverable at a glance.
- **TrueCharts wording corrected** — docs now state that TrueCharts support is being explored and may be added after reviewing their contribution guidelines, rather than implying it is already in progress.

## 2026.05.1 — 2026-05-29

### Fixed
- **SQLite "(code: 5) database is locked"** — on slow disks (e.g. Synology NAS, Raspberry Pi) concurrent writes from the background feed updater and API request handlers collided on SQLite's single write lock, surfacing as `(code: 5) database is locked`. Writes now serialize through a single pooled connection, and connections open with WAL journaling + `synchronous=NORMAL` + a 30s `busy_timeout` so contending writers queue instead of failing immediately. Thanks to @update-freak for the report and @nielmin for the corroborating details (#19)

### Changed
- **Dependency updates** — refreshed the full Rust dependency tree, most notably **sqlx 0.8 → 0.9**. sqlx 0.9 audits runtime-built SQL strings via a new `SqlSafeStr` trait, so dynamically assembled queries are now explicitly wrapped with `sqlx::AssertSqlSafe`. Also bumped axum, axum-extra, clap, config, lettre, reqwest, tokio, tower-http and ~130 transitive crates (#14)

## v0.1.1 — 2026-03-23

### Fixed
- **SSO sessions expired after 24 hours** — OAuth/SSO sessions were hardcoded to 24h while regular login sessions lasted 365 days, causing SSO users to lose access daily until re-login

### Added
- **Configurable session duration** — new `RPODDER_SESSION_DURATION_DAYS` setting (default: 90 days) controls session lifetime for both regular and SSO login. Configurable via env var or `session_duration_days` in TOML config

## v0.1.0 — 2026-03-17

Initial release. Full gpodder.net-compatible podcast sync server with web UI.

### Backend (Rust/axum)
- **Auth**: HTTP Basic Auth + session cookies, argon2 password hashing
- **Devices**: CRUD, auto-create on first sync, real subscriber counts
- **Subscriptions**: Simple API (GET/PUT) + Advanced delta API (POST/GET with since), JSON/OPML/TXT formats
- **Episode Actions**: upload/download with filters (since, device, podcast), deduplication, play validation
- **Directory**: search (FTS5/tsvector with prefix matching + LIKE fallback), toplist, tags, suggestions
- **Feed Fetching**: RSS/Atom parsing via feed-rs, conditional GET, on-demand fetch, background updater (30min)
- **Privacy**: detect and hide private/paid feeds with access tokens in URLs
- **Advanced**: sync groups, settings (per scope), podcast lists, chapters, favorites
- **CLI**: `rpodder serve`, `migrate`, `user create/delete`, `repair`
- **Config**: TOML file + `RPODDER_*` env vars
- **Health**: `GET /health` endpoint
- **Multi-DB**: PostgreSQL (scale) + SQLite (self-hosting)
- **URL normalization**: lowercase host, strip trailing slashes, strip fragments

### Web UI (Svelte 5 + Tailwind v4)
- **Embedded in binary** via `rust-embed` (feature `web-ui`, default on)
- **Disableable**: `cargo build --no-default-features` for API-only mode
- **Pages**: home, login, discover (directory/toplist/tag/search/podcast detail), subscriptions, devices
- **Discover**: gpodder.net-style directory with sidebar, categories, tag cloud, podcast detail with paginated episodes
- **Subscribe/Unsubscribe**: from search results, tag pages, podcast detail, subscriptions page
- **Devices**: real sub count, rename, delete with confirmation
- **Privacy**: private feeds hidden from directory, visible in user's subscriptions

### Infrastructure
- Docker multi-stage build (bun frontend + Rust backend)
- docker-compose profiles: dev (PostgreSQL + cargo-watch), sqlite, release
- GitHub Actions CI (build, test, clippy, fmt)
- Systemd service file with security hardening
- Idempotent migrations (IF NOT EXISTS)
- FTS5 repair command (`rpodder repair`)

### Tested with
- Kasts (KDE) — full sync flow verified
- 82 automated tests (unit + integration)
