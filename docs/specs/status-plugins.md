# Design: provider plugins on Status, in Server settings and in the chart

Rev 5 (2026-12-04): after the fourth and last goldfish round (readiness: implementation ready; the critic's remaining points folded in, as the owner decided: "Un ultimo giro, poi implemento"). Ponytail approved rev 3 and rev 4.

Mocks, approved by the owner on 2026-12-04: the board "Provider plugins" on the Design canvas https://claude.ai/artifact/BFhr6u3j7W3CSw7ZvHPMpW. They draw the existing components (`FeatureCard`, `Recipe`, `ProvidersAdmin`) with the reasons below; the implementation reuses those components as they are and adds no styling of its own.

Branch `am/providers-status`: `am/rpodder` (9b905ad, Status and Server settings) plus the three provider-plugin commits rebased on it (1516cb1, 23f8abc, aff3fee). It ships in the release after 2026.12.0, in its own pull request (owner, 2026-12-04: "Release successiva"). Media plugins (`am/provider-media`, yt-dlp) are out: their entry comes with that branch (owner: "Lo lascio all'altra sessione").

It extends `docs/specs/server-status-settings.md` (here "the spec"), whose out-of-scope list defers "the plugin and media-plugin entries, their recipes and `persistence.plugins`" to the plugin branches. It implements, from `docs/prds/server-status-settings-by-feature-2026-12-04.md`, the table row "Provider plugins", FR15 (`persistence.plugins`) and R9, with the two deviations listed under "Deviations from the PRD".

## Why

The owner, after the Status demo: "molto bello ma manca tutta la parte relativa ai plugins." Status lists nine features and none is the provider plugins that `am/providers` adds. An admin cannot see whether plugins work, what they need (a public base URL for their feed links, a local directory that survives a restart), or how to get it from Helm.

## Scope

In:
1. A tenth catalogue entry, `plugins`: lamp, reason, requirements, recipe, the attention badge and the metric, all through the existing Status machinery.
2. A check at start-up that the plugins directory exists and can be written, kept by `Providers`.
3. Server settings: the Providers section gets the anchor `id="providers"`, and its `RPODDER_BASE_URL` notice links to `/status#plugins`.
4. Chart 0.3.0: `persistence.plugins` (off by default) at `/app/data/providers`, fail rule 7, `ci/plugins-values.yaml` (the recipe) and `ci/plugins-volume-values.yaml` (CI only).
5. `FeatureCard.svelte`: an unmet need draws as blocking only when the feature is not off.
6. Saving a plugin's settings clears `disabled_reason` whether the plugin is saved enabled or not (owner, 2026-12-04: "Il salvataggio cancella l'avviso"): the admin has seen the update notice and chosen. Today only a save that enables it clears the reason, so a plugin left off after an update would keep its notice, and Attention on Status, for good.
7. Docs, CHANGELOG (a new Unreleased section), tests, the E2E, the spec's tables.

Out:
- Media plugins.
- A Test button for plugins: each plugin's card in Server settings has Sync now and shows its health check.
- "Update available" in the lamp: the Providers card shows it.
- A `noexec` check: a plugin that cannot be executed fails to start, and its card says why.
- Telling whether the directory is a persistent volume: a volume and a host disk look alike from inside the process, so the requirement says "Not checked".
- Re-checking the directory after start-up (a write probe on every metrics scrape is not worth it).
- Probing `{dir}/.state`, where plugins keep their working directories: it sits on the same filesystem as `{dir}`, so the top-level probe answers for it.
- Plugins in S3 (PRD).
- A Compose override: `deploy/compose/base.yaml` keeps `/app/data` on `rpodder-data`, and the plugins directory defaults to `/app/data/providers` in the image (`config.rs` default `./data/providers`, working directory `/app`).
- The image tag and `appVersion`: this branch leaves `values.yaml` `image.tag`, `Chart.yaml` `appVersion` and `deploy/compose/base.yaml` at 2026.12.0; the release commit bumps all three with the Cargo version, as `chart.yml`'s pin check requires.

## Deviations from the PRD

The owner accepted both on 2026-12-04 ("Accetto entrambi"); the PRD is not edited.

1. PRD "If the plugins directory is missing, the feature is off and says so": a missing or unwritable directory turns R2 to Missing and leaves the lamp to the plugin rows. The built-in Il Post needs no directory, so an enabled Il Post on a read-only disk works and the lamp says On.
2. PRD R9 lists "outbound HTTPS to GitHub releases, to install" and "executable" among the requirements: neither is a row. An install that cannot reach GitHub fails with its error in Server settings, and a file that cannot be executed is refused at start with its reason on the card. Probing either from Status would mean a network call or a spawn per snapshot.

## Surfaces touched

Server (`crates/rpodder-server/src/`):
- `features/mod.rs`: `FeatureId::Plugins` (`as_str` and `parse`), the catalogue row, `CATALOGUE: [Feature; 10]`.
- `features/rules.rs`: `configured` gets `FeatureId::Plugins => true`; `evaluate` gets `FeatureId::Plugins => plugins::plugins_eval(state).await`; `mod plugins;`. The new code (`plugins_eval`, `row_trouble`, `health_label`, `names_list`, `not_checked`) goes in the child module `features/rules/plugins.rs`, which reaches `Eval`, `needs`, `better_with` and `needs_reason` through `super::` (rules.rs is at 378 lines).
- `features/recipes.rs`: `PLUGINS`.
- `providers/mod.rs`: `dir_usable`, `dir_is_usable`, the probe in `load_dir`.
- `features/probe.rs`: no change; its match (lines 65-71) ends in a `_ =>` arm, and plugins have no Test.

Database (`crates/rpodder-db/src/`), for scope item 6:
- `sqlite_providers.rs:180-181` and `postgres_providers.rs:164-165`, in `update_provider_settings`: `disabled_reason = NULL, disabled_detail = NULL` unconditionally, in place of the `CASE WHEN ?1 / $1 THEN NULL ELSE … END`. The `auth` health lines stay as they are (cleared only when enabled and `clear_auth`).
- `docs/specs/provider-plugins.md:825` "Only a successful PUT that results in `enabled = true` clears it." → "Any successful PUT clears it: saved enabled, the plugin runs again; saved disabled, the admin has seen the notice and keeps it off."; line 845 "When the result is `enabled = true`, it also clears `disabled_reason` and `disabled_detail`, and, when `clear_auth`, an `auth` health." → "It always clears `disabled_reason` and `disabled_detail`; when the result is `enabled = true` and `clear_auth`, it also clears an `auth` health."; the trait comment it quotes at line 1100 likewise; the doc comment over `update_provider_settings` in `rpodder-core/src/repo.rs:1014-1016` ("`enabled = true` also clears `disabled_reason` and `disabled_detail`, and `health` when it is `auth` and `clear_auth`.") → "Clears `disabled_reason` and `disabled_detail`; with `enabled = true` and `clear_auth`, also `health` when it is `auth`."
- `tests/features.rs` (`crates/rpodder-server/src/tests/features.rs`): `IDS` (line 38) becomes `[&str; 10]` with `"plugins"` after `"podcast_index"`; the metric assertion `lines.len(), 36` (line 793) becomes 40; `mod plugins;` for cases P1–P10 and the unit tests, in `tests/features/plugins.rs` (the file is at 927 lines), using the parent's helpers through `super::`.
- `tests/providers.rs` (`crates/rpodder-server/src/tests/providers.rs`): cases P11–P13 below, next to `load_dir_registers_executable_plugin_files` (line 1463), whose helpers `app_with_providers_dir` (line 1447) and `plugin_copy` (line 1436) they use.

Web (`web/src/`):
- `lib/components/Recipe.svelte`: new prop `feature: string`; the footer line (line 112) gets a plugins branch.
- `lib/components/FeatureCard.svelte`: line 58 passes `feature.configured && feature.state !== 'off'` to `requirementGlyph`; line 97 passes `feature={feature.id}` to Recipe.
- `lib/components/ProvidersAdmin.svelte`: `id="providers"` on the section (line 313); the notice link (line 324).
- `lib/providers.ts`: a comment over `HEALTH_LABELS` naming its Rust copy.

Deploy and CI:
- `deploy/helm/rpodder/`: `values.yaml`, `values.schema.json`, `Chart.yaml` (0.3.0), `templates/_validate.tpl` (rule 7), `ci/plugins-values.yaml`, `ci/plugins-volume-values.yaml`, `README.md`.
- `deploy/helm/fail-cases/rule-7.yaml`.
- No workflow edit: `chart.yml` renders `deploy/helm/rpodder/ci/*-values.yaml` (line 72) and runs every `deploy/helm/fail-cases/*.yaml` by glob, reading each fail case's `# expect:` first line.
- `tests/docker/tests/20_features.sh` and `20_providers.sh`. No rename: the harness sorts names, so `20_features` already runs before `20_providers`.

Docs: listed under "Docs" below.

## Interfaces

### Catalogue (`features/mod.rs`)

| id | group | label | summary | settings | has_test | docs (under `https://thekoma.github.io/rpodder/`) |
|---|---|---|---|---|---|---|
| plugins | integrations | Provider plugins | Adds podcasts from services that have no public feed. | `providers` | no | `admin-guide/providers/` |

`recipes: recipes::PLUGINS`. It sits after `podcast_index`, so the ids in catalogue order are `cache, analysis, sso, email, registration, directory, podcast_index, plugins, metrics, web_ui`. `current_recipe` stays `None` (only the cache sets it).

### Recipe (`features/recipes.rs`)

```rust
pub(super) const PLUGINS: &[Recipe] = &[Recipe {
    id: "plugins",
    label: "",
    helm: Some(deploy_file!("helm/rpodder/ci/plugins-values.yaml")),
    compose: None,
    env: "RPODDER_BASE_URL=https://podcasts.example.com",
}];
```

`deploy/helm/rpodder/ci/plugins-values.yaml`, rendered by CI and shown in the Helm tab. On the default chart the data volume already holds `/app/data/providers`, so the recipe turns no volume on; the comment says when `persistence.plugins` is wanted and why it is wrong with the data volume on:

```yaml
# Provider plugins need the public URL their feed links use.
# Installed plugins live in /app/data/providers. The data volume (on by
# default) holds them, so they survive a restart. With the data volume off
# (PostgreSQL), turn on persistence.plugins instead:
#   persistence:
#     plugins:
#       enabled: true
#       size: 1Gi
# Leave it off while the data volume is on: it would mount an empty volume
# over the plugins already installed there.
controllers:
  rpodder:
    containers:
      main:
        env:
          RPODDER_BASE_URL: https://podcasts.example.com
```

`deploy/helm/rpodder/ci/plugins-volume-values.yaml`, CI only (like `ci/sqlite-values.yaml`, no recipe uses it), so the plugins volume renders in CI. Rule 2 fails SQLite without the data volume, hence the PostgreSQL URL:

```yaml
# CI only: PostgreSQL without the data volume, plugins on their own volume.
persistence:
  data:
    enabled: false
  plugins:
    enabled: true
controllers:
  rpodder:
    containers:
      main:
        env:
          RPODDER_DATABASE_URL: postgres://rpodder:change-me@postgres:5432/rpodder
```

`catalogue_recipes` adds plugins to the features whose every recipe has `helm`; its "every Env KEY appears in the Helm text" check covers `RPODDER_BASE_URL`.

No Compose tab: both Compose setups already keep the plugins on a volume (`deploy/compose/base.yaml` mounts `/app/data` on `rpodder-data`; the root `docker-compose.yml:121` mounts `providers-data` at `/app/data/providers`), so a restart loses no plugin there. A Compose user who sees "Not loaded" has a plugin that no longer starts; the card says why and offers Update, and the recipe (Helm comment, Env base URL) does not apply. `docs/src/admin-guide/providers.md` says so in its Status section.

### Directory check (`providers/mod.rs`)

```rust
pub struct Providers { /* … */ dir_usable: std::sync::atomic::AtomicBool }
impl Providers {
    /// False when the start-up check found the directory missing or not writable.
    pub fn dir_usable(&self) -> bool;                  // load(Ordering::Relaxed)
    #[cfg(test)]
    pub fn set_dir_usable(&self, usable: bool);         // store(Ordering::Relaxed)
}
/// True when `dir` is a directory this process can create a file in.
/// Writes `{dir}/.download-write-probe` and removes it again.
pub(crate) fn dir_is_usable(dir: &Path) -> bool;
```

- `Providers::new` (the only constructor; `TestApp` uses it and never runs `load_dir`) starts `dir_usable` at true.
- `load_dir` (line 270):
  - `create_dir_all` fails: store false, then return as today (after its `error!`);
  - after `remove_leftovers(&self.dir)`: store `dir_is_usable(&self.dir)`; when false, `error!(dir = %self.dir.display(), "providers: the providers directory is not writable")` and continue (plugin files can still load from a read-only directory);
  - `candidate_files` fails: store false, then return as today.
- `dir_is_usable`: `OpenOptions::new().create(true).write(true).truncate(true).open(dir.join(".download-write-probe"))` (not `create_new`), then `std::fs::remove_file` of it. Either step failing gives false. No `unsafe`, no `statvfs`.
- The name starts with `.download-` (`DOWNLOAD_PREFIX`): `candidate_files` skips dotfiles, so it is never taken for a plugin, and a probe left by a crash between the two steps is removed by `remove_leftovers` (line 402) at the next start, before the next probe.

### State (`features/rules.rs`)

- `in_build`: true. External plugins need no Cargo feature; only the built-in Il Post sits behind `provider-ilpost`.
- `configured`: true, as for registration and directory. For plugins it means "the settings section always exists": the Providers section of Server settings is where a plugin is turned on, so it always shows (no off line), and the Status card always shows its Settings link (`feature.settings && feature.configured`, `FeatureCard.svelte`). The other two readers of `configured` see the same value: `requirementGlyph` gets `configured && state !== 'off'` (Web, below), and the Test route never reaches it, since `has_test` is false and it answers 404 first (`routes/features.rs`).

`plugins_eval(state: &AppState) -> Eval` reads, in this order:
1. `feeds = state.feed_base.is_some()`; `usable = state.providers.dir_usable()`; `dir = std::path::absolute(state.providers.dir()).unwrap_or_else(|_| state.providers.dir().to_path_buf()).display().to_string()`. Absolute, so the default `./data/providers` reads `/app/data/providers` in the image, the path the Helm comment names; `absolute` touches no file.
2. `ProviderRepo::list_providers`, then sorted by `id` in Rust (`sort_by(|a, b| a.id.cmp(&b.id))`), whatever order the SQL returns. On error: `warn!(error = %e, "features: cannot list providers")`, and return `Eval::new(true, State::Off, "Couldn't read the plugin list", requirements)`. Off, not Attention: `snapshot` is documented as infallible, "a database error inside is logged and that source raises nothing" (`features/mod.rs:458`), as the cache's and the analysis' database reads already do; a database outage is not a plugin fault, and it shows elsewhere.
3. For each row, `entry = state.providers.entry(&row.id).await` (an in-memory map; no call to the plugin).

Per row:
- `name`: `entry.describe.name` when there is an entry, else `row.id`.
- `down`: the entry's origin is `Origin::External { process, .. }` and `process.status()` is `ProcessStatus::Down { .. }` (an in-memory read, as `routes/providers.rs:394` does). The SDK sets Down when a call kills or loses the child, and the next call starts it again (`rpodder-provider-sdk` v0.1.0, `src/host.rs:86-90`); an idle exit leaves it Running. Calls come from the sync cycle and Sync now, so Down can stay up to one cycle (`CYCLE_INTERVAL`, `providers/sync.rs`). Accepted: the last call did crash, and the next cycle either restarts the plugin or turns the trouble into a health value. A row the cycle skips (health `auth`, `providers/sync.rs:105`) is not restarted, but T2 then wins and the reason says "Credentials rejected".
- **Present**: the row has an entry, or `row.install_repo` is set. A row that is neither is a leftover and every rule below ignores it: a GitHub plugin after Remove (`remove_provider` clears the install metadata, unregisters, and leaves `enabled` as it was), a local file deleted or refused at start, or a built-in this build leaves out. Its card in Server settings still shows "Plugin not loaded". Status cannot tell a local file that stopped loading from a built-in this build leaves out (both are an enabled row with no entry and no install metadata), so it shows neither rather than raise a false alarm for every built-in left out.
- **Lost**: `row.enabled`, no entry, `row.install_repo` set: a GitHub install whose file is gone (no volume at a restart) or no longer starts. The card offers Update.

Requirements, computed whatever the state:

| # | kind | label | met |
|---|---|---|---|
| R1 | needs | A public base URL for feed links (RPODDER_BASE_URL) | `feeds` |
| R2 | better_with | A writable directory at {dir}, to install plugins | `usable` |
| R3 | better_with | A volume holding {dir}, so installed plugins survive a restart | `None` |

`not_checked(label) -> Requirement` builds R3: kind `BetterWith`, `met: None`. The web already renders `met: null` as `CircleHelp` with "Not checked" (`FeatureCard.svelte:26`, `features.ts:21`).

R2 and R3 carry the directory, so their labels depend on the configuration. `FeatureCard.svelte:57` keys requirements by label, and the three stay distinct; a test compares R2 and R3 by prefix ("A writable directory at ", "A volume holding "), not whole.

Troubles, from the pure function

```rust
/// The first trouble of one present row, with its `since`.
fn row_trouble(row: &ProviderRow, name: &str, down: bool) -> Option<(String, Option<DateTime<Utc>>)>
```

checked in this order (T2 first: a health value names the fix, such as rejected credentials, and a down process is often its consequence; the names T1–T4 are kept from earlier revisions):

| trouble | applies when | text | since |
|---|---|---|---|
| T2 health | `row.enabled`, `row.health` is `Some(h)` with `h != "ok"` | "{name}: " + `health_label(h)` | `row.health_checked_at` |
| T1 process down | `row.enabled && down`, health `None` or `"ok"` | "{name}: process down" | `None` |
| T3 sync | `row.enabled`, `row.health` is `None` or `"ok"`, `row.last_sync_error.is_some()` (the card's `syncError` rule, `ProvidersAdmin.svelte:334`) | "{name}: last sync failed" | `row.last_sync_at` |
| T4 disabled by an update | `row.disabled_reason.is_some()`, whatever `enabled` says | "{name}: disabled by an update; fill in its settings" | `None` |

`health_label(h: &str) -> &'static str` maps the health values, an exact, case-sensitive match. A failed health check writes `ProviderError::kind()` (`providers/sync.rs:596`; the kinds are in `rpodder-provider-sdk` v0.1.0 `src/error.rs:31-43`: `unsupported`, `auth`, `limited`, `blocked`, `bad_request`, `internal`, `timeout`, `crashed`, `incompatible`). `"auth"` → "Credentials rejected", `"limited"` → "Rate limited", `"blocked"` → "Blocked", `"timeout"` → "Timed out", `"crashed"` → "Plugin crashed"; every other value, the other four kinds included, → "Error". This is the table of `web/src/lib/providers.ts` `HEALTH_LABELS` (line 65) and `healthText` (line 76); both copies carry a comment naming the other.

How each trouble clears:
- T2 other than `auth`, and T3: the next sync rewrites `health`, and a successful sync writes `last_sync_error = NULL` (`set_sync_result(…, None, …)`). Health is written at the end of a sync, and no sync runs without a base URL (`run_cycle` returns early, `providers/sync.rs:81`), so a stale value can outlive a removed and restored base URL until the next cycle; rule 3 covers the time without it.
- T2 `auth`: never by itself. `run_cycle` skips a row whose health is `auth` (`providers/sync.rs:105`) until the admin saves its settings with new credentials or presses Sync now, which is the fix the reason asks for.
- T4: when the admin saves the plugin's settings, enabled or not (scope item 6).

No reason carries text the plugin reported (health message, sync error, process error): the card in Server settings shows those. The reasons do carry plugin names (`describe.name`) and ids, on an admin-only page.

`names_list(items: &[String]) -> String` writes every list in a reason (the ids of rule 1, the names of rules 2 and 5): at most three, joined with ", ", then " and {n} more" when there are more. `["a","b","c","d","e"]` gives "a, b, c and 2 more"; three or fewer give them all.

Rules, the first that matches wins:

1. Some present row is lost: **failing**, "Not loaded: " + `names_list` of their ids, `since` null. The recipe opens as "How to fix it" on the Helm comment about the volumes.
2. No present row is enabled, and no present row has `disabled_reason`: **off**.
   - No present rows: "No plugins installed".
   - Otherwise: "Installed, none enabled: " + `names_list` of the present rows' names.
3. R1 unmet: **attention**, "Needs a public base URL for feed links (RPODDER_BASE_URL)" (`needs_reason`). It comes before the plugin troubles on purpose: without the base URL no plugin serves a feed, whatever each one's state. A plugin disabled by an update keeps its notice on its card in Server settings.
4. Some present row has a trouble: **attention**, the first trouble by row order, plus " (+{k} more)" where k is the number of other present rows with a trouble. `since` is that trouble's.
5. **on**, "Enabled: " + `names_list` of the names of the enabled present rows.

`Eval::new(true, state, reason, requirements)` for every outcome, plus `.since(since)` in rule 4. With nothing enabled the feature is off, so a fresh install without `RPODDER_BASE_URL` raises no badge (the spec's common "unmet needs" rule applies from rule 3 on).

Only rule 1 is Failing: the other troubles are fixed in the plugin's card (credentials, the service), and Failing would open a deployment recipe that does not help them.

Cost: one `list_providers` query (a table with one row per plugin, a handful at most) and in-memory reads per snapshot. The snapshot runs on a Status load, on each metrics scrape, and through `attention_count` (`features/mod.rs:478`) on every `/api/2/me` of an admin, so every page an admin loads adds this one query. Accepted without a cache, like the other features' reads; on a database error each snapshot logs one `warn!`.

### Web

- `Recipe.svelte`: props become `{ recipes, initial = null, docs, testable, feature }` with `feature: string`. The footer span (line 112) reads:

  ```svelte
  <span>{feature === 'plugins'
    ? 'After the restart, enable a plugin in Server settings.'
    : testable ? 'After the restart, press Test on this card.' : 'After the restart, this card turns On.'}</span>
  ```
- `FeatureCard.svelte`:
  - line 58: `requirementGlyph(req, feature.configured && feature.state !== 'off')`. Plugins are always configured, so with nothing enabled an unmet R1 would otherwise draw as the blocking TriangleAlert inside "How to turn it on". For the features whose `configured` can be false, false already means off. Registration and directory are always configured and can be off, but they have no requirements today, so nothing visible changes; a requirement added to them later gets the same, wanted, rule: no blocking glyph while off. The episode cache and the audio analysis switched off in Server settings are configured and Off too: an unmet need inside their "How to turn it on" now draws as the plain Missing circle, which matches the Off lamp ("Nothing is wrong").
  - line 97: `<Recipe … feature={feature.id} />`.
- `ProvidersAdmin.svelte`:
  - line 313: `<section id="providers" aria-labelledby="providers-heading" class="flex scroll-mt-20 flex-col gap-3">` (`scroll-mt-20`, as `FeatureCard.svelte:70` and the settings off line at `settings/+page.svelte:69`, keeps the heading below the sticky bar);
  - a new optional prop `onsaved?: () => void`, called after each successful call that changes a plugin: the settings save (`save`, line 186), Install (`install`, line 259), Update, Remove and Sync now, and again when the poll sees the last syncing card finish, since a sync's health and error land when it ends. `settings/+page.svelte:97` passes `<ProvidersAdmin onsaved={loadFeatures} />`, as it does for `ServerSettings`, so the Status badge (`auth.setAttention`) follows a save that clears an update notice;
  - line 324: `<p>Set <span class="data">RPODDER_BASE_URL</span> to serve provider feeds. <a href="/status#plugins" class="font-semibold text-ink underline underline-offset-[3px]">How to set it</a></p>` (the classes of the "Account" link, `settings/+page.svelte:82`).
- The settings page changes only to pass `onsaved={loadFeatures}` (above). It renders `<ProvidersAdmin />` unconditionally (line 96), so the section with its skeleton exists before any scroll. The scroll comes from `ServerSettings.svelte:42`, after its own load, when the cache or the analysis section shows; from `settings/+page.svelte:49` when both are hidden. Either way the Providers heading is in the page, and its content, loading later, grows below it, so `/settings#providers` stays on the heading. The demo checks both cases.
- `/status#plugins` from that link: the Status page mounts, loads, then calls `scrollToHash()` (`status/+page.svelte:85`).

## UX flow

Status (`/status`), Integrations panel, after Podcast Index. An ordinary `FeatureCard`:
- lamp, label, summary, reason (with `ago(since)` when `since` is set);
- R1–R3 in the body when on, attention or failing, inside "How to turn it on" when off, where an unmet R1 draws as the plain Missing circle;
- actions: "Settings" → `/settings#providers`, always. No Test;
- the recipe disclosure, titled by state (`FeatureCard.svelte:33`), with Helm and Env tabs; footer "Read the docs" and "After the restart, enable a plugin in Server settings."

Server settings (`/settings#providers`): the page scrolls to Providers, after the feature sections and before Users. Without `RPODDER_BASE_URL` its notice links to `/status#plugins`.

The Status badge counts plugins in Attention or Failing like any other feature.

Example reasons (the mocks use them):
- default image, nothing set: off, "Installed, none enabled: Il Post";
- Il Post and YouTube enabled, base URL set: on, "Enabled: Il Post, YouTube";
- YouTube enabled, no base URL: attention, "Needs a public base URL for feed links (RPODDER_BASE_URL)";
- YouTube's credentials rejected 12 minutes ago: attention, "YouTube: Credentials rejected · 12 min ago";
- a GitHub plugin gone after a restart without a volume: failing, "Not loaded: youtube".

## Auth & ownership

No new route. The entry is part of `GET /api/admin/features` (admin group); `attention` in `/api/2/me` is computed for admins only, as today.

## gpodder compatibility

None.

## Data & migrations

None. `ProviderRepo::list_providers` and the `providers` columns (migration 018) exist in both databases.

## Privacy

Reasons hold plugin names and ids and fixed texts, on an admin-only page: no feed URL, no username, no text a plugin reported. The snippets hold placeholders.

## Build variants & footprint

- `--no-default-features` (no `web-ui`, no `provider-ilpost`): the entry is in the build. An Il Post row left in the database from a default build is a leftover there and is ignored.
- The start-up check writes and removes one small file.

## Helm

`values.yaml`, `persistence`. The comment over `data` (lines 177-178, "The SQLite database and the installed provider plugins. With PostgreSQL and no plugins you can turn it off.") is replaced; the `data` block itself is unchanged:

```yaml
  # The SQLite database. Installed provider plugins (/app/data/providers) live
  # on it too unless persistence.plugins is on. With PostgreSQL you can turn it
  # off, and turn persistence.plugins on if you install plugins from GitHub.
  data: { …unchanged… }
  # Installed provider plugins (RPODDER_PROVIDERS_DIR). Turn it on when the
  # data volume is off (PostgreSQL) and you install plugins from GitHub. With
  # the data volume on, leave it off: it would mount an empty volume over the
  # plugins already installed in /app/data/providers.
  plugins:
    enabled: false
    type: persistentVolumeClaim
    accessMode: ReadWriteOnce
    size: 1Gi
    # Always <release>-plugins, whether or not the data volume is on.
    suffix: plugins
    # storageClass: ""
    # existingClaim: ""
    globalMounts:
      - path: /app/data/providers
```

The comment over `RPODDER_PROVIDERS_DIR: /app/data/providers` (env block, `values.yaml:24`) becomes "on persistence.plugins, or on persistence.data when plugins is off, so they survive a restart".

`values.schema.json`: `persistence.plugins` with the same properties as `persistence.cache`.

`_validate.tpl`, after the S3 block (outside `if eq $backend "s3"`), at the end of `rpodder.validate`:

```
  {{- /* Rule 7: the plugins volume mounts at /app/data/providers only */ -}}
  {{- if include "rpodder.isEnabled" (get $persistence "plugins") -}}
    {{- $dir := get $env "RPODDER_PROVIDERS_DIR" -}}
    {{- if and (kindIs "string" $dir) (ne $dir "") (ne (trimSuffix "/" $dir) "/app/data/providers") -}}
      {{- fail "persistence.plugins mounts at /app/data/providers: set RPODDER_PROVIDERS_DIR to /app/data/providers (or remove it)" -}}
    {{- end -}}
  {{- end -}}
```

It fires only when a user overrides the chart's own `RPODDER_PROVIDERS_DIR`; a `valueFrom` value is not checked. The data volume and the plugins volume on together is allowed (a separate size or class for plugins); the README warns about turning it on later. A `persistence.plugins` with `type: emptyDir` is not refused: the default is a PVC, and unlike the cache (rule 3, where `RPODDER_CACHE_BACKEND=disk` asks for storage the values may not give) nothing else in the values asks for plugin storage, so an explicit `emptyDir` is the user's own choice.

`deploy/helm/fail-cases/rule-7.yaml`:

```yaml
# expect: persistence.plugins mounts at /app/data/providers
persistence:
  plugins:
    enabled: true
controllers:
  rpodder:
    containers:
      main:
        env:
          RPODDER_PROVIDERS_DIR: /data/plugins
```

`Chart.yaml` version 0.3.0. README (`deploy/helm/rpodder/README.md`):
- line 34 "Installed provider plugins on the data volume (`RPODDER_PROVIDERS_DIR=/app/data/providers`)." → "Installed provider plugins on the data volume, or on `persistence.plugins` when the data volume is off (`RPODDER_PROVIDERS_DIR=/app/data/providers`).";
- the "Turning features on" table gains, before the `ci/sqlite-values.yaml` row: "| `ci/plugins-values.yaml` | Provider plugins: the public base URL (the plugins stay on the data volume) |" and "| `ci/plugins-volume-values.yaml` | Nothing to copy: CI renders the plugins volume with PostgreSQL and no data volume |";
- the "Checks" list gains "7. `persistence.plugins` enabled while `RPODDER_PROVIDERS_DIR` names another path."; the sentence after the list, "rules 3 to 6 need it", stays (rule 7 reads `RPODDER_PROVIDERS_DIR` the same way and stays silent when it comes from a Secret);
- the volumes table gains the row "`persistence.plugins` | off | `/app/data/providers` | Installed provider plugins, when the data volume is off";
- a new "Upgrading from 0.2.0": "Nothing to do: `persistence.plugins` is new and off. With the data volume on, your plugins already live on it. Turning `persistence.plugins` on later mounts an empty volume over `/app/data/providers` and hides them: Status then shows them as Not loaded. Install them again from Server settings, or copy the directory onto the new volume first."

## Docs

- `docs/src/admin-guide/server-status.md`:
  - the groups table, line 21: "| Integrations | Podcast Index search, Provider plugins |";
  - a new section "## Provider plugins" between "## Lamp states" and "## The Test button" (line 62): what Off, On, Attention and Failing mean for plugins (rules 1–5 in prose, with the example reasons of "UX flow"), the three requirements and why the volume says "Not checked", that plugins have no Test (each plugin's card has Sync now), and that the Settings link opens the Providers section. It links `providers.md` for the volumes.
- `docs/src/admin-guide/providers.md`: a short "On the Status page" section (the lamp, "Not loaded", the volumes, and that Compose already keeps the plugins on a volume, so "Not loaded" there means a plugin that no longer starts); the Helm row of its deployment table (line 192) becomes "`/app/data/providers`, on the data volume (`persistence.data`), or on `persistence.plugins` when the data volume is off".
- `docs/src/getting-started/kubernetes.md`: `persistence.plugins` next to `persistence.cache`, with the same "only when the data volume is off" line.
- `docs/specs/provider-plugins.md:919`: "the Helm chart sets it to `/data/providers` on its PVC" becomes "the Helm chart sets it to `/app/data/providers`, on `persistence.data` or `persistence.plugins`".
- `CHANGELOG.md`: a new `## Unreleased` section above `## 2026.12.0 — 2026-12-03`, with `### Added` and one bullet in the file's style: "- **Provider plugins on the Status page** — a lamp that says whether plugins work, what they need (a public base URL, a writable directory, a volume) and the Helm values. Chart 0.3.0 adds `persistence.plugins` for setups without the data volume. Saving a plugin's settings now clears its update notice even when you leave it off.". The release commit renames the heading.
- `CLAUDE.md:133`: "lists the nine optional features" → "the ten optional features".
- The count sweep: `git grep -nE "nine|\b9\b|36" -- docs/src web/src CLAUDE.md tests/docker crates/rpodder-server/src/tests/features.rs docs/specs/server-status-settings.md`. The pattern also matches unrelated numbers (a 36 px button, a step 9), so each hit is read by hand and only those that count features change, to ten, 10 or 40. The known hits: `tests/docker/tests/20_features.sh:22,26`, `tests/features.rs:38,793`, and the spec lines listed next.
- The spec (`docs/specs/server-status-settings.md`), replacing text:
  - line 87 "runtime evidence from the mailer, OIDC sign-in and plugins;" → "runtime evidence from the mailer and OIDC sign-in (plugins: `docs/specs/status-plugins.md`);";
  - line 89 → "the `media_plugins` entry, which ships with its branch (PRD R9); the `plugins` entry and `persistence.plugins` are in `docs/specs/status-plugins.md`.";
  - line 240 `[Feature; 9]` → `[Feature; 10]`;
  - Catalogue table, after the `podcast_index` row (line 275): the row of "Catalogue" above;
  - Recipes table, after the `podcast_index` row (line 292): "| plugins | plugins | "" | `ci/plugins-values.yaml` | – | `RPODDER_BASE_URL=https://podcasts.example.com` |";
  - the `catalogue_recipes` list (line 298) "every recipe of cache, sso, email, podcast_index and metrics has `helm`" → "every recipe of cache, sso, email, podcast_index, plugins and metrics has `helm`";
  - State table, after the `podcast_index` row (line 366): "| plugins | always | true | See `docs/specs/status-plugins.md`: failing "Not loaded: …" · off "No plugins installed", "Installed, none enabled: …" or "Couldn't read the plugin list" · attention (base URL, or a plugin's trouble) · on "Enabled: …" | needs "A public base URL for feed links (RPODDER_BASE_URL)"; better with a writable directory and a volume (not checked) |";
  - line 482 → "There are 40 lines in total: 10 features × 4 states.";
  - line 848 "with the 9 ids in catalogue order" → "with the 10 ids in catalogue order";
  - line 898 "has 36 `rpodder_feature_state` lines" → "has 40 `rpodder_feature_state` lines";
  - line 912 "200, 9 features" → "200, 10 features";
  - line 937 "Failure evidence from the mailer, OIDC sign-in, the metrics bind and plugins." → "Failure evidence from the mailer, OIDC sign-in and the metrics bind.";
  - line 940 → "The media-plugin entry and its recipe, with its branch (the plugin entry: `docs/specs/status-plugins.md`).".

## Failure modes

| Situation | What the admin sees |
|---|---|
| Fresh install, no `RPODDER_BASE_URL` | Off, "Installed, none enabled: Il Post"; "How to turn it on" lists R1 Missing (plain circle); no badge |
| A plugin enabled, no base URL | Attention, "Needs a public base URL for feed links (RPODDER_BASE_URL)"; the Providers notice links to the card |
| Read-only directory, built-in enabled | On; R2 Missing; an install from GitHub fails with its error in Server settings (deviation 1) |
| GitHub plugin lost at a restart (no volume) | Failing, "Not loaded: youtube", "How to fix it" open on the Helm comment about the volumes; the card offers Update |
| `persistence.plugins` turned on over the data volume | The same Failing for each GitHub plugin; the README's upgrade note says why |
| GitHub plugin that no longer starts (bad file, incompatible describe) | The same Failing; the card says why and offers Update |
| Local plugin file enabled but deleted or refused at start | Ignored on Status (leftover); its card in Server settings shows "Plugin not loaded" |
| GitHub plugin removed while enabled | Ignored (leftover); Status as if it were never installed |
| Built-in left out of this build, row still enabled | Ignored (leftover) |
| A plugin disabled by an update, nothing else enabled, base URL set | Attention, "{name}: disabled by an update; fill in its settings", until the admin saves its settings, enabled or not (scope item 6) |
| The same without the base URL | Attention on the base URL (rule 3); the card keeps the update notice |
| Credentials rejected | Attention, "YouTube: Credentials rejected · 12 min ago", until the admin saves new credentials or presses Sync now (syncs skip an `auth` row); the card holds the message |
| A stale `limited`, `timeout` or `crashed` after the base URL came back | Attention on that health until the next cycle rewrites it |
| Plugin process down after a crash | Attention, "YouTube: process down", up to one sync cycle, until the next call restarts it |
| Compose deployment, a plugin "Not loaded" | Failing; the plugins sit on a volume there, so the plugin no longer starts; its card says why. The recipe's Helm comment does not apply |
| `list_providers` fails | Off, "Couldn't read the plugin list"; one `warn!` per snapshot, like the other sources' database errors; no badge |
| An Update or install swapping a plugin while a snapshot runs | That snapshot may read the plugin as down (the swap shuts the old process down) or lost (unregistered for a moment), and the badge counts it for that request. Accepted: guarding with `install_lock().try_lock()` would make an install that starts in the same instant answer Busy (`install.rs:155`) |
| `helm install` with `persistence.plugins.enabled` and another `RPODDER_PROVIDERS_DIR` | Rule 7 message |

## Verification criteria

Rust, `crates/rpodder-server/src/tests/features.rs`. A fake built-in is `Arc::new(FakeProvider::default())` (describes id `fake`, name "Fake"), passed to `TestApp::with_builtins(config, vec![p.clone()])` and registered with `app.register(p)`. Rows change through `app.repo()`: `ensure_provider`, `update_provider_settings(id, &ProviderSettings { enabled, access: ProviderAccess::All, config: "{}".into(), users: vec![] }, false, now)`, `set_health`, `set_sync_result`, `set_install(id, repo, tag, now)`, `reconcile_provider(…, Some("detail"), now)` (disables with `disabled_reason`). `now` is `Utc::now()`. `base_url` is the TestApp config field: `{"base_url": ""}` makes `state.feed_base` None and leaves the process-wide feed base alone (`tests/mod.rs:75-79`), so it cannot race other tests.

- P1 `TestApp::new()`: plugins off, "No plugins installed", `configured` true, `settings` "providers", `has_test` false, `test` null; R1 met, R2 met, R3 `met` null; R2's label starts with "A writable directory at /" (absolute).
- P2 Fake registered, not enabled: off, "Installed, none enabled: Fake".
- P3 Fake enabled: on, "Enabled: Fake".
- P4 P3 with `{"base_url": ""}`: attention, "Needs a public base URL for feed links (RPODDER_BASE_URL)".
- P5 P3, then `set_health("fake", "auth", Some("x"), t, None)`: attention, "Fake: Credentials rejected", `since` = t.
- P6 Fake registered, `reconcile_provider("fake", "{}", "1.0.0", 1, Some("detail"), now)`: attention, "Fake: disabled by an update; fill in its settings".
- P6b P6, then `update_provider_settings("fake", &ProviderSettings { enabled: false, … }, false, now)`: `disabled_reason` and `disabled_detail` are `None` on the row; plugins off, "Installed, none enabled: Fake". (Scope item 6; a repo test with the same assertion on the row goes in `crates/rpodder-db/tests/provider_repo.rs`, which runs on SQLite; the PostgreSQL statement is the same edit, checked by review.)
- P7 `ensure_provider("ghost")`, `set_install("ghost", Some("owner/ghost"), Some("v1.0.0"), now)`, enabled, no entry: failing, "Not loaded: ghost".
- P8 P7, then `set_install("ghost", None, None, now)` (as Remove does): the row is a leftover; plugins off, "No plugins installed".
- P9 Fake enabled with a health trouble, plus `ensure_provider("ghost2")` with `set_install(…, now)` set but not enabled and `reconcile_provider(…, Some(…))`: the reason ends " (+1 more)".
- P10 `app.state.providers.set_dir_usable(false)`: R2 `met` false, state unchanged from P1.
- `row_trouble` unit tests: T1 (`down = true`, enabled), T2, T3 (health `None` and `"ok"`; not with health `"auth"`), T4 on a row not enabled, and `None` for a healthy row and for a disabled row without a reason.
- `health_label`: each of the nine SDK kinds listed above (five labelled, four "Error") and an unknown value.
- `names_list`: zero, one, three and five items.
- `dir_is_usable`: a fresh temp directory is true and leaves no file behind; a path that is a regular file is false.
- `IDS` with plugins; 40 `rpodder_feature_state` lines; `catalogue_recipes`.

Rust, `crates/rpodder-server/src/tests/providers.rs`, with `TempDir::new()`, `app_with_providers_dir` and `plugin_copy`:
- P11 T1 wiring: `plugin_copy(&dir, "fake-provider", 0o755, &[])`, `load_dir`, enable `fake-sh` with `settings_of(&app, "fake-sh", true, ProviderAccess::All, Vec::new(), json!({"token": "t"}))`; plugins on, "Enabled: Fake (sh)". Then `process.shutdown().await` on the entry's `Origin::External { process, .. }`: plugins attention, "Fake (sh): process down". Unregister at the end, as the neighbouring tests do.
- P12 `providers_dir` a regular file: write a file at `tmp.0.join("providers")`, `TestApp::with_config(json!({"providers_dir": that path}))`, `load_dir`: `dir_usable()` false (the `create_dir_all` branch), and `crate::features::snapshot(&app.state, Utc::now())` shows plugins with R2 `met` `Some(false)`: the `load_dir` → `dir_usable` → R2 chain without the test setter.
- P13 read-only directory: `app_with_providers_dir`, chmod the directory `0o555`, `load_dir`: `dir_usable()` false. When `dir_is_usable` still answers true after the chmod (tests running as root, as in the Docker cargo image), the test restores the mode and returns early with an `eprintln!` saying it was skipped. It restores `0o755` at the end so `TempDir` can delete the directory. CI runs `cargo test` as the runner's non-root user, so P13 runs there; P12 runs everywhere; the demo's read-only tmpfs covers the real start-up.
- P14 `list_providers` failing: a `TestApp`, its SQLite pool closed (`if let Db::Sqlite(pool) = &*app.state.db { pool.close().await }`), then `crate::features::snapshot`: no panic, plugins off, "Couldn't read the plugin list".

Web: `bun run test` and `bun run build`. No new web unit test: `requirementGlyph` keeps its tests (`features.test.ts:12-28`) and does not change; the two web edits are expressions at call sites (the argument at `FeatureCard.svelte:58`, the footer branch in `Recipe.svelte`), checked by the demo screenshots below.

Chart: lint; every `ci/*-values.yaml` renders, `plugins-values.yaml` and `plugins-volume-values.yaml` included; every fail case fails with its `# expect:` substring, rule 7 included.

Docker E2E, SQLite and PostgreSQL, `COMPOSE_PROJECT_NAME=rpodder-e2e`. `run-integration.sh` starts from empty volumes (`down -v`), which the first assertion relies on:
- `20_features.sh` step 1: `'.features | length'` is `10`; `[.features[] | select(.id == "plugins")] | first | .configured` is `true`; `… | .state` is `"off"`; `… | .reason | startswith("Installed, none enabled")` is `true`. The E2E image is the default build, so the built-in Il Post is always there, and `run-integration.sh` also mounts `fake-sh`; neither is enabled yet. The E2E compose sets `RPODDER_BASE_URL`, so the "off with R1 unmet" path is not exercised end to end: P1 (with `{"base_url": ""}` it reads the same) and the demo cover it.
- `20_providers.sh` section 3, after `wait_until "providers: first sync stores both podcasts" prov_synced` and its `admin_json` checks: `GET /api/admin/features` gives plugins `.state` `"on"` and `.reason | startswith("Enabled: ")` `true`. The first sync has finished and succeeded by then, so T3 cannot fire; `health` is `None` or `"ok"`. The assertion sits after the early `return 0` that skips the file when the plugin did not load (line 30), so without `PROVIDERS_E2E=1` it is skipped with the rest. This proves `plugins_eval` against PostgreSQL through the real router.

Demo, on the local demo image with Il Post: screenshots of the plugins card
- off with "How to turn it on" open: R1 as the plain Missing circle, R3 "Not checked", the footer "After the restart, enable a plugin in Server settings.";
- on with Il Post enabled and a base URL;
- attention without the base URL;
- `/settings#providers` opened cold, once with the cache section showing and once with cache and analysis hidden: the page lands on the Providers heading, not under the bar;
- the notice's "How to set it" link landing on `/status#plugins`;
- the real start-up wiring of the directory check: the demo container started once with `--tmpfs /app/data/providers:ro`, so `load_dir` finds the directory read-only: R2 Missing on the card, the `error!` line in the log, Il Post still enabled and On.

## Out-of-scope follow-ups

- Media plugins (with `am/provider-media`).
- A runtime write failure during an install does not change `dir_usable`.
- Detecting a non-persistent or `noexec` plugins directory.
- Telling a local file that stopped loading from a built-in left out of the build.
