# Provider media, URL resolve and multi-line secrets

Status: design, rev 4 (2026-12-03). After the third goldfish round, Andrea
chose to proceed to the implementation plan with every round-3 point answered
here ("Override and proceed", 2026-12-03). Branch `am/provider-media`, worktree
`/Users/koma/src/rpodder-worktrees/rpodder-provider-media`, based on
`am/providers` (9189a82). It implements the first three items of
"Out-of-scope follow-ups" in `docs/specs/provider-plugins.md` (line 1579:
rpodder calling `media()`, `File` answers, a YouTube-style plugin), plus what
a plugin fed by users needs. Paths are relative to the worktree; `SDK/` is
`~/src/rpodder-provider-sdk`, `ILPOST/` is `~/src/rpodder-provider-ilpost`.

## Why

Andrea wants a `ytdlp` plugin that admins install by hand (YouTube only in
v1). Its episodes have no public audio URL: googlevideo URLs expire after
~6 h and are bound to the IP that extracted them, so the server must download
the audio itself. rpodder never calls `media()` today and drops every episode
without a public URL (`crates/rpodder-server/src/providers/sync.rs:458-482`,
`episodes_skipped_no_media`). The plugin has no podcast list of its own:
each user adds a channel by pasting its URL, and the podcast is then shared
like any other provider podcast. Cookies (a Netscape cookies.txt) are needed
to pass YouTube's bot checks from server IPs, but the only secret field is a
single-line password input capped at 4096 chars.

Andrea's decisions (2026-12-03, this conversation):

- rpodder first, plugin after. rpodder calls `media()` and puts `File`
  answers into the shared episode cache, which must be enabled.
- Users paste channels in the existing "add feed" field; the plugin declares
  the hosts it recognises; the podcast is shared like an RSS podcast ("Ogni
  utente puó aggiungere il suo podcast e i podcast vengno condivisi tra tutti
  come ora per i podcast rss").
- Cookies from the start, through a multi-line secret field.
- "Prefetch + su richiesta": rpodder downloads the newest N episodes of
  podcasts with at least one subscriber; the others on first play.
- External apps (AntennaPod, Kasts) get these episodes too, through the
  per-user feed link ("Web player + app esterne").
- Prefetch counts toward the instance daily cap and uses the rate limit;
  first-play downloads do not count, like listener cache downloads today.
- Analysis of these episodes is a later step.
- When the service refuses the plugin's credentials during a download or a
  resolve, the plugin stops as a whole (health `auth`) until the admin saves
  new ones ("Fermare tutto").

## Scope

In:

1. SDK 0.2.0 (the contract stays 1): `ConfigField.multiline`,
   `Describe.media`, `Describe.sources`, a `resolve` call, limits in the
   `media` call, `Default` on the describe types, a process-group kill when a
   `ProcessProvider` is dropped.
2. Il Post plugin 0.2.0: builds against SDK 0.2.0, no behaviour change.
3. rpodder:
   - own media URLs for episodes without a public URL;
   - the cache downloads them through the plugin, on play and by prefetch;
   - a media route for external apps, and tokened enclosures in the per-user
     feed;
   - resolve from AddFeed;
   - the multi-line secret input;
   - a `cache.prefetch_episodes` setting;
   - the base-URL rebase also moves own media URLs.

Out (see "Out-of-scope follow-ups"):

- analysis of plugin-only episodes;
- per-user credentials;
- an admin view to remove resolved podcasts, and refreshing a resolved
  podcast's metadata;
- resolving URLs that gpodder clients upload;
- playback while a plugin download runs.

## Surfaces touched

- SDK: `SDK/src/types.rs`, `SDK/src/provider.rs`, `SDK/src/protocol.rs`,
  `SDK/src/serve.rs`, `SDK/src/host.rs`, `SDK/src/validate.rs`,
  `SDK/src/fake.rs`, `SDK/src/bin/rpodder-provider-fake.rs`, `SDK/README.md`,
  `SDK/tests/*`, `SDK/Cargo.toml` (0.2.0).
- Il Post: `ILPOST/src/*` (struct literals, `media` signature),
  `ILPOST/Cargo.toml` (SDK tag, version 0.2.0).
- rpodder-core:
  - `own_feeds.rs` (media URLs);
  - `types.rs` (`is_analysable`, `ProviderPodcastRow.resolved`,
    `RebaseCounts`, `MediaMove`);
  - `repo.rs` (`map_podcast`, `rebase_feed_urls`, `claim_entry`,
    `entry_failed`).
- rpodder-db:
  - migrations `019_provider_resolved` (PG + SQLite), registered in
    `MIGRATIONS` (`crates/rpodder-db/src/lib.rs`) and in the down list of
    `migrations_down_then_up`;
  - `postgres_providers.rs`, `sqlite_providers.rs`, `postgres_cache.rs`,
    `sqlite_cache.rs`.
- rpodder-server:
  - `providers/`: `sync.rs`, `mod.rs`, `feed.rs`, `rebase.rs`, new
    `media.rs`, new `resolve.rs`, new `plugin_call.rs`;
  - `cache/`: `mod.rs`, `download.rs`, `mime.rs`, new `prefetch.rs`;
  - `routes/`: `cache.rs`, `providers.rs`, `episodes.rs`, `helpers.rs`,
    `subscriptions.rs`;
  - `analysis/limiter.rs`, `settings.rs`, `config.rs`, `main.rs` (startup
    order, `api_router`);
  - tests in `src/tests/providers/` and `src/tests/` (below).
- Web: `web/src/lib/components/ProviderConfigForm.svelte`,
  `web/src/lib/components/AddFeed.svelte`, `web/src/lib/api.ts`,
  `web/src/lib/providers.ts`, `web/src/lib/providers.test.ts`,
  `web/src/lib/components/ServerSettings.svelte`.
- E2E: new `tests/docker/fake-media-provider.sh`,
  `tests/docker/compose.e2e.yml` (one more bind mount), new
  `tests/docker/tests/20_provider_media.sh`.
- Docs: CLAUDE.md (config table), `docs/src/getting-started/configuration.md`,
  `docs/src/admin-guide/providers.md`, `docs/API_REFERENCE.md` (resolve and
  media routes), `docs/ARCHITECTURE.md` (plugin media through the cache),
  `docs/specs/provider-plugins.md` (its follow-ups point here), the `config/`
  example.

## Interfaces

### SDK 0.2.0

The version is 0.2.0 because `media` changes signature and `Describe` and
`ConfigField` gain public fields. This should be the last break of this
kind: the three describe types implement `Default`, so code that builds them
with `..Default::default()` keeps compiling when fields are added later. No
`#[non_exhaustive]`.

The wire contract stays `CONTRACT_MAJOR = 1`. Every addition is optional on
the wire:

- A 0.1.0 plugin on a 0.2.0 host declares no media, no sources and no
  multiline field. A 0.1.0 plugin asked for `resolve` answers -32601
  (`serve.rs:165`), which the host reads as `Unsupported`
  (`protocol.rs:117`).
- A 0.2.0 plugin on a 0.1.0 host works without the new features: the host
  ignores the unknown keys (`Describe` has no `deny_unknown_fields`).

The README gains a section "Additive changes within contract 1": new optional
`Describe` fields use `#[serde(default)]`, and old plugins answer new methods
with -32601.

```rust
// SDK/src/types.rs
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Describe {
    // existing: id, name, version, contract, config_version, config
    /// The plugin answers `media()` with `File` for episodes it lists with
    /// `media: None`. Hosts keep such episodes only when this is true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub media: bool,
    /// Host names (lowercase, no scheme, port or path) of pages a user can
    /// paste to add a podcast. Non-empty means the plugin answers `resolve()`.
    /// Matched exactly: list every variant (`www.youtube.com`, `youtube.com`,
    /// `m.youtube.com`, `youtu.be`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// Written by hand so that `contract` is `CONTRACT_MAJOR`: everything else is
/// empty, 0 or false. `Describe { id, name, version, ..Default::default() }`
/// is a valid describe once the strings are set.
impl Default for Describe { /* contract: CONTRACT_MAJOR, rest empty */ }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConfigField {
    // existing: key, label, kind, required, help, default, options
    /// Only with `kind: Secret`: the value may hold newlines and up to
    /// `MULTILINE_SECRET_MAX_CHARS` chars; hosts show a multi-line input.
    #[serde(default, skip_serializing_if = "is_false")]
    pub multiline: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldKind { #[default] Text, Secret, Number, Bool, Select, TextList }

/// What `media()` gets.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaRequest {
    pub podcast: String,   // ProviderPodcast.id
    pub episode: String,   // ProviderEpisode.id
    pub dest: PathBuf,     // the plugin writes the file here for `File`
    /// Answer BadRequest("too large") rather than write more than this.
    pub max_bytes: Option<u64>,
    /// Download no faster than this, in bytes per second.
    pub max_rate: Option<u64>,
}
```

`is_false` is a private helper. The README tells plugin authors to set
`mimetype` on a plugin-only episode to the type `media()` will return
(`audio/mp4`, `audio/webm`…), because the feed's enclosure `type` comes from
it. It also says when `media` and `resolve` answer `Auth`: only when the
service refuses the account's credentials as a whole (for ytdlp, rejected
cookies). A single item that is members-only, age-restricted, private or
removed is `BadRequest`, because rpodder stops the whole plugin on `Auth`
(see "Health" under "Plugin calls outside the main process").

```rust
// SDK/src/provider.rs
async fn media(&self, config: &Config, request: &MediaRequest)
    -> Result<Media, ProviderError> { Err(ProviderError::Unsupported) }

/// Turn a page address a user pasted into a podcast of this plugin.
/// `BadRequest` when the address is not one the plugin can add.
async fn resolve(&self, config: &Config, url: &str)
    -> Result<ProviderPodcast, ProviderError> { Err(ProviderError::Unsupported) }
```

Wire (`SDK/src/protocol.rs`, `serve.rs`, `host.rs`):

- `media` params: `{config, podcast, episode, dest, max_bytes?, max_rate?}`,
  serialised compactly by serde_json in that field order.
  - The two new keys are omitted when None. `MediaParams` gains both as
    `Option<u64>` with `#[serde(default)]`, so a 0.1.0 plugin ignores them.
  - `ProcessProvider::media` takes a `&MediaRequest` and makes `dest`
    absolute against rpodder's working directory, as it does today
    (host.rs:296).
- `resolve` params: `ResolveParams { config, url }` (`{config, url}` on the
  wire); the result is a `ProviderPodcast` object. serve.rs dispatches
  `"resolve"`. `ProcessProvider::resolve` calls it.
- Errors keep today's shape: `{"code":-32000,"message":…,"data":{"kind":"bad_request"}}`.

