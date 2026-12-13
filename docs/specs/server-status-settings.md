# Design: server status and server settings, by feature

**Status:** draft rev 5, 2026-12-04. The design check hit its three-revision cap at round 4 with small gaps left. The owner was asleep, so the safest option was taken: rev 5 folds every remaining gap in, and implementation starts.

**Source:** implements `docs/prds/server-status-settings-by-feature-2026-12-04.md` (the PRD). The section and FR numbers below refer to it. The PRD's decisions (G1-G17, OQ1-OQ7) are fixed and are not reopened here.

**Rev 2** folds in:
- the goldfish critic and readiness passes;
- ponytail's design review: an S3 probe by PUT and DELETE, the CI path filter, and cuts to compose, `core`, the busy lock, the ServerSettings split, `switched_by`, `requirements[].env`, the schema regex and rule 7.

**Rev 3** folds in round 2:
- ponytail: the 24 h window applies to the cache's store event only, and `test` is null for features with no Test;
- critic and readiness:
  - unknown cache backend and registration values;
  - the copy when a Test passes but a restart is still due;
  - the S3 DELETE outcome;
  - `misconfigured` counts as Failing;
  - the cache accessors;
  - the analysis usage in the reason, so the E2E proves the PostgreSQL query;
  - exact test values, the fail-case contents, the build variants and the footprint.

**Rev 4** folds in round 3 and the mocks:
- `/me` built as a map;
- compose: one owner per key, with the database URL interpolated from `.env`, the override carrying only the volume, and Compose ≥ 2.24;
- the cache directory created in the image;
- the S3 requirement keyed on the backend;
- probes run in a spawned task, so a timeout cannot leave an S3 object, and the S3 temp file goes in `<cache_dir>/tmp`;
- the S3 status mapping;
- the email error kinds as an enum;
- the Rust view structs;
- Recipe defaults, AnalysisOps conditions, requirement rows while off, "Last test" only after a pass;
- the E2E preconditions and exact paths.

**Rev 5** folds in round 4 (the cap round):
- the cache problem reason is built as `format!("{problem}. Fix it and restart.")`; cache rule 6's reason carries no time, because FeatureCard appends `ago(since)`;
- one byte formatter, `fmt_bytes`, with fixed units;
- `UsersAdmin` renders its own section, heading and count; the `#users` hash claim is gone;
- the Core card shows "—" for a value whose source returned null;
- the mocks canvas is cited; `server-status.md` has fixed headings;
- test 7 reaches `set_free_bytes` through `Store::Disk`; a `CHANGELOG.md` entry; the 0.1.0 chart's explicit database URL in rule 1 and the README; `limitsForm`'s labelledby argument renamed with the section ids;
- rebutted: the badge counts attention as well as failing, because the owner decided "Badge Failing + Attention" (G16).
- a last readiness pass (round 5, run in the background while work started) asked about the web move and the docs; its answers are folded in: the admin page's Episode cache notice and Running dot go, the AnalysisOps line range, `ago` plurals, the docs check, the E2E `attention` check, the Test-failure reload, and `bun run build` as a gate. The round-5 critic's points are folded in too: the switch body `{"enabled":0}`, one HTTP status mapping for SSO and Podcast Index, tests for the store-evidence wiring and the S3 probe branches, the probe key under `episodes/`, a catch path on the Status page, hash scrolling on Status, Server settings waiting for the features, and the version pins bumped by the release commit with a CI check.

## Why

The owner's words (PRD, Problem statement): "Admin non è admin ma è il server status". Today `/admin` holds half of the server's context and `/settings` holds the other half, mixed with personal settings. Admins cannot see:
- which features are on;
- what each one needs;
- how to turn one on in Helm or compose.

This design delivers PRD §Proposed solution:
- a `/status` feature map with lamps, requirements and recipes;
- a gear-opened Server settings page, grouped by feature;
- personal settings in `/account`;
- per-feature volumes and `fail` rules in the Helm chart and in compose.

## Scope

**In** (PRD §Scope "In"):
- **Pages:** `/status`, `/settings` (Server settings) and `/account`, plus the `/admin` redirect, the gear, and the Status tab with its badge.
- **API and metric:** the feature catalogue, `GET /api/admin/features`, `POST /api/admin/features/{id}/test`, `attention` in `/api/2/me`, and the `rpodder_feature_state` metric.
- **Components:** `Lamp`, `FeatureCard`, `Recipe`, `UsersAdmin` and `AnalysisOps`.
- **Helm:**
  - per-feature persistence and fixed mounts;
  - six `fail` rules, including the `/data` upgrade guard;
  - secrets as commented values;
  - a minimal `values.schema.json`;
  - `strategy: Recreate` and `fsGroup`;
  - the CI values files and the negative cases;
  - a chart workflow;
  - chart version 0.2.0 with `appVersion` 2026.12.0.
- **Compose:** `deploy/compose/base.yaml`, which loads an optional `.env`; the `cache-disk.yaml` override; and a cache volume for the repo's `release` profile.
- **CI and build:**
  - `ci.yml` stops ignoring the files the server compiles in;
  - the `Dockerfile` copies `deploy/` into the build stage.
- **Docs and fixes:** docs, DESIGN.md, CLAUDE.md, and the PRD's bug list.

**Out** (PRD §Scope "Out" and the follow-ups):
- editing env-only settings from the UI;
- per-field provenance;
- background probes;
- pre-filled snippets;
- plugin storage in S3;
- publishing the chart;
- multi-replica;
- i18n;
- runtime evidence from the mailer and OIDC sign-in (plugins: `docs/specs/status-plugins.md`);
- kubeconform;
- the `media_plugins` entry, which ships with its branch (PRD R9); the `plugins` entry and `persistence.plugins` are in `docs/specs/status-plugins.md`.

**Where this differs from the PRD's wording.** No decision is reopened.
1. **FR8 `enabled` is `configured`.** It means the env asks for the feature: a cache backend is set, an issuer and client id are set, and so on. A broken feature is configured and Failing, so it keeps its Test and its settings. The cache can be configured while its runtime switch is off, so the lamp then says Off.
2. **FR9: two evidence records, not one map, and the newest wins.** Test outcomes live in a map in `AppState`. The cache's last store outcome lives on `EpisodeCache`, which has no handle on `AppState`. The rule does not change: a later success clears a failure. A store event older than 24 h is ignored, so an idle cache does not stay Failing for ever. A Test record lasts until the next Test or a restart (R8: only evidence clears a failure).
3. **FR10: no per-feature busy lock.** The probes are idempotent, and the button is disabled while its request runs (ponytail). `could_not_check` therefore comes only from the 10 s timeout.
4. **FR7: `recipes` is required on every entry, but not every recipe has files.**
   - Features with a volume, a secret or a port get a Helm CI values file.
   - Only the disk cache gets a compose override, because it adds a volume. Every other compose change is env lines in the `.env` that `base.yaml` loads.
   - Every recipe has an Env snippet.
   - Web UI is a build-time feature and has none.
5. **FR19: compose validation runs `base.yaml` and `base.yaml` plus `cache-disk.yaml`.** The repo's `docker-compose.yml` is the dev and E2E file and has no `rpodder` service.
6. **NFR "at most one database query" becomes at most two small queries.** One reads the eviction warning (only when a cache exists), the other today's analysis usage (only when a daily cap is set).
7. **FR16 adds rule 2: SQLite needs the data volume.** Without it, the database is lost on restart. That is the same harm the upgrade guard prevents.

## Surfaces touched

### Server (`crates/rpodder-server/src/`)

**New files:**
- `features/mod.rs`: types, `CATALOGUE`, `snapshot()`, `attention_count()`, `render_metric()`.
- `features/probe.rs`: the Test runners.
- `features/recipes.rs`: the recipe constants and their `include_str!`s. The relative path from that file is `../../../../deploy/…`.
- `routes/features.rs`: the two handlers.
- `tests/features.rs`: the new tests.

**Changes to existing files:**

| File | Change |
|---|---|
| `main.rs` | `mod features;`, two routes in the `admin` group (~line 539), `feature_tests: Arc::default()` in the `AppState` literal (line 182) |
| `routes/mod.rs` | `pub mod features;` |
| `state.rs` | `pub feature_tests: Arc<features::FeatureTests>` |
| `tests/mod.rs` | `feature_tests: Arc::default()` in the `TestApp` literal (line 76); `mod features;` |
| `cache/mod.rs` | `store_health: Mutex<Option<StoreEvent>>` on `EpisodeCache` (`None` in `EpisodeCache::new`), plus `last_store()` and `note_store()` |
| `cache/download.rs` | `self.note_store(false)` right after line 132 (`self.fail(entry_id, &key, "store")`) and `self.note_store(true)` right before line 158 (`info!(…"cache: episode stored")`). Both sit in `impl EpisodeCache` (`run_download(self: &Arc<Self>, …)`) |
| `cache/s3.rs` | new `pub(crate) async fn probe(&self, tmp_dir: &Path) -> TestOutcome` on `S3Store` |
| `email.rs` | split `build_transport` into `fn transport_builder(config) -> Result<SmtpTransportBuilder, String>`. `build_transport` becomes `transport_builder(config)?.build()`, with unchanged behaviour. New `pub(crate) enum ProbeError { Build, Permanent, Transient, Tls, Other }` and `pub(crate) fn test_connection(config) -> Result<bool, ProbeError>`: `transport_builder` failing gives `Build` (its String is dropped), then it builds with `.timeout(Some(Duration::from_secs(8)))` and calls lettre's `test_connection()`. A lettre error maps in this order: `is_permanent()` → `Permanent`, `is_transient()` → `Transient`, `is_tls()` → `Tls`, else `Other`. No error text leaves the function |
| `podcast_index.rs` | new `pub(crate) async fn probe(config) -> TestOutcome`, reusing the private `auth_headers` |
| `routes/admin.rs` | `me` (line 741) adds `attention` (see `/api/2/me`) |
| `state.rs` / `main.rs` | `feature_tests` is a `pub` field. The metrics router (`main.rs:214-231`) is built with `state.clone()`, so it shares the same `Arc<FeatureTests>` and sees every Test result |
| `routes/health.rs` | `metrics` appends `features::render_metric(&snapshot)` |
| `web_ui.rs:4` | fix the comment that names a non-existent `RPODDER_SERVE_UI` (bug list) |

### Web (`web/src/`)

