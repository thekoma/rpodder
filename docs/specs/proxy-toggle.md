# Episode cache switch ("proxy toggle"), rev 5

Rev 5, from critic and readiness round 4, makes these changes. Round 4 hit the 3-revision cap, and the user chose "Procedi comunque", so rev 5 goes to implementation without another goldfish round.
- The player's "once per entry" recovery guard now runs after the POST, so an `off` answer always reaches the publisher (critic 1).
- The doc states how markers refresh after the move to the publisher (critic 2, rebutted: `#usePublisherForLoad` already re-reads them).
- The download row states the window between step 4 and `entry_ready` (critic 3).
- The footprint states the cost of `resume()` (critic 4).
- The checkbox placement, the `mark_pending` body, the test entry id and the E2E variables are spelled out (readiness 1-4). Readiness 5 needed nothing: let-chains are already used, for example at `feed_updater.rs:231`.

Rev 4, from critic round 3, made these changes:
- `fill_cache` keeps `analysed_from` for an entry the analysis read: it is a DB write, so it runs while off too;
- only a download source is marked `pending`;
- `run_match` marks its entry `pending` when it bails because the switch is off, so a match job dropped by the flip is redone on `resume()`;
- the doc states that a pending entry shows no markers until it is re-matched;
- walkthrough step 5 checks the markers;
- the resume test runs through `put_settings`.