Process cleanup (`SDK/src/host.rs`): `Running` gets `impl Drop` that calls
`kill_group(self.pgid)` before the `Child` drops. `Running::kill` sets
`self.pgid = None` after its own `kill_group`, so the group is never
signalled twice. Today a dropped `ProcessProvider` kills only the direct
child (`kill_on_drop`), so a plugin's own children (yt-dlp, the JS runtime)
would outlive an abandoned call. The host uses `process_group(0)`, so the
plugin's pid is the group id. The reasoning in the comment on `Running::kill`
covers the Drop case too: the leader is not reaped yet, or the group still
has members.

Validation (`SDK/src/validate.rs`):

- `MULTILINE_SECRET_MAX_CHARS = 65_536`. `validate_value` for a Secret with
  `multiline` allows up to that many chars, newlines included. Without
  `multiline` the 4096 rule is unchanged.
- `validate_describe`:
  - `multiline` on a kind other than Secret is a problem:
    `"{key}: multiline is only for secret fields"`.
  - `sources`: at most 16 entries, each 1-253 chars of `[a-z0-9.-]`, no
    leading or trailing dot, no duplicates. The problem text is
    `"sources: <reason>"`.

The fake plugin (`SDK/src/fake.rs`):

- `with_sources(&["fake.test"])`:
  - `resolve` answers `https://fake.test/<id>` (one path segment) with
    podcast `<id>`, title `"Fake <id>"`, and gives
    `BadRequest("not a fake page")` for any other URL.
  - `episodes(<id>)` for an id other than `p1`/`p2` returns one episode
    `{id: "<id>-e1", title: "Fake <id> 1", released: 2026-01-01T06:00:00Z,
    media: None, mimetype: "audio/mpeg"}`.
- `with_file_media(bytes)`:
  - sets `describe.media = true`;
  - `media` for any episode with `media: None` (p2/e3 as today, and every
    `<id>-e1`) writes `bytes` to `dest` and returns
    `File { mime: "audio/mpeg", size }`;
  - when `max_bytes` is smaller than `bytes` it writes nothing and returns
    `BadRequest("too large")`.
- The bin reads both from `fake-overrides.json`, next to its existing keys:
  `"sources": ["fake.test"]` and `"file_media": "<text written as the file>"`.

SDK tests:

- validate: multiline (65 536 accepted, 65 537 refused, newline kept;
  multiline on Text refused), sources rules;
- serve: `resolve`, and `media` with the limits on the wire;
- host (fake bin): `resolve`, `media` returning `File` with the file at
  `dest`;
- host: dropping a `ProcessProvider` during a call kills a grandchild.
  - A shell plugin starts `sleep 300 & echo $! > pid`, then answers
    nothing.
  - The test waits for the pid file and drops the provider.
  - Within 2 s, `/proc/<pid>/stat` must be gone or show state `Z`. In a
    container without an init, the killed orphan stays a zombie of PID 1,
    so "gone" alone would fail.
- contract: a `Describe` JSON shaped like 0.1.0 (no new keys) parses, and
  `Describe::default().contract == CONTRACT_MAJOR`.

### Il Post 0.2.0

`ILPOST/` moves to SDK tag v0.2.0:

- its `Describe` and `ConfigField` literals end with `..Default::default()`;
- `media` takes `&MediaRequest` and keeps returning `Url`;
- the version becomes 0.2.0.

No behaviour change.

Both repos stay local until Andrea's OK. During development, rpodder's
workspace `Cargo.toml` uses `[patch."https://github.com/thekoma/rpodder-provider-sdk"]`
and `[patch."https://github.com/thekoma/rpodder-provider-ilpost"]` pointing
at the local paths; the Docker cargo container mounts `~/src` read-only for
that.

This was checked on 2026-12-03 in a throwaway copy, with
`cargo metadata --offline`:

- both packages resolve to the local paths;
- Il Post's own git dependency on the SDK is patched too;
- there is a single SDK package in the graph.

Before the rpodder commit, and only after Andrea's OK to push and tag both
repos:

- the patches are removed;
- `crates/rpodder-server/Cargo.toml:46, 60` and the Il Post line point at
  `tag = "v0.2.0"`.

The Docker image build cannot see `~/src` (it is outside the build context),
so the Docker E2E runs only after the tags are pushed (see "Verification
criteria").

### Own media URLs (rpodder-core/src/own_feeds.rs)

An episode the plugin lists with `media: None` gets this stable URL:

```
{base}/feeds/{provider}/{external_podcast_id}/media/{episode_id}
```

- Each segment is percent-encoded by `path_segments_mut`, as in `feed_url`.
- The podcast segment is the raw external id, without the `.xml` that feed
  URLs carry.
- `episode_id` is the plugin's `ProviderEpisode.id`.
- Like `feed_url`, the result goes through `normalize_url`, so that
  `EpisodeRepo::find_by_url` matches the stored rows.

```rust
impl FeedBase {
    pub fn media_url(&self, provider: &str, podcast: &str, episode: &str) -> String;
    /// `{base}/feeds/{provider}/{podcast}/media/`, with the trailing slash:
    /// the prefix every media URL of that podcast starts with (rebase).
    pub fn media_prefix(&self, provider: &str, podcast: &str) -> String;
    /// Some((provider, podcast, episode)) for base + exactly the five segments
    /// `feeds/<p>/<podcast>/media/<episode>`, each non-empty, percent-decoded.
    pub fn parse_media(&self, url: &str) -> Option<(String, String, String)>;
    /// parse_media, then media_url: the stored form, without the token.
    pub fn canonical_media(&self, url: &str) -> Option<String>;
}
pub fn parse_own_media(url: &str) -> Option<(String, String, String)>; // feed_base()?.parse_media(url)
```

`parse_media` follows `parse` (own_feeds.rs:63-88) step by step:

1. `Url::parse(&normalize_url(url))`, so a trailing slash is stripped and
   accepted, and the query and fragment are ignored.
2. The same scheme, host and port as the base.
3. The base segments as a prefix, then exactly five segments:
   `feeds`, provider, podcast, `media`, episode.
4. The provider, podcast and episode are decoded with `decode`; each must be
   non-empty.

`FeedBase::parse` keeps requiring exactly three segments, so a media URL is
never taken for a feed URL, and the reverse.

Tests:

- a round trip with odd ids (as `feed_url_and_parse_round_trip`), including
  ids holding `/`, `?`, `%` and spaces;
- a trailing slash parses to the same triple;
- refusals: wrong origin, four or six segments, a second segment other than
  `media`, an empty id;
- `canonical_media` drops the token.

Episode ids follow the podcast id rule: 1-`PODCAST_ID_MAX` chars, not `.` or
`..`, no control characters. `valid_podcast_id` (sync.rs:509) is renamed
`valid_plugin_id` and used for both. An episode with an invalid id gets no
media URL: it is dropped and counted in `episodes_skipped_no_media`.

`is_analysable` (`rpodder-core/src/types.rs:689`): its first check, before
the `audio/*` mimetype early return at :691, returns false when `url` is an
own media URL (`parse_own_media(url).is_some()`). Every analysability
decision goes through it: scheduler.rs:22, segments.rs:558, worker.rs:552,
analysis/copies.rs:88, analysis/mod.rs:228, and analysis_requests.rs:197
through `episode_analysable`. So the analysis never queues or downloads
these episodes. `is_analysable_cases` gains an own media URL with an
`audio/mpeg` mimetype, which must return false.

### Data: migration 019_provider_resolved

`provider_podcasts.resolved` marks a podcast that a user added through
`resolve`: the sync reads its episodes even when `podcasts()` does not list
it.

- `migrations/postgresql/019_provider_resolved.up.sql`:
  `DO $$ BEGIN ALTER TABLE provider_podcasts ADD COLUMN resolved BOOLEAN NOT NULL DEFAULT FALSE; EXCEPTION WHEN duplicate_column THEN NULL; END $$;`
- PostgreSQL `.down.sql`: `ALTER TABLE provider_podcasts DROP COLUMN IF EXISTS resolved;`
- `migrations/sqlite/019_provider_resolved.up.sql`:
  `ALTER TABLE provider_podcasts ADD COLUMN resolved INTEGER NOT NULL DEFAULT 0;`
  The runner ignores "duplicate column" errors
  (`crates/rpodder-db/src/lib.rs:492`).
- SQLite `.down.sql`: `ALTER TABLE provider_podcasts DROP COLUMN resolved;`
  (needs SQLite ≥ 3.35, which sqlx bundles).
- `"019_provider_resolved"` is added to `MIGRATIONS` (after
  `018_providers`); the test `compiled_migrations_match_the_migration_files`
  checks that list against the files. Its down file goes first in the down
  list of `migrations_down_then_up`.

It was `017` while `am/providers` had `016_providers`; the rebase of
`am/providers` on `2026.12.0` (where `016_up_next` landed) made providers
`017`, so this one is `018`. The runner re-runs every idempotent `.up.sql`
at each start with no tracking table, so a renumbering is safe.

Repo (`rpodder-core/src/repo.rs`, both impls):

- `map_podcast(provider, external_id, podcast_id, resolved: bool)`:
  - an insert sets `resolved`;
  - on conflict, `resolved = provider_podcasts.resolved OR excluded.resolved`,
    so a later listing never clears it.
  - Existing callers pass `false`.
- `ProviderPodcastRow` gains `resolved: bool`; `provider_podcasts` selects
  it.
- `rebase_feed_urls` gains the media moves (see "Base-URL rebase").
- Cache repo changes are in "Cache".

### Plugin calls outside the main process (providers/plugin_call.rs)

`media()` and `resolve()` never run on the plugin's long-lived process.
That process runs one call at a time (`SDK/src/host.rs:88`), and a sync
holds it for minutes. Update, Remove and shutdown wait for its call in
flight (`ProcessProvider::shutdown`, host.rs:152), so a two-hour download
there would block them.

```rust
/// The provider one call runs on.
pub(crate) enum CallProvider {
    /// A fresh process of an external plugin, for this call only. Dropping
    /// it kills the process group (SDK 0.2.0).
    Fresh(ProcessProvider),
    /// A built-in, in-process.
    BuiltIn(Arc<dyn Provider>),
}
impl CallProvider {
    pub(crate) fn get(&self) -> &dyn Provider;
}
/// Spawns (external) or borrows (built-in) the provider for one call.
pub(crate) async fn call_provider(
    providers: &Providers,
    entry: &Entry,
    call_timeout: Duration,
) -> Result<CallProvider, ProviderError>;
```

A caller writes:

```rust
let answer = tokio::time::timeout(t, async {
    let p = call_provider(providers, entry, t).await?;
    p.get().media(&config, &request).await
})
.await;
```

The elapsed case is mapped to `Err(Timeout)`. The timeout covers the spawn
and the `describe` too, so resolve's 30 s is the whole cost of one candidate.
`p` lives inside the future: it drops when the call returns, when the timeout
fires, or when the caller's future is dropped (a client that disconnects
during a resolve), and each drop kills the process group.

