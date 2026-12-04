# PRD: Server status and server settings, organised by feature

Status: approved, 2026-12-04, with the recommended answers to every open question (see [Decisions on the open questions](#decisions-on-the-open-questions)). Depth: standard. Research: web, plus the self-hosted SearXNG, Firecrawl and Camofox for blocked pages, through four lenses: prior art, UX and visual language, Helm and API patterns, and a contrarian view. Reviewed by ponytail (smallest complete change). Owner: thekoma.

Related:
- the "admin config in DB" decision: analysis and cache limits are edited on one Settings page, never back in /admin;
- [Analysis + Up next PRD](analysis-on-request-up-next-2026-12-01.md);
- specs `docs/specs/episode-cache.md` and `docs/specs/proxy-toggle.md`;
- provider plugins: `docs/specs/provider-plugins.md`, on branch `am/providers`, not merged yet.

## Executive summary

rpodder has a dozen optional features, and nothing says which ones are on, which are broken, or what each one needs. Today three things are mixed up:

- /admin mixes status, operations and user management;
- /settings mixes personal settings with server limits;
- feature state is spread over four endpoints.

This PRD splits the admin surface by job:

- **Status** (the former Admin page) maps every feature with a lamp, its requirements, and a copyable recipe to turn it on.
- **Server settings** sits behind a gear next to the avatar. It holds the runtime settings of each enabled feature, and the users.
- **Account** in the user menu holds personal settings.

One feature catalogue in the server feeds both pages and a Prometheus gauge. The Helm chart and the compose file gain one volume per feature, and their CI values files double as the recipes the UI shows. The work ships in 2026.12.0, by the owner's decision.

## Problem statement

- **Admins cannot see which optional features are active.** SSO, email, registration, Podcast Index search and metrics appear nowhere in the UI.
- **A feature that is off does not say why, or what it needs.** The UI blames `RPODDER_AUDIO_ANALYSIS_ENABLED` even when the build lacks the `audio-analysis` Cargo feature.
- **Server settings live in two places.** Limits and the cache switch are in /settings (admins only). Operations and users are in /admin. An admin who opens Admin looking for "the settings" finds half of them.
- **Requirements are real, but nothing shows them.**
  - The disk cache needs a writable persistent volume.
  - S3 needs a bucket and a small local tmp.
  - Plugins need a local, persistent, executable directory.
  - Media plugins need the cache.

  The Helm chart wires none of these. The default cache dir, `/app/data/cache`, is outside the chart's `/data` volume, so the chart loses the cache on every restart.
- **Nobody can tell what an option costs before turning it on.** The base state of rpodder is "here is the publisher's MP3 link", and it needs nothing. Everything else is optional.

## Target users

- **Homelab admin with compose and SQLite** (Raspberry Pi, NAS). Wants to know what is on, and how much disk the cache will take. Edits `docker-compose.yml`.
- **Kubernetes admin with Helm, PostgreSQL and S3.** Wants each feature's disk and secret as chart values, checked before install, and no volume at all when the features allow it.
- **Regular user.** Sees only Account and nothing about the server.

Moments of need:
- right after install: "what do I have?";
- when something breaks: "why is the cache failing?";
- before turning something on: "what does proxy mode need?".

## Current state

**Admin page.** `web/src/routes/admin/+page.svelte` (367 lines) shows:
- version and database;
- Refresh feeds;
- totals;
- user management;
- analysis counters and operations;
- a cache notice, shown only when there is a problem.

There is no feature overview.

**Settings page.** `web/src/routes/settings/+page.svelte` (268 lines) holds the personal sections. For admins it adds `ServerSettings.svelte` (331 lines) with:
- analysis and cache limits;
- the cache switch;
- the usage meter;
- anchors `#server`, `#server-cache` and `#server-analysis`.

**Navigation** (`web/src/routes/+layout.svelte`):
- admins get an Admin tab in the bar (lines 139-147), which moves to the popover on mobile;
- Settings is in the account popover (line 172).

**Feature flags** come from four places:

| Source | Fields |
|---|---|
| `/auth/sso/info` (public) | sso enabled, provider name, registration, podcastindex, public directory |
| `/api/2/me` | `episode_cache` |
| `/api/admin/settings` | limits, plus `fixed` env facts such as `cache_backend` and `analysis_workers` |
| `/api/admin/cache` | backend, problem (`CacheStatus.problem`), usage |

SMTP state is inferred from an error string.

**Runtime-editable today:** six analysis limits, three cache limits, and the cache switch. `instance_settings` rows override the env defaults. Everything else is env-only.

**Metrics:** hand-written text format, served on a separate port (`rpodder_build_info`, `rpodder_*_total`, `rpodder_db_pool_size`).

**Helm** (`deploy/helm/rpodder`):
- bjw-s common 5.3.0 wrapper, with one `templates/common.yaml`;
- one 2Gi PVC at `/data`, with SQLite at `/data/rpodder.db`;
- no cache, S3 or Secret wiring;
- version 0.1.0, unpublished, `appVersion` 2026.05.1;
- no CI: `deploy/**` is in the CI `paths-ignore`.

**Compose:**
- the `sqlite` profile mounts `sqlite-data` at `/app/data`, with the database and the cache inside it;
- the `release` profile has no volume for `/app/data/cache`, so its cache does not survive a restart.

**Bugs found along the way**, to fix inside this work:
- the chart puts the cache outside its PVC;
- the `release` profile loses its cache on restart;
- the chart comment "audio never stored" has been false since the episode cache;
- `web_ui.rs:4` names an `RPODDER_SERVE_UI` that does not exist;
- `audio-analysis.md` says 3 backfill episodes, but the code says 10;
- the Providers admin card (on `am/providers`) shows no warning when the cache is off.

## Proposed solution

### Information architecture

| Place | Who | What |
|---|---|---|
| **Status** (`/status`, formerly `/admin`; a tab in the bar with a count badge) | admins | **Core card:** a base line ("Episodes play from the publisher. Every feature below is optional."), version, database and its path, feed updater with Refresh feeds, totals. Then one card per feature, grouped as Audio, Access, Integrations and Operations. Operations (re-analyse, refresh feeds) sit inside their card. |
| **Server settings** (`/settings`; gear next to the avatar, labelled "Server settings") | admins | Runtime settings grouped by feature, for enabled features. Each disabled feature that has settings gets one line ("Off · needs a cache backend · Status"). Then Users. |
| **Account** (`/account`, in the user menu) | everyone | Personal settings, moved unchanged from today's /settings. |

Redirects:
- `/admin` redirects to `/status`;
- `/settings` sends non-admins to `/account`;
- in-app links to the old anchors are updated.

DESIGN.md changes to allow the gear in the bar, as navigation to Server settings. This is the owner's decision, and it overrides the rule "the bar carries navigation only".

### The feature catalogue

One static table in the server describes every feature. Each entry has:
- id, group and label;
- how it is switched: build, env or runtime;
- hard requirements ("needs") and soft requirements ("better with");
- runtime settings and operations;
- a live Test, where there is one;
- a docs link;
- its recipe files.

The docs link and the recipe files are required fields, so an entry without them does not compile. The status API, the pages and the metric all read the catalogue.

| Feature | Group | Switched by | Needs (hard) | Better with (soft) | Runtime settings | Test |
|---|---|---|---|---|---|---|
| Episode cache ("proxy mode") | Audio | env backend `disk`/`s3`, runtime switch | disk: a writable persistent volume at the cache mount. s3: endpoint, bucket, credentials, and a local tmp of at least max episode size × workers | n/a | switch, retention, max size, low-space margin | disk writable / bucket reachable |
| Audio analysis | Audio | build `audio-analysis`, env switch | nothing: the download streams to the decoder, so it needs no disk and no RAM proportional to the episode | Episode cache: a re-analysis reads the stored file instead of downloading again | six limits | n/a |
| Provider plugins (ships with `am/providers`) | Integrations | env dir | a local, persistent, executable directory at the plugins mount; outbound HTTPS to GitHub releases, to install | n/a | installed plugins: install, update, remove | n/a |
| Media plugins (ships with `am/provider-media`) | Integrations | n/a | Provider plugins; Episode cache on | n/a | n/a | n/a |
| SSO / OIDC | Access | env issuer, client id, secret | public base URL for the callback | n/a | n/a | OIDC discovery |
| Email (SMTP) | Access | env host, from | n/a | n/a | n/a | SMTP connect and login |
| Registration | Access | env mode | n/a | Email: activation and password reset | n/a | n/a |
| Public directory | Access | env | n/a | n/a | n/a | n/a |
| Podcast Index search | Integrations | env key, secret | n/a | n/a | n/a | API auth |
| Metrics | Operations | env | a free port | n/a | n/a | n/a |
| Web UI | Operations | build `web-ui` | n/a | n/a | n/a | n/a |

Answers to the owner's questions, from the code and the research:

- **Proxy mode** needs a cache backend. That is either a disk volume sized for the max cache size plus the low-space margin, or an S3 bucket plus a small local tmp. With the switch off, the player plays from the publisher and the analysis decodes in memory.
- **Audio analysis needs no disk.** It is better with the cache, so its card lists the cache as "better with", not as a requirement.
- **Plugins do not go in S3.** They are executables, so they need a local, persistent, executable mount. Fetching them from a bucket at start would cost three things:
  - an integrity check on every download;
  - a start-up dependency on S3;
  - a failure on clusters that mount emptyDir `noexec`.

  If the plugins directory is missing, the feature is off and says so.

### Lamps

| State | Glyph (Lucide) | Token | Label | When |
|---|---|---|---|---|
| Off | `circle` (hollow ring) | muted ink | OFF | Not configured. Neutral: it never nags and never counts in the badge. |
| On | `circle-check` | success | ON | Configured, and no recent failure. |
| Attention | `triangle-alert` | warning | ATTENTION | On, but degraded on a hard condition: low space, cache at its cap, daily cap reached. |
| Failing | `octagon-x` | danger, as an outline or soft fill, never a red fill | FAILING | Configured, and the latest evidence is a failure. |
| Not in this build | `circle-dashed` | muted, still 3:1 | NOT IN THIS BUILD | Compiled out. A dimmed row with a docs link only. |

Rules for lamps:
- Every lamp carries a visible label and a one-line reason with its time, for example "S3 upload failed 12 min ago".
- The glyph is `aria-hidden` when the label is visible.
- Requirement rows use the same glyphs, with "Needs" or "Better with" as text.
- An unmet soft requirement is a neutral hint. It never turns a lamp to Attention.
- If a Test cannot run (a timeout before connecting, or a Test of the same feature already running), "Could not check" appears next to the button, and the lamp does not change.
- The Status tab in the bar shows a badge with the count of Failing and Attention features ("2 features need attention"). It is never a bare dot.

### Recipes

A feature that is Off or Failing shows its requirement checklist and a recipe:
- tabs for Helm, Compose and Env, with one copy button per tab;
- a docs link;
- a closing "Run Test" step, where a Test exists.

The snippets are the chart's own CI files, which the server embeds with `include_str!`:
- `deploy/helm/rpodder/ci/<feature>-values.yaml`;
- `deploy/compose/<feature>.yaml`, a compose override.

CI renders the same files the UI shows, so the two cannot drift. Snippets are not pre-filled, and secrets appear as an `existingSecret` name. The cache recipe sets the volume size and `RPODDER_CACHE_MAX_GB` from one documented number.

### Helm and compose

**Values.** Plain bjw-s values, plus `fail` rules, with no custom templates:
- one persistence entry per feature, with `enabled: false` by default: `persistence.data` for SQLite, `persistence.cache` for the disk backend, and `persistence.plugins` when `am/providers` merges;
- each entry takes `size`, `storageClass`, `accessMode` and `existingClaim`.

The admin turns an entry on together with its backend. A `fail` rule catches a mismatch in either direction. For example, the disk backend without `persistence.cache` fails, and so does the reverse.

**Mounts** are fixed everywhere: `/app/data`, `/app/data/cache` and `/app/data/providers`. The image, compose and the code defaults already resolve there. Only the chart moves, from `/data`.

**Upgrade guard.** A `fail` rule rejects a database URL that starts with `sqlite:///data/`, and names the new path. Without it, an upgraded chart would silently open an empty database on the container layer. The PVC stays the same; only the mount path and the URL change.

**S3 backend.** The cache mount is an emptyDir with a `sizeLimit`, holding tmp only. With PostgreSQL, S3 and no plugins, the pod needs no PVC at all.

**Credentials.** These are the S3 keys, the OIDC client secret, the SMTP password and the Podcast Index secret. They use bjw-s's native `secretKeyRef` and `envFrom` against an `existingSecret`, or the `secrets:` block for a Secret the chart creates. The chart ships these as commented values, not template code.

**Deployment.** The chart sets `RPODDER_CACHE_DIR` and `RPODDER_PROVIDERS_DIR` to the mounts, which fixes the cache-outside-PVC bug. It also sets:
- `strategy: Recreate` with one replica, because RWO volumes cannot attach to two pods;
- `fsGroup: 1000`.

**Validation:**
- `values.schema.json` with `if/then` for per-feature values;
- the `fail` rules above;
- a new chart workflow on `deploy/helm/**` that runs `helm lint`, `helm template` over every `ci/*-values.yaml`, and the negative cases. It must not trigger a release.

**Compose:**
- it mirrors the per-feature volumes through the override files;
- `sqlite-data` and `pgdata` keep their names and mount points;
- the `release` profile gets a cache volume.

## Scope

**In:**
- the three pages, the redirects, the gear and the badge;
- the feature catalogue, the status endpoint, the Test endpoint, the attention count and the metric;
- the lamp and recipe components;
- Helm per-feature volumes, secrets as values, the schema, the `fail` rules and the upgrade guard;
- the chart CI, plus a chart version bump with `appVersion` following the release;
- the compose override files and volumes;
- docs: the admin guide for each feature, and DESIGN.md;
- the bugs listed under Current state.

**Out:**
- editing env-only settings from the UI: the backend, disks, secrets, SSO and SMTP stay in env and Helm;
- per-field provenance (env default compared with override);
- background probes;
- pre-filled snippets;
- plugin storage in S3;
- a Helm chart repository, or publishing the chart;
- multi-replica support;
- translating the UI;
- the follow-ups listed at the end.

## User stories

1. As an admin, I open Status and see on one screen which features are on, off, failing or compiled out, each with its reason.
2. As an admin, I open the Episode cache card while it is off. I see what it needs, how much disk it will use, and a Helm or compose snippet I can adapt and paste.
3. As an admin, I press Test on SSO and get "ok", "unreachable" or "rejected", with no raw error and no URL.
4. As an admin, I click the gear and change the cache retention, in the one place where server settings live.
5. As an admin, I see "1" on the Status tab when the S3 bucket starts refusing uploads.
6. As a regular user, I find my personal settings under Account, and I never see server settings.
7. As a Kubernetes admin, I run `helm install` with the disk backend and no cache volume, and it fails with a message that names the missing value.

## Functional requirements

**Navigation and pages**

- **FR1** Admins get two entries that non-admins do not see:
  - a Status tab in the bar (in the popover on mobile);
  - a gear next to the avatar, whose accessible name and tooltip are "Server settings".
- **FR2** `/status` shows the Core card, including the base line and the database path. Below it come the feature cards, grouped as Audio, Access, Integrations and Operations, in catalogue order. If the status endpoint fails, the page shows one error row.
- **FR3** `/settings` shows admins the runtime settings of each enabled feature, then Users.
  - Each disabled feature that has settings gets one line: its state, its first unmet requirement, and a link to its Status card.
  - Non-admins are redirected to `/account`.
- **FR4** `/account` holds every personal setting from today's `/settings`, with unchanged behaviour.
- **FR5** `/admin` redirects to `/status`. In-app links to `#server`, `#server-cache` and `#server-analysis` point to the new sections.
- **FR6** Refresh feeds, re-analyse and the other analysis operations move into their cards, with unchanged behaviour.

**Server**

- **FR7** A static feature catalogue lists every feature in the table above. The docs link and the recipe files are required fields, and the metric is generated by iterating the catalogue.
- **FR8** `GET /api/admin/features` is admin only. For each feature it returns:
  - `id`, `group` and `label`;
  - `in_build`, `enabled`, `state` (`off|on|attention|failing`), `reason` and `since`;
  - `requirements[]`, where each item has `kind: needs|better_with`, `label`, `met: true|false|null`, and `fix` (env names plus the recipe file contents);
  - the `settings` anchor;
  - `test`: whether one is available, plus the last outcome and its time.

  It never returns a secret, and never a feed, enclosure or copy URL.
- **FR9** Feature state comes from three sources:
  - the configuration at start-up;
  - `CacheStatus.problem`;
  - one in-memory map `feature → (outcome, at)`, written only by the Test endpoint and by the cache store's error path.

  The map resets on restart, and a later success clears a failure.
- **FR10** `POST /api/admin/features/{id}/test` is admin only. It:
  - takes no input, and uses only the stored configuration;
  - times out after 10 s;
  - runs at most one Test per feature at a time (`try_lock`);
  - answers `ok`, `unreachable`, `rejected`, `misconfigured` or `could_not_check`;
  - logs the outcome without hosts, URLs or credentials.
- **FR11** `/api/2/me` adds, for admins only, `attention`: the count of Failing and Attention features.
- **FR12** `/metrics` exposes `rpodder_feature_state{feature, state}`, with one series per state per feature, and exactly one of them at 1. Compiled-out features report `off`. Labels never carry URLs or secrets.

**Components**

- **FR13** A lamp component renders the five states of the Lamps table, with glyph, label and reason. Cards and requirement rows both use it. The stamp stays for record state only.
- **FR14** A recipe component renders the requirement checklist, the Helm, Compose and Env tabs (each with a copy button), the docs link and the Test step.

**Helm and compose**

- **FR15** The chart has `persistence.data`, `persistence.cache` and, with `am/providers`, `persistence.plugins`.
  - Each entry defaults to `enabled: false`, except `data`, which is on for SQLite.
  - Each honours `existingClaim`, `storageClass`, `accessMode` and `size`.
  - Each mounts at its fixed path.
- **FR16** `fail` rules reject these combinations, and each message names the missing value:
  - the disk backend without `persistence.cache`, and the reverse;
  - the S3 backend without a bucket or credentials;
  - a SQLite database URL under `/data/`.
- **FR17** With the S3 backend:
  - the cache mount is an emptyDir with `sizeLimit`;
  - endpoint, bucket and region are values;
  - all four secrets are documented as commented bjw-s values, using `existingSecret` plus key names, or the chart's `secrets:` block.
- **FR18** The chart sets `RPODDER_CACHE_DIR`, `RPODDER_PROVIDERS_DIR` and the SQLite URL to the mounts. It also sets `strategy: Recreate` with one replica, and `fsGroup: 1000` with `fsGroupChangePolicy: OnRootMismatch`.
- **FR19** CI validates the chart and the compose files:
  - `values.schema.json` rejects wrong types and missing per-feature values;
  - a chart workflow on `deploy/helm/**` runs lint, template over `ci/*-values.yaml`, and the negative cases, and never tags a release;
  - every `deploy/compose/<feature>.yaml` passes `docker compose -f docker-compose.yml -f <file> config`.
- **FR20** In compose, `sqlite-data` and `pgdata` keep their names and mount points, and the `release` profile's cache survives a restart.

## Non-functional requirements

- **Performance:**
  - The status endpoint reads in-memory state and configuration, plus at most one database query.
  - There is no background probe.
  - Nothing new runs on a Raspberry Pi unless an admin presses Test.
- **Accessibility:** WCAG 2.2 AA.
  - Text is 4.5:1; glyphs and lamp outlines are 3:1, in both themes.
  - State is never shown by colour alone: shape, label and reason carry it.
  - The badge has an accessible name.
  - The tabs are an ARIA tablist.
  - Everything works from the keyboard.
  - Glyphs are checked at 12 px and 16 px, and under deuteranopia and protanopia simulation.
- **Security and privacy:**
  - The status, Test and settings endpoints sit behind `require_admin_layer`.
  - The Test is input-free, runs one at a time per feature, and gives coarse answers. Test buttons have been an SSRF and port-probing route in FreeScout and OpenProject.
  - No secret appears in any API, recipe, log or metric label.
  - The S3 endpoint and bucket are shown to admins only.
  - The public `/auth/sso/info` keeps its current fields and gains none.
- **Build variants:** works with `--no-default-features`, where the API reports `web-ui` as not in the build, and without `audio-analysis`.
- **Footprint:** in compose, the per-feature volumes are named volumes, so a Pi needs no sizing work.
- **i18n:** English UI, as today.

## Success metrics

- Every runtime-editable setting is reachable from exactly one place, Server settings. /status holds no form fields. Checked in review.
- Every catalogue entry has a docs link, recipe files and a metric series. The types enforce the first two; the metric is generated from the catalogue.
- CI renders 100% of the files the UI shows as recipes.
- The chart workflow renders at least these combinations:
  - SQLite with the cache off;
  - SQLite with the disk cache;
  - PostgreSQL with S3 and no volume;
  - plugins on, once `am/providers` merges.

  It also fails on the invalid combinations, including the `/data` URL guard.
- Owner check, on the mocks and on the build: from Status, find why a feature is off and copy a working snippet in under a minute. Do this for the cache, SSO and plugins.

## Risks and mitigations

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| R1 A large change inside 2026.12.0, on top of the uncommitted SSO fixes. The contrarian lens recommended shipping the Helm part in the next release. | high | high | The owner chose to ship inside. Two tracks run in parallel (see Implementation hints), each step green on its own. The release waits for both, plus the E2E on both databases. |
| R2 Snippets drift from the chart. | low | medium | The snippets are the CI files. |
| R3 Test buttons used to probe the network or credentials. | low (endpoints come from env) | high | FR10: admin only, no input, coarse answers. |
| R4 The mount move loses chart users' data. | medium | high | Only the chart moves. The upgrade guard (FR16) stops a stale `/data` URL. The PVC stays, and a migration note is added. |
| R5 An RWO volume gets stuck on rollout (Multi-Attach). | medium on multi-node | medium | `strategy: Recreate` with one replica. |
| R6 Admins read the gear as "my settings". | medium | low | Label and accessible name "Server settings", a page title to match, admins only, and Account in the user menu. |
| R7 Too many lamp states to read at a glance. | medium | low | Distinct shapes, a mono label and a reason line. Off and Not in this build stay quiet. |
| R8 A lamp stays Failing after the cause is gone (Home Assistant's "repair won't go away"). | medium | medium | A later success clears it, and the reason names the time. |
| R9 The plugin branches do not merge in time. | medium | low | Their catalogue entries, recipe files and `persistence.plugins` ship with those branches. |
| R10 A page full of Off lamps reads as "broken". | medium | low | The base line on the Core card. |

## Implementation hints

Two tracks, with each step green on its own:

- **Track A, the product:**
  - **A1. Mocks.** Status, Server settings and Account, in the Design canvas, in the DESIGN.md world, with real data and impeccable. The owner and ponytail review them. It needs no code, and owner review is the long pole, so it starts first.
  - **A2. Server.** The catalogue, `/api/admin/features`, the Test endpoint, the `/me` count and the metric. The mocks fix the contract.
  - **A3. Pages.** The Account move first, since it is a pure move. Then Server settings, then Status with the lamp and recipe components.
- **Track B, the chart, in parallel:**
  - the chart workflow;
  - per-feature persistence, the `fail` rules and the upgrade guard;
  - the `ci/*-values.yaml` files;
  - the compose override files.
- **Last:** docs, DESIGN.md, the bug list, and the E2E on SQLite and PostgreSQL.

## Decisions on the open questions

The owner approved the recommended answers on 2026-12-04. Each one already shapes the sections above.

- **OQ1 Helm values shape.** Plain bjw-s values plus `fail` rules, with no `features:` block.
  - bjw-s already covers G8 without templates.
  - The research found no chart that uses a `features:` block.
  - The cost is two lines per feature, in files that double as recipes.
- **OQ2 Mounts.** `/app/data`, `/app/data/cache` and `/app/data/providers` everywhere. Only the chart moves (version 0.1.0, unpublished), behind the upgrade guard.
- **OQ3 Image default database URL** (`sqlite://rpodder.db`, which resolves to `/app/rpodder.db`). It stays unchanged.
  - Compose and the chart set the URL explicitly.
  - Changing the default would break `docker run` users who mount `/app/rpodder.db`.
- **OQ4 A failed Test.** It turns the lamp to Failing, because it is real evidence. "Could not check" leaves the lamp unchanged.
- **OQ5 Soft requirements.** They are neutral hints and never cause Attention. This follows Nextcloud's experience, where warnings on optional things annoyed admins.
- **OQ6 Disabled features in Server settings.** Each one gets one line instead of being hidden.
- **OQ7 The badge.** It shows one count of Failing and Attention ("need attention").

**Needs human verification:**
- the Carbon status-indicator element list (v10 and the current page differ);
- the shape of Paperless `/api/status/`;
- Plex, Navidrome, Audiobookshelf and Authentik were not read;
- what popular homelab charts do with per-feature PVCs;
- the bjw-s 5.3.0 field names for `secrets:` and `emptyDir.sizeLimit`, to check against its schema in track B.

## Sources & references

**Prior art**
- Immich config file and jobs: https://docs.immich.app/install/config-file, https://docs.immich.app/administration/jobs-workers
- Immich server features endpoint: https://github.com/immich-app/immich/issues/16438
- Jellyfin static config vs runtime settings: https://jellyfin.org/docs/general/administration/configuration/
- Jellyfin missing ffmpeg: https://forum.jellyfin.org/t-solved-ffmpeg-path-not-set
- Home Assistant Repairs: https://www.home-assistant.io/integrations/repairs/, https://contributors.home-assistant.io/core/integrations/repairs/, https://community.home-assistant.io/t/repair-warning-wont-go-away/761407
- Nextcloud setup warnings and checks: https://docs.nextcloud.com/server/stable/admin_manual/configuration_server/security_setup_warnings.html, https://docs.nextcloud.com/server/stable/developer_manual/digging_deeper/setup_checks.html, https://help.nextcloud.com/t/many-could-not-check-on-security-and-setup-warnings/201840
- Paperless-ngx system status: https://github.com/paperless-ngx/paperless-ngx/discussions/10632, https://docs.paperless-ngx.com/changelog/
- Gitea self check and config: https://github.com/go-gitea/gitea/blob/main/templates/admin/self_check.tmpl, https://github.com/go-gitea/gitea/blob/main/templates/admin/config.tmpl
- Mastodon server checks: https://github.com/mastodon/mastodon/blob/main/app/views/admin/dashboard/index.html.haml
- Grafana feature toggles: https://grafana.com/docs/grafana/latest/setup-grafana/configure-grafana/feature-toggles/
- GitLab Admin Area: https://docs.gitlab.com/administration/admin_area

**UX and accessibility**
- WCAG 2.2 use of colour: https://www.w3.org/WAI/WCAG22/Understanding/use-of-color.html
- Carbon status indicators: https://carbondesignsystem.com/patterns/status-indicator-pattern
- Primer: https://primer.style/octicons/usage-guidelines, https://primer.style/product/components/state-label/accessibility
- Unraid colour-blind request: https://forums.unraid.net/topic/33117-section-508-compliance-webgui-indicator-support-for-color-blind-users/
- TrueNAS app storage: https://apps.truenas.com/getting-started/app-storage/
- Grafana plugin dependencies: https://grafana.com/developers/plugin-tools/reference/plugin-json

**Helm and API**
- bjw-s persistence: https://bjw-s-labs.github.io/helm-charts/docs/app-template/reference/persistence/
- bjw-s PR validation workflow: https://raw.githubusercontent.com/bjw-s-labs/helm-charts/main/.github/workflows/pr-validate.yaml
- GitLab chart object storage secrets: https://docs.gitlab.com/charts/advanced/external-object-storage/
- JSON Schema conditionals: https://json-schema.org/understanding-json-schema/reference/conditionals
- Kubernetes bind mount options (alpha): https://kubernetes.io/docs/tasks/configure-pod-container/configure-bind-mount-options/
- noexec emptyDir: https://vcluster.com/docs/vcluster/troubleshoot/noexec-emptydir-volumes
- OpenMetrics: https://prometheus.io/docs/specs/om/, https://opentelemetry.io/docs/specs/otel/compatibility/prometheus_and_openmetrics/

**Risk**
- Confusion between personal and global settings: https://redmine.gc.cuny.edu/issues/21095, https://emby.media/community/topic/93904-combine-settings-and-manage-server-icons, https://www.github.com/invoiceninja/invoiceninja/discussions/8897
- Test-button SSRF: https://fluidattacks.com/advisories/freer
- RWO volumes and a chart-made plugins PVC: https://issues.redhat.com/browse/RHIDP-5344

## Out-of-scope follow-ups

- Per-field provenance in Server settings (env default compared with override), after the Immich lesson.
- Failure evidence from the mailer, OIDC and plugin paths, if someone asks "why is it red" without having pressed Test.
- Pre-filled snippets.
- kubeconform in the chart workflow.
- SSO auto-create ignores the registration policy.
- reqwest clients without timeouts.
- `unsubscribe` with `ref_url=""`.
- The accepted round-6 review items from PR #50.
- Plugins fetched from GitHub releases at start, for read-only root filesystems, if someone asks.
- A Helm chart repository, and publishing the chart.
- Editing env-only settings from the UI.