**Routes:**
- NEW `routes/status/+page.svelte`.
- NEW `routes/account/+page.svelte`: a copy of today's `routes/settings/+page.svelte` without the `ServerSettings` mount (line 267), with the h1 and `<title>` "Account".
- REWRITE `routes/settings/+page.svelte` as Server settings.
- `routes/admin/+page.svelte` is deleted and REPLACED by `routes/admin/+page.ts`, a redirect. Its other parts go with it:
  - the header's green "Running" dot (lines 163-169): a page that loads is a running server, and the Core card shows the version and database;
  - the Episode cache notice (lines 344-367): the cache lamp's reason replaces it on Status (rules 1, 5 and 6), and Server settings keeps its full warning notice, so `cacheWarningText` in `lib/cacheLogic.ts` and its tests stay. The lamp's 24 h window differs from the old `still_low` trigger on purpose (FR9).
- `routes/+layout.svelte`: the Status tab and badge, the gear, the popover entries, and `setAttention` in the `getMe()` effect.
- `routes/devices/+page.svelte:375`: `href="/settings"` becomes `href="/account"`.

**Components:**
- NEW `lib/components/Lamp.svelte`, `FeatureCard.svelte` and `Recipe.svelte`.
- NEW `lib/components/UsersAdmin.svelte`: the admin page's Users section (lines 190-268) with its script, moved unchanged:
  - state: `users`, `showCreateForm`, `newUsername`, `newPassword`, `newEmail`, `creating`, `setPasswordUser`, `setPasswordValue`;
  - handlers: `handleCreate`, `run`, `handleDeactivate`, `handleActivate`, `handleToggleAdmin`, `handleDelete`, `handleResetPassword`, `confirmSetPassword`.
  - It has no props, and loads `getAdminUsers()` itself in an `$effect` with a `browser` guard and a loaded flag.
  - It renders the whole section: `<section id="users" aria-labelledby="users-h">`, the h2 "Users" (`id="users-h"`) with the brass count of `users.length`, then the list and forms, as the admin page does today.
- NEW `lib/components/AnalysisOps.svelte`: the admin page's Audio analysis section (lines 270-342, from `{#if analysis}` to its closing `{/if}`) with `analysisAction`, `analysisUrl`, `analysisBusy` and `mb()`, moved unchanged.
  - Props: `{ analysis: AnalysisAdmin; onchange: () => void }`. `onchange` replaces the `loadData()` call in `analysisAction`'s `finally`.
  - The section's own `<h2>` goes, because the card shows the label.
- `lib/components/ServerSettings.svelte`:
  - new props `{ showCache: boolean; showAnalysis: boolean; onsaved?: () => void }`;
  - the cache section is wrapped in `{#if showCache}` and the analysis section in `{#if showAnalysis}`;
  - the cache section moves before analysis;
  - the "Server" group heading (`h2 id="server"`, line 217) is removed;
  - the section ids become `cache` and `analysis` (from `server-cache` and `server-analysis`): the `section(...)` id, the `<section aria-labelledby>` and `limitsForm`'s last (`labelledby`) argument, at lines 230, 231, 236, 241, 242 and 326;
  - the comment at line 36 becomes "A link from Status (#cache, #analysis) arrives before these sections exist.";
  - `onsaved?.()` runs after every successful save or reset.
  - The hash-scroll in `load()` already reads `location.hash` generically and stays as it is.
- NEW `lib/features.ts` (`attentionLabel`, `requirementGlyph`, `ago`) and `lib/features.test.ts`, added to the `test` script in `web/package.json`.
- `lib/api.ts`: the types, `getFeatures()`, `testFeature()`, and `MeInfo.attention`.
- `lib/auth.svelte.ts`: an `attention` number in memory, `setAttention()`, and a reset to 0 in `logout()`.

### Deploy and CI

- `deploy/helm/rpodder/`: `values.yaml`, `Chart.yaml`, `templates/common.yaml`, NEW `templates/_validate.tpl`, NEW `values.schema.json`, NEW `ci/*-values.yaml`, `README.md`.
- NEW `deploy/helm/fail-cases/*.yaml`.
- NEW `deploy/compose/base.yaml` and `deploy/compose/cache-disk.yaml`.
- `docker-compose.yml`: the `release-cache` volume on `rpodder-release`.
- `Dockerfile`:
  - `COPY deploy/ deploy/` after `COPY migrations/ migrations/` (line 37);
  - line 75 becomes `RUN mkdir -p /app/data/cache && chown -R rpodder:rpodder /app/data`. A fresh named volume mounted at `/app/data/cache` then copies that ownership, so the disk cache can write on first start instead of failing with `PROBLEM_DIR`.
- `.github/workflows/ci.yml`: in both `paths-ignore` lists, `'deploy/**'` becomes these four entries:
  - `'deploy/helm/rpodder/templates/**'`
  - `'deploy/helm/rpodder/*.yaml'`
  - `'deploy/helm/rpodder/values.schema.json'`
  - `'deploy/helm/fail-cases/**'`

  The compiled-in files (`deploy/helm/rpodder/ci/**` and `deploy/compose/**`) then trigger the Rust tests and the image build, and a recipe change on `main` cuts a release, as any binary change does. For the ignored chart files, `chart.yml` is the only guard.
- NEW `.github/workflows/chart.yml`.

### Docs

- NEW `docs/src/admin-guide/server-status.md`, with a nav entry under Administration in `mkdocs.yml`. Its headings: "What the page shows"; "Lamp states" (a table of the five states, with Attention against Failing spelled out); "The Test button" (what each outcome means, and that Could not check leaves the lamp alone); "What the Test touches" (the S3 probe needs `PutObject` and `DeleteObject` under `episodes/`, and may leave an `episodes/.rpodder-probe-…` object if the DELETE fails); "Recipes" (Helm, compose `.env`, Env); "The Status badge"; "The metric" (`rpodder_feature_state`).
- `CHANGELOG.md`: the 2026.12.0 entry gains the Status page, Server settings and Account, and a breaking note for the chart (0.2.0 mounts the data volume at `/app/data`; a values file that sets `sqlite:///data/…` now fails with a message saying what to change).
- `getting-started/kubernetes.md`: persistence per feature, the mount move with a migration note, and secrets.
- `getting-started/docker.md`: `base.yaml`, `.env` and the override, with the minimum Docker Compose 2.24 (for `env_file` with `required: false`).
- `admin-guide/audio-analysis.md`: 3 becomes 10 backfill episodes.
- `admin-guide/episode-cache.md`: sizing.
- `admin-guide/user-management.md`: a short "Email (SMTP)" section.
- `getting-started/configuration.md`: add `rpodder_feature_state` to the list of exposed metrics in its existing Metrics section (line 87).
- `DESIGN.md`: the gear in the bar and the Lamp component.
- `CLAUDE.md`: Workspace, Key Design Decisions, and the routes.

No DB table, migration, repo trait or env var is added.

## Interfaces

### Catalogue (`features/mod.rs`)

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureId { Cache, Analysis, Sso, Email, Registration, Directory, PodcastIndex, Metrics, WebUi }
// as_str(): "cache" "analysis" "sso" "email" "registration" "directory" "podcast_index" "metrics" "web_ui"
// parse(&str) -> Option<FeatureId>

#[derive(Clone, Copy, Serialize)] #[serde(rename_all = "snake_case")]
pub enum Group { Audio, Access, Integrations, Operations }

#[derive(Clone, Copy, PartialEq, Eq, Serialize)] #[serde(rename_all = "snake_case")]
pub enum State { Off, On, Attention, Failing }        // metric order

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)] #[serde(rename_all = "snake_case")]
pub enum TestOutcome { Ok, Unreachable, Rejected, Misconfigured, CouldNotCheck }

pub struct Recipe {
    pub id: &'static str,              // "cache-disk"
    pub label: &'static str,           // "Disk volume"; "" when it is the feature's only recipe
    pub helm: Option<&'static str>,    // include_str!("../../../../deploy/helm/rpodder/ci/<id>-values.yaml")
    pub compose: Option<&'static str>, // include_str!("../../../../deploy/compose/<id>.yaml"), cache-disk only
    pub env: &'static str,             // inline const, KEY=value lines
}

pub struct Feature {
    pub id: FeatureId,
    pub group: Group,
    pub label: &'static str,
    pub summary: &'static str,
    pub settings: Option<&'static str>, // section id on /settings
    pub has_test: bool,
    pub docs: &'static str,             // absolute URL
    pub recipes: &'static [Recipe],
}

pub static CATALOGUE: [Feature; 10] = [/* in the order of the table below */];