- External (`Origin::External { path, .. }`):
  - It runs `ProcessProvider::spawn(path, opts)` with
    `opts = SpawnOptions::new(providers.state_dir(file_name), format!("{file_name}:call"))`.
    `file_name` is `path`'s file name, so the work dir is the same
    `.state/<file>` as the main process (the plugin's downloaded tools live
    there). `opts.call_timeout = call_timeout`.
  - The spawned `describe` must report the registered `id` and `version`.
    Otherwise the result is `Err(Incompatible)`: the file changed under a
    running entry.
- Built-in: `CallProvider::BuiltIn(entry.provider.clone())`.
- Timeouts: media `cache::DOWNLOAD_TIMEOUT` (2 h; the const moves from
  `cache/download.rs` to `cache/mod.rs` as `pub(crate)`), resolve 30 s.
- Nothing serialises these calls per plugin. They are bounded elsewhere:
  - media calls by the cache's two download workers (`DOWNLOAD_WORKERS`,
    `cache/mod.rs:61`), at most one of them a prefetch;
  - resolve calls by the per-user limit.

  A per-plugin semaphore would leave a download worker waiting while the
  other plugin download runs, stalling RSS downloads queued behind it.
- Update and Remove neither wait for nor stop these calls. A call already
  running finishes on the old file (Linux keeps the inode). A call that
  starts after Remove finds no entry, which `media::fetch` reports as
  `Unavailable`. Shutdown drops the tasks, so the processes die with their
  groups.
- The SDK README gains: "media and resolve run in their own processes,
  possibly at the same time as the main process and each other, in the same
  work dir: use unique names for temporary files, and install shared files
  (such as a downloaded tool) atomically: write them under a unique temporary
  name, then rename into place; use a file that is already there as it is."
  The ytdlp plugin's pinned fetch already works this way (temp file, sha256
  check, rename).

`load_config` (sync.rs:235) becomes `pub(crate) async fn load_config(db:
&Db, entry: &Entry)`: it only ever used `state.db`. The sync passes
`&state.db`.

Health: a call outside the sync that fails with `Auth`, `Blocked` or
`Limited` writes the provider's health with
`ProviderRepo::set_health(id, e.kind(), detail, now, Some(settings_rev))`,
the rev from `load_config`, as `SyncBook::health_of` does (sync.rs:594). The
admin card then shows it as it shows sync failures. A small
`pub(crate) async fn record_health(db, id, rev, &ProviderError)` in sync.rs
does this, and `SyncBook::health_of` calls it too.

What each health value then stops:

- `auth`: everything, until an admin saves the provider's settings (or
  presses Sync now). `run_cycle` already skips a provider whose health is
  `auth` (sync.rs:105). `media::fetch` refuses at once (step 1). The prefetch
  and resolve skip the provider.
  - So expired cookies stop discovery, downloads, prefetch and resolves for
    that plugin until the admin pastes new ones. This is Andrea's decision
    (2026-12-03, "Fermare tutto"): the admin sees it on the card at once, and
    the settings save that brings new cookies clears it.
  - Episodes published meanwhile come back at the first full read after the
    restart (see "Sync").
- `blocked` and `limited`: only the prefetch, and only until the next sync
  cycle, whose successful `check()` writes `ok` (sync.rs:193). While the
  service keeps blocking the server, the prefetch therefore tries at most one
  episode per sync cycle (about every 25-30 min), and each failed episode is
  remembered for a day. Plays and resolves still try, and fail with the
  existing messages. This is accepted: no separate backoff state.

Logs: plugin error texts never reach the logs (the rule in
`providers/mod.rs:1-8` and `sync.rs:1-6`). A log line carries the provider
id, the cache entry id where there is one, and `ProviderError::kind()`. The
text goes only into the health message for the three kinds above, which only
admins see.

### Plugin media (providers/media.rs)

```rust
/// What the cache holds to reach the plugins without `AppState`.
#[derive(Clone)]
pub struct PluginMediaHandle {
    pub(crate) providers: Arc<Providers>,
    pub(crate) db: Arc<Db>,
}

/// Parsed from an own media URL.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginEpisode { pub provider: String, pub podcast: String, pub episode: String }

pub struct FetchedFile { pub mime: &'static str, pub bytes: u64 }
pub enum MediaFailure { Unavailable, TooLarge, NotAudio, Failed }

pub async fn fetch(
    handle: &PluginMediaHandle,
    target: &PluginEpisode,
    dest: &Path,
    max_bytes: u64,
    max_rate: Option<u64>,
    progress: &(dyn Fn(u64) + Sync),
) -> Result<FetchedFile, MediaFailure>;
```

`fetch` steps:

1. Checks, any of which gives `Unavailable`:
   - `providers.entry(provider)` is None;
   - the provider row is disabled;
   - the row's health is `"auth"`;
   - `!entry.describe.media`;
   - `load_config` reports missing required keys.
2. `call_provider(.., DOWNLOAD_TIMEOUT)`, then
   `p.get().media(&config, &MediaRequest { podcast, episode, dest, max_bytes: Some(max_bytes), max_rate })`.
3. The call future is driven in a `tokio::select!` loop with a 2 s
   interval. On each tick:
   - `tokio::fs::metadata(dest)`; an error (the file not there yet) is
     skipped;
   - otherwise `progress(len)`;
   - and if `len > max_bytes`, the loop drops the call (killing the process
     group) and returns `TooLarge`. A plugin that ignores `max_bytes`
     cannot fill the disk by more than about 2 s of transfer.
   - No task is spawned: the loop ends with the call.
4. The result:
   - `Ok(File { mime, size })`:
     - `mime::safe_mime(Some(&mime), "")` must return a type starting with
       `audio/` (the table in `cache/mime.rs:10-44` knows `audio/mp4`,
       `audio/webm`, `audio/opus` and the rest), else `NotAudio`;
     - `size > max_bytes` → `TooLarge`;
     - `dest` must exist with `metadata.len() == size`, else `Failed`;
     - `FetchedFile.mime` is the `safe_mime` value.
   - `Ok(Url { .. })` → `Failed`: a plugin-only episode needs a `File`
     answer, and rpodder does not download plugin URLs here (debug log
     `url_answer`).
   - `Err(Unsupported)` → `Unavailable`.
   - `Err(Auth | Blocked | Limited)` → `record_health`, then `Unavailable`.
   - `Err(BadRequest(t))` with `t` containing "too large" → `TooLarge`.
   - Any other error, including `Incompatible` and `Timeout` → `Failed`.
5. `dest` is removed on every failure.

`dest` is the cache's own temporary file. The plugin process runs as the
same OS user as rpodder, so it can write there; a built-in gets the path as
it is.

Startup order (`main.rs:218-226`): today the cache starts before
`Providers::start`, and its startup `sweep()` re-queues every `preparing`
row. A plugin download interrupted by a restart would then run with no
providers loaded and fail. So `main.rs` swaps the two:

1. `Providers::start` runs first.
2. `PluginMediaHandle { providers, db }` is built.
3. `EpisodeCache::from_config(&cfg, db, live, Some(handle))` starts the
   cache, whose sweep then finds the registry loaded.

`from_config` (`cache/mod.rs:190`) gains a fourth parameter,
`plugins: Option<PluginMediaHandle>`, passed through `start` and stored as a
plain `plugins: Option<PluginMediaHandle>` field of `EpisodeCache`. Its
three callers:

- `main.rs:222`: moved after `Providers::start` (main.rs:226), with
  `Some(PluginMediaHandle { providers: provider_registry.clone(), db: db.clone() })`.
- `tests/mod.rs:100` (`TestApp::with_builtins`, which `with_config` and
  `with_cache_config` go through): `Providers::new` (mod.rs:102) moves before
  it, and it passes `Some` of a handle built from those providers. Every
  `TestApp` then has the handle.
- `tests/episode_cache.rs:871`: `None`.

Without a handle, a plugin source fails as `download`.

### Cache (cache/mod.rs, cache/download.rs, cache/prefetch.rs, routes/cache.rs)

**Claim.** `claim_entry(requested_by: Option<Uuid>, episode_id, new_id,
new_key, reset_ready, max_preparing, now)`:

- The preparing count has two SQL forms, so PostgreSQL keeps using the
  partial index `cache_entries_requested_by`:
  - `Some(u)`: `WHERE requested_by = ? AND state = 'preparing'`;
  - `None`: `WHERE requested_by IS NULL AND state = 'preparing'`.
- The insert and the restart update bind the `Option`. A user's claim that
  restarts a failed row writes that user as the requester (the update sets
  `requested_by`, sqlite_cache.rs:200), so a failed prefetch row restarted
  by a play becomes a listener download.
- Existing callers pass `Some(user)`.
- `None` is the prefetch. A `preparing` row with a NULL requester is a
  prefetch download for rate and usage purposes. The only other way to get
  one: `cache_entries.requested_by` is `ON DELETE SET NULL` (migration 015),
  so deleting a user mid-download turns that user's preparing row into one.
  It then gets the rate limit and counts in usage, which is harmless and
  accepted.

**Failure time.** `entry_failed(id, key, error, now)` also sets
`last_used_at = now`, in both impls. Today it leaves `last_used_at` at the
claim time, so a download that fails after 90 minutes would look 90 minutes
old.

With this:

- `last_used_at` of a failed row is the time it failed;
- `delete_failed_entries` (evict.rs:59) removes it a day after the failure;
- the media route's "failed in the last hour" rule means what it says;
- eviction is unaffected: it orders only ready rows by `last_used_at`
  (`evictable_entries`, evict.rs:97), and no index changes.

`touch_entry` is only called on ready entries (prepare, `audio`, the media
route), so it never moves a failed row's time. Callers of `entry_failed`
(the download's `fail`, `enqueue`'s `busy`) pass `Utc::now()`.

**Claim helper.** `EpisodeCache::claim(self: &Arc<Self>, requested_by:
Option<Uuid>, episode_id: Uuid, primary: &str, max_preparing: i64) ->
Result<Claim>`, with
`pub enum Claim { Ready(CacheEntry), Preparing(CacheEntry), Failed(CacheEntry), LimitReached, QueueFull }`.

- It holds what `routes/cache.rs::prepare` does today from `existing`
  through `enqueue` (routes/cache.rs:~214-280):
  - reads the existing entry and sets `reset_ready` when a ready file is
    `Absent`;
  - builds the key with `new_key(url_extension(primary))`;
  - calls `claim_entry`;
  - when the entry was started, or is preparing and not active, queues it.
    A full queue marks it `failed: busy` (as `enqueue` does today) and
    returns `QueueFull`.
  - A `Ready` entry is touched.
- `Failed` comes back only in a race: another writer failed the row between
  the claim's read and its return (`claim_entry` returns the row as it is
  then, sqlite_cache.rs:~216-226). A failed row seen by the claim itself is
  always restarted.
- `prepare` keeps its responses: `Ready` → 200, `Preparing` → 202,
  `Failed` → 200 with the failed view (as today), `LimitReached` → 429,
  `QueueFull` → 503 "busy".
- The media route and the prefetch use the same helper.