Rev 3, from critic round 2, made these changes:
- an analysis that ends while the switch is off marks the episode's ready entry `pending`, with a DB write only, so `resume()` re-matches it;
- `resume()` only re-sends pending matches and no longer re-enqueues `preparing` rows;
- the accepted trade-offs are stated (the generic text for `failed: off`, a stale tab's flag, the `fail()` log wording, the player glue checked in the browser only);
- `audio` gives 404 in both off states.

Ponytail round 2 cut the field-error line under the checkbox.

Rev 2 made these changes:
- adds the player fix for a media error after switching off (critic 1);
- states the test harness concretely (critic 2, readiness 1 and 3);
- makes the E2E restore unconditional (critic 3);
- names the existing assertions that change (critic 4, readiness 5 and 6);
- adds a log of the switch's state (critic 5) and a `by_id` test (critic 6);
- adds the advice to lower retention to free space sooner (critic 7);
- writes out the docs content (critic 8, readiness 4);
- places the download check (readiness 2) and spells out the worker code (readiness 8);
- drops `ERROR_TEXT.off`, as ponytail suggested.

## Why

The user asked on 2026-12-03: "ti chiedo se é possibile abilitare/disabilitare globalmente la modalitá "proxy" per rpodder. L'idea é mantenere una sorta di retrocompatibilitá. ... tutto il meccanismo richiede uno spazio disco che non tutti magari vogliono/possono avere."

The "proxy" is the shared episode cache (docs/specs/episode-cache.md). Today, turning it on or off means changing `RPODDER_CACHE_BACKEND` and restarting. Turning it off that way also leaves every stored file behind: no `EpisodeCache` is built, so the eviction loop never runs. Admins need one switch in Settings → Server that takes effect without a restart and lets the stored files drain away.

rpodder never edits audio. The cache serves the publisher's file unchanged, and the player skips segments. The UI copy below says only that.

**User decisions (AskUserQuestion, 2026-12-03). Do not reopen them.**
- **D1, stored files:** switching off stores no new files. The eviction (retention, maximum size, low space) keeps running until the cache is empty.
- **D2, "off is off":** while off, the player plays from the publisher, the analysis decodes in memory, and stored files are not read.

## Scope

**In:**
- A live instance setting `cache.enabled` (0 or 1). Its default is the new config field `cache_enabled`: env `RPODDER_CACHE_ENABLED`, default `true`, which is today's behaviour.
- One gate, `AppState::cache_on()` / `EpisodeCache::enabled()`, read by every place that would read or store a cache file.
- A checkbox in the Episode cache card of Settings → Server. It is shown only when a backend is configured and working.
- Re-enabling at run time resumes pending matches, as the startup sweep does.
- One condition in the player, so that a recovery after a media error accepts `off` and moves to the publisher's file.
- Tests at every level, and the docs.

**Out:**
- The backend and its S3 keys stay env-only, because they are deployment secrets.
- No "Empty the cache now" button: D1 chose draining. The off hint and the admin guide say to lower "Keep unused episodes" to free the space sooner.
- Downloads already running are not aborted mid-transfer. They finish and their file is thrown away (see Failure modes).
- No per-user opt-out.
- No change to `MiniPlayer.svelte`.

## Surfaces touched

| File | Change |
|---|---|
| `crates/rpodder-server/src/config.rs` | New field `cache_enabled: bool`, `#[serde(default = "default_true")]`, last in the cache block (before the closing brace at line 157) |
| `crates/rpodder-server/src/settings.rs` | New static `CACHE_ENABLED`; `SETTINGS: [&Setting; 10]`; `CacheLimits.enabled: bool`; the `CacheLimits` literal in the test `config_defaults_without_rows` (`:436`) gains `enabled: true` |
| `crates/rpodder-server/src/state.rs` | `AppState::cache_on()` |
| `crates/rpodder-server/src/cache/mod.rs` | `EpisodeCache::enabled()`, `mark_pending()`, `mark_episode_pending()` and `resume()`; `sweep()` is split into `requeue_preparing()` and `send_pending_matches()` and checks the switch |
| `crates/rpodder-server/src/cache/download.rs` | `run_download` checks the switch at step 1 and step 4 |
| `crates/rpodder-server/src/cache/matcher.rs` | `run_match` marks its entry pending and returns when off |
| `crates/rpodder-server/src/analysis/worker.rs` | `input()` and `fill_cache()` use the cache only when it is enabled |
| `crates/rpodder-server/src/routes/cache.rs` | `usable()`, `accessible()` and `by_id` use `cache_on()`; their doc comments and `prepare`'s say so |
| `crates/rpodder-server/src/routes/admin.rs:751` | `"episode_cache": state.cache_on().is_some()` |
| `crates/rpodder-server/src/routes/admin_settings.rs` | `put_settings`: on a change of the switch, log it; off→on calls `cache.resume()` |
| `web/src/lib/player.svelte.ts:1138` | `#prepare` with `recovering` accepts `off` |
| `web/src/lib/cacheLogic.ts` (+ `.test.ts`) | `cacheSwitchPatch()`, `recoveryContinues()`; `mediaErrorAction` loses `retried` |
| `web/src/lib/components/ServerSettings.svelte` | The checkbox row in the Episode cache card; `saveSettings` returns `boolean` |
| Docs | See "Docs" below |

No migration, because `instance_settings` already stores any key. No repo trait change. No gpodder API change. No TypeScript type change: `AdminSettings.cache` is already `Record<string, SettingField>` (`api.ts:1042`).

## Interfaces

### Configuration

```rust
// config.rs, last field of the cache block
/// Instance switch for the episode cache (default: true). Off: nothing is
/// read from or stored in the cache, and eviction drains it. Overridable
/// from Settings → Server.
#[serde(default = "default_true")]
pub cache_enabled: bool,
```

The env var is `RPODDER_CACHE_ENABLED`, parsed like `RPODDER_AUDIO_ANALYSIS_ENABLED` (`config.rs:97`), so `true` and `false` both work.

### Setting

```rust
// settings.rs, after LOW_SPACE_GB
static CACHE_ENABLED: Setting = Setting {
    key: "cache.enabled",
    min: 0,
    max: 1,
    get: |c| i64::from(c.cache_enabled),
    set: |c, v| c.cache_enabled = v == 1,
};

pub static SETTINGS: [&Setting; 10] = [ /* the 9 existing, unchanged */, &CACHE_ENABLED ];

pub struct CacheLimits {
    pub retention_days: i64,
    pub max_bytes: i64,
    pub low_space_bytes: i64,
    /// The instance switch: off stops every read and store, not eviction.
    pub enabled: bool,
}
// impl From<&AppConfig> for CacheLimits gains: enabled: CACHE_ENABLED.clamped(cfg) == 1,
```

- `effective()` needs no change. It applies each stored row through `setting.set` into `merged`, then builds `CacheLimits::from(&merged)`. `values` lists every `SETTINGS` key.
- A patch takes `{"cache": {"enabled": 0 | 1 | null}}`. Any other value gets the existing 400, with `field: "cache.enabled"` and "Must be between 0 and 1" (or "Must be a whole number, or null to reset").
- `GET /api/admin/settings` lists `cache.enabled` as a `SettingField` (`value` and `config` are 0 or 1), last in the `cache` group.

### Gates

```rust
// state.rs
impl AppState {
    /// The episode cache when it exists and its switch is on.
    pub fn cache_on(&self) -> Option<Arc<EpisodeCache>> {
        self.cache.clone().filter(|c| c.enabled())
    }
}

// cache/mod.rs
impl EpisodeCache {
    /// The instance switch (`cache.enabled`), read live.
    pub fn enabled(&self) -> bool { self.settings.cache().enabled }

    /// Startup: `requeue_preparing()` (off: each `preparing` row gets
    /// `failed: off`), then, when on, `send_pending_matches()`.
    async fn sweep(self: &Arc<Self>) { ... }

    /// The first half of today's `sweep()` body (`cache/mod.rs:302-312`),
    /// with `if !self.enabled() { self.fail(entry.id, &entry.storage_key, "off").await; continue; }`
    /// before each `enqueue`.
    async fn requeue_preparing(&self) { ... }

    /// The second half of today's `sweep()` body (`:313-323`), unchanged.
    fn send_pending_matches(self: &Arc<Self>) { ... }

    /// After the switch went from off to on: re-send ready `pending` matches.
    /// It skips `preparing` rows, because the downloads left while off already
    /// ended `failed: off` and a live one must not be enqueued twice.
    pub fn resume(self: &Arc<Self>) { self.send_pending_matches() }

    /// A ready entry whose match can't be (re)done while the switch is off:
    /// marked `pending` (DB only, no file read) so that `resume()` re-matches
    /// it. Same SQL as the matcher's own writes.
    async fn mark_pending(&self, entry: &CacheEntry) {
        let written = with_repo!(&*self.db, |repo| {
            EpisodeCacheRepo::entry_matched(
                &repo, entry.id, &entry.storage_key, CacheMatch::Pending, entry.duration_ms, None,
            )
            .await
        });
        if let Err(e) = written {
            warn!(entry_id = %entry.id, error = %e, "cache: cannot mark the entry for a new match");
        }
    }

    /// While off, a download-sourced analysis of `episode_id` ended: its ready
    /// entry, if any, is marked pending (entry_for_episode, then mark_pending
    /// when the state is Ready; a lookup error is logged as in match_episode).
    pub async fn mark_episode_pending(&self, episode_id: Uuid) { ... }
}
```

A `pending` entry shows no markers: `segments?cache=<id>` gives `copy.status: "pending"` (`routes/segments.rs:279`) until it is re-matched. While the switch is off, this only affects a tab still playing that file (an S3 URL issued before the switch, or a buffered disk file). Such a tab loses its markers when an analysis or match of its episode is dropped. After `resume()` the markers come back.

`send_pending_matches` runs `pending_matches` in its own spawned task (today it awaits the list, then spawns the sends), so `resume()` is synchronous and the PUT never waits.

What each place does when the switch is off:

| Place | Today with a cache | Off |
|---|---|---|
| `GET /api/2/me` (`routes/admin.rs:751`) | `episode_cache: true` | `false` |
| `usable()` (`routes/cache.rs:152`), used by POST and GET `/api/2/me/cache` | the cache | `None`, so 200 `{"state":"off"}`, as when no backend is set |
| `by_id` (`:346`) | the entry's view | first line: `if state.cache_on().is_none() { return off(); }` (the `off()` helper at `:80`), before any id parsing or access check. This also covers no backend, which changes today's 404 (see Verification) |
| `accessible()` (`:328`), used by `audio` | the entry | `let cache = state.cache_on().ok_or(StatusCode::NOT_FOUND)?;`, so 404, with no backend and with the switch off alike. The player's media-error path is the same in both |
| Worker `input()` (`analysis/worker.rs:403`) | reads a ready entry, keeps its download in `<cache_dir>/tmp` | neither (code below) |
| Worker `fill_cache()` (`:474`) | `analysed_from`, `adopt` or `match_episode` | `Source::Entry` is unchanged: `analysed_from` is a DB write, and the entry was read while the switch was on. `Source::Download`: first `if !cache.enabled() { cache.mark_episode_pending(target.episode_id).await; return; }`. The kept file, if any, is removed when its `TempFile` drops (`worker.rs:145`) |
| `run_download` step 1 (`cache/download.rs:53`) | downloads | right after the `match found`, before `let key`/`running.insert`: `if !self.enabled() { self.fail(entry_id, &entry.storage_key, "off").await; return; }` |
| `run_download` step 4 (`:111`, "Still wanted?") | stores | before the `still_preparing` check: `if !self.enabled() { remove(&tmp).await; self.fail(entry_id, &key, "off").await; return; }` |
| `run_match` (`cache/matcher.rs:35`), after its `current` lookup | decodes and matches | `if !self.enabled() { if let Some(entry) = &current { self.mark_pending(entry).await; } self.discard_local(job.local.as_deref()).await; return; }`, so `resume()` redoes the dropped match |
| `sweep()` (`cache/mod.rs:300`), at startup only | re-enqueues `preparing` rows; sends `pending` matches | each `preparing` row gets `failed: off`; no match is sent |
| Eviction loop (`cache/evict.rs:29`, every 15 min) | runs | **unchanged (D1)**: entries unused for `retention_days` go; above the size cap or, on disk, below the free-space floor the least recently used go; failed rows go after a day |
| `GET /api/admin/cache` | counts | **unchanged**: it reads `state.cache`, so the card shows what is left |
| `segments?cache=<id>` (`routes/segments.rs:239`) | the entry's alignment | **unchanged**: it reads DB rows, never the file. An S3 file still playing from an issued URL keeps its markers, unless its entry was marked `pending` (see above) |

Worker `input()`, the two uses of `self.cache`:

```rust
let cache = self.cache.as_ref().filter(|c| c.enabled());
if let Some(cache) = cache {
    // ... the existing read of a ready entry, unchanged ...
}
let keep = cache.map(|cache| cache.analysis_tmp(Uuid::now_v7()));
// download_and_fingerprint(..., keep.as_deref()) as today: None decodes in memory
```

### Re-enabling and the log

In `put_settings` (`routes/admin_settings.rs:118`):

```rust
let before = state.settings.cache().enabled;
match state.settings.update(...).await {
    Ok(()) => {
        let after = state.settings.cache().enabled;
        if before != after {
            tracing::info!(by = %auth_user.0.id, enabled = after, "episode cache switched");
            if after && let Some(cache) = &state.cache {
                cache.resume();
            }
        }
        Json(view(&state)).into_response()
    }
    // ... errors as today ...
}
```

- A `failed: off` row starts again on the next POST, because the claim restarts failed rows (`routes/cache.rs:282`).
- The `before` read sits outside `update`'s write lock. That is a deliberate trade-off (see Failure modes, "Two admins").

### Player

Today a media error on the cached file is asked again once per entry. `mediaErrorAction` returns `fail` when `retried === cacheId` (`web/src/lib/cacheLogic.ts:117-121`), and `#mediaRetried` is cleared only by `#clearCache` (`player.svelte.ts:1073`). A listener who already had one recovery on an entry would get the error row on the next media error after the switch went off, with no POST. So the "once per entry" guard moves from before the POST to after it: every media error on a cached file POSTs, and the answer decides.

In `web/src/lib/player.svelte.ts`:
- the `error` listener (`:267-277`) passes `{ cacheId, restoredIdle, wantPlay }` to `mediaErrorAction`, without `retried`;
- `#recoverCached` (`:1296`), before `this.#mediaRetried = id;` (`:1307`):
  ```ts
  const failed = this.#mediaRetried === id ? id : null;
  ```
  and its last line becomes `void this.#prepare(this.#cacheGen, ep, true, failed);`;
- `#prepare` (`:1136`) gains a last parameter `failed: string | null = null` (the three other callers, `:1006`, `:1226` and `:1249`, are unchanged), and its check (`:1139`) becomes:
  ```ts
  if (recovering && !recoveryContinues(view, failed)) {
  ```
- the comment above `#prepare` (`:1134-1135`) becomes: "After a media error (`recovering`) only an off answer, or a ready or preparing answer for an entry that has not already failed after a recovery, helps; anything else is the error row."

With `off`, `#applyView` then calls `#usePublisherForLoad(ep)` (`:1157`). That plays the publisher's file at the position `#recoverCached` already set (`#startAt(at)`, `:1313`), playing if it was playing. It ends with `#startAnalysis(ep)` (`:1216`): `#cacheId` is null by then, so the segments are read again without `cache=`, and `#maybeAskCopy` reports the publisher's copy on a DAI podcast. The old markers stay on screen only while that request runs.

The guard stays bounded: a second error on the same entry still ends on the error row when the answer is that same entry again. The only change while the cache is on is one extra POST before that error row.

### Web helpers

```ts
// cacheLogic.ts
/** The value to send for the cache switch: null (back to the configuration) when `on` is the
 *  configured value, else 1 or 0. Switching back leaves no override behind. */
export function cacheSwitchPatch(on: boolean, config: number): number | null {
  return on === (config === 1) ? null : on ? 1 : 0;
}

/** After a media error on the cached file, whether the cache's answer keeps the episode going:
 *  the publisher's file when the cache was switched off (`off`), or the cache's file again (`ready`,
 *  `preparing`) unless it is the entry `failed`, which already failed after a recovery (null on the
 *  first recovery). */
export function recoveryContinues(view: { state: string; id?: string } | null | undefined, failed: string | null): boolean {
  if (!view) return false;
  if (view.state === 'off') return true;
  if (view.state !== 'ready' && view.state !== 'preparing') return false;
  return failed === null || view.id !== failed;
}

// mediaErrorAction loses `retried` (MediaErrorState drops the field) and its last line becomes
// `return 'recover';`.
```

### Settings card

In `ServerSettings.svelte`, the `{@const}` and the `{#if cacheField}` block go first in the `{:else if cache}` branch (`:239`), as a sibling placed right before the backend line's `<div class="space-y-1.5">` (`:240`), not inside it. The backend is disk or s3 there, with no problem. It mirrors the checkbox rows of the Settings page (`web/src/routes/settings/+page.svelte:164-169`):

```svelte
{@const cacheField = settings.cache.enabled}
{#if cacheField}
  {@const on = cacheField.value === 1}
  <label class="flex items-start gap-3 cursor-pointer">
      <input type="checkbox" checked={on} disabled={savingGroup !== null}
        onchange={(e) => toggleCache(e.currentTarget, e.currentTarget.checked)}
        aria-describedby="cache-switch-hint" class="mt-1 w-4 h-4 cursor-pointer" />
      <span>
        <span class="block font-semibold">Play episodes from this server</span>
        <span id="cache-switch-hint" class="block text-sm text-ink-2 mt-0.5">
          {#if on}
            The web player plays the publisher's file, unchanged, from this server's copy, so skip markers fit shows that insert different ads for each listener.
          {:else}
            The web player plays from the publisher, and the server stores no new episodes. Stored episodes are deleted after {cache.limits.retention_days} days without use; lower "Keep unused episodes" below to free the space sooner.
          {/if}
          {#if cacheField.source === 'admin'}
            <span class="whitespace-nowrap">Set here; configuration: {cacheField.config === 1 ? 'on' : 'off'}.</span>
          {/if}
        </span>
      </span>
  </label>
{/if}
```

```ts
async function toggleCache(input: HTMLInputElement, next: boolean) {
  const s = settings;
  const field = s?.cache.enabled;
  if (!s || !field || savingGroup) { input.checked = !next; return; }
  const ok = await saveSettings('cache', { cache: { enabled: cacheSwitchPatch(next, field.config) } },
    next ? 'Episode cache on' : 'Episode cache off');
  // A refused save leaves the box as the server has it.
  if (!ok) input.checked = s.cache.enabled?.value === 1;
}
```

- `saveSettings` returns `Promise<boolean>`: `true` when `r.ok`, `false` otherwise. `resetLimit` and `saveLimits` ignore the value.
- `settings` is non-null in that branch, the same narrowing the existing `limitsForm(settings, 'cache', …)` call relies on.
- `limitsOf` lists only the names in `LIMITS`, so `enabled` never shows in the number form. `applySettings` keeps a harmless draft for it.
- The meter, the contents, the warning and the limits form stay while the switch is off, so the admin watches the cache drain.
- When the backend is `off` or has a problem, the card is unchanged and shows no checkbox.

## UX flow

1. An admin opens Settings → Server. The Episode cache card shows "Play episodes from this server", ticked, with the "on" hint.
2. The admin unticks it. The box is disabled while saving. Then:
   - the client sends `PUT /api/admin/settings {"cache":{"enabled":0}}`;
   - the toast says "Episode cache off";
   - the off hint appears, with the retention days;
   - "Set here; configuration: on." appears;
   - the card numbers refresh.
3. When a listener loads or reloads the app, `/api/2/me` says `episode_cache: false`. The player plays the publisher's URL directly (`#usePublisher`) and sends no `/me/cache` request.
4. An already open tab still holds `episode_cache: true`:
   - its next POST gets `off`, and `#applyView` plays from the publisher (`player.svelte.ts:1157`);
   - a tab polling a preparing entry gets `off` from `by_id` and does the same;
   - a tab playing a cached file switches to the publisher on its next media error (Player above).
5. Eviction deletes each entry `retention_days` after its last use, and "Space used" falls to 0. To go faster, the admin lowers "Keep unused episodes"; the next pass (within 15 minutes) applies it.
6. The admin ticks the box again. The value sent is `null`, because it equals the configuration, so no override is left. The toast says "Episode cache on" and `resume()` re-sends pending matches. Listeners get `episode_cache: true` on their next `/api/2/me`.

## Auth & ownership

- The switch rides on `PUT /api/admin/settings`, already behind `require_admin_layer`; a non-admin gets 403.
- The `/api/2/me/cache*` routes stay behind `require_auth_layer`. `by_id` answers `off` before reading the id, so it reveals nothing about an entry. Every other answer keeps the existing access checks.
- No `{username}` segment and no new id lookup.

## gpodder compatibility

None. `/api/2/me` and `/api/2/me/cache*` are rpodder web-UI endpoints. `episode_cache` already exists; only its value can now change at run time.

## Data & migrations

- None. `instance_settings` stores `cache.enabled` as JSON text (`"0"` or `"1"`), like the other keys (`migrations/*/014_instance_settings.up.sql`).
- A stored value outside 0..1 is skipped with the existing warning.
- `cache_entries` gets one new failure code: `off`.

## Privacy

- No URL is logged.
- New failures use the existing `fail()` log (`entry_id`, `error = off`).
- The switch logs `by` (a user id) and `enabled`.
- Nothing new is fetched, and private feeds are untouched.

## Build variants & footprint

- `--no-default-features` builds: the cache module, `settings.rs` and the routes do not depend on `web-ui`, and the worker changes sit inside the existing `audio-analysis` code.
- There is no new task, and no new query in a hot path: `enabled()` is one read lock on the settings snapshot.
- `resume()` costs one re-match per ready `pending` entry still stored: entries never matched, plus those `mark_pending` touched while off. Each is a read-back (from S3, or the disk file) and a decode, queued behind the single matcher, as the startup sweep already does after a restart. The bound is the entries that survived the drain, so the longer the switch stayed off, the smaller the burst. Accepted.
- On a Raspberry Pi this is the footprint feature: off stores nothing new, and the cache drains to zero.

## Failure modes

| Situation | What happens |
|---|---|
| The PUT fails (network, 500) | The existing error toast; the box goes back to the server's value |
| The PUT gets a 400 on `cache.enabled` | Not reachable from this UI, which sends only 0, 1 or null. The box goes back to the server's value |
| Switch off while a download runs | The transfer finishes (at most `max_episode_mb`, under `DOWNLOAD_TIMEOUT`). Step 4 deletes the temp file and marks the row `failed: off`, so nothing is stored. Failed rows are removed after a day. Accepted: a flip after the step 4 check, during `put_file` (an S3 PUT) or before `entry_ready`, still stores that one file. Step 7's match then reaches the `run_match` guard and marks it `pending`, and eviction drains it like any other entry |
| Switch off while a listener plays a disk-cached file | The next Range request gets 404, which is a media error. `#recoverCached` POSTs, even after an earlier recovery on this entry (Player), and gets `off`, and the publisher's file plays at the same position, playing if it was. A file already fully buffered plays to its end; the next load goes to the publisher |
| Switch off while a listener plays an S3 file | The presigned URL keeps working until `expires_at` (at most 6 hours), because the bucket serves it. The heartbeat gets `off` and stops refreshing it. At expiry, the media error takes the same path as on disk |
| Switch off while an analysis job downloads with `keep` | The job ends `done`, `fill_cache` returns, and the `TempFile` drop deletes the kept file |
| Switch off with matcher jobs queued (from a download, an adopt or `match_episode` just before the flip) | Each job's entry is marked `pending` and the job is dropped; `discard_local` removes S3 temp files. `resume()` redoes the matches |
| Restart with the switch off | `EpisodeCache::new` still clears `tmp` and starts the workers, the matcher and eviction. `sweep()` marks `preparing` rows `failed: off` and sends no match |
| An analysis from a download ends while off | `fill_cache` marks the episode's ready entry `pending` (DB only). On re-enable, `resume()` re-matches it against the new analysis, so its markers fit |
| An analysis that read the entry (switch on at its start) ends after the flip | `analysed_from` still marks the entry `identical` (DB only), which is correct because it is the analysed copy |
| Switch on again | `resume()` re-sends pending matches, including the entries above, and `failed: off` rows restart on the next POST. Stored files that survived are used again |
| A tab polled across off → on and reads a `failed: off` row | Accepted: the generic "The server couldn't prepare the episode." with Try again, which POSTs and restarts the row. The race needs two flips within one poll interval |
| An open tab keeps `episode_cache: true` | Accepted: the flag is persisted until the next `/api/2/me` (a reload). Each episode start in that tab costs one POST that answers `off`, then plays from the publisher |
| Operator logs while off | Accepted: a dropped download logs the existing `cache: download failed` with `error = off`, matching the row's `failed` state. The switch itself logs `episode cache switched` |
| Two admins toggle at once | `update()` serialises the writes, but `before` is read outside its lock. A missed `resume()` only leaves pending matches until the next restart or analysis; a redundant one re-matches with the same result. Trade-off: no change to `LiveSettings::update`'s signature |
| Backend `off` or broken | No checkbox; the existing notice. `cache_on()` is `None` whatever the setting says |

## Docs

- `docs/src/getting-started/configuration.md`, after the `RPODDER_CACHE_BACKEND` row (`:129`):
  `| RPODDER_CACHE_ENABLED | true | With a backend set: play episodes from the cache and keep new ones. false: nothing is read from or stored in the cache, and stored episodes are deleted as they expire. Editable in **Settings → Server** |`
- `CLAUDE.md`, in the env table:
  - after `RPODDER_CACHE_BACKEND`, add `| RPODDER_CACHE_ENABLED | true | Episode cache switch: off reads and stores nothing, and eviction drains it; editable in Settings → Server |`;
  - in the sentence under the table, change "and the three cache limits" to "the three cache limits and the cache switch".
- `docs/src/admin-guide/episode-cache.md`, a new section "## Turning it off" after "## In Settings":
  - What the checkbox does, as in the hints.
  - Stored episodes are not deleted at once. Each goes `retention_days` after its last use, and the size and free-space limits keep applying.
  - To free the space sooner, lower "Keep unused episodes" (down to 1 day); the next pass within 15 minutes applies it.
  - Ticking it again uses what is left and stores new episodes.
  - `RPODDER_CACHE_ENABLED=false` sets the default, and `RPODDER_CACHE_BACKEND=off` removes the cache entirely, with no eviction of what is already there.
- `docs/src/api/episodes.md`:
  - in the state table (`:403`), add to `off`: "or switched off in Settings → Server";
  - add `off` to the `failed` errors (`:402`): "`off`, the cache was switched off during the download";
  - after `GET /api/2/me/cache/{id}`, say it answers `{"state":"off"}` whenever the cache is off;
  - for `/audio` (`:422`), add "the cache is off" to the 404 cases.
- `docs/src/api/admin.md:179`: `cache` also has `enabled` (`1` on, `0` off).
- `docs/src/api/auth.md:91`: "`true` when the server's episode cache is configured and switched on".
- `docs/API_REFERENCE.md`:
  - `:102`: "…; `{"state":"off"}` when the cache is off";
  - `:106`: add the example `{"cache": {"enabled": 0}}`.
- Not edited:
  - `docs/specs/episode-cache.md`, a design record of what was built then;
  - `config/` (the example TOML and the systemd unit), which has no cache keys.

## Verification criteria

**Rust unit tests** (`settings.rs` tests):
- `config_defaults_without_rows` (`:427`): the `CacheLimits` literal gains `enabled: true`, and `e.values["cache.enabled"] == 1`.
- New `cache_enabled_follows_config_and_rows`:
  - `{"cache_enabled": false}` gives `e.cache.enabled == false` and `values["cache.enabled"] == 0`;
  - config true with the row `("cache.enabled","0")` gives `false`, and `overridden` contains `cache.enabled`;
  - the row `("cache.enabled","2")` is skipped, so the value stays `true`.
- New `validate_cache_enabled`: `{"cache":{"enabled":2}}` gives `Err` with field `cache.enabled`; `0`, `1` and `null` are accepted.

**Integration tests** (`crates/rpodder-server/src/tests/episode_cache.rs`, disk cache in a temp dir, in-memory SQLite):
- New local helpers:
  - `async fn root(app) -> TestUser`: `create_user` plus `UserRepo::set_admin`, as `admin()` in `tests/admin_settings.rs:21`;
  - `async fn switch(app, cookie, value: Value) -> StatusCode`: PUT `{"cache":{"enabled": value}}` to `/api/admin/settings` through `app.send_full`, as `put()` in `tests/admin_settings.rs:29`.
- `switched_off_reads_as_off`:
  - `fx.ready(&fx.alice, 1)` gives a ready entry with id `id`; then `switch(.., json!(0))` gives 200;
  - `/api/2/me` gives `episode_cache: false`; `fx.post` and `fx.lookup` give `{"state":"off"}`;
  - `fx.by_id(&fx.alice, &id)` and `fx.by_id(&fx.alice, "not-a-uuid")` give 200 `{"state":"off"}`;
  - `audio_req(cookie, &id, Some("bytes=0-9"))` gives 404;
  - `/api/admin/cache` as root still has `entries == 1`;
  - `switch(.., Value::Null)` gives 200; then `fx.post` gives `ready` with the same id, and the Range request gives 206;
  - `fx.site.hits(1) == 1` throughout.
- `switched_off_download_is_dropped`, mirroring `a_row_deleted_during_the_download_leaves_no_object` (`:915`):
  - `fx.site.hold()`; `fx.post(&fx.alice, 1)` gives 202; `let entry = fx.entry(1).await.unwrap()`; `eventually` sees `hits(1) == 1`;
  - `switch(.., json!(0))`; `fx.site.release()`; `eventually` sees `!fx.cache().is_active(entry.id)`;
  - `fx.entry(1)` is `Failed` with `error == Some("off")`; `fx.dir.files("episodes")` and `fx.dir.files("tmp")` are empty.
- `startup_sweep_when_off`, the restart pattern of `startup_sweep_requeues_rematches_and_clears_tmp` (`:847`):
  - claim a `preparing` row for episode 1 and a ready row for episode 2, with its file written and `entry_ready`;
  - build `config` = `{"cache_backend":"disk","cache_dir":<dir>,"cache_enabled":false}`, then `settings = LiveSettings::load(&config, &fx.app.db)`;
  - start `EpisodeCache::from_config(&config, fx.app.db.clone(), settings)`;
  - right after it returns: episode 1's row is `Failed` with `error == Some("off")`, `fx.site.hits(1) == 0`, the restarted cache's `match_decodes() == 0`, and episode 2's `match_kind` is still `Pending`.
- `eviction_drains_while_off`, mirroring `eviction_expires_unused_entries` (`:1426`):
  - `TestApp::with_cache_config(dir, {"cache_low_space_gb": 0, "cache_enabled": false})`;
  - `ready_entry(&app, ids[0], 10, now - Duration::days(31))` and `ready_entry(&app, ids[1], 10, now - Duration::days(1))`;
  - `app.cache().run_eviction(now)`: the old one is gone (`exists` false), the recent one stays.
- `resume_rematches_pending`, `#[cfg(feature = "audio-analysis")]`, both flips through `put_settings` (the HTTP `switch` helper):
  - a ready row as in the startup test, set to `Identical` with `EpisodeCacheRepo::entry_matched(.., CacheMatch::Identical, ..)`;
  - `switch(.., json!(0))`;
  - `fx.cache().match_now(id, &key)` leaves `match_decodes()` at 0 and turns the match to `Pending` (the dropped job);
  - `switch(.., Value::Null)` gives 200; `eventually` sees the match is no longer `Pending`, and `match_decodes() == 1`.
- Changed assertion in `cache_off_answers_off` (`:769`): `by_id` with no backend now gives 200 `{"state":"off"}` instead of 404. This is intended: it is the same answer as POST and lookup, and a stale tab stops polling at once.
- In `mod analysis`, the new `switched_off_the_analysis_neither_reads_nor_keeps`:
  - `fx.ready(&fx.alice, 4)`, then `fx.settled(4)`;
  - `fx.app.state.settings.update(&fx.app.db, &json!({"cache":{"enabled":0}}), fx.alice.user.id, Utc::now())`;
  - `analyse_all(&fx, true)`;
  - `fx.site.hits(4) == 2`: the analysis downloaded and did not read the cached file;
  - episodes 1-3 have no entry; episode 4's entry has the same id and `match_kind == Pending`;
  - `fx.dir.files("episodes").len() == 1`, and `analysis_files(&fx)` is empty;
  - then the update with `{"cache":{"enabled":null}}` and `fx.cache().resume()`: `eventually` episode 4's `match_kind` is no longer `Pending`.
- The player glue (`#prepare` → `#applyView` → `#usePublisherForLoad`) lives in a runes module that `node --test` cannot load (as in docs/specs/player-phase-c.md, Verification criteria). Its decision is the tested `recoveryContinues`. Browser walkthrough step 5 is its only end-to-end check.

**Admin settings** (`src/tests/admin_settings.rs`):
- The sorted key list of `cache` (`:87`) becomes `["enabled", "low_space_gb", "max_gb", "retention_days"]`.
- New `cache_switch_setting`:
  - GET gives `body["cache"]["enabled"] == {"value":1,"config":1,"source":"config","min":0,"max":1}`;
  - PUT `{"cache":{"enabled":0}}` gives `source: "admin"`, `value: 0`, and `app.state.settings.cache().enabled == false`;
  - PUT `{"cache":{"enabled":2}}` gives 400 with `field: "cache.enabled"`;
  - a non-admin PUT gives 403.

**Web unit tests** (`cacheLogic.test.ts`):
- `cacheSwitchPatch(true, 1) === null`, `(false, 1) === 0`, `(true, 0) === 1`, `(false, 0) === null`.
- `recoveryContinues`, with `failed = null`: true for `{state:'ready',id:'e1'}`, `{state:'preparing',id:'e1'}` and `{state:'off'}`; false for `failed`, `none`, `busy`, `null` and `undefined`.
- `recoveryContinues`, with `failed = 'e1'`: `off` is true, the same `ready` and `preparing` with id `e1` are false, and `{state:'ready',id:'e2'}` is true.
- `mediaErrorAction` (`cacheLogic.test.ts:125-137`): the `retried` cases go away with the field. `{cacheId:'e1', restoredIdle:false, wantPlay:true}` gives `recover`, `cacheId: null` gives `fail`, and a restored idle file gives `publisher`.

**Docker E2E** (`tests/docker/tests/16_episode_cache.sh`, profiles `sqlite` and `postgres`), a new final step with no early `return` between switching off and the restore. It reuses the script's own names: `AUTH_HEADER` (the admin, `-u`), `cache_post "$CACHE_FEED" "$EP1" -u "$AUTH_HEADER"` (`:53-57`) for the POST, `ENTRY_URL` for `/audio`, and `curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Content-Type: application/json'` for the PUT to `/api/admin/settings`:
- PUT `{"cache":{"enabled":0}}` as admin gives 200;
- `/api/2/me` gives `.episode_cache == false`;
- POST `/api/2/me/cache` for the cached episode gives `.state == "off"`;
- `/audio` for its id gives 404;
- `/api/admin/cache` gives `.entries >= 1`;
- PUT `{"cache":{"enabled":null}}` gives 200, whatever the assertions above gave;
- POST gives `.state == "ready"`.

`fail` only counts (`entrypoint.sh:30`, `set -uo pipefail` without `-e`), so the restore always runs and scripts 17-19 find the cache on.

**Browser walkthrough** (walk instance with `RPODDER_CACHE_BACKEND=disk`, Chrome MCP, 1440 and 390 px):
1. Settings → Server shows the ticked box with the "on" hint.
2. Untick it: the toast, the off hint with the retention days, and "Set here; configuration: on." appear.
3. Reload, then play an episode: the network tab shows the publisher's URL and no `/api/2/me/cache` request. Markers still show on a non-DAI podcast.
4. Tick the box again: no "Set here" line. Play: the MiniPlayer goes through preparing or ready from the cache.
5. While a cached episode of a non-DAI podcast plays, untick the box from a second tab, then seek past the buffered part. Playback goes on from the publisher's URL at the seek position, with no error row, and the seek bar still shows the episode's markers.
6. Impeccable polish pass on the card, in both states.

## Out-of-scope follow-ups

- An "Empty the cache now" button that deletes every entry through `delete_entry` (`cache/evict.rs:163`).
- Aborting a running download as soon as the switch goes off, instead of at step 4.
- A per-user "never play from the server's copy" preference.