// The response types (serialised as the JSON under GET /api/admin/features)
#[derive(Serialize)] #[serde(rename_all = "snake_case")]
pub enum RequirementKind { Needs, BetterWith }
#[derive(Serialize)]
pub struct Requirement { pub kind: RequirementKind, pub label: String, pub met: Option<bool> }
#[derive(Serialize)]
pub struct LastTest { pub outcome: TestOutcome, pub at: String }          // RFC 3339, Secs, Z
#[derive(Serialize)]
pub struct TestView { pub available: bool, pub last: Option<LastTest> }
#[derive(Serialize)]
pub struct RecipeView { pub id: &'static str, pub label: &'static str,
    pub helm: Option<&'static str>, pub compose: Option<&'static str>, pub env: &'static str }
#[derive(Serialize)]
pub struct FeatureView {
    pub id: FeatureId, pub group: Group, pub label: &'static str, pub summary: &'static str,
    pub in_build: bool, pub configured: bool, pub state: State,
    pub reason: String, pub since: Option<String>,                       // RFC 3339, Secs, Z
    pub requirements: Vec<Requirement>, pub settings: Option<&'static str>,
    pub test: Option<TestView>, pub docs: &'static str, pub recipes: Vec<RecipeView>,
    pub current_recipe: Option<&'static str>, // cache only: "cache-disk" | "cache-s3" from RPODDER_CACHE_BACKEND, so "How to fix it" opens on it
}
#[derive(Serialize)] pub struct CoreView { pub database_path: Option<String> }
#[derive(Serialize)] pub struct Snapshot { pub core: CoreView, pub attention: usize, pub features: Vec<FeatureView> }
```

| id | group | label | summary | settings | has_test | docs (under `https://thekoma.github.io/rpodder/`) |
|---|---|---|---|---|---|---|
| cache | audio | Episode cache | Stores each episode once and plays it from this server. | `cache` | yes | `admin-guide/episode-cache/` |
| analysis | audio | Audio analysis | Finds intros, outros and ads so players can skip them. | `analysis` | no | `admin-guide/audio-analysis/` |
| sso | access | Single sign-on | Signs people in with your identity provider. | – | yes | `admin-guide/sso/` |
| email | access | Email (SMTP) | Sends sign-up confirmations and password resets. | – | yes | `admin-guide/user-management/` |
| registration | access | Registration | Decides who can create an account. | – | no | `admin-guide/user-management/` |
| directory | access | Public directory | Lets visitors browse and search without signing in. | – | no | `user-guide/discovery/` |
| podcast_index | integrations | Podcast Index search | Adds Podcast Index results to search and trending. | – | yes | `admin-guide/external-search/` |
| plugins | integrations | Provider plugins | Adds podcasts from services that have no public feed. | `providers` | no | `admin-guide/providers/` |
| metrics | operations | Metrics | Serves Prometheus metrics on a separate port. | – | no | `getting-started/configuration/` |
| web_ui | operations | Web UI | This web interface, built into the server. | – | no | `getting-started/installation/` |

### Recipes

Secret values in Env snippets are always `change-me`. Helm files never hold a secret value; they use `valueFrom.secretKeyRef`. In compose, every key lives in `.env` only, and the `cache-disk.yaml` override adds only the volume, so no key has two owners.

| feature | recipe id | label | helm file | compose override | env snippet (lines) |
|---|---|---|---|---|---|
| cache | cache-disk | Disk volume | `ci/cache-disk-values.yaml` | `cache-disk.yaml` | `RPODDER_CACHE_BACKEND=disk`, `RPODDER_CACHE_MAX_GB=20` |
| cache | cache-s3 | S3 bucket | `ci/cache-s3-values.yaml` | – | `RPODDER_CACHE_BACKEND=s3`, `RPODDER_CACHE_S3_ENDPOINT=https://s3.example.com`, `RPODDER_CACHE_S3_BUCKET=rpodder-cache`, `RPODDER_CACHE_S3_REGION=us-east-1`, `RPODDER_CACHE_S3_ACCESS_KEY=change-me`, `RPODDER_CACHE_S3_SECRET_KEY=change-me` |
| analysis | analysis | "" | – | – | `RPODDER_AUDIO_ANALYSIS_ENABLED=true` |
| sso | sso | "" | `ci/sso-values.yaml` | – | `RPODDER_BASE_URL=https://podcasts.example.com`, `RPODDER_OAUTH_ISSUER_URL=https://auth.example.com/application/o/rpodder/`, `RPODDER_OAUTH_CLIENT_ID=rpodder`, `RPODDER_OAUTH_CLIENT_SECRET=change-me`, `RPODDER_OAUTH_PROVIDER_NAME=SSO` |
| email | email | "" | `ci/email-values.yaml` | – | `RPODDER_SMTP_HOST=smtp.example.com`, `RPODDER_SMTP_PORT=587`, `RPODDER_SMTP_SECURITY=starttls`, `RPODDER_SMTP_USER=rpodder`, `RPODDER_SMTP_PASSWORD=change-me`, `RPODDER_SMTP_FROM=rpodder@example.com` |
| registration | registration | "" | – | – | `RPODDER_REGISTRATION=open` |
| directory | directory | "" | – | – | `RPODDER_PUBLIC_DIRECTORY=true` |
| podcast_index | podcast-index | "" | `ci/podcast-index-values.yaml` | – | `RPODDER_PODCASTINDEX_KEY=change-me`, `RPODDER_PODCASTINDEX_SECRET=change-me` |
| plugins | plugins | "" | `ci/plugins-values.yaml` | – | `RPODDER_BASE_URL=https://podcasts.example.com` |
| metrics | metrics | "" | `ci/metrics-values.yaml` | – | `RPODDER_METRICS_ENABLED=true` |
| web_ui | – | – | – | – | none (`recipes: &[]`) |

Unit test `catalogue_recipes` checks:
- every feature except `web_ui` has at least one recipe with a non-empty `env`;
- every recipe of cache, sso, email, podcast_index, plugins and metrics has `helm`;
- recipe ids are unique;
- every Env line whose KEY ends in `_SECRET`, `_SECRET_KEY`, `_ACCESS_KEY`, `_PASSWORD` or `_PODCASTINDEX_KEY` has the value `change-me`;
- when `helm` is set, every KEY of the Env snippet appears in the Helm text. This catches drift between the two tabs.

### Evidence

```rust
// features/mod.rs
#[derive(Default)]
pub struct FeatureTests { last: std::sync::Mutex<HashMap<FeatureId, TestRecord>> }
#[derive(Clone, Copy)] pub struct TestRecord { pub outcome: TestOutcome, pub at: DateTime<Utc> }
impl FeatureTests {
    pub fn last(&self, id: FeatureId) -> Option<TestRecord>;
    pub fn record(&self, id: FeatureId, outcome: TestOutcome, at: DateTime<Utc>); // ignores CouldNotCheck
}

// cache/mod.rs
#[derive(Clone, Copy)] pub struct StoreEvent { pub ok: bool, pub at: DateTime<Utc> }
pub fn last_store(&self) -> Option<StoreEvent>;
pub(crate) fn note_store(&self, ok: bool);          // at = Utc::now()
```

- Both records reset on restart.
- **Window:** a store event older than 24 h is ignored, so an idle cache does not stay Failing for ever. Test records have no window: one lasts until the next Test or a restart.
- **Newest wins:** of the cache's last store event (within the window) and its last Test record, take the newer one. On a tie, the Test wins.
  - A failure makes the cache Failing. A store failure reads "Storing an episode failed; the next stored episode or a passing Test clears this". A Test failure reads "Test: <outcome text>".
  - `since` is the event's time.
- SSO, email and Podcast Index have only the Test record. A record that is not `ok` makes the feature Failing, with "Test: <outcome text>" and `since` = the record's `at`.
- **Every recorded outcome other than `ok` is a failure**, `misconfigured` included: the owner decided "a failed Test = FAILING". `could_not_check` is never recorded.
- Outcome text: Ok, Unreachable, Rejected, Misconfigured, Could not check.

The pure function `cache_evidence(store: Option<StoreEvent>, test: Option<TestRecord>, now) -> Option<(String, Option<DateTime<Utc>>)>` returns the failure reason and its `since`, or `None` when the newest evidence is a success or there is none. It holds the window and tie rules and is unit-tested.

### State per feature: `snapshot()`

Signatures:
- `pub async fn snapshot(state: &AppState, now: DateTime<Utc>) -> Snapshot`. It is infallible: a database error inside it logs `warn!` and that source raises nothing.
- `Snapshot` as declared under Catalogue.
- `pub async fn attention_count(state: &AppState) -> usize`, which is `snapshot(state, Utc::now()).await.attention`.
- Requirements are computed the same way whether or not the feature is configured, so an off feature still lists what it needs. The UI shows them inside "How to turn it on" (see FeatureCard).

`attention` counts the features whose state is attention or failing.

**Common rules:**
- `in_build == false` means `state: off`, `configured: false`, reason "Not in this build".
- Precedence, unless a row says otherwise: failing, then attention, then on. Off applies when the feature is not configured.
- A configured feature with an unmet `needs` requirement is in attention, and the reason is "Needs " plus that requirement's label with a lowercase first letter ("Needs a sender address (RPODDER_SMTP_FROM)"). `since` is null.
- `better_with` never changes the state (OQ5).

**Cache accessors**, the same ones `get_cache` uses (`admin_settings.rs:192-216`), so the lamp and the Server settings form cannot disagree:

| Value | Source |
|---|---|
| problem, backend, location | `state.cache_status` (`problem`, `backend`, `location`). `location` is the cache directory for disk and `<endpoint>/<bucket>` for S3 (`Store::location`, `store.rs:80`) |
| free bytes | `state.cache.as_ref().and_then(\|c\| c.store().free_bytes())`, an inline `statvfs`, as `get_cache` and `evict.rs:132` call it |
| margin | `state.settings.cache().low_space_bytes` |
| switch | `cache.enabled()` (`cache/mod.rs:299`) |
| warning | `cache::read_warning(&state.db)` |

| id | in_build | configured | state rules, in order (first match wins) | requirements |
|---|---|---|---|---|
| cache | always | `cache_backend` trimmed and lowercased is not "" and not "off" (so an unknown value such as "tape" is configured, and broken) | 1. `cache_status.problem` is set: **failing**, `since` null. The reason is `format!("{problem}. Fix it and restart.")`, or `format!("{problem}. The Test passes now: restart to apply.")` when the last Test record is `ok` (the `PROBLEM_*` constants and the `S3 settings invalid: …` text carry no final period). 2. Not configured: **off**, "No cache backend: episodes play from the publisher". 3. `state.cache` is set and `!cache.enabled()`: **off**, "Switched off in Server settings" (evidence is ignored while off). 4. `cache_evidence` returns a failure: **failing**. 5. Disk, a margin > 0, and free bytes below it: **attention**, "Low disk space: {free} free, margin {margin}", both through `fmt_bytes`. 6. The warning's `at` is less than 24 h ago: **attention**, "Copies deleted for space" plus " (cap reached)" when `reason == "max_gb"`, else " (disk below the margin)"; `since` = `at`. The reason carries no time: FeatureCard appends ` · ` + `ago(since)`. 7. **on**: "Disk · {location}" or "S3 · {location}" | not configured: needs "A disk volume or an S3 bucket" (met false). Backend neither disk nor s3: needs "A known backend: disk or s3" (met false). disk: needs "A writable volume at {cache_dir}" (met = no problem). s3: needs "Endpoint, bucket and keys that S3 accepts" (met = no problem; this also covers `"S3 settings invalid: …"` from `S3Store::new`, `cache/mod.rs:~213`) |
| analysis | `cfg!(feature = "audio-analysis")` | `analysis::enabled(&state.config)`, which already includes the feature check (`analysis/mod.rs:119`); no extra `cfg` needed | not configured: **off**, "Off: RPODDER_AUDIO_ANALYSIS_ENABLED is false" (or "Not in this build"). Otherwise, with `cap = state.settings.analysis().daily_cap_bytes`: when `cap` is `Some`, run `AnalysisRepo::usage_for(Utc::now().date_naive())`; on success `used ≥ cap` gives **attention**, "Daily download cap reached ({used} of {cap} today); resumes at 00:00 UTC", else **on**, "{N} worker" or "{N} workers" (plural by count) + " · {used} of {cap} today". With no cap, or when the query fails (`warn!`), **on**, "1 worker" or "{N} workers". `used` and `cap` are always in MB (MiB, `bytes / 1_048_576`, rounded down), even above 1 GiB, e.g. "0 MB of 1 MB today" | better_with "Episode cache: a re-analysis reads the stored copy" (met = `state.cache_on().is_some()`) |
| sso | always | `oauth_configured()` | off "Not configured" · failing (Test) · attention (unmet need) · on "Provider: {oauth_provider_name}" | needs "Issuer URL, client id and client secret" (met = `!oauth_client_secret.is_empty()`); needs "A public base URL for the callback (RPODDER_BASE_URL)" (met = `!base_url.is_empty()`) |
| email | always | `smtp_configured()` | off "Not configured" · failing (Test) · attention (unmet need) · on "SMTP server set" | needs "A sender address (RPODDER_SMTP_FROM)" (met = `!smtp_from.is_empty()`) |
| registration | always | true | Mirrors `registration.rs:40-52` exactly, case-sensitive, untrimmed. `== "closed"`: **off**, "Closed: admins create accounts". `== "invite"`: attention on the unmet need, else **on**, "Invite: sign-up confirms by email". `== "open"`: **on**, "Open: anyone can sign up". Any other value: **attention**, "RPODDER_REGISTRATION is not open, closed or invite, so sign-up is open". The handler always lets the first account register when no user is active; the lamp ignores that edge, because only an admin (an active user) sees it, and the metric on a fresh instance reports the configured value | invite: needs "Email (SMTP) for confirmation links" (met = `smtp_configured()`). open and other values: better_with "Email for password reset" (met = `smtp_configured()`). closed: none |
| directory | always | true | `public_directory`: **on**, "Open to visitors". Otherwise **off**, "Behind sign-in" | none |
| podcast_index | always | `podcastindex_configured()` | off "Not configured" · failing (Test) · on "Search and trending on" | none |
| plugins | always | true | See `docs/specs/status-plugins.md`: failing "Not loaded: …" · off "No plugins installed", "Installed, none enabled: …" or "Couldn't read the plugin list" · attention (base URL, or a plugin's trouble) · on "Enabled: …" | needs "A public base URL for feed links (RPODDER_BASE_URL)"; better with a writable directory and a volume (not checked) |
| metrics | always | `metrics_enabled` | off "Off" · on "Serving /metrics on port {metrics_port}" | none |
| web_ui | `cfg!(feature = "web-ui")` | = in_build | **on**, "Built in" | none |

`CoreView { database_path: Option<String> }`, derived from `state.config.database_url` (not the live `Db`):
- SQLite: the URL with `sqlite://` (or `sqlite:`) and any `?query` stripped. A relative path is shown as given. The default `sqlite://rpodder.db` (`config.rs:165`) gives `rpodder.db`.
- PostgreSQL: `None`, because its URL carries credentials.

Version and database kind already come from `getBuildInfo()` (`/api/2/me/build`).

**Byte formatting.** `pub(crate) fn fmt_bytes(b: u64) -> String` in `features/mod.rs`, with `GIB = 1024³` and `MIB = 1024²`:
- `b >= GIB`: `format!("{:.1} GB", b as f64 / GIB as f64)`;
- otherwise `format!("{} MB", b / MIB)`.

Cache rule 5 uses it for both numbers. Tests: `fmt_bytes(1_503_238_553) == "1.4 GB"`, `fmt_bytes(2 * GIB) == "2.0 GB"`, `fmt_bytes(5 * MIB + 1) == "5 MB"`, `fmt_bytes(0) == "0 MB"`. The analysis reason does not use it (always MB, above).

### `GET /api/admin/features`

It sits in the `admin` router group (`require_admin_layer()` + `require_auth_layer(state)`, `main.rs` ~536-592). Anonymous gets 401 and a non-admin gets 403. It always answers 200 with the snapshot:

```json
{
  "core": { "database_path": "/app/data/rpodder.db" },
  "attention": 1,
  "features": [{
    "id": "cache", "group": "audio", "label": "Episode cache",
    "summary": "Stores each episode once and plays it from this server.",
    "in_build": true, "configured": true,
    "state": "attention",
    "reason": "Low disk space: 1.4 GB free, margin 2.0 GB",
    "since": null,
    "requirements": [{ "kind": "needs", "label": "A writable volume at /app/data/cache", "met": true }],
    "settings": "cache",
    "test": { "available": true, "last": { "outcome": "ok", "at": "2026-12-04T01:02:03Z" } }, // null when the feature has no Test
    "docs": "https://thekoma.github.io/rpodder/admin-guide/episode-cache/",
    "recipes": [{ "id": "cache-disk", "label": "Disk volume", "helm": "…", "compose": "…", "env": "…" }],
    "current_recipe": "cache-disk" // null for every other feature, and for the cache when the backend is off or unknown
  }]
}
```

- Times are RFC 3339, with seconds and `Z`.
- `met` is `true`, `false` or `null`.
- `test` is null when `has_test` is false (analysis, registration, directory, metrics, web_ui). Otherwise `test.available` is `configured`, and `test.last` is null when no Test ran since start-up.
- The response never carries secrets, the SMTP host, the OIDC issuer, the PostgreSQL URL, or any feed, enclosure or copy URL.

### `POST /api/admin/features/{id}/test`

Same group. It takes no body.

| Case | Status | Body |
|---|---|---|
| unknown id, or `has_test: false` | 404 | `{"error":"unknown feature"}` |
| `configured == false` | 409 | `{"error":"not configured"}` |
| ran | 200 | `{"outcome": "<TestOutcome>", "at": "<rfc3339>", "feature": <the FeatureView recomputed after recording>}` |

- The probe runs in its own `tokio::spawn`ed task. The handler awaits the `JoinHandle` inside `tokio::time::timeout(Duration::from_secs(10))`.
  - When the timeout expires, the outcome is `could_not_check`: not recorded, and the lamp is unchanged (OQ4).
  - The task keeps running to its end, so an S3 probe still DELETEs its object and removes its temp file. Its late result is dropped and not recorded.
  - A panic in the task (a `JoinError`) also gives `could_not_check`.
- The only log line is `info!(feature = id.as_str(), outcome = ?outcome, "feature test")`. It never logs an error value, because reqwest errors print URLs.

### Probes (`features/probe.rs`)

Each probe is built from `AppConfig`, not from the live cache. A cache that failed at start-up, or whose switch is off, can still be tested. The Test deliberately ignores the live settings in `instance_settings`. They hold only limits (sizes, days, rates, the switch); every endpoint and credential comes from `AppConfig`.

The SSO and Podcast Index probes share one `reqwest::Client` built with:
- `connect_timeout(5 s)` and `timeout(8 s)`;
- `redirect(Policy::none())`, so a 3xx counts as non-2xx;
- `user_agent("rpodder/<CARGO_PKG_VERSION>")`, an honest UA as the media-fetch rule asks.

Both hosts come from env, never from user input. The S3 probe uses the `S3Store`'s own client, which already sets `Policy::none()` (`s3.rs:147`).

| Feature | Probe | ok | rejected | misconfigured | unreachable |
|---|---|---|---|---|---|
| cache, backend neither disk nor s3 (after trim and lowercase) | none: no I/O | – | – | always | – |
| cache, disk | `create_dir_all(<cache_dir>/tmp)`, write 1 byte to `<cache_dir>/tmp/.feature-test-<uuidv7>`, delete it | all succeed | any I/O error | – | – |
| cache, S3 | endpoint, bucket or a key empty: misconfigured, with no network. `S3Store::new(S3Config{…})` returns Err: misconfigured. Otherwise `S3Store::probe(tmp_dir)`: `create_dir_all(<cache_dir>/tmp)` (the S3 backend downloads there too, and the image's root may be read-only), write 1 byte to `<cache_dir>/tmp/.feature-test-<uuidv7>`, then `self.send(Method::PUT, "episodes/.rpodder-probe-<uuidv7>", Some(Upload { path, mime: "application/octet-stream" }))` once, with no retry loop, then `send(Method::DELETE, same key, None)`, then remove the local file whatever happened | PUT 2xx, and DELETE 2xx or 404 | PUT 401/403; PUT 2xx then DELETE 401/403 (a bucket policy without DeleteObject: the cache needs both); a local I/O error writing the temp file (`SendError::Local` included) | a 3xx (no redirects followed) or any other 4xx | `SendError::Network`, or a 5xx |
| sso | `oauth_client_secret` empty: misconfigured, with no network. Otherwise GET `{issuer without trailing /}/.well-known/openid-configuration` | 2xx, and the JSON has string `authorization_endpoint` and `token_endpoint` (the sign-in reads `issuer` from this document, `oauth.rs:270`, so the Test does not compare it) | – | a 3xx or 4xx, bad JSON, or a missing field | a send error, or a 5xx |
| email | `tokio::task::spawn_blocking(move \|\| email::test_connection(&cfg))`. lettre 0.11.23 `test_connection()` connects, negotiates TLS per `smtp_security`, logs in when `smtp_user` is set (`connection()` calls `auth` when credentials exist), then NOOPs and QUITs | `Ok(true)` | `Ok(false)`, or an error with `is_permanent()` (a 5xx reply, such as 535) | a builder error (invalid host), or an error with `is_tls()` | an error with `is_transient()` (a 4xx reply, such as greylisting), or any other error |
| podcast_index | GET `https://api.podcastindex.org/api/1.0/search/byterm?q=rpodder&max=1` with `auth_headers` | 2xx | 401/403 | a 3xx or any other 4xx | a send error, or a 5xx |

- The email probe maps `email::test_connection`:
  - `Ok(true)` → ok;
  - `Ok(false)` and `Err(Permanent)` → rejected;
  - `Err(Build)` and `Err(Tls)` → misconfigured;
  - `Err(Transient)` and `Err(Other)` → unreachable.
- The disk and S3 temp files sit in `<cache_dir>/tmp`. Only the start-up sweep (`prepare_tmp`, `cache/mod.rs:168`) clears that directory, and the Test cannot run before the server has started, so the two never race.
- SSO and Podcast Index map a send error and a 5xx to unreachable, as S3 does. One pure function, `fn http_outcome(status: StatusCode, auth_rejects: bool) -> Option<TestOutcome>` (`None` for 2xx, so the caller goes on to check the body), holds the status mapping for both; `auth_rejects` is true for Podcast Index (401/403 → rejected) and false for SSO (401/403 → misconfigured). It has its own unit test over 200, 302, 401, 403, 404 and 503.
- A blocking thread can outlive the 10 s timeout by up to lettre's 8 s per step. That is acceptable, because only an admin click starts one.
- The S3 probe needs the PutObject and DeleteObject permissions, which the cache needs anyway. The docs list them, and say that a crash between the PUT and the DELETE leaves one 1-byte object named `episodes/.rpodder-probe-<uuid>`, which nothing sweeps (the cache never lists the bucket; its entries live in the database). It is safe to delete. The key sits under the cache's own `episodes/` prefix (`store.rs:17`), so a bucket policy scoped to `episodes/*` passes the Test exactly when it lets the cache work.

### `/api/2/me`

The `me` handler builds its body with `serde_json::json!` (`admin.rs:747`). It keeps that map in a `let mut body` and, only when `u.is_admin`, runs `body["attention"] = json!(features::attention_count(&state).await)`, so a non-admin's body has no `attention` key at all. This is rpodder's own endpoint, not mygpo's, so the change is additive.

An admin's `/me` runs `snapshot()`, whoever calls it (the web UI once per app load, or a client that authenticates as an admin). Its cost:
- `all_settings` on `instance_settings`, a table of a few rows, when a cache exists;
- one single-row `usage_for` when a daily cap is set;
- one inline `statvfs` for a disk cache.

That is well under a millisecond on a Raspberry Pi, so there is no extra caching.

### Metric

`routes::health::metrics` already builds its own `Router` with `state.clone()` (`main.rs:214-231`), so it has `feature_tests`. It appends `features::render_metric(&snapshot(&state, Utc::now()).await)`:

```
# HELP rpodder_feature_state State of each feature; exactly one state per feature is 1
# TYPE rpodder_feature_state gauge
rpodder_feature_state{feature="cache",state="off"} 0
rpodder_feature_state{feature="cache",state="on"} 1
rpodder_feature_state{feature="cache",state="attention"} 0
rpodder_feature_state{feature="cache",state="failing"} 0
```

There are 40 lines in total: 10 features × 4 states.
- Compiled-out features report `off`.
- `snapshot()` is infallible, so it cannot fail a scrape. Its cost per scrape is the same as for `/me` (above); a 15 s scrape interval adds no measurable load.
- Label values come only from `FeatureId::as_str` and the state names.

### Web client (`lib/api.ts`)

```ts
export type FeatureState = 'off' | 'on' | 'attention' | 'failing';
export type TestOutcome = 'ok' | 'unreachable' | 'rejected' | 'misconfigured' | 'could_not_check';
export interface FeatureRequirement { kind: 'needs' | 'better_with'; label: string; met: boolean | null }
export interface FeatureRecipe { id: string; label: string; helm: string | null; compose: string | null; env: string }
export interface FeatureView {
  id: string; group: 'audio' | 'access' | 'integrations' | 'operations'; label: string; summary: string;
  in_build: boolean; configured: boolean; state: FeatureState; reason: string; since: string | null;
  requirements: FeatureRequirement[]; settings: string | null;
  /** null when the feature has no Test */
  test: { available: boolean; last: { outcome: TestOutcome; at: string } | null } | null;
  docs: string; recipes: FeatureRecipe[];
}
export interface FeaturesResponse { core: { database_path: string | null }; attention: number; features: FeatureView[] }
/** null when the server can't answer; throws ApiError (401) like the other admin calls. */
export async function getFeatures(): Promise<FeaturesResponse | null>;
export type TestResult =
  | { ok: true; outcome: TestOutcome; at: string; feature: FeatureView }
  | { ok: false; status: number; error: string };
export async function testFeature(id: string): Promise<TestResult>;
// MeInfo gains: attention?: number;
```

`lib/features.ts` (pure, unit-tested in `features.test.ts`):
- `attentionLabel(n: number): string` returns "1 feature needs attention" or "N features need attention".
- `requirementGlyph(req, configured): 'met' | 'missing' | 'blocking' | 'unknown'` returns, in order:
  - `met` when `met === true`;
  - `unknown` when `met === null`;
  - `blocking` for an unmet `needs` on a configured feature;
  - `missing` otherwise.
- `ago(iso: string, now: Date): string` returns "just now" (< 60 s), "N min ago" (< 60 min), "N h ago" (< 24 h), "1 day ago" (< 48 h) or "N days ago". Minutes, hours and days are floored. "min" and "h" never take a plural.

Grouping and outcome text are inline in the components:
- `FeatureCard` maps an outcome to "OK", "Unreachable", "Rejected", "Misconfigured" or "Could not check".
- The status page groups features by `group` in the order audio, access, integrations, operations.

## UX flow

The DESIGN.md world is "Reading Room Catalog". The mocks (track A1, the Design canvas at https://claude.ai/artifact/BFhr6u3j7W3CSw7ZvHPMpW) fix the visuals; this section fixes structure and behaviour. The Core card is the DESIGN.md catalog card (panel, 3px red top rule, radius `0 0 6px 6px`, rest lift). The group panels are `panel` with a `rule` border and hairline rows, no shadow.

### Lamp (`Lamp.svelte`)

Props: `{ state: 'off'|'on'|'attention'|'failing'|'not_in_build'; size?: 'sm'|'md' }`

The lamp is a stamp led by a glyph: 1px border in currentColor, 3px radius, mono 600 uppercase 0.6875rem.

| state | Lucide | colour token | fill | border | label |
|---|---|---|---|---|---|
| off | `Circle` | ink-3 | none | solid | OFF |
| on | `CircleCheck` | success | none | solid | ON |
| attention | `TriangleAlert` | warning | warning-soft | solid | ATTENTION |
| failing | `OctagonX` | danger | danger-soft (never a solid red fill) | solid | FAILING |
| not_in_build | `CircleDashed` | ink-3 | none | dashed (DESIGN.md: dashed = not held) | NOT IN THIS BUILD |

- The glyph is `aria-hidden="true"`.
- The label is visible text. Stamps record state, so this is a legitimate stamp use.
- The lamp does not render the reason. `FeatureCard` renders the reason and `ago(since)` next to it, so the lamps line up in one column.
- Sizes: `md` is a 22 px stamp with a 14 px glyph (cards), `sm` the 20 px stamp with a 12 px glyph (off lines).

The requirement row shows `requirementGlyph`, then the text "Needs" or "Better with", then the label:

| requirementGlyph | glyph | trailing word |
|---|---|---|
| met | `CircleCheck` (success) | "Met" |
| missing | `Circle` (ink-3) | "Missing" |
| blocking | `TriangleAlert` (warning) | "Missing" |
| unknown | `CircleHelp` (ink-3) | "Not checked" |

### Status page (`/status`)

1. **Guard.** `$effect` with a `browser` guard and a loaded flag. If `!auth.username || !auth.isAdmin`, call `goto('/')` and return. This is the same guard as today's admin page.
2. **Load.** `Promise.all([getFeatures(), getBuildInfo(), getAdminStats(), getAnalysisAdmin()])`. On success, call `auth.setAttention(features.attention)`.
3. **Error.** The load runs inside `try`/`catch`. A throw from any of the four calls (an `ApiError`, a network failure) is handled like a null from `getFeatures()`, except that a 401 calls `auth.logout()` and `goto('/login')` as other pages do. If `getFeatures()` returns null, show only a notice, "Couldn't load the server status.", with a Retry button that runs step 2 again (PRD FR2). If `getBuildInfo()` or `getAdminStats()` returns null, the Core card still renders and shows "—" for each value that source would give.
4. h1 "Status". `<title>`: "Status · rpodder". After the first successful load, `await tick()` and scroll to `location.hash` when it names an element, as `ServerSettings.load()` does, so `/status#cache` lands on the card.
5. **Core card**, a catalog card with rest lift:
   - the line "Episodes play from the publisher. Every feature below is optional.";
   - a definition list:
     - Version: `v{version}` with `build_tag` and the first 7 characters of `build_sha`, in mono;
     - Database: `database` capitalised, plus `core.database_path` in mono for SQLite;
     - Feed updater: "Every 30 minutes", with the **Refresh all feeds** button (`handleForceUpdate` → `forceUpdateFeeds()`, moved unchanged);
     - Totals: users, devices, subscriptions, podcasts and episode actions, as brass mono counts from `getAdminStats()`.
6. **Groups.** Four h2 headings, Audio, Access, Integrations and Operations. Each heading sits over one panel whose rows are divided by hairlines, one row per feature (the Flat Rows Rule: no shadow on these panels).
   - A feature with `in_build: false` is NOT a `FeatureCard`. The page renders a row of its own: `<Lamp state="not_in_build">`, the label, the summary in ink-3 and a "Read the docs" link. It has no requirements, no Test and no recipe.
7. **FeatureCard** (one row of that panel). Props: `{ feature: FeatureView; onupdate: (f: FeatureView) => void; children?: Snippet }`. The root has `id={feature.id}`, so `/status#cache` scrolls to it. The row is a grid: a 128 px lamp column, the body, and an actions column on the right. Below 640 px the lamp sits above the body. It shows:
   - `<Lamp size="md" state={feature.state}>` in the lamp column;
   - in the body: the label (600) with `summary` after it in ink-3 at 0.8125rem, then the reason in ink at 0.875rem, followed by " · " + `ago(since)` in mono ink-3 when `since` is set;
   - the requirement rows, in the body when the state is on, attention or failing. When the state is off they sit inside the "How to turn it on" disclosure, above the recipe, so an off feature stays one compact row (the owner's "funzioni spente come riga");
   - the `children` snippet. The status page passes `<AnalysisOps analysis={analysisAdmin} onchange={reloadAnalysis}>` for analysis only when `in_build && configured` and `getAnalysisAdmin()` returned non-null, and nothing for the others. `reloadAnalysis` refetches `getAnalysisAdmin()` and the features, and calls `auth.setAttention()`. The cache's numbers live in the reason and in Server settings.
   - in the actions column, a "Settings" link (quiet, small) to `/settings#{settings}` when `settings` and `configured`;
   - in the actions column, when `test?.available`, a **Test** button (secondary, small). In the body, "Last test: OK · {ago}" when `test.last.outcome` is `ok`. A failed Test already shows in the reason ("Test: Unreachable · 3 min ago"), so it is not repeated.
     - While the request runs, the button is disabled and reads "Testing…".
     - On `{ok:true}`: `onupdate(result.feature)`. The page replaces the card's data and calls `auth.setAttention()` with its count of attention and failing features. If the outcome is `could_not_check`, the text "Could not check. Try again." replaces "Last test", and the lamp is unchanged.
     - When `testFeature` throws (network failure, or the browser gives up before the server's 10 s timeout), the card treats it as `{ok:false}` with the status text "Could not reach the server".
     - On `{ok:false}`: the status text sits next to the button, "Not configured" for 409 and "Test not available" for 404. The page also reloads its features and calls `auth.setAttention(features.attention)` with the reloaded count. The status text stays until the next Test press on that card.
   - a recipe disclosure, when `recipes` is not empty. `<details>` is titled "How to fix it" when failing (open by default), "How to turn it on" when off (closed), and "How to change it" when on or attention (closed). Its body is `<Recipe>`.
8. **Recipe** (`Recipe.svelte`). Props: `{ recipes: FeatureRecipe[]; docs: string; testable: boolean }`. The card passes `testable={feature.test !== null}`.
   - With more than one recipe (the cache): a radiogroup of the labels ("Disk volume", "S3 bucket"). The first recipe is selected at first.
   - An ARIA tablist, "Helm", "Compose" and "Env", showing only the tabs whose text is not null. Env always exists. The first tab present is selected at first (Helm where it exists). Switching recipe keeps the tab when the new recipe has it, else picks its first. ArrowLeft and ArrowRight move between tabs, and Home and End jump to the ends.
   - The choice is component state. The status page renders cards in a keyed `{#each features as f (f.id)}`, so a card's `onupdate` keeps its Recipe instance and the choice survives.
   - Each panel holds `<pre><code>{text}</code></pre>` and a **Copy** button. It calls `navigator.clipboard.writeText`, then toasts "Copied". On failure it selects the text and toasts "Press Ctrl+C to copy".
   - The Env panel ends with the hint "Set these as environment variables: in Helm under `controllers.rpodder.containers.main.env`, in compose in the `.env` file next to `base.yaml`."
   - Footer:
     - the link "Read the docs" to `docs`;
     - "After the restart, press Test on this card." when `testable`, otherwise "After the restart, this card turns On."

### Server settings (`/settings`)

1. **Guard.** If `!auth.username`, call `goto('/')`. If `!auth.isAdmin`, call `goto('/account', { replaceState: true })`.
2. Load `getFeatures()` in an `$effect` with a `browser` guard. `ServerSettings` loads its own data, as today.
3. h1 "Server settings" (`<title>` "Server settings · rpodder"), with the subtitle "Settings for the whole server. Your own settings are under Account." The word Account links to `/account`.
4. `<ServerSettings showCache={…} showAnalysis={…} onsaved={reloadFeatures} />`:
   - `showCache` is the cache feature's `configured`, and `showAnalysis` the analysis feature's.
   - `ServerSettings` is not rendered until `getFeatures()` settles (a skeleton holds its place), so a section never appears and then turns into an off line, and `ServerSettings.load()` scrolls to the hash only once the final sections exist. If `getFeatures()` failed, both are `true`, so the forms still show, and the server rejects edits that do not apply.
   - `reloadFeatures` refetches the features and calls `auth.setAttention()`, so the badge follows a save, such as the cache switch turned off.
5. **Off lines.** For each feature that has `settings` but `configured == false`, one line with `id={feature.settings}` (so `/settings#cache` still lands on it): `<Lamp size="sm">`, the label, "Off · needs {first unmet needs label}" (the reason when there is none), and a link "Status" to `/status#{id}`. The lines sit where the section would be.
6. `<UsersAdmin />`, which renders the Users section itself (section, h2 and brass count).

### Account (`/account`)

Today's personal sections, unchanged: theme, web player sync and group, skip preferences, password. The h1 is "Account". Every signed-in user can open it.

### Navigation (`+layout.svelte`)

- **Status tab.** The Admin tab becomes Status: `href="/status"`, active when `path.startsWith('/status')`, and the same markup and red rule as today.
  - When `auth.attention > 0`, a brass count badge (`<span aria-hidden="true">{n}</span>`) follows the text, and the link gets `aria-label="Status, {attentionLabel(n)}"`. It is never a bare dot.
- **Gear.** For admins only, just before the account button, at every width: `<a href="/settings" aria-label="Server settings" title="Server settings">` with the Lucide `Settings` icon (20 px, `aria-hidden`).
  - It is a 36 px square quiet button in shell-ink-2, shell-ink when active.
  - When `path.startsWith('/settings')`, it has `aria-current="page"` and the 3px red rule.
- **Account popover.**
  - "Settings" (line 172) becomes "Account" (`/account`, `UserRound` icon).
  - The `md:hidden` Admin link becomes "Status" (`/status`, `Activity` icon), with " · {n}" after the label when `n > 0`.
- **`getMe()` effect.** It adds `auth.setAttention(me.attention ?? 0)`.

### Redirects

- `routes/admin/+page.ts`: `import { redirect } from '@sveltejs/kit'; export const load = () => { redirect(307, '/status'); };`
- In-app links: the admin page's `/settings#server` and `/settings#server-cache` links go away with the page. `devices/+page.svelte:375` points to `/account`.
- A direct hit on `/admin`, `/status`, `/settings` or `/account` reaches the SPA through `web_ui.rs`'s fallback to `index.html` (`web_ui.rs:31,41`), and the client-side redirect runs from there. These are page routes, so `web/vite.config.ts` needs no proxy entry; the new API paths sit under `/api`, which it already proxies.

## Auth & ownership

- Both routes join the `admin` group in `api_router`:
  - `.route("/api/admin/features", get(routes::features::list))`
  - `.route("/api/admin/features/{id}/test", post(routes::features::test))`

  Session cookie, Basic Auth and OAuth-issued sessions all pass through the same `require_auth_layer`.
- No `{username}` segment and no per-user data.
- `/api/2/me` stays where it is. `attention` is computed only for admins.
- The Test takes no input, and every endpoint comes from env.
- CSRF posture is the same as for the existing admin POSTs.

## gpodder compatibility

None. No mygpo endpoint changes.

## Data & migrations

None. The reads use the existing `cache::read_warning` (which calls `InstanceSettingsRepo::all_settings`) and `AnalysisRepo::usage_for`.

## Privacy

- No feed data reaches a public surface.
- The API, the metric labels, the logs and the recipes never carry: secrets, feed, enclosure or copy URLs, the SMTP host, the OIDC issuer, or the PostgreSQL URL.
- The S3 `<endpoint>/<bucket>` appears in the cache reason for admins only. `/api/admin/cache` already returns it.

## Build variants & footprint

- **`--no-default-features`:** `web_ui` and `analysis` report `in_build: false`.
  - The `analysis` module compiles in both builds (`main.rs:1` has no `cfg`), and `analysis::enabled` already returns false without the feature. So `features/` calls it with no `cfg` of its own.
  - When `enabled` is false, the usage query never runs.
  - The `web_ui` entry uses `cfg!(feature = "web-ui")` and touches nothing in `web_ui.rs`.
  - The gate runs `cargo build --no-default-features` and `cargo clippy --no-default-features -- -D warnings`. The Rust tests run in the default build; the assertions that depend on the build use `cfg!`, so they would hold in either.
- **`include_str!`:** paths are resolved at compile time from a full checkout. That is what CI uses (`actions/checkout`), what the Docker build gets once it copies `deploy/` (`.dockerignore` does not exclude `deploy/`), and what `Dockerfile.dev` gets, since it bind-mounts the whole source. A missing file fails the build loudly. No `.env` file is added to the repo.
- **Raspberry Pi:** no background task. `snapshot()` costs a few-row read of `instance_settings`, at most one single-row query and one `statvfs`. It runs on a Status load, on an admin's `/me`, on a Server settings load and on each `/metrics` scrape. A Test runs only on click.
- **PostgreSQL at scale:** the same small queries, none of which grows with podcasts or users.

## Helm (track B)

`values.yaml`, with bjw-s common 5.3.0 field names. B1 checks every one of them against the dependency's `values.schema.json` after `helm dependency build`:

```yaml
controllers:
  rpodder:
    replicas: 1
    strategy: Recreate
    containers:
      main:
        image: { repository: ghcr.io/thekoma/rpodder, tag: 2026.12.0, pullPolicy: IfNotPresent }
        env:
          RPODDER_DATABASE_URL: sqlite:///app/data/rpodder.db
          RPODDER_CACHE_DIR: /app/data/cache
          # … existing commented env; "audio is never stored" corrected to describe the episode cache …
        # envFrom:
        #   - secretRef: { name: rpodder-secrets }   # a Secret you manage, holding RPODDER_* keys
defaultPodOptions:
  securityContext: { fsGroup: 1000, fsGroupChangePolicy: OnRootMismatch }
persistence:
  data:
    enabled: true
    type: persistentVolumeClaim
    accessMode: ReadWriteOnce
    size: 2Gi
    # storageClass: ""
    # existingClaim: ""
    globalMounts: [{ path: /app/data }]
  cache:
    enabled: false
    type: persistentVolumeClaim
    accessMode: ReadWriteOnce
    size: 25Gi
    # storageClass: ""
    # existingClaim: ""
    globalMounts: [{ path: /app/data/cache }]
# secrets:              # or let the chart create a Secret (its values then live in your values file)
#   main:
#     stringData: { RPODDER_CACHE_S3_SECRET_KEY: change-me }
```

`templates/_validate.tpl` defines `rpodder.validate`, and `templates/common.yaml` includes it right after `bjw-s.common.loader.init`. Its inputs:
- `$env := .Values.controllers.rpodder.containers.main.env`.
- A value is *set* when it is a non-empty string, or a map with a `valueFrom` key.
- `$backend` is the env's `RPODDER_CACHE_BACKEND` when it is a string (lowercased), else `"off"`.

| # | Condition | `fail` message |
|---|---|---|
| 1 | `RPODDER_DATABASE_URL` is a string matching `^sqlite:(//)?/data/` | `RPODDER_DATABASE_URL points under /data, but the data volume now mounts at /app/data: use sqlite:///app/data/rpodder.db (the PVC itself is unchanged)` |
| 2 | URL is a string starting with `sqlite:` and `persistence.data.enabled` is not true | `SQLite needs persistence.data.enabled=true, or the database is lost on restart` |
| 3 | `$backend == "disk"`, and not (`persistence.cache.enabled` and (`type == persistentVolumeClaim` or `existingClaim` set)) | `RPODDER_CACHE_BACKEND=disk needs persistence.cache.enabled=true with a persistentVolumeClaim or existingClaim` |
| 4 | `persistence.cache.enabled` and `$backend` is not `disk` or `s3` | `persistence.cache is enabled but RPODDER_CACHE_BACKEND is not disk or s3` |
| 5 | `$backend == "s3"` and `RPODDER_CACHE_S3_ENDPOINT` or `RPODDER_CACHE_S3_BUCKET` is not set | `RPODDER_CACHE_BACKEND=s3 needs RPODDER_CACHE_S3_ENDPOINT` (or `…BUCKET`) |
| 6 | `$backend == "s3"`, `RPODDER_CACHE_S3_ACCESS_KEY` or `_SECRET_KEY` not set, and `empty .Values.controllers.rpodder.containers.main.envFrom` (true for absent, null and `[]`) | `RPODDER_CACHE_BACKEND=s3 needs RPODDER_CACHE_S3_ACCESS_KEY and RPODDER_CACHE_S3_SECRET_KEY (env with valueFrom.secretKeyRef, or envFrom)` |

When the URL is unset or comes through `valueFrom`, rules 1 and 2 cannot see it and stay silent. The chart README says so.

Template notes:
- The env map is read with `dig` defaults, so a missing `controllers.rpodder.containers.main` never breaks rendering.
- A *set* check is `or (and (kindIs "string" $v) (ne $v "")) (and (kindIs "map" $v) (hasKey $v "valueFrom"))`.

`values.schema.json` (draft-07):
- `additionalProperties: true` throughout;
- `persistence.data` and `persistence.cache`: `enabled` boolean, `type` enum [persistentVolumeClaim, emptyDir], `accessMode` enum [ReadWriteOnce, ReadWriteMany, ReadWriteOncePod], `size`, `storageClass` and `existingClaim` strings;
- nothing else.

**CI values files** (`deploy/helm/rpodder/ci/`), the snippets the UI shows. Each starts with a `#` comment line naming what it turns on. A secret is always:

```yaml
RPODDER_X:
  valueFrom:
    secretKeyRef: { name: <secret>, key: <key> }
```

| file | keys |
|---|---|
| `sqlite-values.yaml` | `{}`, with the comment "Defaults: SQLite on persistence.data, episode cache off". Not a recipe |
| `cache-disk-values.yaml` | env `RPODDER_CACHE_BACKEND: disk`, `RPODDER_CACHE_MAX_GB: "20"`; `persistence.cache: { enabled: true, size: 25Gi }`, with the comment "size = RPODDER_CACHE_MAX_GB + the 2 GB low-space margin + 3 GB headroom" |
| `cache-s3-values.yaml` | the comment "# Episode cache in an S3 bucket, with PostgreSQL: the database URL comes from a Secret, so there is no data volume"; env `RPODDER_DATABASE_URL` from secret `rpodder-db`/`url`; `RPODDER_CACHE_BACKEND: s3`, `RPODDER_CACHE_S3_ENDPOINT: https://s3.example.com`, `RPODDER_CACHE_S3_BUCKET: rpodder-cache`, `RPODDER_CACHE_S3_REGION: us-east-1`; `RPODDER_CACHE_S3_ACCESS_KEY` from `rpodder-s3`/`access-key`, `RPODDER_CACHE_S3_SECRET_KEY` from `rpodder-s3`/`secret-key`; `persistence.data.enabled: false`; `persistence.cache: { enabled: true, type: emptyDir, sizeLimit: 2Gi }`, with the comment "downloads in progress only". bjw-s common 5.x accepts `sizeLimit` on an `emptyDir`. If B1's schema check rejects it, the line goes and the comment stays |
| `sso-values.yaml` | env `RPODDER_BASE_URL: https://podcasts.example.com`, `RPODDER_OAUTH_ISSUER_URL: https://auth.example.com/application/o/rpodder/`, `RPODDER_OAUTH_CLIENT_ID: rpodder`, `RPODDER_OAUTH_PROVIDER_NAME: SSO`; `RPODDER_OAUTH_CLIENT_SECRET` from `rpodder-oidc`/`client-secret` |
| `email-values.yaml` | env `RPODDER_SMTP_HOST: smtp.example.com`, `RPODDER_SMTP_PORT: "587"`, `RPODDER_SMTP_SECURITY: starttls`, `RPODDER_SMTP_USER: rpodder`, `RPODDER_SMTP_FROM: rpodder@example.com`; `RPODDER_SMTP_PASSWORD` from `rpodder-smtp`/`password` |
| `podcast-index-values.yaml` | `RPODDER_PODCASTINDEX_KEY` from `rpodder-podcastindex`/`key`, `RPODDER_PODCASTINDEX_SECRET` from `rpodder-podcastindex`/`secret` |
| `metrics-values.yaml` | env `RPODDER_METRICS_ENABLED: "true"`; `service.main.ports.metrics: { port: 9091 }` |

**Negative cases** (`deploy/helm/fail-cases/`): each is a values file whose first line is `# expect: <a distinctive substring of that rule's message>`. The env paths below sit under `controllers.rpodder.containers.main.env`.

| file | `# expect:` | values |
|---|---|---|
| `rule-1.yaml` | `now mounts at /app/data` | `RPODDER_DATABASE_URL: sqlite:///data/rpodder.db` |
| `rule-1-short.yaml` | `now mounts at /app/data` | `RPODDER_DATABASE_URL: sqlite:/data/rpodder.db` |
| `rule-2.yaml` | `SQLite needs persistence.data.enabled=true` | `persistence.data.enabled: false` (URL stays the default) |
| `rule-3.yaml` | `RPODDER_CACHE_BACKEND=disk needs` | `RPODDER_CACHE_BACKEND: disk` (cache volume off by default) |
| `rule-4.yaml` | `persistence.cache is enabled but` | `persistence.cache.enabled: true` (backend unset) |
| `rule-5.yaml` | `needs RPODDER_CACHE_S3_ENDPOINT` | `RPODDER_CACHE_BACKEND: s3` only |
| `rule-6.yaml` | `needs RPODDER_CACHE_S3_ACCESS_KEY` | `RPODDER_CACHE_BACKEND: s3`, `RPODDER_CACHE_S3_ENDPOINT: https://s3.example.com`, `RPODDER_CACHE_S3_BUCKET: b`, `persistence.cache: { enabled: true, type: emptyDir }` |

**`.github/workflows/chart.yml`:**
- Triggers: `pull_request` and `push`, with `paths: ['deploy/**', '.github/workflows/chart.yml']`.
- One `ubuntu-latest` job with these steps:
  1. `actions/checkout@v4`;
  2. `azure/setup-helm@v4` with `version: v3.19.0`;
  3. `helm dependency build deploy/helm/rpodder`;
  4. `helm lint deploy/helm/rpodder`;
  5. a loop over `deploy/helm/rpodder/ci/*-values.yaml` running `helm template t deploy/helm/rpodder -f "$f" > /dev/null`;
  6. a loop over `deploy/helm/fail-cases/*.yaml`, where `helm template` must exit non-zero and its stderr must contain the `# expect:` substring;
  7. `docker compose -f deploy/compose/base.yaml config -q` and `docker compose -f deploy/compose/base.yaml -f deploy/compose/cache-disk.yaml config -q`.
- No tags, release or image. It is not a required status check in branch protection, so the Rust CI's `paths-ignore` never blocks a PR on it.
- The local gate runs the same commands with helm 4.3.0. Both versions must pass.

**`Chart.yaml`:** `version: 0.2.0`, `appVersion: "2026.12.0"`.

**Version pins.** `values.yaml`'s image tag, `Chart.yaml`'s `appVersion` and `deploy/compose/base.yaml`'s image tag pin the release. The release commit bumps them with the other version files: `AGENTS.md`'s "Where the version lives" table gains these three rows. `chart.yml` gains a step that fails when any of the three differs from `[workspace.package] version` in `Cargo.toml`, and `Cargo.toml` joins its `paths`, so a release commit that forgets them fails the chart check.

**`README.md`:** an "Upgrading from 0.1.0" section. The 0.1.0 chart set `RPODDER_DATABASE_URL: sqlite:///data/rpodder.db` in its own `values.yaml` (line 13). If you never set the URL yourself, 0.2.0's default `sqlite:///app/data/rpodder.db` points at the same file on the same PVC, now mounted at `/app/data`: nothing to do. If your values file sets the `/data` URL (copied from 0.1.0), rule 1 stops the upgrade: change it to `sqlite:///app/data/rpodder.db`; the PVC stays. It also notes that rules 1 and 2 cannot see a URL that comes from a Secret.

## Compose (track B)

`deploy/compose/base.yaml`:

```yaml
services:
  rpodder:
    image: ghcr.io/thekoma/rpodder:2026.12.0
    restart: unless-stopped
    ports: ["3005:3005"]
    environment:
      # A default only: set RPODDER_DATABASE_URL in .env to change it (Compose reads .env for ${…}).
      RPODDER_DATABASE_URL: ${RPODDER_DATABASE_URL:-sqlite:///app/data/rpodder.db}
    env_file:
      - path: .env        # features' env lines (Status → Env tab); Docker Compose 2.24 or newer
        required: false
    volumes:
      - rpodder-data:/app/data
volumes:
  rpodder-data:
```

`environment:` beats `env_file:` in Compose. That is why the database URL is interpolated rather than fixed, and why every other key lives only in `.env`. Compose reads the `.env` next to `base.yaml` both for `${…}` and through `env_file`.

`deploy/compose/cache-disk.yaml`:

```yaml
# Episode cache on its own volume. Put RPODDER_CACHE_BACKEND=disk (and RPODDER_CACHE_MAX_GB) in .env.
services:
  rpodder:
    volumes:
      - rpodder-cache:/app/data/cache
volumes:
  rpodder-cache:
```

The default `RPODDER_CACHE_DIR` is `./data/cache`, which under the image's `WORKDIR /app` is this mount.

In the repo's `docker-compose.yml`, `rpodder-release` gets the volume `release-cache:/app/data/cache`, declared under `volumes:` (PRD FR20). `sqlite-data` and `pgdata` keep their names and mounts.

## Failure modes

| Situation | What the admin sees | API |
|---|---|---|
| Features endpoint fails | Status: one notice with Retry. Server settings: both forms show, without off lines | `getFeatures()` → null |
| DB error reading the warning or today's usage | That source raises nothing; the rest is accurate | 200; `warn!` |
| Test exceeds 10 s | "Could not check. Try again."; the lamp is unchanged | 200 `could_not_check` |
| Test on a feature that turned off since the page loaded | "Not configured"; the page reloads its features | 409 |
| S3 upload starts failing | Cache FAILING, "Storing an episode failed; the next stored episode or a passing Test clears this · 2 min ago". The badge updates on the next `/me`, Status load or Server settings save | — |
| No download for 24 h after a store failure | The failure ages out and the lamp returns to On, by design: a passing Test or a stored episode is the evidence, and none has failed for a day | — |
| SSO, email or Podcast Index Test failed yesterday | Still FAILING with "Test: …" until the next Test or a restart | — |
| Cache broken at start-up | FAILING with the problem and "Fix it and restart."; Test runs from the config; the cache form still shows | Test 200 |
| Admin fixes the cause, Test passes, no restart yet | Still FAILING; "Last test: OK · just now"; the reason ends "The Test passes now: restart to apply." | Test 200 `ok` |
| Unknown `RPODDER_CACHE_BACKEND` (e.g. "tape") | FAILING with "Unknown cache backend. Fix it and restart."; requirement "A known backend: disk or s3" missing | Test 200 `misconfigured`, no I/O |
| `RPODDER_REGISTRATION=Open` (wrong case) | ATTENTION: "RPODDER_REGISTRATION is not open, closed or invite, so sign-up is open" | — |
| A Test reports `misconfigured` (e.g. SSO without a client secret) | FAILING "Test: Misconfigured" | 200 |
| Clipboard blocked | Text selected; toast "Press Ctrl+C to copy" | — |
| Non-admin opens `/status` | Redirected to `/` | API 403 |
| Non-admin opens `/settings` | Redirected to `/account` | — |
| Anonymous opens either page | Redirected to `/` | API 401 |
| `helm install` with the disk backend and no cache volume | Fails with the rule 3 message | — |
| Chart 0.1.0 values with `sqlite:///data/…` | The upgrade fails with the rule 1 message | — |

## Verification criteria

**Rust** (`crates/rpodder-server/src/tests/features.rs`, `TestApp`, which drives the real `api_router`):

1. `GET /api/admin/features`: anonymous 401, non-admin 403, admin 200 with the 10 ids in catalogue order.
2. With the default config:
   - `cache.state` is "off" with `configured` false;
   - registration is "on" with reason starting "Open";
   - directory is "on";
   - sso, email, podcast_index and metrics are "off";
   - `web_ui.in_build == cfg!(feature = "web-ui")` and `analysis.in_build == cfg!(feature = "audio-analysis")`;
   - `core.database_path == Some("rpodder.db")`, from the default `database_url` `sqlite://rpodder.db` (`TestApp::new` passes an empty config, and `config.rs:165` supplies the default);
   - `test` is null for analysis, registration, directory, metrics and web_ui, and an object for the other four.
3. `TestApp::with_cache(tmp)`: cache "on", `configured`, reason starts with "Disk".
4. S3: `TestApp::with_config(json!({"cache_backend":"s3","cache_s3_endpoint":"https://s3.example.com","cache_s3_bucket":"","cache_s3_access_key":"AKIA-NEVER-SHOWN","cache_s3_secret_key":"s3cr3t-never-shown"}))`. The cache is "failing", `configured` true, `test.available` true, and the reason starts with `PROBLEM_S3`. The response body contains neither key. `POST /api/admin/features/cache/test` returns `misconfigured`, with no network.

The tests reach the cache through `app.cache()` (`tests/mod.rs`, the `EpisodeCache` handle) or `app.state.cache`, and the database through `app.repo()` or `app.db`.
5. Switch off: with a disk cache, call `note_store(false)`, then turn `enabled` off through `PUT /api/admin/settings` (`{"cache":{"enabled":0}}`, the integer the UI saves (`settings.rs:396` reads `as_i64`)): state "off", reason "Switched off in Server settings".
6. Newest wins and the window (a unit test on `cache_evidence`):
   - a store failure at t1 is failing;
   - a store success at t2 > t1 is not;
   - a Test failure at t3 > t2 is failing with "Test: Rejected";
   - a store failure 25 h old is ignored;
   - a Test failure 25 h old is still failing;
   - on equal times, the Test wins.
6b. Unknown backend: `with_config(json!({"cache_backend":"tape"}))` gives failing with `PROBLEM_BACKEND` and the requirement "A known backend: disk or s3" with `met` false. `POST /api/admin/features/cache/test` gives `misconfigured`.
7. Cache attention:
   - `match cache.store() { Store::Disk(d) => d.set_free_bytes(Some(1)), _ => unreachable!() }` (`set_free_bytes` is `#[cfg(test)]`, `store.rs:200`) with the default 2 GB margin gives attention, reason starting "Low disk space: 0 MB free, margin 2.0 GB".
   - A warning written with `InstanceSettingsRepo::apply_settings` under `cache::WARNING_KEY`, with `at` set to now, gives attention "Copies deleted for space".
   - The same warning with `at` 25 h ago gives "on".
8. Analysis (`#[cfg(feature = "audio-analysis")]`): `{"analysis":{"daily_mb":1}}` via `PUT /api/admin/settings`.
   - With no usage, the state is "on" and the reason ends "0 MB of 1 MB today".
   - After `AnalysisRepo::add_usage(today, 2 * 1024 * 1024)`, the state is "attention" and the reason starts "Daily download cap reached (2 MB of 1 MB today)".
9. Registration:
   - `invite` without SMTP: attention, reason "Email (SMTP) for confirmation links";
   - `"Open"`: attention, reason starts "RPODDER_REGISTRATION is not open, closed or invite";
   - `closed`: off.
10. Test routing:
    - `POST /api/admin/features/nope/test` gives 404;
    - `POST /api/admin/features/registration/test` gives 404;
    - `POST /api/admin/features/email/test` with SMTP unset gives 409;
    - `POST /api/admin/features/cache/test` with a disk cache gives 200 `ok`, and the next GET shows `test.last.outcome == "ok"`.
11. Email: `smtp_host: "127.0.0.1"`, `smtp_port: 1`, then `POST /api/admin/features/email/test` gives `unreachable`.
    - The email lamp is failing.
    - The admin's `/api/2/me` has `attention == 1`.
    - A non-admin's `/api/2/me` has no `attention` key.
12. SSO, against a local axum server on `127.0.0.1:0`:
    - valid discovery gives `ok`;
    - 404 gives `misconfigured`;
    - a JSON body without `token_endpoint` gives `misconfigured`;
    - an empty client secret gives `misconfigured`, with no request reaching the server (counted).
12b. `http_outcome` unit test (above), and SSO against the local server answering 503 gives `unreachable`.
12c. S3 probe branches, against a local axum stub on `127.0.0.1:0` used as an `http://` endpoint (the same harness the `cache/s3.rs` tests use): PUT 200 then DELETE 204 gives `ok`; PUT 200 then DELETE 404 gives `ok`; PUT 403 gives `rejected`; PUT 200 then DELETE 403 gives `rejected`; PUT 503 gives `unreachable`; PUT 400 gives `misconfigured`. Podcast Index has a fixed URL and no seam, so its probe is covered only through `http_outcome`.
12d. Store evidence wiring, through the real download path (`cache/download.rs`, with the stub media server the existing download tests use): an S3 store whose stub answers PUT with 500 leaves `last_store()` as a failure after the download; a disk store leaves it as a success. If the existing download tests offer no such harness, the S3 failure case uses the `cache/s3.rs` stub and the disk case the existing disk download test, each with one added assertion on `last_store()`.
13. Metric: `routes::health::metrics` output has 40 `rpodder_feature_state` lines, and exactly one line per feature ends in ` 1`. The metrics port wiring is not exercised end to end (the E2E does not enable `RPODDER_METRICS_ENABLED`); it is the existing `state.clone()` router, unchanged.
14. `catalogue_recipes` (above).

**Web:** `lib/features.test.ts` covers `attentionLabel`, `requirementGlyph` (all four results) and `ago` (each bucket, including "1 day ago"). `bun run test` and `bun run build` pass (the build is the only Svelte compile check).

**Docs:** each listed page carries the facts named in "Docs" above, checked by reading it against the shipped behaviour; `mkdocs.yml` gains the nav entry "Server status" under Administration. A `mkdocs build` runs only if the image is at hand (it is not a gate).

**Chart:** the workflow's commands, run locally with helm 4.3.0 and compose through colima:
- lint;
- every `ci/*-values.yaml` renders;
- each `rule-<n>.yaml` fails with its substring;
- both compose configs validate.

**Docker E2E:** NEW `tests/docker/tests/20_features.sh`. It needs `run-integration.sh`, which exports `RPODDER_CACHE_BACKEND=disk`, the condition the cache assertion depends on.
1. Admin `GET /api/admin/features`: 200, 10 features, `cache.state` "on" or "attention" (a nearly full runner disk would give attention).
2. Create a non-admin with `POST /api/admin/users`, as `10_session_revocation.sh` does. That user's GET returns 403.
3. `POST /api/admin/features/registration/test`: 404.
4. `POST /api/admin/features/cache/test`: `outcome` "ok", and the next GET shows it in `test.last`.
5. Precondition: the E2E image is the default build, and `RPODDER_AUDIO_ANALYSIS_ENABLED` is unset, so it defaults to true. The step first asserts `analysis.in_build && analysis.configured` and calls `skip` otherwise. Then `PUT /api/admin/settings` with `{"analysis":{"daily_mb":1}}`, then GET: 200, with `analysis.state` "on" or "attention" and `analysis.reason` containing "of 1 MB today". That text appears only when the usage query succeeded, so on the postgres profile it proves the PostgreSQL query. Then reset with `{"analysis":{"daily_mb":null}}`.
6. The admin's `/api/2/me` has a number in `attention` (only its type is checked: the count depends on the runner's disk).
7. Delete the non-admin with `DELETE /api/admin/users/{username}` (`main.rs:542`).

The suite runs on SQLite and PostgreSQL with `COMPOSE_PROJECT_NAME=rpodder-e2e`.

**Demo walkthrough:** headless Playwright in Docker against the local demo, which is a rebuilt image on its own port. It saves screenshots of:
- `/status`, light and dark, at 1280 and 390 px;
- a cache Test;
- a recipe tab switched with the keyboard;
- `/settings` with forms, off lines and Users;
- `/settings#cache` scrolled into view;
- `/account`;
- `/admin` landing on `/status`;
- a non-admin landing on `/account`;
- a second instance with broken S3 settings showing FAILING and the badge.

impeccable polish runs on the rendered pages.

## Out-of-scope follow-ups

- Failure evidence from the mailer, OIDC sign-in and the metrics bind.
- Clearing the eviction warning when space recovers. The 24 h window bounds its effect on the lamp.
- Per-field provenance, pre-filled snippets, kubeconform, and a `ServiceMonitor` value.
- The media-plugin entry and its recipe, with its branch (the plugin entry: `docs/specs/status-plugins.md`).
- SSO auto-create ignores the registration policy.
- The reqwest clients in `oauth.rs` and `podcast_index.rs` have no timeouts.