**Usable.** `routes/cache.rs::usable` returns
`Result<Option<(Arc<EpisodeCache>, String)>, StatusCode>`, the cache and
the primary URL. It reads the primary URL once:
`EpisodeRepo::primary_urls(&[episode.id])`, falling back to
`normalize_url(episode_url)`, the lookup `prepare` does today, which `prepare`
then reuses instead of repeating. It returns Some when the cache is on,
`analysis::from_feed` holds, and either:

- the primary URL is an own media URL; or
- otherwise, `episode_is_analysable`, as today.

`lookup` ignores the URL. `from_feed` holds for provider episodes, because
`map_episodes` sets `guid` to the plugin's id when the plugin gives none
(sync.rs:470).

**Download.** In `download.rs`:

```rust
enum Source { Url(String), Plugin(PluginEpisode) }
async fn resolve(&self, entry: &CacheEntry) -> Option<Source>;
```

- `resolve` keeps today's lookups and `from_feed` check. When the primary
  URL parses with `parse_own_media` it returns `Source::Plugin`, otherwise
  `Source::Url(primary)`. None as today.
- `run_download` step 3:
  - `Url`: unchanged, inside `DOWNLOAD_TIMEOUT`.
  - `Plugin`:
    - `providers::media::fetch(handle, &target, &tmp, max_episode_bytes, rate, &|n| report(n, None))`.
      It is not wrapped again: the call's own `DOWNLOAD_TIMEOUT` covers it,
      and the spawn and describe before the call are bounded by the 10 s
      describe timeout.
    - `rate` is `settings.analysis().max_rate_bytes` when
      `entry.requested_by.is_none()` (a prefetch), else None. A listener
      who asks for an episode its prefetch is already downloading waits on
      that throttled call: the rate goes to the plugin when the call starts,
      and a restart would throw the partial file away. Accepted, since a
      prefetch runs only while no other download is queued, one at a time.
    - `TooLarge` → `too_large`; every other failure → `download`.
  - The temporary file is the same `self.tmp.join("dl-<uuid>")` for both
    sources.
- Steps 4-6 are unchanged. The stored mime is `FetchedFile.mime`.
- After `entry_ready` succeeds for a prefetch (`requested_by` None), it calls
  `AnalysisRepo::add_usage(today, bytes)`. A failed download adds nothing.
  A finished prefetch can overshoot the cap by at most one
  `max_episode_bytes`, which is accepted.
- Step 7 for `Plugin` skips `send_match`. It calls
  `entry_matched(id, key, CacheMatch::Unmatched, None, None)` at once.
  `compute_match` (`cache/matcher.rs:147-175`) would decode the whole file
  before finding no analysed copy, and plugin episodes are never analysed.
- `run_download` returns whether the job was a plugin download that ended
  ready. When it was, `download::worker` calls
  `cache.prefetch_wake.notify_one()`.

**Serving.** The serving part of `routes/cache.rs::audio` (from `local_path`
to the headers, lines ~382-420) becomes
`pub(crate) async fn serve_ready(state, cache, entry, req) -> Response`,
used by `audio` and the media route. When the storage key has no extension
(own media URLs have none), `Content-Disposition` takes the extension from
`entry.mime` through a new `mime::ext_for(mime)`: the first `BY_EXTENSION`
entry with that type, else `bin`.

**Prefetch (cache/prefetch.rs).** One task, spawned in `EpisodeCache::start`
beside `evict::run_loop`. It wakes:

- on `prefetch_wake`, a `Notify` on `EpisodeCache`, which fires after a
  plugin download that ended ready, and after a provider sync that stored
  episodes of a followed media podcast;
- every 30 min.

After a failed prefetch nothing wakes it early, so the next try is at most
one per tick or sync, about every 25-30 min. On each wake it runs
`prefetch_one()`:

1. It stops when any of these holds. `limits = settings.cache()` and
   `a = settings.analysis()` (settings.rs:272-276) are read once.
   - `limits.prefetch_episodes == 0`;
   - `self.plugins` is None;
   - `active` (`cache/mod.rs:141`, download jobs queued or running) is not
     empty. A prefetch thus never queues ahead of a listener and takes at
     most one worker. The download queue is an `mpsc::Sender`, which cannot
     report its length, so `active` is the test.
   - `a.daily_cap_bytes` is `Some(cap)` and
     `AnalysisRepo::usage_for(today) >= cap`, as `worker.rs:337` checks it;
   - there is no room: `self.usage().await?.bytes` (`cache/mod.rs:564`) +
     `a.max_episode_bytes` > `limits.max_bytes`;
   - `self.store.free_bytes()` (store.rs:164) is `Some(free)` (disk only),
     `limits.low_space_bytes > 0`, and
     `free < limits.low_space_bytes + a.max_episode_bytes`.
   - A database error in any of these reads ends the pass with a warning.
2. Candidates:
   - Providers: registered entries whose describe has `media`, whose row
     is enabled, and whose health is none of `auth`, `blocked` and
     `limited` (see "Health": `blocked` and `limited` last until the next
     sync cycle).
   - Their `provider_podcasts` rows with `subscribers > 0`, merged across
     providers and ordered by subscribers descending, then podcast id.
     `subscribers` is `podcasts.subscribers` (types.rs:1230), the count
     rpodder keeps for every podcast, gpodder device subscriptions included,
     as `is_due` uses it (sync.rs:493).
   - For each such podcast, its newest `n` episodes
     (`EpisodeRepo::list_for_podcast(podcast_id, n, 0)`, the podcast page's
     order), then one `primary_urls` call over all of them.
   - The candidates are visited by rank: every podcast's newest episode
     first, then every podcast's second newest, and so on.
3. It walks the candidates in that order. For each one whose primary URL is
   an own media URL it calls `EpisodeCacheRepo::entry_for_episode`
   (repo.rs:800), and stops at the first with no cache entry at all:
   `cache.claim(None, episode_id, primary, 1)`, then it returns whatever the
   outcome. `QueueFull` can only happen in a race (the pass starts only
   with `active` empty); the row then stays `failed: busy`, which delays that
   episode by a day.

Cost per wake: P episode lists, one `primary_urls` call, and up to P×n
single-row `entry_for_episode` lookups when everything is already cached,
where P is the number of followed media podcasts (tens on a Pi). With P = 50
and n = 3 that is about 200 indexed queries. A wake happens at most once per
finished plugin download, once per provider sync and once every 30 min. If a
large instance ever shows this in profiles, one SQL query for the whole
candidate search replaces it.

- **Failure memory.** A failed prefetch leaves a `failed` row, so that
  episode is skipped until `delete_failed_entries` removes the row, a day
  after the failure. A video that cannot be fetched is tried about once a
  day. A user's play of it always restarts at once. After an admin fixes
  expired cookies, episodes that failed meanwhile come back within a day. A
  listener download that failed is skipped the same way, because the
  prefetch only claims episodes with no entry at all.
- **Stuck rows and starvation.** A `preparing` row with a NULL requester
  is a queued or running download. It ends within `DOWNLOAD_TIMEOUT` (2 h),
  or at the next start's sweep, so it holds the `max_preparing = 1` slot no
  longer than that. On an instance that is never idle the prefetch never
  runs; plays still work, so this is accepted.
- **Eviction.** The room check means a prefetch never pushes the cache over
  `max_gb`. Its entries are ordinary LRU entries (`last_used_at` = the claim
  time). If a listener download pushes the total over and an eviction takes
  a prefetched entry, it is fetched again only once there is room for a
  full-size episode again, so there is no loop. A prefetched episode nobody
  plays is deleted after `retention_days` like any entry, and fetched again
  on a later pass while it is still among the newest N: one download per
  such episode per retention period, bounded and accepted.
- **Cache off.** No task runs when the cache is off.

### Setting cache.prefetch_episodes

In `settings.rs`:

- A new setting:
  `static PREFETCH_EPISODES: Setting { key: "cache.prefetch_episodes", min: 0, max: 50, get: |c| c.cache_prefetch_episodes.into(), set: |c, v| c.cache_prefetch_episodes = v as u32 }`,
  added to `SETTINGS`, which becomes `[&Setting; 10]`.
- `CacheLimits` gains `prefetch_episodes: u32`, filled by
  `From<&AppConfig>` and by the override path like the other three.
- The `settings.rs` tests that build `CacheLimits { .. }` literals (around
  :436) add `prefetch_episodes: 3`.
- The group `cache` already exists, so `GROUPS`, the PUT body and `view()`
  need no new group: `view()` lists every `SETTINGS` entry of the group.

`config.rs`: `AppConfig.cache_prefetch_episodes: u32`, env
`RPODDER_CACHE_PREFETCH_EPISODES`, default 3.

`ServerSettings.svelte`: `LIMITS.cache` gains
`{ name: 'prefetch_episodes', label: 'Plugin episodes downloaded ahead', hint: 'Newest episodes of followed plugin podcasts without a public audio link, kept in the cache. 0: only when played.' }`.

### Media route

`GET /feeds/{provider}/{podcast}/media/{episode}`, registered in
`api_router` (main.rs:470) next to the feed route (main.rs:710), in the same
public group. axum also routes HEAD here. The handler is
`providers::feed::media`, which takes `method: Method`. axum percent-decodes
the path segments. It authenticates like the feed route through `feed_user`
(feed.rs:127): `?token=`, else the session, else Basic; an unknown token
means no user.

1. No feed base → 404.
2. No user → 401 with the feed route's Basic challenge.
3. `user_can_access(provider)` is false → 403.
4. The podcast at `base.feed_url(provider, podcast)` must be mapped to
   `provider` (the feed route's check), else 404.
5. `primary = base.media_url(provider, podcast, episode)`. The episode is
   `EpisodeRepo::find_by_url(podcast.id, &primary)`, else 404. An episode
   with an own media URL has only that URL, so `primary` is also what
   `primary_urls` would return.
6. Cache off → 503 with no `Retry-After`.
7. The existing entry decides the answer for every user who got this far:
   - `ready`, and its file is not `Absent`:
     - disk → `serve_ready` (Range works, and HEAD gets headers only);
     - S3 → 302 to `presign_get` (6 h), for HEAD too (presigning is local
       and costs nothing);
     - in both cases the entry is touched, as in `audio`.
   - `failed`, with `last_used_at` (its failure time) under 1 h ago → 503 +
     `Retry-After: 3600`, without a new claim. Otherwise an app retrying a
     video that fails would start a new download on every request.
8. Everything else (no entry, `preparing`, `failed` an hour ago or more)
   needs a subscription: `SubscriptionRepo::is_subscribed(user, podcast.id)`
   is false → 404.
   - This matches the web cache path, where `episode_access`
     (segments.rs:515-543) requires a subscription for private feeds; own
     feed URLs are private.
   - So an unsubscribed user can fetch only what step 7 answers: a cached
     file, or the one-hour refusal of a recent failure. An app that keeps an
     unsubscribed feed still plays what is cached. A `preparing` entry is
     503 for a subscriber and 404 for anyone else, which is intended.
9. HEAD → 503 + `Retry-After: 30`. A HEAD never starts a download.
10. Otherwise `cache.claim(Some(user), episode.id, &primary,
    MAX_PREPARING_PER_USER)`:
    - `Ready` → as in step 7;
    - `Preparing` or `Failed` → 503 + `Retry-After: 30`;
    - `LimitReached` or `QueueFull` → 503 + `Retry-After: 120`.

An AntennaPod auto-download of a new feed hits the per-user limit of two
after two episodes. The rest get 503 and come through on the app's retries.
This is accepted.

Every response carries `Cache-Control: private`, and the 503s carry
`no-store`. The 401 and 403 carry no `Retry-After`. The request span logs the
method and path only, as for the feed route, so tokens never reach the logs.

### Feed with tokened enclosures (providers/feed.rs)

`serve` (feed.rs:46) already has the token. After `feed_items` returns the
`(Episode, String)` pairs, and when the request carried `?token=`, `serve`
maps each URL: when `parse_own_media(&url)` is Some, the URL (already in
canonical form) becomes `format!("{url}?token={token}")`. `render` and
`render_item` are unchanged.

- `etag(podcast)` becomes `etag(podcast, tokened: bool)`. It appends `-t`
  (`W/"<micros>-<count>-t"`) when the request carried a token. That is
  decided before `feed_items`, so a 304 still costs no episode query.
  - ETags are per URL, and the token is in the URL, so a conditional
    request after a token rotation goes to a new URL and gets a full 200.
  - The feed already answers `Cache-Control: private, max-age=300`
    (feed.rs:108), and a shared cache would key on the full URL, token
    included, so two users' bodies never share a cache entry.
  - After a token rotation an app gets 401 on the feed and on the old
    enclosure URLs. The user adds the new feed link, as with own feed URLs
    today. Episode identity on the server survives, because uploads are
    canonicalised.
- The module comment (feed.rs:6) changes to: "Without `?token=` the body is
  the same for every user and holds no token; with it, enclosures of
  episodes rpodder fetches through the plugin carry that token."
- The enclosure `type` is the episode's mimetype. `map_episodes` keeps the
  plugin's mimetype when it starts with `audio/`, else None, and
  `render_item` then falls back to `audio/mpeg`, as for any episode.
- The enclosure `length` is the plugin's `filesize`, or 0.

### Episode URLs in sync outputs (routes/episodes.rs, routes/subscriptions.rs, routes/helpers.rs)

- Upload (episodes.rs:~183): the loop computes `episode_url` before
  `upload_episode` and stores it as `episode_ref_url` (:259). It becomes
  `own_feeds::feed_base().and_then(|b| b.canonical_media(&raw)).unwrap_or_else(|| normalize_url(&raw))`.
  So the lookup and the stored `episode_ref_url` both use the canonical
  form, without the token. `upload_episode` itself is unchanged.
- `FeedLinks::for_urls` (helpers.rs:316) also fetches the token when any URL
  in `urls` is an own media URL.
- `FeedLinks::link` (helpers.rs:346) turns an own feed URL into canonical +
  `?token=` (as today), and an own media URL into `canonical_media` +
  `?token=`. Any other URL comes back unchanged.
- `download_episode_actions` (episodes.rs:328): its `for_urls` call (:411)
  gets the episode URLs as well as the podcast URLs, and each action's
  `episode` goes through `link`.
- `/api/2/updates/{username}/{device}` (`combined_updates`,
  subscriptions.rs:~705-735): its `for_urls` call gets each update's episode
  `url` as well as its `podcast_url`, and both go through `link`.

A client gets back the URL it holds.

Other outputs are unchanged and show the plain own media URL without a
token: the web UI's `episodes.json`, the podcast page, History, Up next and
subscription exports. They identify episodes by id or by that canonical URL,
and anything a client later posts back goes through the upload's
canonicalisation. The web player always asks the cache for these episodes. If it ever
plays the plain URL directly (cache off), the media route answers 503 and the
player shows its existing playback error.

When a plugin later gives a public URL for an episode it used to list with
`media: None`, or the reverse, `store_episodes` (`feed_updater.rs:489`)
finds episodes by URL (`get_or_create_for_url`). It creates a new episode
row for the new URL, as it does for an RSS feed whose enclosure URL changes.
The old row and its cache entry stay.

### Base-URL rebase (providers/rebase.rs, ProviderRepo::rebase_feed_urls)

```rust
// rpodder-core/src/types.rs
pub struct MediaMove { pub podcast_id: Uuid, pub old_prefix: String, pub new_prefix: String }
pub struct RebaseCounts {
    // existing: podcasts, subscriptions, subscription_changes, episode_actions
    pub episode_urls: i64,   // episode_urls.url rows moved
    pub episode_refs: i64,   // episode_actions.episode_ref_url rows moved
}
// repo.rs
fn rebase_feed_urls(&self, pairs: &[(String, String)], media: &[MediaMove], apply: bool)
    -> impl Future<Output = Result<RebaseCounts>> + Send;
```

`rebase.rs::run` builds `media` from the same rows as `pairs`.

- `old` is `FeedBase::new(&old_base)`, and `new` is the configured base.
- Each row gives `MediaMove { podcast_id, old_prefix: old.media_prefix(provider, external_id), new_prefix: new.media_prefix(provider, external_id) }`.

Both lists go into the one existing transaction, so a dry run still rolls
everything back.

PostgreSQL: two statements after `REBASE_UPDATES`, with `$1 uuid[]`,
`$2 text[]`, `$3 text[]` from `media`:

```sql
UPDATE episode_urls t SET url = m.new_prefix || substr(t.url, length(m.old_prefix) + 1)
FROM episodes e, unnest($1::uuid[], $2::text[], $3::text[]) AS m(podcast_id, old_prefix, new_prefix)
WHERE e.id = t.episode_id AND e.podcast_id = m.podcast_id
  AND substr(t.url, 1, length(m.old_prefix)) = m.old_prefix;

UPDATE episode_actions t SET episode_ref_url = m.new_prefix || substr(t.episode_ref_url, length(m.old_prefix) + 1)
FROM episodes e, unnest($1::uuid[], $2::text[], $3::text[]) AS m(podcast_id, old_prefix, new_prefix)
WHERE e.id = t.episode_id AND e.podcast_id = m.podcast_id
  AND substr(t.episode_ref_url, 1, length(m.old_prefix)) = m.old_prefix;
```

SQLite: per move, the same two updates with
`WHERE episode_id IN (SELECT id FROM episodes WHERE podcast_id = ?1) AND substr(url, 1, length(?2)) = ?2`.

- No LIKE is used, so `_` and `%` in a base are literal.
- The join through `episodes.podcast_id` limits the scan to the moved
  podcasts.
- The URLs are ASCII, so `length` and `substr` agree in both dialects.
  Both prefixes come from `FeedBase`, which builds them with the url crate:
  a non-ASCII host becomes punycode and a non-ASCII path is percent-encoded,
  whatever base the admin configured.
- `episode_actions.episode_id` is NOT NULL (sqlite 001_initial:182, the same
  in PostgreSQL), so the join through `episodes` reaches every action row.
- SQLite runs two statements per move, up to 2000 moves per provider, in the
  one transaction. That is fine for a CLI command run once.
- `rebase.rs` already refuses when a podcast holds a new feed URL, so the
  UNIQUE on `episode_urls.url` cannot be hit by the new prefixes.

`print` adds `{} episode URLs, {} episode action URLs` to the counts line.
The "already at" rule (`counts.podcasts == 0` on a dry run) is unchanged.

### Sync (providers/sync.rs)

- `map_episodes(episodes, own_media: Option<OwnMedia<'_>>)`, with
  `pub(crate) struct OwnMedia<'a> { pub base: &'a FeedBase, pub provider: &'a str, pub podcast: &'a str }`.
  - When `own_media` is Some, an episode with no usable `media` and a valid
    id gets `media_url = base.media_url(provider, podcast, &e.id)` instead
    of being dropped.
  - Its mimetype is kept only when it starts with `audio/`.
  - Without `own_media`, the episode is dropped and counted as today.
- `store_podcast_episodes` gains `media: bool` and builds `OwnMedia` from
  its feed base, the provider id and `row.external_id`.
  - `media` is `entry.describe.media && state.cache.is_some()`, computed
    once per run in `sync_episodes`.
  - The first read after a resolve (below) passes the same value.
- `sync_episodes` (sync.rs:342) also reads resolved rows that `podcasts()`
  did not list. In its row loop, the line
  `let Some(podcast) = podcasts.remove(&row.external_id) else { continue };`
  (sync.rs:369) becomes:
  - the listed `Podcast` from the map, as today;
  - else, when `row.resolved && row.subscribers > 0`, the `Podcast` from
    `PodcastRepo::find_by_id(row.podcast_id)`; a missing podcast is skipped
    with a warning;
  - else `continue`, as today.
  - `is_due`, `since` and `full_read` are unchanged. A row never synced is
    due (`is_due` with `last_synced_at` None).
  - A resolved row nobody follows is not read. It is read at the first cycle
    after someone subscribes.
  - The resolved podcast's title and image stay as `resolve` gave them: no
    `store_podcast` call here, since refreshing them is a follow-up.
  - `sync_episodes` runs only when `podcasts()` succeeded (sync.rs:196-210
    returns earlier). A plugin made only for resolved podcasts, like ytdlp,
    returns `[]` there, which fails only when the plugin itself is broken.
- After the run, when `media` is true and any synced podcast has
  subscribers, `cache.prefetch_wake.notify_one()`.
- Episodes dropped while the cache was off, or before the plugin declared
  `media`, come back at the next full read: the first read of each UTC day,
  or "Sync now" (`all_due`). Incremental reads (`since`) do not list them
  again.

### Resolve (providers/resolve.rs, routes/providers.rs)

`POST /api/2/me/providers/resolve` sits in the `/api/2/me` group behind
`require_auth_layer` (main.rs:591-596). The body is
`Json<ResolveBody { url: String }>`; axum's `Json` requires
`Content-Type: application/json` (otherwise 415). Every error body is
`{"error": "<code>", "message": "<English sentence>"}`, the shape the web
client's `errorFrom` (api.ts:~517) reads.

1. `url` is over 2048 chars (`URL_MAX`), does not parse with `url::Url`, is
   not http(s), or has no host → 404 `no_provider`.
2. The URL is normalised: userinfo and fragment stripped, and a trailing dot
   removed from the host (the url crate already lowercases it). The plugin
   gets this normalised string.
3. No feed base → 502 `provider_unavailable`.
4. Candidates are `accessible_providers(user)` whose registered entry is
   enabled and whose `describe.sources` contains the host exactly, in id
   order.
   - None → 404 `no_provider`.
   - A candidate whose health is `auth` is skipped and remembered as
     "unavailable". So when the only plugin for a host waits for new
     credentials, the user gets 502, not the RSS fallback.
   - When every candidate declares `media` and the cache is off → 503
     `cache_off` ("Episodes from this plugin need the episode cache, which
     is off."). Otherwise its episodes would all be dropped. Candidates
     without `media` are unaffected.
5. Per-user limit: every call that reaches this step takes a token, 20 per
   rolling hour. Over the limit → 429 `rate_limited`.
   - `analysis/limiter.rs` becomes a generic
     `pub struct RollingLimit { max: usize, window: Duration, taken: LazyLock<Mutex<HashMap<Uuid, VecDeque<Instant>>>> }`
     with `pub const fn new(max, window)` and `pub fn try_take(&self, user, now) -> bool`
     (today's algorithm).
   - The analysis keeps `pub static PROMOTIONS: RollingLimit = RollingLimit::new(10, 1 h)`,
     and its call sites call `PROMOTIONS.try_take`.
   - resolve.rs has `static RESOLVES: RollingLimit = RollingLimit::new(20, 1 h)`.
   - Both live in memory and reset on restart, which is accepted. The map
     keeps one entry per user who ever took a token, as today's limiter
     does, so it is bounded by the number of users.
6. For each candidate in order, skipping one that declares `media` while the
   cache is off:
   - `load_config`; missing required keys → remember "unavailable", next.
   - One 30 s `timeout` around `call_provider(.., 30 s)` and
     `p.get().resolve(&config, &url)`, as in "Plugin calls outside the main
     process":
     - `Ok(p)` with `valid_plugin_id(&p.id)` → the winner, stop.
     - `Ok` with an invalid id → remember "unavailable", next.
     - `Unsupported` → next, nothing remembered.
     - `BadRequest` → remember "not resolvable", next.
     - `Auth`, `Blocked` or `Limited` → `record_health`, remember
       "unavailable", next.
     - Anything else → remember "unavailable", next.
7. The winner is stored by
   `pub(crate) async fn store_resolved(state, entry, podcast: ProviderPodcast, cap: usize) -> Result<StoredResolved, ResolveError>`,
   which the handler calls with `cap = MAX_PODCASTS_PER_PROVIDER` (2000).
   - Types:
     - `pub(crate) struct StoredResolved { pub row: ProviderPodcastRow, pub feed_url: String, pub title: String }`:
       the row as stored (with its `last_synced_at`), the canonical own feed
       URL, and the title stored.
     - `pub(crate) enum ResolveError { Full, Db(AppError) }`: 409
       `provider_full`, and 500 with the generic message.
   - Rows: `provider_podcasts(provider)`, counted in Rust.
   - When the external id is already mapped → re-store it (idempotent: the
     same row and feed URL).
   - When the count is below `cap` → store it.
   - At the cap → `ResolveError::Full`, with a warning log carrying the
     provider id and "resolve refused: the provider holds the maximum number
     of podcasts". Nothing is unmapped; the admin view to remove resolved
     podcasts is a follow-up. One user's rate limit needs about 100 hours of
     pasting to get there.
   - Resolved rows and listed rows share the cap, and `store_podcasts`'
     truncation of `listed` is unchanged.
   - Storing is `store_podcast` (sync.rs:310, made `pub(crate)`), then
     `map_podcast(.., resolved: true)`, then `provider_podcasts` again to
     return the stored row.
   - Two resolves of different channels at the same moment near the cap can
     both pass the count, so the provider can end one row over 2000. That is
     harmless and accepted, with no lock.
8. The first episode read:
   - When `row.last_synced_at` is Some (a channel already read, resolved
     again), no task starts and `episodes_ready` is true.
   - Otherwise the handler spawns
     `resolve::first_read(state.clone(), entry.clone(), row.external_id.clone())`
     with `tokio::spawn`. The task owns its clones, so it keeps running when
     the client disconnects. It returns `bool`, true when it stored the
     episodes. Its steps:
     1. It waits for the provider's `sync_lock` (`lock_owned()`) for up to
        10 min; on timeout it returns false.
     2. It reads its row again, and returns true when `last_synced_at` is
        now set (a sync read it meanwhile).
     3. `load_config`, then `episodes(config, external_id, None)` on the main
        process. It holds the sync lock, so no sync runs at the same time.
     4. `store_podcast_episodes(.., media)` and `set_podcast_synced`; then it
        wakes the prefetch and returns true.
     5. A failure is logged with the provider id and error kind, `Auth`,
        `Blocked` or `Limited` go through `record_health`, and it returns
        false. The row stays unsynced and is due, so the first sync cycle
        after the user subscribes reads it (see "Sync").
   - Several resolves spawn several tasks, each parked on the lock. That
     costs a few hundred bytes each and is bounded by the rate limit.
9. The handler awaits the task with
   `tokio::time::timeout(FIRST_READ_WAIT, &mut handle)`, where
   `const FIRST_READ_WAIT: Duration` is 20 s (1 s under `cfg(test)`, so the
   timeout test stays quick), then answers 200
   `{"feed_url": "<canonical>", "title": "<title>", "provider": "<entry.describe.name>", "episodes_ready": <bool>}`.
   `episodes_ready` is true when step 8 found the row already read, or when
   the task finished within 20 s and returned true. On a timeout the handle
   is dropped and the task keeps running. While a long sync of the same
   provider holds the lock, `episodes_ready` is false, which is accepted.
10. When every candidate failed: any "not resolvable" → 422
    `not_resolvable`; otherwise 502 `provider_unavailable`.

One candidate takes at most about 50 s (30 s resolve + 20 s wait), which
stays under the usual 60 s reverse-proxy timeout. The user's subscription is
not made here: the web client subscribes to `feed_url` with the existing
call, so devices and gpodder sync see an ordinary subscription to the own
feed URL.

Visibility: a resolved channel becomes a provider podcast that every user
with access to the plugin sees in the plugin's list (`my_providers`), as
Andrea decided (quoted in "Why"). That list grows by at most 2000 rows per
provider.

### Web UI

Before any UI code, per the project rules:

- a mock of the two changes, made from this section in the Design canvas in
  the DESIGN.md world, is shown to Andrea;
- the impeccable context and craft floor before the edits, and polish on the
  rendered page after.

The changes reuse existing classes and patterns only.

- `ProviderConfigForm.svelte` (the secret branch, l.78-85): a Secret with
  `field.multiline` renders
  `<textarea {id} rows="6" autocomplete="off" spellcheck="false" class="field data text-sm">`.
  - It keeps the same `value`, `oninput`, `disabled`, aria attributes,
    `describedBy`, and placeholder rule ("Saved, leave empty to keep" when
    `secretsSet` has the key) as the password input, and the same
    null/""/value PUT rules.
  - The label and help text are the field's own `label` and `help`, as for
    every field.
  - The `ConfigField` type in `providers.ts` and `api.ts` gains
    `multiline?: boolean`.
- `providers.ts`: `export function resolveOutcome(status: number, code?: string, body?: ResolveBody): ResolveOutcome`,
  a pure function, tested in `providers.test.ts` (already in
  `web/package.json`'s `test` script).
  - `ResolveOutcome` is one of:
    - `{ kind: 'added', feedUrl, title, provider, episodesReady }`;
    - `{ kind: 'not_mine' }`;
    - `{ kind: 'error', message }`.
  - 200 → `added`.
  - 404 with code `no_provider`, and 422 → `not_mine`.
  - 409 → "This plugin already holds as many podcasts as it can."
  - 429 → "Too many attempts, try again in a while."
  - 502 → "The plugin for this address is not available right now."
  - 503 with code `cache_off` → "Episodes from this plugin need the episode
    cache, which is off."
  - 504 or 0 (network) → "The server did not answer in time. The channel
    may have been added: try again."
  - Anything else → "Couldn't add the address, try again." This includes a
    404 without the `no_provider` code, such as a proxy's. The web UI is
    embedded in the same binary as the route, so that only happens when
    something in front of rpodder answers instead.
- `api.ts`:
  `export async function resolveProviderUrl(url: string): Promise<ResolveOutcome>`.
  - It calls `strictJson('/api/2/me/providers/resolve', { method: 'POST', body })`.
  - On `ApiError` with status 401 or 403 it rethrows, so `AddFeed`'s
    existing `isAuthError` → `sessionExpired` path handles it.
  - Every other `ApiError` → `resolveOutcome(e.status, e.code)`; success →
    `resolveOutcome(200, undefined, body)`.
- `AddFeed.svelte` (l.15-39): inside the existing `try`, after
  `feedUrlFromText`:
  - `const outcome = await resolveProviderUrl(url)`;
  - `added` → `subscribe(username, outcome.feedUrl)`,
    `notify('Added from ' + outcome.provider)`, then
    `goto('/discover/podcast?url=' + encodeURIComponent(outcome.feedUrl))`;
  - `not_mine` → today's code path, unchanged (`subscribe(username, url)`,
    …). A 422 also falls through, so an RSS URL on a host a plugin claims
    (`www.youtube.com/feeds/videos.xml?channel_id=…`) still adds as RSS.
  - `error` → `error = outcome.message`, shown in the existing
    `text-sm text-danger` line. Nothing is subscribed.
  - The button already shows "Adding…" while `busy`, and the existing
    `finally` (l.37-38) clears `busy` after every outcome, errors included.
- Vite: `/api` and `/feeds` are already proxied (`web/vite.config.ts`), so
  nothing changes there.

## UX flow

Admin:

1. Installs the ytdlp plugin with the existing installer.
2. Pastes cookies.txt into the multi-line field and saves.
3. Sets access.

Settings → Server shows "Plugin episodes downloaded ahead" (default 3).

User, web:

1. Pastes `https://www.youtube.com/@channel` into Add feed. The button shows
   "Adding…".
2. Sees "Added from YouTube" and lands on the podcast page with the
   channel's episodes, or with its empty state if the first read took longer
   than 20 s; the episodes then appear on a later visit.
3. Plays an episode:
   - The player asks the cache (POST /api/2/me/cache).
   - The entry is preparing while the plugin downloads, then ready, and the
     episode plays.
   - Within a few downloads, the newest 3 episodes of each followed channel
     are already in the cache, so they start at once.

User, AntennaPod:

1. Adds the per-user feed link of a podcast they subscribe to
   (`…/feeds/ytdlp/UC….xml?token=…`). The enclosures carry the token.
2. Downloading a cached episode works.
3. Downloading an episode that is not cached yet gets 503 + Retry-After, and
   the server starts fetching it; AntennaPod's retry, or the user's, then
   succeeds.
4. Episode actions round-trip with the tokened URL, through both
   `episodes/{user}.json` and `/updates`.

## Auth & ownership

- Resolve: `require_auth_layer`, and only providers the user can access
  (`accessible_providers`, which requires an enabled plugin, an active user
  and an access rule). There is no `{username}` segment.
  - It is a JSON POST, and the session cookie is `SameSite=Lax`
    (routes/auth.rs:60, oauth.rs:376), so a cross-site form cannot call it:
    a form POST carries no Lax cookie and cannot set the JSON content type.
- Media route: public group, with its own authentication (token, session or
  Basic) like `/feeds/{provider}/{feed}`.
  - `user_can_access` is checked on every request; the podcast must be
    mapped to that provider, and the episode must belong to that podcast.
  - Starting a download also requires a subscription to the podcast, as on
    the web cache path; serving a cached file does not.
  - A guessed URL under a provider the user cannot access is 403 whether it
    exists or not. An unknown episode under an accessible provider is 404.
  - A cross-site top-level GET carries a Lax cookie, so another site could
    make a logged-in user's browser start one download of an episode of a
    podcast that user subscribes to. The cost is bounded by the per-user
    limit of two preparing downloads, and nothing leaks. This is accepted.
- The cache API (`/api/2/me/cache*`) keeps `episode_access`.
- Admin config with multiline secrets uses the existing admin routes.
  Redaction is unchanged because the kind stays `Secret`
  (routes/providers.rs:372, 507).

## gpodder compatibility

No path, status or field changes on `/api/2/*`, `/subscriptions/*`,
`/search.json`, `/toplist` or `/suggestions`. Changes visible to clients:

- provider feeds read with a token carry tokened enclosure URLs for
  plugin-only episodes;
- uploads of those URLs, with or without a token, map to the episode;
- episode-action downloads and `/updates` return the tokened form, as
  subscription outputs already do for own feed URLs.

Clients that never use provider feeds see nothing new.

## Privacy

- Own media URLs hold no secret. The token appears only in the per-user feed
  body and in API outputs to that user; it never reaches the logs
  (path-only spans) or stored rows (uploads are canonicalised).
- Provider podcasts stay out of the public directory, toplist, search and
  suggestions exactly as today (own feed URLs are private).
- Resolved channels are visible to users with access to the plugin (see
  "Resolve", Visibility).
- The plugin fetches every channel a user pastes with the admin's
  credentials (the cookies). Content those credentials unlock, such as
  members-only or age-restricted videos, becomes shared with every user who
  has access to the plugin. Problems with the account (bot checks, a ban)
  hit the admin's account. This follows from shared, admin-configured
  plugins. The admin guide states it next to the access setting, so the
  admin grants access knowingly.
- Plugin error texts, which may hold channel or googlevideo URLs, never
  reach the logs, API responses or `cache_entries.error`. That column keeps
  its short codes. Auth, Blocked and Limited texts go to the provider's
  health message, which only admins see, as sync errors do today.
- The plugin must not print cookies. This is documented in the plugin
  README, as the existing rule for plugin stderr.

## Build variants & footprint

- `--no-default-features`: nothing here touches `web_ui.rs`; the new routes
  are API routes. The prefetch and plugin-media code lives in `cache/` and
  `providers/`, which build with or without the `audio-analysis` feature, as
  today.
- Pi with SQLite:
  - no extra idle process: media and resolve processes live only during
    their call;
  - at most two plugin downloads at once (the download workers). A prefetch
    starts only when nothing else is downloading, so it takes at most one
    worker.
  - One prefetch task. Its wakes are bounded (see "Prefetch"), each costing
    P episode lists, one `primary_urls` call and at most P×n indexed
    single-row lookups.
  - One parked task per resolve whose first read waits for the sync lock,
    bounded by the 20-per-hour limit.
  - Disk is bounded by the existing cache limits plus the room check, and a
    plugin download is cut at `max_episode_bytes`.
- PostgreSQL at scale: resolved rows count toward the 2000-per-provider cap.
  The resolved-rows loop reads only rows with subscribers. The rebase joins
  through `episodes.podcast_id`. The preparing count keeps its partial
  index.

## Failure modes

| What breaks | What the user sees | API |
|---|---|---|
| Cache off | Plugin-only episodes are not added at sync (counted as today); existing ones cannot play; resolve for a media plugin refused | cache POST `{"state":"off"}`; media route 503; resolve 503 `cache_off` |
| Plugin `media()` fails, crashes or times out (2 h) | The player shows the existing cache error | entry `failed: download` |
| Plugin writes past `max_episode_bytes` | The existing "too large" error; the process is killed | `failed: too_large` |
| Cookies refused (expired) | The plugin stops as a whole until the admin saves new cookies: no syncs, downloads, prefetch or resolves; users see the cache error, or "not available right now" on Add feed; the admin card shows health `auth` | entry `failed: download`; health `auth`; resolve 502 |
| Bot check or rate limit | Cache error for that play; the admin card shows `blocked`/`limited` until the next sync cycle; prefetch pauses until then, so it tries at most once per cycle | entry `failed: download`; health set |
| Plugin returns non-audio or a URL | Download error | `failed: download` |
| Restart during a plugin download | The download is queued again at startup and runs | — |
| Prefetch of a video fails | That episode is retried about once a day | failed row kept a day after the failure |
| Downloads running or queued | Prefetch waits for an idle moment; on an instance that is never idle it never runs, and plays still work | — |
| Download queue filled by listeners in the instant a prefetch claims | That episode's prefetch is delayed a day | `failed: busy` |
| Daily cap reached | Prefetch pauses until UTC midnight; play still works | — |
| Cache full (no room for one more episode) | Prefetch pauses; play still works (eviction as today) | — |
| Resolve: no plugin for the host, or the plugin says "not mine" | Normal RSS add | 404 / 422 → client falls back |
| Resolve: plugin down, health `auth`, auth refused, invalid id | Inline message | 502 |
| Resolve: the provider already holds 2000 podcasts | Inline message; a warning in the log for the admin | 409 |
| Resolve flooding | Inline message | 429 |
| Resolve: first read slower than 20 s or failing | The podcast page is empty until a read succeeds (or the next cycle) | 200, `episodes_ready: false` |
| Resolve behind a proxy that times out | "Did not answer in time, try again"; retrying is idempotent | 504 from the proxy |
| Resolve: session expired | The existing session-expired flow | 401 |
| External app, episode not cached yet | Download fails once, works on retry | 503 + Retry-After 30 |
| External app, episode failed in the last hour | Download fails until an hour has passed | 503 + Retry-After 3600 |
| External app, two downloads already preparing | Later items wait for retries | 503 + Retry-After 120 |
| External app, user no longer subscribed | Cached episodes play; others are not found | 404 |
| Token rotated | The external app gets 401 on feed and media | 401 |
| Old rpodder (SDK 0.1.0) with a 0.2.0 plugin | The plugin registers; no resolve, no plugin-only episodes. The multiline field shows as single-line, the cookies get mangled, and the plugin's `check` reports auth | — |
| Base URL changed | Startup guard as today; `rpodder providers rebase` also moves media URLs | — |

## Verification criteria

SDK (`cargo test` in the SDK repo, in Docker):
`validate::multiline_secret_limits`, `validate::multiline_only_on_secret`,
`validate::sources_rules`, `serve::resolve_round_trip`,
`serve::media_params_carry_limits`, `host::resolve_calls_plugin`,
`host::media_file_written_to_dest`, `host::drop_kills_process_group`,
`contract::describe_without_new_keys_parses`,
`contract::describe_default_contract`.

Il Post: `cargo test` passes against the patched SDK.

rpodder (`cargo test --workspace`, in-memory SQLite, with the `[patch]`):

- `own_feeds::media_url_round_trip`, `own_feeds::media_parse_refusals`,
  `own_feeds::media_trailing_slash`, `own_feeds::canonical_media_drops_token`,
  `own_feeds::feed_and_media_urls_do_not_cross` (`parse` refuses a media URL
  and `parse_media` refuses a feed URL).
- `types::is_analysable_cases`: an own media URL with `audio/mpeg` → false.
- `limiter`: `RollingLimit` keeps today's behaviour (the existing limiter
  tests, moved to the struct).
- How the Rust tests get the fake plugin with the new features: no new
  `TestApp` helper.
  `TestApp::with_builtins(json!({"cache_backend": "disk", "cache_dir": dir}), vec![Arc::new(FakeProvider::default().with_sources(&["fake.test"]).with_file_media(b"fake audio"))])`
  sets the cache through the config keys that `with_cache_config` uses
  (tests/mod.rs:128). `FakeProvider` already has `Default` and builder
  methods (fake.rs:30, 99-123); the two new ones follow them. Tests without a
  cache leave the two keys out.
- Sync tests in `src/tests/providers.rs`:
  - a plugin with `media` keeps a media-None episode under its own media
    URL;
  - cache off or `media` false drops it as today;
  - an invalid episode id is dropped and counted;
  - a resolved row with a subscriber that `podcasts()` does not list is
    synced, and one without subscribers is not;
  - `map_podcast` never clears `resolved`.
- Plugin calls (`src/tests/providers/plugin_call.rs`, with a shell plugin
  written to a temp dir as `src/tests/providers/install.rs` does):
  - an external plugin's `media` writes the file;
  - a plugin whose spawned describe reports another version →
    `Incompatible`;
  - a 1 s call timeout on a plugin that never answers → `Timeout`, and its
    process group is gone afterwards. Dropping the call future is the same
    code path as a client disconnecting during a resolve, so this also
    covers that case.
- Cache tests (fake plugin with file media, disk store in a temp dir):
  - a `preparing` entry for an own media URL becomes ready through the
    plugin, with match `unmatched` and no decode (`match_decodes` stays 0);
  - plugin `BadRequest("too large")` → `too_large`;
  - a plugin that writes past `max_bytes` while ignoring it → `too_large`;
  - plugin `Auth` → `failed: download` and provider health `auth`; a
    second play of another episode then fails without calling the plugin
    (the fake counts its `media` calls), and `run_cycle` skips the provider;
  - a prefetch download adds usage, and a listener download does not;
  - `entry_failed` sets `last_used_at` to the failure time;
  - startup: a `preparing` row for an own media URL left from a previous
    run becomes ready after the cache starts with the handle.
- Prefetch tests:
  - only podcasts with subscribers, and none of a provider whose health is
    `auth` or `blocked`;
  - newest first, by rank, across two providers;
  - one at a time, and none while a listener download is queued or running;
  - a `failed` entry is skipped, a listener's failed entry too;
  - the daily cap reached claims nothing;
  - no room claims nothing;
  - setting 0 claims nothing.
- Repo tests in `crates/rpodder-db/tests/` (SQLite):
  - `claim_entry` with `None` counts only NULL-requester rows;
  - a user restart of a failed NULL row writes the user;
  - `entry_failed` writes `last_used_at`;
  - `map_podcast` with `resolved` true, then false, keeps true.
  - The PostgreSQL forms of these are run by the E2E on `postgres` (below).
- New `src/tests/providers/media.rs` (real `api_router` through `TestApp`):
  - media route: 401, 403, 404 for a wrong podcast or episode, 503 with the
    cache off;
  - not cached and subscribed: 503 + `Retry-After: 30`, and the entry is
    now preparing;
  - not cached and not subscribed: 404, and no entry is created;
  - `preparing` and not subscribed: 404;
  - HEAD on an uncached episode: 503, and no entry is created;
  - failed in the last hour: 503 + 3600, and no new claim;
  - ready on disk: 200 with Range, the right `Content-Type`, and a
    `Content-Disposition` extension taken from the mime, for an
    unsubscribed user too;
  - ready on S3: the cache configured with the S3 backend against
    `http://127.0.0.1:9` (presigning is local; the presence check fails,
    which counts as present) → 302 with a `Location` on that endpoint, for
    GET and for HEAD;
  - the feed with a token has tokened enclosures only for own media URLs,
    and the `-t` ETag;
  - an episode-action upload with a tokened media URL maps to the episode
    and stores the canonical URL;
  - `episodes/{user}.json` and `/api/2/updates/{user}/{device}` return the
    tokened URL.
- New `src/tests/providers/resolve.rs`:
  - 200: the podcast is mapped `resolved`, its episodes are stored, and
    `episodes_ready` is true;
  - 404 for an unknown host; 404 for a too-long URL;
  - 422 when the plugin answers BadRequest;
  - 502 when the plugin answers Auth, and health is then `auth`; a second
    resolve then gives 502 without calling the plugin;
  - 503 `cache_off` for a media plugin with the cache off;
  - 429 on the 21st call;
  - 415 without a JSON content type;
  - resolving the same URL twice gives the same feed URL, and the second
    answer has `episodes_ready` true without a new first read (the fake
    counts its `episodes` calls);
  - `store_resolved` with `cap = 1`: with one row stored, another channel →
    `Full`, and the same channel again still succeeds;
  - two resolves of different channels in a row: both podcasts get their
    episodes;
  - with the sync lock held by the test, the answer comes after
    `FIRST_READ_WAIT` with `episodes_ready` false, and the episodes are
    stored once the test releases the lock.
- Settings: PUT `cache.prefetch_episodes` accepts 0..=50 and refuses 51.
- Migration: `sqlite_migrate_is_idempotent` and the `MIGRATIONS` list test
  pass with 017.
- Rebase (SQLite repo test): a dry run counts media URLs and episode refs,
  and writes nothing; apply rewrites `episode_urls.url` and
  `episode_actions.episode_ref_url` of the moved podcasts only.

Web unit tests: `providers.test.ts` covers every `resolveOutcome` branch.
`bun run build` passes.

The PostgreSQL path, after Andrea's OK to push and tag SDK and Il Post
v0.2.0. Before that, the Docker image cannot build.

- E2E `tests/docker/tests/20_provider_media.sh` (both `sqlite` and
  `postgres`, cache backend `disk`, only with
  `COMPOSE_PROJECT_NAME=rpodder-e2e` and after asking):
  - The new `tests/docker/fake-media-provider.sh` is bind-mounted by
    `compose.e2e.yml` as `/app/data/providers/fake-media-provider`, next to
    the existing one. It is a sh JSON-RPC loop like `fake-provider.sh`, with
    id `fake-media`:
    - `describe` has `"media":true,"sources":["fake.test"]`;
    - `podcasts` returns `[]`;
    - `resolve` maps `https://fake.test/<id>` to `{"id":"<id>","title":"Fake <id>"}`,
      and anything else to the error `{"code":-32000,"message":"not a fake page","data":{"kind":"bad_request"}}`;
    - `episodes` returns one episode `<podcast>-e1` with no media and
      mimetype `audio/wav`;
    - `media` takes `dest` with `sed -n 's/.*"dest":"\([^"]*\)".*/\1/p'`
      (key order does not matter, and the path is a plain absolute path
      under the cache dir, with nothing to unescape). It writes a fixed
      `printf` payload there and answers
      `{"kind":"file","mime":"audio/wav","size":<wc -c>}`.
  - The steps:
    1. The admin enables the plugin with access for all, and the cache is
       on.
    2. Resolve `https://fake.test/p9` gives the feed URL.
    3. Subscribe.
    4. The feed read with a token lists `p9-e1` with a tokened `/media/`
       enclosure.
    5. Before this step the admin sets `cache.prefetch_episodes` to 0
       (PUT Settings → Server), so the prefetch does not fetch `p9-e1`
       first. GET it → 503, then (with `wait_until`) 200 with the payload
       bytes.
    6. Episode actions: upload and download round trip.
    7. Prefetch, which also runs `claim_entry` with a NULL requester on the
       backend under test: the admin sets `cache.prefetch_episodes` to 1,
       resolves `https://fake.test/p10` and subscribes. `wait_until` a HEAD
       on `p10-e1`'s tokened media URL answers 200. A HEAD never starts a
       download, so only the prefetch can have fetched it.
    8. 18_providers.sh keeps passing unchanged.
- PostgreSQL rebase, checked by hand once in the test gate: on the
  `rpodder-e2e` postgres stack, run `rpodder providers rebase` (dry run)
  inside the release container with `RPODDER_BASE_URL` set to another value,
  and expect non-zero `episode URLs` after step 5 above.

Web (Chrome MCP on http://localhost:5173 against a backend with the fake
plugin built in):

- the multi-line secret field keeps its newlines after save (the value shows
  as "Saved");
- Add feed with `https://fake.test/p9` shows "Added from Fake" and lands on
  the podcast page with episodes;
- a non-plugin URL still adds as RSS;
- `https://fake.test/a/b`, which the fake refuses, falls through to the RSS
  flow and shows its existing "Couldn't add the feed, try again.";
- playing `p9-e1` goes preparing → plays;
- with the backend stopped, Add feed with `https://fake.test/p11` shows "The
  server did not answer in time…", and the button is enabled again.

Not tested, and accepted: `Claim::Failed`, which only comes from a race
between two writers of the same row.

Build: `cargo build --no-default-features`,
`cargo clippy --workspace -- -D warnings`, `cargo fmt --all -- --check`.

## Implementation notes

Where the code differs from this design, and why. None of these changes what a user or a client sees.

- **Resolve candidates** are the registered entries, in id order, that are enabled, whose `describe.sources` has the host and that `ProviderRepo::user_can_access` allows. `accessible_providers` lists only providers that already have a podcast, so a YouTube plugin with no channel yet would never be a candidate and the first Add feed of a channel would fall back to RSS.
- **`serve_ready(cache, entry, req)`** takes no `state`: it needs only the cache handle.
- **`PluginEpisode::parse(url)`** builds the target from an own media URL (through `own_feeds::parse_own_media`) instead of each caller splitting it.
- **Storage keys of plugin files** end in `.bin` (`store::DEFAULT_EXT`): `store::new_key` always gives a key an extension, and an own media URL has none. `serve_ready` treats `.bin` like a key without one: `Content-Disposition` takes the extension from `entry.mime` through `mime::ext_for`. `ext_for("audio/webm")` is `weba`, the first `BY_EXTENSION` entry with that type.
- **`try_prefetch`** returns `None` when the claim answers `LimitReached` or `QueueFull`: nothing was claimed, so the pass does not report that episode as claimed. The next pass tries again.
- **Tests**: the sync of a media plugin's episodes and of `resolved` rows live in `tests/providers/media.rs` and `tests/providers/resolve.rs` rather than in `tests/providers.rs`. An episode id that is not URL-safe is covered by the unit test `episodes_without_media_get_own_media_urls`.

## Out-of-scope follow-ups

- Analysis (fingerprints, skips) of plugin-only episodes read from the cache:
  lift the `is_analysable` exclusion, and have the worker read the cache
  only, never download.
- Per-user plugin credentials ("bring your own account").
- An admin view to remove resolved podcasts; refreshing a resolved podcast's
  title and image (needs the source URL stored and a periodic `resolve`).
- Resolving YouTube URLs that gpodder clients upload as subscriptions.
- Starting playback while the plugin download is still running.
- The managed plugin file store from provider-plugins.md.
- The ytdlp plugin itself (separate repo, after this lands).
- The Add feed hint naming the sites the user's plugins handle ("or a YouTube channel page"); it needs those sites in `/api/2/me`. Andrea's decision on the mock (2026-12-03): leave the hint as it is for now.

## Changes since rev 3

From ponytail's round-3 verdict (cuts):

- No batch lookup (`cached_episode_ids`): the prefetch looks up entries one
  by one and stops at the first claimable candidate.
- No unmapping at the 2000 cap: 409 `provider_full` and a warning log.
- One first-read task per resolve, awaited through its `JoinHandle` for
  `FIRST_READ_WAIT`; no per-provider flag, loop or database polling.
- `Claim::QueueFull` is a unit variant; the prefetch no longer deletes its
  row, since it starts only when no download is queued or running.

From Andrea's answer ("Fermare tutto"): health `auth` from a download or a
resolve stops the whole plugin until the admin saves its settings, and
resolve answers 502 for a host whose only plugin is in that state. The
README tells plugins to answer `Auth` only for refused account credentials.

From the round-3 critic and readiness reports:

- `blocked` and `limited` last until the next sync cycle, and what that
  means for the prefetch is stated.
- Exact helpers for the prefetch's checks (`active`, `usage()`,
  `store.free_bytes()`, `usage_for`), and where resolved rows enter
  `sync_episodes`.
- The media route's `primary`, its rule for unsubscribed users in every
  entry state, HEAD on S3, and no `Retry-After` on 401/403.
- `from_config`'s new parameter and its three callers; how tests build the
  fake plugin with sources and file media.
- `StoredResolved` and `ResolveError`; `episodes_ready` on a re-resolve; the
  timeout covering the spawn and the describe.
- Notes on atomic tool installation, the feed's existing `Cache-Control`,
  token rotation, rebase with non-ASCII bases, and the episode-action join.
- Tests added: media and feed URLs never parse as each other, `auth` stops
  later calls, the E2E prefetch step on both backends, the network-error
  web check.

## Changes since rev 2

- The startup order is swapped: providers first, then the cache with the
  plugin handle, so a restarted plugin download finds its plugin.
- `entry_failed` records the failure time. "Failed in the last hour" and the
  one-day failure memory count from the failure.
- `/updates` gets tokened episode URLs. The upload canonicalises at the call
  site.
- The media route starts downloads only for subscribers, and serves cached
  files to anyone with access.
- Prefetch:
  - skips plugins whose health is auth, blocked or limited;
  - waits for the next tick after a failure;
  - starts only when nothing else is downloading;
  - leaves no row on a full queue;
  - wakes only after plugin downloads, syncs and every 30 min;
  - looks up entries in batches.
- `max_bytes` is enforced by rpodder, which kills the plugin.
- Resolve:
  - 503 `cache_off`;
  - unmapping of unfollowed resolved rows at the cap;
  - one first-read task per provider;
  - `episodes_ready` means the read succeeded;
  - error bodies with `message`.
- Web: a pure `resolveOutcome` with unit tests, 401/403 rethrown, and
  concrete markup.
- The SDK: a hand-written `Describe::default` with `contract =
  CONTRACT_MAJOR`, a drop test that accepts zombies, and `call_provider`
  instead of an async closure. The `[patch]` was checked.
- Migration registration, the NULL-safe count split for the index, and the
  Privacy note on shared admin credentials.
