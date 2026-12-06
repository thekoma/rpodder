# Provider plugins

Design doc, revision 17. Date: 2026-12-03. Status: design, no code yet.

Round 1 of the design check: the comprehension pass passed; the critic and the readiness pass asked for a revision; ponytail approved with changes. Round 2: the critic and the readiness pass asked for another revision, ponytail approved revision 2 with five changes, and the user decided two open points. Round 3: the critic (15 points) and the readiness pass (10 questions) asked for another revision; ponytail approved revision 3 with three changes. Round 4 hit the 3-revision cap: ponytail approved revision 4, the critic (13 points) and the readiness pass (7 questions) did not; the user chose to settle the open points in chat (a grilling session, 14 decisions). Round 5: ponytail approved revision 5 with four changes; the critic (13 points) and the readiness pass (12 questions) asked for another revision, and the user decided two more points. Round 6: ponytail approved revision 6 with two changes; the critic (12 points, one of them an access bypass through podcast aliases) and the readiness pass (9 questions) asked for another revision. Round 7: ponytail approved revision 7 with two small asks; the critic (6 points) and the readiness pass (11 questions) asked for another revision. Round 8: ponytail approved revision 8 with no changes and the readiness pass found it implementable; the critic (9 points) asked for another revision. Round 9: ponytail approved revision 9 with one change and one optional one; the readiness pass had one question and the critic 5 points. Round 10: ponytail approved revision 10 with one nit; the readiness pass had two small questions and the critic 3 points. Round 11: ponytail approved revision 11 and the readiness pass found it implementable; the critic (4 points) asked for another revision. Round 12: ponytail approved revision 12 and the readiness pass found it implementable; the critic (3 points) asked for another revision. Round 13: ponytail approved revision 13, the critic found no gaps (`design ready`), and the readiness pass had three small questions. Round 14: ponytail approved revision 14; the readiness pass had four small questions and the critic 3 points. Round 15: ponytail approved revision 15 with one change, and the readiness pass found it implementable. Round 16: ponytail approved revision 16 with one optional change and the readiness pass found it implementable; the critic had 3 points. The "Revision log" at the end lists what changed and why.

Source documents:
- the brainstorm brief, `docs/eg-brainstorms/provider-plugins-2026-12-02.md`;
- the decisions the user made in the `/eg-new-feature` scope check, quoted below where they matter.

## Why

The user pays for services that publish podcasts behind a login, such as Il Post. Today a separate service, ilpostapi (Python, FastAPI), turns those podcasts into RSS feeds. rpodder should do this itself, through plugins.

The user's words:

> Lo scopo dei plugin é di aggiungere a tutti gli utenti l'accesso a quei podcast, con l'unica limitazione di essere fruibili solo se autenticati e abilitati (i plugin vengono configurati da un amministratore centralmente, la disponibilitá dei podcast viene gestita come "per tutti gli utenti" o "solo per questi tutenti".

On packaging:

> Possiamo definire ogni plugin in una sua repo e poi avere core che le importa nella release?

On external plugins:

> deve poter essere possibile aggiungere un plugin come un eseguibile/binario esterno in maniera che venga varicato da rpodder allo start. Come fa home assistant. I plugin possono per CORE essere compilati all'interno e per i plugin di terze parti o non inclusi per default dalla release aggiunti come file esterni non deve servire ricompilare rpodder per usarli.

On plugin configuration, which comes from the plugin and is versioned:

> serve un modo per i plugin per avere una loro configurazione passata dal plugin verso rpodder. [...] rpodder registra il plugin e tiene a db le configurazioni e la versione del plugin. alla registrazione del plugin chiede la versione se la versione cambia chiede la struttura della configurazione anchéssa versionata. se la versione non cambia gli manda la configurazione memorizzata, se cambia, aggiunge/rimuove i campi, se ce ne sono di nuovi obbligatori disabilita il plugin e avvisa via log e via warning in UI che il plugin é disabilitato perché ci sono delle breaking changes. [...] se volessi fare un plugin con youtube dove ytdl mi estrae l'MP3 del podcast devo potergli passare l'elenco dei podcast/canali idem con spotify.

The user also asked for installation from GitHub releases in the first version, with a check for new versions every few hours and an optional GitHub token set by the admin to stay within the API rate limits.

Liability: rpodder never distributes or curates third-party plugins. The admin installs them, knowingly, from a repository the admin names.

## Scope

**In:**

1. **A fixed contract** in the crate `rpodder-provider-sdk`, which has its own git repo. The calls are `describe`, `check`, `podcasts`, `episodes(podcast, since)` and `media(podcast, episode, dest)`; `media` answers `Url` or `File`.
2. **Two ways to load a plugin, behind one trait:**
   - *built in:* a plugin crate compiled into rpodder behind a Cargo feature; the default features include `provider-ilpost`;
   - *external:* an executable file in `RPODDER_PROVIDERS_DIR`. rpodder starts it at startup and talks newline-delimited JSON-RPC 2.0 over its stdin and stdout, with no rebuild.
   - An external plugin with the same id as a built-in one replaces it, as a Home Assistant custom integration replaces a core one.
3. **The first plugin, `rpodder-provider-ilpost`**: ilpostapi rewritten in Rust, in its own repo. The crate is a library (compiled into rpodder) and a binary (the SDK's `run()`).
4. **Admin configuration per plugin**: enabled or disabled; settings through a form generated from the plugin's own schema (credentials, lists, choices, numbers, switches); access `all` or `users` (a chosen list); "Sync now".
5. **Versioned plugin configuration.** rpodder stores each plugin's version, its config schema version and its settings. At every registration it reconciles the stored settings with the schema: removed fields are dropped, new fields get their default. A required field left without a value disables an enabled plugin, with a warning in the log and on its card in /admin.
6. **The sync loop**: `check`, `podcasts`, then `episodes` per due podcast, stored in the normal tables. A provider podcast is an ordinary rpodder podcast whose URL is an rpodder feed URL. An episode whose audio URL already belongs to a private feed (a URL with a token, such as an ilpostapi feed) moves to the provider podcast with its history, fingerprints and analysis; one that belongs to a public podcast or to another provider podcast stays where it is and is counted (the user's decision, "Prende quelli privati"). An episode that no feed ever filled in (created by an episode-action upload) also moves, whatever its podcast: it is not part of that podcast's feed.
7. **An RSS 2.0 feed per provider podcast** at `GET /feeds/{provider}/{external_id}.xml`. A client authenticates with a per-user token (`?token=…`), a session cookie or HTTP Basic.
8. **Per-user tokens in client URLs.** Every gpodder input strips the token from rpodder feed URLs; the gpodder sync outputs add the caller's own token back. The database holds one podcast per provider podcast.
9. **Access enforcement.**
   - rpodder feed URLs count as private feeds everywhere rpodder already handles private feeds: hidden from the directory, search, toplist and suggestions; never fetched by the feed updater; their fingerprints are never evidence for other podcasts.
   - Reads of a provider podcast, its episodes, segments, chapters and cache answer 404 to users without access.
   - Uploads that name a provider podcast the user cannot access are dropped.
10. **A user page, `/providers`**, listing the provider podcasts the user can access, with Subscribe, "Copy feed link" and "Reset my feed link".
11. **Installation from a GitHub release**: the admin names `owner/repo` and accepts responsibility; rpodder downloads the asset for its OS and CPU, checks it against the SHA-256 digest GitHub publishes for the asset, and starts it. rpodder checks for new releases every `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS` (default 12) and shows "Update available". "Update" and "Remove" exist. The GitHub token is set from /admin and stored write-only.

**Out** (listed again under follow-ups):

- **rpodder calling `media()`.** The contract, the SDK and the Il Post plugin implement it, but rpodder v1 never calls it: it plays, analyses and caches the stable `media` URL that `episodes` returns, and skips (and counts) episodes without one. `File` answers, expiring URLs and adoption into the shared episode cache come with the first plugin that needs them. No plugin we build needs them, and the paths they touch (a media route, cache adoption, the analysis fetcher) are large.
- Remote plugins over HTTP, per-user provider credentials, sandboxing, signatures of plugin binaries.
- Removing episodes or podcasts that a provider stops listing.
- Changing `RPODDER_BASE_URL` after provider podcasts exist, and recognising feed URLs on any host other than the one in `RPODDER_BASE_URL` (another hostname, or the other scheme, is an ordinary feed URL). The user's decision: clients reach rpodder through one address ("Un solo indirizzo").
- Moving episodes out of public podcasts or out of another provider's podcasts.
- Keeping settings that a schema change removed (see "Reconcile").
- Provider categories as rpodder tags.
- A Spotify plugin; it is never part of the release (see the brief).
- Any catalogue or default list of third-party plugins.

## Repos, crates and the build

| Repo (local first) | Crate | License |
|---|---|---|
| `~/src/rpodder-provider-sdk` | `rpodder-provider-sdk`: lib, plus the bin `rpodder-provider-fake` (`required-features = ["fake"]`) | MIT OR Apache-2.0, so third parties can link it freely |
| `~/src/rpodder-provider-ilpost` | `rpodder-provider-ilpost`: lib plus bin | AGPL-3.0-or-later, like rpodder, which compiles it in |
| rpodder (this repo) | depends on both | AGPL-3.0-or-later |

The licenses are defaults the user may change. The `LICENSE` files and the `license` fields in `Cargo.toml` are written with these values in step 1 and 2 of the implementation.

The repos stay local until the user approves creating them on GitHub, before the release.

**Dependency tree.** `sdk ← ilpost ← rpodder`, and rpodder also depends on the SDK directly. Both edges must point at the same source, or Cargo sees two crates and `dyn Provider` does not match.

**During development** (until the "Before merge" steps below, done on 2026-12-03):
- `providers/` in the rpodder worktree holds clones of the two local repos: `git clone ~/src/rpodder-provider-sdk providers/rpodder-provider-sdk`, and the same for ilpost. The first step adds the line `/providers/` to the root `.gitignore`. The origin repos in `~/src` stay the source of truth: SDK and Il Post changes are made, tested (`cargo test --all-features`) and committed there, and the clones follow with `git -C providers/<repo> pull`. Nothing is edited inside `providers/`.
- The root `Cargo.toml` gains `exclude = ["providers"]` in `[workspace]`, so the clones are not workspace members and `cargo test --workspace`, `cargo clippy --workspace` and `cargo fmt --all` do not run on them. Path dependencies still resolve.
- `crates/rpodder-server/Cargo.toml` uses path deps: `rpodder-provider-sdk = { path = "../../providers/rpodder-provider-sdk", features = ["host"] }` and `rpodder-provider-ilpost = { path = "../../providers/rpodder-provider-ilpost", optional = true }`; the dev-dependency is the same SDK path with `features = ["host", "fake"]`.
- The ilpost crate depends on `path = "../rpodder-provider-sdk"`. The two clones are siblings in `providers/` and in `~/src`.
- **Building without a host toolchain.** The host has no Rust; every crate is built and tested in Docker, with the image `rpodder-rust-tools:bookworm`, the shared registry volume and one target volume per checkout:
  - from `~/src/rpodder-provider-sdk`: `docker run --rm --init -v "$PWD":/src -w /src -v rpodder-claude-cargo-registry:/usr/local/cargo/registry -v rpodder-provider-sdk-target:/src/target rpodder-rust-tools:bookworm cargo test --all-features`;
  - from `~/src/rpodder-provider-ilpost`: the same with `-v rpodder-provider-ilpost-target:/src/target`, plus `-v ~/src/rpodder-provider-sdk:/rpodder-provider-sdk:ro`, so its path dependency `../rpodder-provider-sdk` resolves;
  - rpodder, from the `rpodder-providers` worktree: the same with `-v rpodder-providers-target:/src/target`. The worktree mount includes `providers/`, so the path dependencies resolve.
  - `--init` is part of all three: it puts an init process at PID 1 that reaps orphans. SDK test 8 and server tests 8 and 11 kill a plugin's process group; without it the killed `sleep` stays a zombie under `cargo`, and `kill -0` still sees it.
- The `Dockerfile` builder stage gets `COPY providers/ providers/` right after the `COPY crates/ crates/` line (line 37 today), before the `cargo build`. `.dockerignore` gains `providers/*/target/` and `providers/*/.git/`, because its `target/` and `.git/` entries only match at the root.

**Permanent Docker changes** (not removed before merge):
- The runtime stage's `RUN mkdir -p /app/data && chown rpodder:rpodder /app/data` (`Dockerfile:75`) becomes `RUN mkdir -p /app/data/providers && chown -R rpodder:rpodder /app/data`. A named volume mounted at `/app/data` or `/app/data/providers` then starts with a providers directory the app can write to.
- The runtime stage installs `tini` next to `ca-certificates libssl3 curl`, and `ENTRYPOINT ["rpodder"]` becomes `ENTRYPOINT ["/usr/bin/tini", "--", "rpodder"]` (`CMD ["serve"]` stays). Today rpodder runs as PID 1, so the grandchildren of a plugin that `killpg` kills (a shell plugin's `sleep`, say) would be reparented to it and never reaped. tini reaps them under compose, `docker run` and the Helm chart (`deploy/helm` sets no `command`), with no flag to remember.
- `docker-compose.yml`: the `rpodder-release` service (PostgreSQL) has no volume today, so an installed plugin would vanish when the container is recreated. It gains `volumes: [providers-data:/app/data/providers]`, and `providers-data:` joins the top-level `volumes:`. `rpodder-sqlite` already mounts `sqlite-data` at `/app/data`.
- `deploy/helm/rpodder/values.yaml`: the chart mounts its `data` PVC at `/data` (`values.yaml:132-140`) and keeps the database there, while the default `./data/providers` resolves to `/app/data/providers`, outside the PVC, so installed plugins would vanish when the pod restarts. The env block gains `RPODDER_PROVIDERS_DIR: /data/providers` next to `RPODDER_DATABASE_URL`, and the comment above `persistence` says that disabling the PVC (with PostgreSQL) also loses installed plugins. The chart sets no `securityContext`, so the root filesystem stays writable and `create_dir_all` works as in compose. `values.yaml` also writes out `replicas: 1` and `strategy: Recreate` under `controllers.rpodder` (keys of the bjw-s `common` library chart that the chart depends on, `Chart.yaml`), so a rollout stops the old pod before it starts the new one, whatever the library's default: two pods would run two sync loops and log in to the service twice (see the one-instance note in the admin guide), and the `data` PVC is ReadWriteOnce anyway. `helm template` of the chart (in Docker, `alpine/helm`, after `helm dependency build`) shows the Deployment with `replicas: 1` and `strategy.type: Recreate`. `deploy/helm/rpodder/README.md` and `docs/src/getting-started/kubernetes.md` say the same in one line.

**Before merge** (part of this feature, each step with the user's OK):
1. Create `github.com/thekoma/rpodder-provider-sdk` and `…/rpodder-provider-ilpost`.
2. Tag the SDK `v0.1.0`.
3. Point ilpost at `git = "https://github.com/thekoma/rpodder-provider-sdk", tag = "v0.1.0"`; add ilpost's release workflow (below); tag ilpost `v0.1.0`.
4. Switch rpodder to the same git URL and tag for both crates.
5. Remove `exclude = ["providers"]`, the `COPY providers/` line, the two `.dockerignore` lines and the `.gitignore` entry.
6. Build the Docker image again. Cargo now fetches the two crates from GitHub in the builder stage; `rust:bookworm` has git, and the stage already has network access for crates.io.

The rpodder branch is not pushed before step 5.

Done on 2026-12-03, with the user's OK: both repos are public, both are tagged `v0.1.0` with signed tags, and the Il Post release carries the two static binaries. rpodder takes both crates from those tags.

**Cargo features in `crates/rpodder-server/Cargo.toml`:** `default = ["web-ui", "audio-analysis", "provider-ilpost"]` and `provider-ilpost = ["dep:rpodder-provider-ilpost"]`. The SDK is a required dependency: serde, serde_json, chrono, async-trait, thiserror, tracing, and tokio with `io-std`, `io-util`, `rt`, `macros`, `time` and `sync`, plus `process` under the `host` feature.

**The two repos' manifests.** Both use edition 2024 and the dependency versions of rpodder's workspace (tokio 1, serde 1, serde_json 1, chrono 0.4 with `serde`, thiserror 2), plus `async-trait = "0.1"` and `tracing = "0.1"`. Their dev-dependencies are `tempfile = "3"`, and `wiremock = "0.6"` for Il Post. The SDK's features are `default = []`; `host = ["tokio/process", "dep:libc"]`, with `libc = { version = "0.2", optional = true }`; and `fake = []`, which does not need `host`. Its bin `rpodder-provider-fake` has `required-features = ["fake"]`. The Il Post crate depends on the SDK with no feature, adds `reqwest` (see "Il Post plugin"), and has the bin `rpodder-provider-ilpost`.

**Release asset convention for external plugins**, in the SDK README and used by the installer. A GitHub release of a plugin repo `owner/NAME` carries one binary per platform, named `NAME-{os}-{arch}`, where `{os}` and `{arch}` are Rust's `std::env::consts::OS` and `ARCH`: for example `rpodder-provider-ilpost-linux-x86_64` and `rpodder-provider-ilpost-linux-aarch64`. Binaries must be statically linked (musl), because the rpodder image is `debian:bookworm-slim` on amd64 and arm64. GitHub computes a SHA-256 digest for every asset uploaded since June 2025 and returns it in the release API as `"digest": "sha256:<hex>"` ([GitHub changelog, 2025-06-03](https://github.blog/changelog/2025-06-03-releases-now-expose-digests-for-release-assets/)); the installer checks the download against it. This is an integrity check of the transfer, not proof of who built the binary, and the docs say so.

ilpost's `.github/workflows/release.yml` (before-merge step 3): on a `v*` tag, build `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` with `cargo build --release --target <t>` and `musl-tools`, each on its native runner (`ubuntu-24.04`, `ubuntu-24.04-arm`; errata: native runners replace `cargo zigbuild`, so no third-party build tool is needed). The workflow checks that the binary links no shared library, renames `target/<t>/release/rpodder-provider-ilpost` to the asset name, and uploads both with `softprops/action-gh-release`. No workflow runs before the repo is on GitHub, and nothing in v1 installs Il Post as a file.

## Interfaces

### The SDK: `rpodder-provider-sdk`

```rust
pub const CONTRACT_MAJOR: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Describe {
    pub id: String,        // ^[a-z0-9][a-z0-9-]{0,31}$; "install", "github-token" and "check-updates" are reserved
    pub name: String,      // non-empty
    pub version: String,   // non-empty; semver recommended
    pub contract: u32,     // the CONTRACT_MAJOR the plugin was built against
    #[serde(default)] pub config_version: u32,      // bump when `config` changes shape
    #[serde(default)] pub config: Vec<ConfigField>,
    // SDK 0.3.0 (docs/specs/providers-tessere.md): a PNG or WebP data URI, at most 16 KiB
    // decoded, checked by `parse_icon`; a refused icon is logged and the monogram shows instead.
    #[serde(default)] pub icon: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfigField {
    pub key: String,       // ^[a-z0-9_]{1,32}$, unique within `config`
    pub label: String,
    pub kind: FieldKind,
    #[serde(default)] pub required: bool,
    #[serde(default)] pub help: Option<String>,
    #[serde(default)] pub default: Option<serde_json::Value>, // valid for `kind`; never on Secret
    #[serde(default)] pub options: Vec<SelectOption>,         // Select only, at least one
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelectOption { pub value: String, pub label: String }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind { Text, Secret, Number, Bool, Select, TextList }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderPodcast {
    pub id: String,                                  // stable, unique within the provider; 1-128 chars,
                                                     // no control characters, not "." or ".."
    pub title: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub author: Option<String>,
    #[serde(default)] pub image: Option<String>,     // http(s) URL
    #[serde(default)] pub link: Option<String>,      // website
    #[serde(default)] pub language: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderEpisode {
    pub id: String,                                  // stable, unique within the podcast
    pub title: String,
    #[serde(default)] pub description: String,      // may be HTML
    #[serde(default)] pub guid: Option<String>,     // rpodder uses `id` when None
    #[serde(default)] pub link: Option<String>,
    #[serde(default)] pub released: Option<DateTime<Utc>>,
    #[serde(default)] pub duration: Option<i64>,    // seconds
    #[serde(default)] pub filesize: Option<i64>,    // bytes
    #[serde(default)] pub mimetype: Option<String>,
    #[serde(default)] pub media: Option<String>,    // public http(s) URL; None = only through media().
                                                    // rpodder identifies an episode by this URL: it must
                                                    // not change, or the episode is stored a second time
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Media {
    Url { url: String, #[serde(default)] expires_at: Option<DateTime<Utc>> },
    File { mime: String, size: u64 },               // the bytes are already written to `dest`
}

/// The settings, one JSON value per key: Text, Secret, Select → string;
/// Number → number; Bool → bool; TextList → array of strings.
/// Serialize/Deserialize as a plain JSON object. `Debug` is written by hand
/// (not derived) and prints the keys only: `Config { keys: ["email", "password"] }`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Config(pub serde_json::Map<String, serde_json::Value>);
impl Config {
    pub fn str(&self, key: &str) -> Option<&str>;
    pub fn f64(&self, key: &str) -> Option<f64>;
    pub fn bool(&self, key: &str) -> Option<bool>;
    pub fn list(&self, key: &str) -> Vec<&str>;    // empty when missing
}
/// Shared by rpodder (admin PUT, reconcile, sync) and plugins (tests).
pub fn validate_value(field: &ConfigField, value: &serde_json::Value) -> Result<(), String>;
/// Id pattern and reserved ids, `name` and `version` non-empty after trimming, key
/// pattern and uniqueness, `options` only and non-empty on Select, every `default`
/// valid for its kind, no default on a Secret.
pub fn validate_describe(d: &Describe) -> Result<(), String>;

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("unsupported")] Unsupported,
    #[error("authentication failed: {0}")] Auth(String),
    #[error("rate limited: {0}")] Limited(String),
    #[error("blocked: {0}")] Blocked(String),
    #[error("bad request: {0}")] BadRequest(String),
    #[error("{0}")] Internal(String),
    // set by the host, never sent by a plugin:
    #[error("timed out")] Timeout,
    #[error("plugin process failed: {0}")] Crashed(String),
    #[error("incompatible plugin: {0}")] Incompatible(String),
}
impl ProviderError {
    /// "unsupported", "auth", "limited", "blocked", "bad_request", "internal",
    /// "timeout", "crashed", "incompatible".
    pub fn kind(&self) -> &'static str;
    /// The inner text; "" for Unsupported and Timeout.
    pub fn detail(&self) -> &str;
}

#[async_trait::async_trait]
pub trait Provider: Send + Sync + 'static {
    fn describe(&self) -> Describe;
    /// Ok when the credentials work.
    async fn check(&self, config: &Config) -> Result<(), ProviderError>;
    async fn podcasts(&self, config: &Config) -> Result<Vec<ProviderPodcast>, ProviderError>;
    /// Episodes released at or after `since` (all when None), newest first.
    /// The host does not filter again: it stores every episode returned,
    /// including those without `released`, and its store skips unchanged ones.
    async fn episodes(&self, config: &Config, podcast: &str, since: Option<DateTime<Utc>>)
        -> Result<Vec<ProviderEpisode>, ProviderError>;
    async fn media(&self, _config: &Config, _podcast: &str, _episode: &str, _dest: &Path)
        -> Result<Media, ProviderError> { Err(ProviderError::Unsupported) }
}

/// Plugin side: answer requests from `input` on `output` until EOF. The test seam.
pub async fn serve_io<P, R, W>(provider: P, input: R, output: W) -> std::io::Result<()>
where P: Provider, R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin;
/// Builds a current-thread runtime and serves stdin/stdout. Exits 0 on EOF, 1 on an I/O error.
pub fn run<P: Provider>(provider: P) -> !;
```

**Host side**, behind the `host` feature:

```rust
pub struct SpawnOptions {
    pub work_dir: PathBuf,             // the child's cwd, HOME and TMPDIR; created 0700 if missing;
                                       // spawn makes it and the program path absolute first
    pub label: String,                 // log field, e.g. the file name
    pub describe_timeout: Duration,    // default 10 s
    pub call_timeout: Duration,        // default 300 s, every other call
}
impl SpawnOptions { pub fn new(work_dir: PathBuf, label: impl Into<String>) -> Self; }

#[derive(Clone, Debug, PartialEq)]
pub enum ProcessStatus { Running, Down { last_error: String } }

pub struct ProcessProvider { /* path, opts, registered Describe, tokio::sync::Mutex<Option<Child + io>>, status */ }
impl ProcessProvider {
    /// Spawns the file and runs `describe`. Err(Incompatible) when `contract != CONTRACT_MAJOR`
    /// or `validate_describe` fails; Err(Crashed) or Err(Timeout) otherwise.
    pub async fn spawn(path: &Path, opts: SpawnOptions) -> Result<Self, ProviderError>;
    pub fn status(&self) -> ProcessStatus;
    /// Kills the child; the next call respawns it. It takes the call mutex, so it
    /// waits for a call in flight: rpodder calls it only while holding the
    /// entry's `sync_lock` (see Update and Remove), when no call is in flight.
    pub async fn shutdown(&self);
}
impl Provider for ProcessProvider { /* RPC; describe() returns the registered Describe */ }
```

Process rules:
- One call at a time: the child sits behind the mutex.
- Before each call the host checks the child with `try_wait()`. A child that exited while idle counts as no child: it is respawned (with `describe` first, below) and the call goes on, so a plugin that died between two cycles costs no failed call.
- When a call fails with a timeout, EOF, an I/O error, or a reply line that does not parse or has another id, the host kills the child, sets `Down { last_error }` and returns `Timeout` or `Crashed`.
- These error texts never quote the plugin's output, which may hold tokens or private URLs. A reply that does not parse gives `Crashed("invalid reply from the plugin: <n> bytes, line <l> column <c>")`, built from `serde_json::Error::line()` and `column()`, never from its `Display`, which can quote the input (an unknown variant, for one). A reply with another id gives `Crashed("reply id mismatch")`; EOF gives `Crashed("the plugin exited")`, with the exit status when it is known.
- `spawn` retries `Command::spawn` up to 5 times, 20 ms apart, when it fails with `raw_os_error() == Some(libc::ETXTBSY)`. A file that was just written and made executable can be busy for a moment when another thread forked while its write descriptor was open (install steps 6 and 10).
- The next call finds no child and respawns it, with `describe` first. If the new `describe.version` differs from the registered one, the host kills it again, sets `Down` with "the plugin file changed from <old> to <new> while rpodder was running; restart rpodder or use Update", and returns `Crashed` with that text. A new version is registered only through startup or Update, so the configuration check always runs on it.
- A successful call sets `Running`. There is no backoff: calls come from the sync loop (every 30 min) and from admin actions, and a crash ends that provider's sync cycle (see "The sync").

**`fake` feature**: `pub struct FakeProvider`, used by the SDK tests and by rpodder's tests.

- `FakeProvider::default()` describes `{id: "fake", name: "Fake", version: "1.0.0", contract: CONTRACT_MAJOR, config_version: 1}` with the four fields of `FakeProvider::default_fields()`:
  - `token`: secret, required, label "Token";
  - `fail`: select, options `none`, `auth`, `limited`, `bad_request`, `crash`, `hang`, default `"none"`;
  - `fail_podcast`: text, optional, label "Podcast that fails". When set, `fail` applies only to `episodes` for that podcast; when empty, to every call;
  - `title_suffix`: text, optional, label "Title suffix". Every episode title gets it appended, so a test changes the data by changing the config.
- Builders: `with_schema(config_version, fields)` replaces the whole field list (a test that adds a field passes `[FakeProvider::default_fields(), vec![new]].concat()`), `with_contract(u32)`, `with_version(&str)`, `with_media_base(&str)` (default `"https://media.test"`), and `with_exit_on_crash()`, which makes `crash` exit the process (below).
- `check`, `podcasts` and `episodes` first read `fail` (only `episodes(fail_podcast)` when `fail_podcast` is set): `auth` gives `Auth("fake auth failure")`; `limited` gives `Limited("fake limit")`; `bad_request` gives `BadRequest("fake bad request")`; `crash` returns `Crashed("simulated crash")`, or, after `with_exit_on_crash()`, exits the process with status 3. The bin calls `with_exit_on_crash()`; in-process tests never do; `hang` sleeps one hour.
- `podcasts`, in this order:
  - `{id: "p1", title: "Fake <One>", description: "First fake podcast", author: "Fake Author", image: "{media}/p1.jpg", link: "https://fake.test/p1", language: "it"}`;
  - `{id: "p2", title: "Fake Two", description: "Second fake podcast"}`, other fields None.
- `episodes(podcast, since)`, newest first, keeping those with `released >= since`:
  - an unknown podcast gives `BadRequest("unknown podcast")`;
  - `p1`: `e3`, `e2`, `e1`; `p2`: `e3`, `e2`, `e1`;
  - episode `eN` is `{id: "eN", title: "Episode N" + title_suffix, description: "<p>Episode N</p>", released: 2026-01-0NT06:00:00Z, duration: 600, filesize: 1000, mimetype: "audio/mpeg", media: "{media}/{podcast}/eN.mp3"}`, except `p2`'s `e3`, whose `media` is None.
- `media(podcast, episode)` returns `Url { url: <that episode's media>, expires_at: None }`, or `Unsupported` when it has none.
- The bin `rpodder-provider-fake` reads an optional `fake-overrides.json` from its working directory, `{"contract"?: u32, "version"?: string, "config_version"?: u32}`, applies the builders, adds `with_exit_on_crash()`, and calls `run`. The cleared environment (below) is why the overrides come from a file.

### The protocol (stdio)

- **Process.** rpodder spawns the file with `env_clear()`. It then sets `PATH=/usr/local/bin:/usr/bin:/bin`, `LANG=C.UTF-8`, and `HOME` and `TMPDIR` to the work dir. `spawn` first makes the program path and the work dir absolute with `std::path::absolute` (no I/O, the path need not exist), so the default relative `./data/providers` gives the child an absolute cwd, `HOME` and `TMPDIR`, and a relative `HOME` can never be read again from inside the child's own cwd. It copies these from its own environment when they are set: `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, their lowercase forms, `SSL_CERT_FILE`, `SSL_CERT_DIR` and `TZ`. The cwd is the work dir. The child leads its own process group (`Command::process_group(0)`), and every kill (timeout, `Crashed`, `shutdown`) sends `SIGKILL` to the whole group with `libc::killpg`, so the children of a shell plugin die with it; `kill_on_drop(true)` stays as the fallback when a `ProcessProvider` is dropped. `libc = "0.2"` joins the `host` feature's dependencies (it is already in the tree). The database URL, the S3 keys and the OAuth secret never reach the plugin.
- **Framing.** One JSON object per line, UTF-8, at most 64 MiB. A longer line from the plugin is a reply that does not parse: the host kills the child and returns `Crashed` (see "Process rules"). A longer line reaching `serve_io` is discarded up to its newline and answered with the `-32700` parse error, and serving continues. stdout carries only protocol lines. A task spawned with the child reads stderr until EOF, so a plugin that writes a lot to stderr never blocks on a full pipe. Each stderr line is logged at `info`, target `rpodder::provider`, field `plugin=<label>`. The target sits under the default filter `rpodder=info` (`main.rs:122`, and `RUST_LOG=rpodder=info` in `config/rpodder.service`), which matches targets by prefix, so the lines show without any `RUST_LOG` change. Each line is cut to at most 1000 bytes at a char boundary by the pure `truncate_line(&str, 1000)`. The SDK README tells authors never to print credentials, tokens or private URLs.
- **Requests.** `{"jsonrpc":"2.0","id":<u64>,"method":<m>,"params":<p>}`, one at a time; the host waits for the reply with the same id.

  | method | params | result |
  |---|---|---|
  | `describe` | `{}` | `Describe` |
  | `check` | `{"config":{…}}` | `{}` (any value is accepted and ignored) |
  | `podcasts` | `{"config":{…}}` | array of `ProviderPodcast` |
  | `episodes` | `{"config":{…},"podcast":"<id>","since":"<RFC 3339>"\|null}` | array of `ProviderEpisode` |
  | `media` | `{"config":{…},"podcast":"…","episode":"…","dest":"/abs/path"}` | `Media`, e.g. `{"kind":"url","url":"…","expires_at":null}` |

  Every call except `describe` carries the config, so the plugin needs no configure step and a restarted plugin has no state to rebuild.
- **Errors.** `{"jsonrpc":"2.0","id":n,"error":{"code":-32000,"message":<detail()>,"data":{"kind":<kind()>}}}`. `serve_io` sends only the plugin-side kinds (`unsupported`, `auth`, `limited`, `blocked`, `bad_request`, `internal`). When the wrapped `Provider` returns a host-only variant (`Timeout`, `Crashed`, `Incompatible`, as a compiled-in fake can), `serve_io` sends kind `internal` with that error's `detail()` as the message, so the host reads it back as `Internal`. The host maps them back to the variant with `message` as its text. `-32601` maps to `Unsupported`. Any other code, a missing or unknown kind, or a host-only kind maps to `Internal(message)`.
- **`serve_io` robustness.** A line that is not JSON gets `{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}}`, and serving continues. A JSON object without `id` is a notification and gets no reply. An unknown method gets `-32601`. Params that do not deserialize get `-32602` with the fixed message `invalid params`: serde's message can quote the value, and `from_value` errors carry no position. `jsonrpc` is not checked. EOF ends `serve_io` with `Ok(())`.

### rpodder: own feed URLs (`crates/rpodder-core/src/own_feeds.rs`)

The canonical URL of a provider podcast marks it for the code that has a URL and no podcast id: the privacy heuristics, `podcast_key` and the feed updater guard tell, without a query, whether a URL is an own feed URL. Access checks never rely on the URL's shape. They resolve the podcast and check `provider_for_podcast(podcast.id)`, because a podcast can hold several URLs (see "Aliases").

```rust
#[derive(Clone, Debug, PartialEq)]
pub struct FeedBase { base: url::Url }   // RPODDER_BASE_URL with any trailing empty path segment removed

impl FeedBase {
    /// None when `base_url` is empty, does not parse, is not http(s), or has a query or fragment.
    pub fn new(base_url: &str) -> Option<Self>;
    /// `normalize_url` of base + "/feeds/{provider}/{external_id}.xml", built with
    /// `Url::path_segments_mut().extend([...])`, which percent-encodes each segment.
    pub fn feed_url(&self, provider: &str, external_id: &str) -> String;
    /// Some((provider, external_id)) when `url`, after `normalize_url`, has the same scheme,
    /// host and port (`port_or_known_default`) as the base, and its path segments are the
    /// base's segments followed by exactly ["feeds", provider, "<segment>.xml"], with a
    /// non-empty provider and segment. `external_id` is the segment percent-decoded
    /// (`percent_encoding::percent_decode_str(..).decode_utf8()`; invalid UTF-8 → None).
    /// Query and fragment are ignored.
    pub fn parse(&self, url: &str) -> Option<(String, String)>;
    /// `parse`, then `feed_url` of the result: the stored form, without the token.
    pub fn canonical(&self, url: &str) -> Option<String>;
}

/// Process-wide, like `rpodder_feed::allow_private_addresses` (fetcher.rs:18-23),
/// but set once: a `std::sync::OnceLock<Option<FeedBase>>`. `main` sets it from
/// `RPODDER_BASE_URL` before it dispatches any subcommand; `TestApp` sets
/// `Some("http://rpodder.test")`. A second call ignores the `OnceLock::set` error
/// (every test passes the same value).
pub fn set_feed_base(base: Option<FeedBase>);
/// None until set, or when `RPODDER_BASE_URL` is empty.
pub fn feed_base() -> Option<&'static FeedBase>;
/// `feed_base().and_then(|b| b.parse(url))`.
pub fn parse_own_feed(url: &str) -> Option<(String, String)>;
/// The `token` query parameter of an own feed URL; None for any other URL or without one.
pub fn own_feed_token(url: &str) -> Option<String>;
```

The core tests never touch the global: they call `FeedBase` methods and the pure functions `privacy::is_likely_private_url_with(base: Option<&FeedBase>, url)` and `url::podcast_key_with(base: Option<&FeedBase>, raw)`. The public functions below call them with `feed_base()`.

**Two settings of the feed base, on purpose:**
- the global above, for core functions that have no `AppState` (privacy, `podcast_key`, the feed updater guard);
- `AppState.feed_base: Option<FeedBase>`, built from `config.base_url` by `cmd_serve` and `TestApp`. The feed route, the admin API (`feeds_enabled`, Sync now) and the sync read this one, so a test can run without a base URL while the global stays set. In production both come from the same value.

Which one each caller reads:

| Reads the global `feed_base()` | Reads `state.feed_base` |
|---|---|
| `privacy::is_likely_private_url` (so the directory funnel, the updater and analysis privacy) | the feed route (404 when None) |
| `url::podcast_key`, so every call-site row that says `podcast_key` | `AdminProviders.feeds_enabled` |
| `UploadGate::accept` (to recognise an own feed URL) | Sync now (503 `no_base_url` when None) and the sync a PUT spawns |
| `FeedLinks::link` (the canonical form) | the sync loop (`spawn` only when Some; `feed_url` in sync step 3) |
| the feed updater guard | |

In a test built with `{"base_url": ""}` the two disagree: uploads still recognise `rpodder.test` URLs, while the feed route, `feeds_enabled` and Sync now see no base. Production never has that split, because `main` (the global) and `cmd_serve` (`state.feed_base`) build both from the same `config.base_url`. That test therefore checks only the right-hand column.

**Startup guard.** A provider podcast is private only because its URL parses against the feed base. If `RPODDER_BASE_URL` became empty or changed while provider podcasts exist, their URLs would look public: the directory would list them, the updater would fetch them, and analysis would use their fingerprints as evidence. So `cmd_serve`, after the migrations and before `Providers::start` and the listener, calls `providers::startup_guard(&db, feed_base.as_ref()) -> anyhow::Result<()>`. That function takes the `url` of the first row of `ProviderRepo::provider_podcast_urls()` (None when there is no provider podcast), calls `check_feed_base(base, url)`, and turns an `Err` into an `anyhow` error with the same message; server test 15 calls it directly. `main` has already set the global from the same value; the guard takes the base as an argument, so that order does not change its result.

```rust
/// Ok when `stored` is None, or when `base` is Some and `base.parse(stored)` is Some.
/// Otherwise Err with the message below.
pub fn check_feed_base(base: Option<&FeedBase>, stored: Option<&str>) -> Result<(), String>;
/// The base a stored own feed URL was built with: the URL with its last three path
/// segments (`feeds`, provider, `<id>.xml`) and any query removed. None when the path
/// does not end in that shape.
pub fn base_of_feed_url(stored: &str) -> Option<String>;
```

The message (the user's decision: it must say what happened, why, and how to get out), with `<old>` from `base_of_feed_url`, which holds no token:

> `rpodder cannot start: provider podcasts were created for <old>, but RPODDER_BASE_URL is now <new>` (or `is empty`)`. Their feed URLs would no longer be recognised as private, so they could appear in the public directory. To fix it, either set RPODDER_BASE_URL back to <old>, or move the provider feeds to the new address with "rpodder providers rebase" (stop rpodder first; podcast apps must add the feeds again). See docs/src/admin-guide/providers.md.`

On `Err`, `cmd_serve` logs the message at error and returns it as the process error, before it listens. The other subcommands do not run the guard; they only set the global, so a subcommand run with the wrong base (`analysis recompute`, for one) treats provider podcasts as public. The admin guide therefore says to fix the base before running any other subcommand. Running the guard in every subcommand would need a database connection in `main` for each of them, which is not worth it.

**`rpodder providers rebase [--yes]`** moves the provider feeds to the current `RPODDER_BASE_URL` (the user's decision). A new `Commands::Providers { action: ProvidersAction }` with one action, `Rebase { #[arg(long)] yes: bool }`, handled by `cmd_providers(cfg, action)` in `main.rs`. Like `cmd_analysis` (`main.rs:247`), it opens the database with `Db::connect(&cfg.database_url)`; like `cmd_serve` (`:162`), it runs `db.migrate()` first when `cfg.run_migrations` is true, so a rebase never meets a schema without the provider tables:
1. It is run with rpodder stopped, with the new `RPODDER_BASE_URL` already set. The admin guide says so; the command cannot detect a running server.
2. `new = FeedBase::new(&config.base_url)`; None stops with "RPODDER_BASE_URL is empty or invalid".
3. `ProviderRepo::provider_podcast_urls()` lists `(podcast_id, provider_id, external_id, url)` for every mapping. No rows: "nothing to move", exit 0. The old base is `base_of_feed_url` of the first URL; a URL whose base differs, or that does not end in the feed shape, stops the command with its podcast id and changes nothing. When `new.feed_url(provider_id, external_id)` equals the first row's `url`: "already at <new>", exit 0.
4. The pairs are `(url, new.feed_url(provider_id, external_id))`, one per row. For each pair, `PodcastRepo::find_by_url(new_url)`: when it finds a podcast other than the row's, the command stops with "podcast <row id> cannot move: podcast <other id> already has the new URL" and changes nothing (`podcast_urls.url` is unique, so the update would fail). Such a row exists only if a client once sent that exact URL, without a token, while it was not an own feed URL; removing it is a manual step for now, and the admin guide says so.
5. Without `--yes`: `ProviderRepo::rebase_feed_urls(&pairs, false)`, which runs the whole transaction and rolls it back, so the counts it returns are exactly what `--yes` would change. It prints the old and new base and the counts (podcasts, subscriptions, subscription changes, episode actions), then "run again with --yes to apply", and exits 0.
6. With `--yes`: `rebase_feed_urls(&pairs, true)`, the same transaction, committed. It rewrites `podcast_urls.url`, `subscriptions.ref_url`, `subscription_changes.ref_url` and `episode_actions.podcast_ref_url` wherever they equal an old URL, with one UPDATE per column that takes all the pairs at once (see `ProviderRepo`), so each table is read once. It prints the counts it changed.

The steps live in `providers::rebase::run(db: &Db, config: &AppConfig, apply: bool) -> anyhow::Result<RebaseReport>`, which `cmd_providers` calls and prints. Each "stops" above is an `Err` with that message; `cmd_providers` prints it and exits with code 1.

```rust
#[derive(Debug, PartialEq)]
pub struct RebaseReport {
    pub old_base: Option<String>,   // None: nothing to move
    pub new_base: String,
    pub applied: bool,              // false for a dry run, "nothing to move" and "already at"
    pub counts: RebaseCounts,       // zero when nothing was counted
}
```

Podcast apps keep the old link, which stops working; users add the feeds again from the Providers page, as after a token reset (the user's decision; moving apps automatically is a follow-up). Episode media URLs and everything keyed by id are untouched. Until a user re-adds a feed, the app's next upload names the old link, which is no longer an own feed URL: rpodder stores it as an ordinary podcast row, private because of its `?token=`, never fetched, listed nowhere. An app that sends its full set (`PUT`) also drops the moved subscription in that step, since its set no longer holds the new URL. The admin guide says both, so they do not look like bugs. It also says why rpodder must be stopped: a running server keeps the old base in memory, so it would treat the rewritten URLs as public (directory, updater, analysis evidence) until it restarts.

**Turning providers off** needs no command: the admin disables the plugins and leaves `RPODDER_BASE_URL` as it is, so the podcasts stay private and their feeds answer 403. Deleting provider podcasts is a follow-up. Because v1 never deletes them, the startup guard stays armed even after every plugin is removed: from then on `RPODDER_BASE_URL` can only be kept or moved with `rebase`. The admin guide says so.

`rpodder-core` gains the dependency `percent-encoding = "2"` (already in the tree through `url`).

**Two changes in existing core functions:**
- `privacy::is_likely_private_url(url)` (`privacy.rs:12`) first returns true when `parse_own_feed(url).is_some()`, on the string it was given (`parse` normalizes it), before its token heuristics. With no other change, provider podcasts are then:
  - hidden by the directory funnel (`directory.rs:900`), which serves search, toplist, suggestions and tags;
  - never fetched by the background updater (`feed_updater.rs:169` and the due filter at `:744`);
  - private for audio analysis (`analysis/mod.rs:158-190`): their fingerprints never count as evidence for other podcasts, and their segments are shown only to their subscribers;
  - behind the subscriber gate of `segments::find_episode` and `segments::episode_access`.
- `url::podcast_key(raw: &str) -> String` (new, in `url.rs`): `normalize_url(raw)`, then `canonical` when it is an own feed URL. This is the input form of every podcast URL a client sends.

### rpodder: the provider registry (`crates/rpodder-server/src/providers/mod.rs`)

```rust
pub struct Providers {
    dir: PathBuf,                                       // RPODDER_PROVIDERS_DIR
    github_api: String,                                 // RPODDER_PROVIDERS_GITHUB_API
    builtins: BTreeMap<String, Arc<dyn Provider>>,      // by describe().id, kept to re-register after Remove
    entries: tokio::sync::RwLock<BTreeMap<String, Arc<Entry>>>,
    install_lock: tokio::sync::Mutex<()>,               // one install, update or remove at a time
    update_check_lock: tokio::sync::Mutex<()>,          // one update check at a time (loop or POST check-updates)
}
pub struct Entry {
    pub provider: Arc<dyn Provider>,
    pub describe: Describe,
    pub origin: Origin,
    pub sync_lock: Arc<tokio::sync::Mutex<()>>,          // taken with try_lock_owned
}
pub enum Origin { BuiltIn, External { path: PathBuf, process: Arc<ProcessProvider> } }
pub enum RegisterError { Invalid(String), Shadowed, Db(AppError) }

impl Providers {
    /// No I/O. TestApp uses it directly.
    pub fn new(cfg: &AppConfig, builtins: Vec<Arc<dyn Provider>>) -> Arc<Self>;
    /// Validates, writes the row (ensure + reconcile) and inserts or replaces the entry.
    pub async fn register(&self, db: &Db, provider: Arc<dyn Provider>, origin: Origin)
        -> Result<Arc<Entry>, RegisterError>;
    /// Removes the entry; shuts down its process if external.
    pub async fn unregister(&self, id: &str) -> Option<Arc<Entry>>;
    /// Creates `dir` if missing, removes leftovers of an interrupted install, then
    /// spawns every candidate file concurrently and registers them in file-name order.
    pub async fn load_dir(&self, db: &Db);
    /// new + register every built-in, then `load_dir().await`. `cmd_serve` awaits it
    /// before it listens and before it starts the sync and update loops, so no request
    /// and no sync ever sees a half-loaded registry. Spawns run concurrently, so startup
    /// waits at most about one describe timeout (10 s) however many plugins there are.
    /// Never fails: problems are logged.
    pub async fn start(cfg: &AppConfig, db: Arc<Db>, builtins: Vec<Arc<dyn Provider>>) -> Arc<Self>;
    pub fn builtins() -> Vec<Arc<dyn Provider>>;    // #[cfg(feature = "provider-ilpost")] IlPost::new()
    pub async fn entry(&self, id: &str) -> Option<Arc<Entry>>;
    pub async fn entries(&self) -> Vec<Arc<Entry>>;
    /// `entry.sync_lock.clone().try_lock_owned()`, then checks that `entry` is still the
    /// registered one (`Arc::ptr_eq` with `self.entry(&entry.describe.id)`). None when the
    /// lock is busy or the entry was replaced or removed meanwhile (the guard is dropped).
    pub async fn lock_current(&self, entry: &Arc<Entry>) -> Option<OwnedMutexGuard<()>>;
}
```

`register`:
1. `describe = provider.describe()`; `validate_describe` failing gives `Invalid`, logged at error with the id or the file.
2. If the current entry with this id is `External` and the new origin is `BuiltIn`: `Shadowed`, logged at warn ("provider <id>: the file <name> overrides the built-in").
3. `ensure_provider(id)`, then the reconcile below, then `reconcile_provider`. A database error gives `Db`: the entry is not inserted, and the error is logged.
4. Insert the entry, replacing the old one. When the old one was `External` with another process, that process is shut down.

`load_dir`:
- First it deletes the leftovers of an install that was interrupted: files `{dir}/.download-*` and directories `{dir}/.state/.download-*`.
- Candidates are the regular files in `dir` whose names do not start with `.` and that have an execute bit (`mode & 0o111 != 0`), in file-name order. Names starting with `.` are reserved for `.state/` and `.download-*`.
- Each is spawned with `SpawnOptions::new(dir/.state/<file name>, <file name>)`, all at once in a `tokio::task::JoinSet` (no new dependency). A spawn error skips the file with a warning naming it.
- The spawned providers are then registered one by one, in file-name order. When an earlier file already registered the id, the later one is skipped with a warning and shut down.
- An external file replaces a built-in with the same id, with a warning. This happens before any sync can start, so no sync of the built-in is in flight.
- **Idle plugins stay resident.** Every loaded external plugin runs from startup to shutdown, even when its row is disabled: typically 5–15 MB each for a static binary. This is accepted for v1; the admin guide says to remove plugins that are not used. Lazy spawning is a follow-up.

`AppState` (`state.rs:10-22`) gains `providers: Arc<Providers>` and `feed_base: Option<FeedBase>`. In `cmd_serve`, right after the database is connected and migrated: `let feed_base = FeedBase::new(&config.base_url)` (`main` already set the global from the same value), the startup guard (above), then `Providers::start(&config, db.clone(), Providers::builtins()).await` with the same `Arc<Db>` that goes into `AppState.db`, then the two loops (below), then the listener.

`TestApp::with_config(json)`:
- uses `base_url = "http://rpodder.test"` unless `json` sets `base_url`;
- calls `own_feeds::set_feed_base(FeedBase::new("http://rpodder.test"))` every time, whatever `base_url` is;
- sets `AppState.feed_base = FeedBase::new(&config.base_url)`, so `{"base_url": ""}` gives a test with feeds off;
- builds `Providers::new(&config, vec![])`, and never calls `load_dir`. Tests 8 and 11 (external loading, installer) pass `{"providers_dir": <temp dir>}`, using the `TempDir` helper of `tests/episode_cache.rs:55`, which moves to `tests/mod.rs` so both files share it; they call `app.state.providers.load_dir(&app.state.db).await` themselves, and find the shell plugin at `concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/docker/fake-provider.sh")`;
- gains `TestApp::register(provider: Arc<dyn Provider>) -> Arc<Entry>`, which calls `register(…, Origin::BuiltIn)`.

### Plugin configuration: schema, versions and reconcile (`providers/config.rs`)

This follows existing patterns:
- the field list follows the `config` array of Stremio addon manifests (key, type, title, default, options, required) and Home Assistant's config-flow selectors, so a Svelte form renders it without a JSON Schema engine;
- the version follows Home Assistant's config entry `VERSION`;
- unlike Home Assistant, there is no plugin-side migration hook in v1: a renamed key loses its value and counts as a new field. An optional `migrate_config` call is a follow-up.

**Values per kind**, checked by `validate_value`:

| Kind | JSON value | Rules | Form control |
|---|---|---|---|
| `text` | string | ≤ 2048 chars; required: non-empty after trim | text input |
| `secret` | string | ≤ 4096 chars; required: non-empty | password input |
| `number` | number | finite | number input |
| `bool` | bool | none | checkbox |
| `select` | string | one of `options[].value` | select |
| `text_list` | array of strings | ≤ 500 items, each 1–2048 chars after trim; required: at least one item | textarea, one item per line; empty lines dropped |

A YouTube plugin, for example, declares `{"key":"channels","label":"Channels","kind":"text_list","required":true,"help":"One channel URL per line"}` and builds `podcasts` from that list.

**Reconcile** is a pure function:

```rust
pub struct Reconciled {
    pub config: serde_json::Map<String, serde_json::Value>,
    pub removed: Vec<String>,   // stored keys no longer in the schema
    pub invalid: Vec<String>,   // stored values that no longer fit their field
    pub breaking: Vec<String>,  // "<key>: needs a value"
}
pub fn reconcile(stored: &serde_json::Map<String, serde_json::Value>, fields: &[ConfigField]) -> Reconciled;
```

1. For each field, in order: a stored value that passes `validate_value` is kept. A stored value that does not is dropped and its key goes to `invalid`, and the field is treated as missing. A missing field takes its `default` when it has one; otherwise, if required, `"<key>: needs a value"` goes to `breaking`; otherwise it stays unset.
2. Stored keys not in `fields` go to `removed` and are dropped.

**Effective value.** `pub fn effective_config(stored: &serde_json::Map<String, serde_json::Value>, fields: &[ConfigField]) -> serde_json::Map<String, serde_json::Value>`, pure, in `providers/config.rs`: for each field, the stored value when it passes `validate_value`, else the field's `default` when it has one; otherwise the key is absent. Three places use it, so they cannot disagree: the sync (step 1 builds the plugin's `Config` from it), the PUT's `missing_config` check, and the `config` values in `AdminProvider` (secrets still `null`). A field with a default is therefore never missing, and a PUT `null` on it brings the default back.

At every registration (`register`, so at startup, install and update):
- when `row.plugin_version != describe.version` or `row.config_version != describe.config_version`, log at info `provider <id>: version <old> → <new>, config <old> → <new>`, with `none` for a first registration;
- log `removed` and `invalid` at info by key name, never with values;
- if `breaking` is not empty and the row is enabled: disable it with `disabled_reason = 'config_changed'` and `disabled_detail = breaking.join("; ")`, and log at warn `provider <id> disabled after an update: <detail>`. A row that is not enabled is left alone: a plugin nobody enabled is simply unconfigured, and enabling it is checked by the PUT;
- write the result with one `reconcile_provider` call, every time.

**Removal is permanent.** This follows the user's rule ("aggiunge/rimuove i campi"). It also holds when an external file with another schema replaces a built-in, and when Remove brings the built-in back: settings the other schema did not have are gone, and the admin enters them again. When Remove brings the built-in back, the same reconcile runs: if a required field of the built-in is now missing and the row is enabled, the row is disabled with `disabled_reason = 'config_changed'` (shown as `attention`), like after an update. The install API asks for an explicit confirmation before a GitHub plugin replaces a built-in (`replace_builtin`, see "HTTP API").

### The sync (`providers/sync.rs`)

```rust
/// Started by cmd_serve only when a feed base is set. Waits 30 s, then one cycle every 1800 s.
pub fn spawn(state: AppState);
pub async fn run_cycle(state: &AppState);
pub async fn sync_provider(state: &AppState, entry: Arc<Entry>, guard: OwnedMutexGuard<()>, all_due: bool)
    -> Result<SyncReport, SyncError>;
#[derive(Debug, Default, Serialize)]
pub struct SyncReport { pub podcasts: usize, pub podcasts_invalid: usize, pub episodes_new: usize,
    pub episodes_adopted: usize, pub episodes_skipped_no_media: usize, pub episodes_skipped_foreign: usize }
pub enum SyncError { NoBaseUrl, MissingConfig(Vec<String>), Provider(ProviderError), Db(AppError) }
// NoBaseUrl: state.feed_base is None. sync_provider checks it first, before step 1, and
// returns it without a call to the plugin or a write; its callers (run_cycle, Sync now,
// the PUT) already skip or answer 503 in that case, so only a direct call meets it.

/// True for Auth, Limited, Blocked, Timeout and Crashed: the service refuses the account
/// or the client, or the plugin hangs or dies, so every other call would fail the same way.
/// False for Unsupported, BadRequest, Internal and Incompatible.
fn ends_cycle(e: &ProviderError) -> bool;
```

`run_cycle` goes through `entries()` one after another. For each: it loads the row and skips it when it is not enabled, or when `health = 'auth'`. Credentials that were rejected are not retried every 30 min, so the provider account is not locked. A saved config or "Sync now" retries. It takes the lock with `providers.lock_current(&entry)` and skips the entry when that gives None, then calls `sync_provider(…, all_due = false)`. The cycle walks a snapshot, and one sync can take minutes, so by the time it reaches an entry an Update or Remove may have replaced it; that old `Entry`'s lock is free again and its process was shut down, and syncing it would respawn whatever file is now at `{dir}/{id}` and write a `crashed` health on the row of a healthy plugin. `lock_current` skips it instead; the next cycle syncs the new entry.

`sync_provider`:
1. **Config.** The sync reads the row once, with the lock held, and keeps `rev = row.settings_rev`; every `set_health` of this sync passes `Some(rev)` (see "A settings change during a sync" below). `Config` from `effective_config(row.config, entry.describe.config)`. When a required field is absent from it: `set_sync_result(now, "missing configuration: <keys>", None)` and `MissingConfig`.
2. **Check.** `check(config)`. On `Err(e)`: `set_health(e.kind(), e.detail())`, `set_sync_result(now, "<kind>: <detail>", None)`, and stop with `Provider(e)`. On `Ok`: `set_health("ok", None)`.
3. **Podcasts.** `podcasts(config)`. On `Err(e)`: `set_sync_result(now, "<kind>: <detail>", None)` and stop with `Provider(e)`, as in step 2; `set_health(e.kind(), e.detail())` only when `ends_cycle(&e)`, so the card shows rejected credentials, a rate limit, a block, a hung or a crashing plugin, and an `auth` health pauses the provider in `run_cycle` as after `check`. Other errors here leave the health `ok` from step 2. Only the first `MAX_PODCASTS_PER_PROVIDER = 2000` podcasts of the list are used, in the plugin's order; when there are more, one warning names the provider and how many were dropped (each listed podcast costs a few writes per cycle). For each podcast:
   - an id that is empty, longer than 128 chars, `.` or `..`, or has control characters is logged at warn with the provider and the id's length, and counted in `podcasts_invalid`. `.` and `..` are refused because `Url::path_segments_mut` would resolve them;
   - the other strings are cleaned with `clean_text` and `clean_url` (below);
   - `url = feed_base.feed_url(provider, p.id)`, already normalized;
   - `PodcastRepo::get_or_create_for_url(url)` (`repo.rs:171`, returns `(Podcast, bool)`), then `ProviderRepo::map_podcast(provider, p.id, podcast.id)`;
   - copy title, description, link, language, `logo_url = image` and author; recompute `compute_content_hash()`, and when it changed set `content_hash` and `updated_at = now` and call `PodcastRepo::update` (`repo.rs:191`);
   - remember `p.id` in `listed: HashSet<String>`;
   - a database error is kept as the first error, and the loop goes on.
4. **Episodes.** For each row of `provider_podcasts(provider)` whose `external_id` is in `listed` and that is due. Rows the provider no longer lists are left alone: they are not called, and their stored episodes stay.
   - a podcast is due when `last_synced_at` is NULL, or `all_due`, or `subscribers > 0` and `last_synced_at < now − 25 min`, or `last_synced_at < now − 24 h`;
   - `episodes(config, external_id, since)` with `since = None` when `full_read(last_synced_at, now, all_due)`, else `last_synced_at − 1 h`. The pure `full_read(last_synced: Option<DateTime<Utc>>, now: DateTime<Utc>, all_due: bool) -> bool` is true when `all_due`, when `last_synced` is None, or when `last_synced` falls on an earlier UTC day than `now` (the daily read; the user's decision). A subscribed podcast, read every 25 min, thus gets one full read with its first sync of each UTC day; an unsubscribed one, read every 24 h, always lands on a new day. "Sync now", enabling and the daily read are therefore full reads, which pick up edits to old episodes; the other reads of the day take only recent ones;
   - `subscribers` counts every subscriber, including one who lost access to the provider. Such a podcast stays on the 25-min cadence; this is accepted, since only an admin's change causes it (the user's decision);
   - `Err(e)` with `ends_cycle(&e)` (`Auth`, `Limited`, `Blocked`, `Timeout`, `Crashed`): keep the error, `set_health(e.kind(), e.detail())`, and **end this provider's cycle**. A hung plugin thus costs one timeout, not one per podcast, and credentials or a client the service refuses are not sent up to `MAX_PODCASTS_PER_PROVIDER` more requests. An `auth` health then pauses the provider in `run_cycle`, as after `check` (a login that works while the per-podcast calls are refused is treated like a failed login). Any other error (`BadRequest`, `Internal`, `Unsupported`, `Incompatible`): keep it and go to the next podcast. `last_synced_at` is not set, since the next `since` would then skip episodes never read, so the podcast stays due and is asked again in the next cycle, 30 min later: no more often than a podcast with subscribers, and at most `MAX_PODCASTS_PER_PROVIDER` calls per provider per cycle. The first error shows on the admin card (`last_sync_error`). This is accepted for v1; a per-podcast backoff is a follow-up;
   - map each episode to `rpodder_feed::ParsedEpisode`: `guid = e.guid.or(Some(e.id))`, `media_url = clean_url(e.media)`, title and description through `clean_text`, `link` through `clean_url`, the other fields one to one; drop those without media and count them;
   - `cap_episodes(&mut parsed, &label)` (`feed_updater.rs:52`, private today; it becomes `pub(crate)`), with `label = "<provider>/<external_id>"`;
   - `let stored = feed_updater::store_episodes(db, podcast.id, &parsed, &label, Foreign::AdoptFromPrivate)`;
   - `podcast.episode_count += stored.created + stored.adopted`. Provider podcasts only gain episodes, because removal is out of scope. The counters are disjoint where it matters: an adopted episode is never in `created`; it is in `updated` too when its metadata changed (`updated` counts every created or changed episode, as the existing loop does);
   - when `stored.updated + stored.adopted > 0`: `podcast.updated_at = now`, which the feed ETag uses;
   - `podcast.last_update = Some(now)`, `PodcastRepo::update`, `analysis::notify_podcast_updated(podcast.id)` (`analysis/mod.rs:142`, a plain `pub fn`) when `created + adopted > 0`, then, unless `stored.incomplete`, `set_podcast_synced(podcast.id, now)`;
   - when `stored.incomplete` (an episode could not be created or updated, or its adoption failed), the podcast keeps its `last_synced_at`, so it is asked again, with the same `since`, when it is next due (by the clock, the next cycle), and the episodes that failed are read again. The error `"<external_id>: some episodes could not be stored"` is kept as the first error when none came before, so the card shows it in `last_sync_error`. What was stored stays stored. An episode that fails every time keeps that podcast's `last_synced_at` frozen, so each read of it asks for the same `since` again; that costs one read of the podcast per cycle, bounded by its size, the same trade-off as the per-podcast errors above (a per-podcast backoff is the follow-up);
5. `set_sync_result(now, first error or None, Some(&serde_json::to_string(&report)))`, and return the report. The stored report is what the admin card shows (`last_sync_report`): how many episodes were skipped because another podcast owns them or because they have no media, and how many podcast ids were invalid. Steps 1 and 2 store None, since they read nothing.

**A settings change during a sync.** A PUT that lands while a sync runs adds 1 to `settings_rev` and, with `retry`, clears an `auth` health, but starts no sync, because the lock is busy ("Rules for PUT"). The running sync still uses the config it read, so a rejection of the old credentials must not pause the provider over the new ones: its `set_health(…, Some(rev))` writes only while the row's `settings_rev` is still `rev`, and is a no-op after the PUT. The new settings are then tried by the next `run_cycle`, within 30 min, or by Sync now. `set_sync_result` stays unconditional: it describes the sync that ran.

**Cleaning provider strings** (`providers/sync.rs`, pure, unit-tested):
- `clean_text(s, max)`: removes every `char::is_control()` character except `\n` and `\t`, and every character that `helpers::is_xml_char` refuses (U+FFFE and U+FFFF among them); then cuts at `max` chars. Titles, authors and languages: 1000; descriptions: 100 000.
- `clean_url(s) -> Option<String>`: `Some` only for a URL that parses, has scheme `http` or `https`, a host, and at most 2048 chars. An episode whose `media` fails it counts as having no media. An image or link that fails it becomes None.

**Episodes that belong to another podcast.** `episode_urls.url` is unique in the whole database (`migrations/sqlite/001_initial.up.sql:131`), and `EpisodeRepo::get_or_create_for_url` returns the episode that owns the URL, whatever podcast it belongs to (`sqlite.rs:930-940`). A provider returns the same mp3 URLs that a private feed such as ilpostapi already stored, so the sync applies the user's rule ("Prende quelli privati"):
The checks run in this order (the user's decision):
- the owner is another provider podcast (`provider_for_podcast(owner)` is Some): not touched, counted in `skipped_foreign` (below);
- the episode is a stub that no feed ever filled in: `guid`, `mimetype` and `released` are all NULL **and** `title` equals the URL that `store_episodes` passes to `get_or_create_for_url`, **and** it is older than `STUB_MIN_AGE` (5 min: `created_at < now − 5 min`). A feed read creates each new episode with that same signature (`get_or_create_for_url` inserts `title = url` and nothing else, `sqlite.rs:1008-1019`) and fills it in with a separate `EpisodeRepo::update` right after (`feed_updater.rs:346-376`); the age keeps a sync that runs between those two writes from taking a public feed's new episode. A younger stub goes on to the next checks: under a private podcast it is adopted by the private rule, under a public one it is skipped and counted in `skipped_foreign`, and the next full read (within a day) adopts it. A feed episode whose metadata update failed keeps the stub's shape until that feed's next successful read, and a provider that lists the same media URL meanwhile adopts it. That is the one way a public podcast can lose a feed episode to a provider; it needs a database error at the wrong moment and a URL both publish, and it is accepted. Both sides are normalized: the action upload stores `normalize_url(episode)` as URL and title, and `store_episodes` normalizes the media URL before the lookup (`feed_updater.rs:345`). An episode-action upload creates exactly that (`episodes.rs:174-190`, `sqlite.rs:990-1015`), under whatever podcast URL the client named. A real feed episode always gets its title from the feed, so it never matches. The stub is adopted, whatever its podcast, so a stub created before the first sync (by mistake or on purpose) cannot keep the episode out of the provider feed;
- otherwise, the owner has no `provider_podcasts` row (`provider_for_podcast(owner)` is None), and its **primary** URL looks private: adopted. `analysis::primary_url_is_private(db, owner)` is a new function next to `podcast_is_private` (`analysis/mod.rs:158`). Both read the podcast's URLs through one new private helper, `podcast_urls_ordered(db, podcast_id) -> Result<Vec<String>, AppError>`, which holds the two SQL branches `podcast_is_private` has today, with `ORDER BY "order"` added. `podcast_is_private` keeps applying `is_likely_private_url` to every URL; `primary_url_is_private` applies it to the first one, the lowest `order`. It is not `podcast_is_private`, which is true when *any* address is private: the dedup can add an alias to a podcast (see "Aliases"), and a tokened alias on a public podcast would make its episodes adoptable. The primary URL is the one the podcast was created with, since `add_url` appends after it (`max(order) + 1`, `sqlite.rs:388`);
- otherwise (the owner is a public podcast): the episode is not touched at all (no metadata update), it counts in `skipped_foreign`, and the sync logs at info `provider <id>/<external_id>: <n> episodes belong to another podcast`, with no URL.

A provider podcast owns only episodes from its own sync or from adoption: an upload that names it attaches only to episodes it already has (see "Call sites"). So the first check never meets a stub that a user created under a provider podcast, and a user with access cannot keep an episode out of another provider podcast that way.

Adoption is `ProviderRepo::adopt_episode(episode.id, podcast.id)`, after which the store goes on as for any episode (metadata update). It counts in `adopted`.

Adopted episodes keep their id, so play history, episode actions, cuts, fingerprints, analysis jobs and cache entries go with them. What stays behind, on purpose:
- `listening_skips` rows keep the old `podcast_id` (migration 013). They are history of what was skipped while listening to the old podcast;
- the old podcast's `analysis_podcasts` row, its subscriptions and its `subscription_changes` stay. The user's subscription to the old feed is theirs to remove;
- the old podcast's `episode_count` stays too high until its own feed is read again;
- **episode actions keep the `podcast_ref_url` they were uploaded with**, the old private feed's URL (the user's decision). The `?podcast=` filter of `download_episode_actions` already follows the episode's current podcast (`sqlite.rs:1281`), so filtering by the provider feed returns them; their `podcast` field still shows the old feed, which is what an app still subscribed to it knows. Each user sees only their own actions, so that URL reaches nobody else. `FeedLinks` leaves it unchanged, since it is not an own feed URL;
- **the `?podcast=` filter on the old feed URL** no longer returns the user's actions for moved episodes, because the filter follows the episode's current podcast (`sqlite.rs:1281`). An app that asks for the old feed's actions alone gets none for those episodes; a download without the filter still returns them, with the old URL in `podcast`. This is accepted, since AntennaPod and Kasts download actions with `since` and no podcast filter. Matching `podcast_ref_url` in the filter as well is a follow-up;
- **plays recorded before the move stay in the user's history.** `in_progress` and `positions` (`latest_plays_sql`), the history (`GET /api/2/history/{user}.json`, `admin.rs:864`) and favorites (`favorites.rs:44`) follow the episode's current podcast, so a user without provider access who played or starred the episode through the old feed still sees it there, with the provider's episode title, and with the provider podcast's title (and logo) in the views that show one. It is their own history of an episode they had; this is accepted, and the admin guide says so. The listening statistics route `GET /api/2/me/listening` (`routes/listening.rs`, uncommitted work on `am/rpodder` that reaches this branch when the two merge) falls under the same rule: it reads only the user's own `listening_skips` and shows the titles of the podcasts they name, which stay the old podcast's after a move (db test 6). It needs no access check, and the call-site grep at merge counts it as own history. New actions and chapters from them for that episode are dropped (see "Call sites"; the user's decision);
- **a stub seeded on purpose.** Before the provider's sync reaches an episode, a user without access can upload an episode action that names its exact audio URL under an ordinary podcast URL. That creates the stub described above, which the sync adopts, and the user's history then shows the provider's titles for it, as for a past play. This is accepted: the user already had the audio URL, which is the episode itself, and the titles add nothing to it. Once the episode belongs to the provider podcast, such an upload is dropped (`accept_episode`);
- **an analysis in flight.** `adopt_episode` moves the episode's `episode_fingerprints` and `analysis_jobs` rows once. A worker that had already claimed the job may still write the fingerprint or segments with the old `podcast_id`. This is accepted: it touches at most the episodes being analysed during that sync, and `rpodder analysis reanalyse --podcast <provider feed URL>` analyses the provider podcast again.

Its subscribers keep the old feed in their apps, which fetch it from its own server, not from rpodder. A subscriber of the old private feed who has no access to the provider no longer sees the moved episodes on the old podcast's page in the web UI, and segment, skip and cache requests for them give 404; their podcast apps are not affected.

**Re-reading the old feed.** When the updater reads the old private feed again (`Foreign::Share`), it meets the moved episodes under the provider podcast. `Share` leaves an episode alone when its owner has a `provider_podcasts` row, and counts it in `skipped_foreign`; it never updates it in place. Otherwise a forced re-read of the old feed would overwrite the provider's titles and descriptions.

**Refactor in `feed_updater.rs`.** The per-episode loop at lines 327-389 moves into:

```rust
pub(crate) enum Foreign { Share, AdoptFromPrivate }
pub(crate) struct StoredEpisodes { pub count: i64, pub updated: i64, pub created: i64,
    pub adopted: i64, pub skipped_foreign: i64,
    pub stored: Vec<Uuid>, pub enclosure_guids: Vec<String>, pub enclosure_links: Vec<String>, pub incomplete: bool }
pub(crate) async fn store_episodes(db: &Db, podcast_id: Uuid, episodes: &[ParsedEpisode], log_url: &str,
    foreign: Foreign) -> StoredEpisodes;
```

- `Foreign::Share` is today's loop with one check: when `episode.podcast_id != podcast_id` and `provider_for_podcast(episode.podcast_id)` is Some, the episode is skipped and counted in `skipped_foreign` (see "Re-reading the old feed"). Any other foreign episode is updated in place, as today. The check costs one indexed query, only for episodes owned by another podcast. `update_podcast_feed_body` passes `Share` and keeps its own `delete_superseded`, count and interval logic.
- `Foreign::AdoptFromPrivate` adds the rules above right after `get_or_create_for_url`, when `episode.podcast_id != podcast_id`. An error from `provider_for_podcast`, `primary_url_is_private` or `adopt_episode` is handled like a failed create: logged at warn with `log_url` (the label) and the error, the episode skipped, and `incomplete` set.
- The provider sync never calls `delete_superseded`, because an incremental read does not list every episode.

**Feed updater guard.** The first statement of `update_podcast_feed_with` (`feed_updater.rs:105`), which every entry point goes through (`update_podcast_feed` and `update_podcast_feed_forced` through `update_podcast_feed_inner`, and `reread_podcast_feed`), so not even its `find_by_url` runs for an own URL, becomes `if own_feeds::parse_own_feed(podcast_url).is_some() { return Ok(FeedOutcome::Skipped) }`. It runs before the podcast is found or created, so:
- no forced path creates a stub for an rpodder feed URL; these paths are `first_read`, `refresh_if_stale` and the admin single update;
- rpodder never fetches its own feeds.

`refresh_if_stale` (`feed_updater.rs:629`) starts with the same check on its `url`, which for a provider podcast is the canonical key the directory handlers looked it up with, and returns `PageRefresh::Fresh` before it touches `RECENT_PAGE_REFRESH` or spawns a task. Opening a provider podcast's page therefore costs no refresh bookkeeping; the sync alone keeps it up to date.

The background due query needs no SQL change: its URL filter at `:744` already drops private URLs.

**Aliases.** A podcast can hold several URLs (`podcast_urls`). In production only the dedup in `update_podcast_feed_body` (`feed_updater.rs:226-262`) adds one: when a fresh podcast's first episode URL already belongs to another podcast, it calls `PodcastRepo::add_url(canonical_id, podcast_url)`, moves the subscriptions (`SubscriptionRepo::migrate_podcast`) and deletes the fresh podcast. It now refuses to merge into a provider podcast. When `provider_for_podcast(canonical_id)` is Some, it logs at debug `podcast <fresh id> shares episodes with provider podcast <canonical id>; not merged` (no URL; at debug, because the line repeats each time that podcast is refreshed) and goes on as for any fresh podcast. Its store runs with `Foreign::Share`, which skips the provider's episodes, so that podcast stays empty in rpodder; podcast apps read the feed themselves. Without this refusal, anyone could publish a feed that lists the provider's mp3 URLs, subscribe to it, and reach the provider podcast through the alias. The reverse merge cannot happen, because the guard above means a provider podcast is never read as a fresh podcast. A provider podcast therefore has only its own feed URL, and access checks still go by podcast id (see "Route helpers"), so they would hold even if an alias existed.

### Route helpers (`crates/rpodder-server/src/routes/helpers.rs`)

```rust
/// Decides, for one upload request, which podcast URLs to store. Built once per request;
/// it remembers each verdict, so an upload of hundreds of episode actions for the same
/// podcast costs one lookup.
pub(crate) struct UploadGate { user_id: Uuid, seen: HashMap<String, Option<String>>, owners: HashMap<Uuid, bool> }
impl UploadGate {
    pub(crate) fn new(user_id: Uuid) -> Self;
    /// `key = podcast_key(raw)`, then `PodcastRepo::find_by_url(key)`. The podcast the URL
    /// resolves to decides, not the URL's shape:
    /// - a provider podcast (`provider_for_podcast` is Some): Some(key) when `key` is its own
    ///   feed URL and `user_can_access(provider, user_id)`; otherwise None. An alias of a
    ///   provider podcast is never accepted, even from a user with access;
    /// - any other podcast: Some(key);
    /// - no podcast: None for an own feed URL (only the sync creates provider podcasts),
    ///   Some(key) for any other URL (the caller creates the podcast as today).
    /// None means the caller drops the item silently. Err(500) only on a database error.
    pub(crate) async fn accept(&mut self, state: &AppState, raw: &str) -> Result<Option<String>, StatusCode>;
    /// For the episode an upload resolved to: true when `provider_for_podcast(podcast_id)`
    /// is None, or when the user may access that provider. Remembered per podcast id in
    /// `owners`. An episode URL is unique in the database, so the episode can belong to a
    /// provider podcast even when the podcast URL the client named is an ordinary one.
    pub(crate) async fn accept_episode(&mut self, state: &AppState, podcast_id: Uuid) -> Result<bool, StatusCode>;
}
/// Authenticated routes: Ok when `provider_for_podcast(podcast_id)` is None; otherwise
/// Err(404) unless `user_can_access(provider, user_id)`.
pub(crate) async fn require_podcast_access(state: &AppState, user_id: Uuid, podcast_id: Uuid) -> Result<(), StatusCode>;
/// Public routes: the same check, but the caller is identified only for a provider podcast,
/// with `authenticate(state, headers)` (`middleware/auth.rs:56`: session cookie, then Basic).
/// No user, an inactive one, or one without access gives Err(404). A read of any other
/// podcast makes no auth query and costs no password hash (`middleware/auth.rs:79-83`).
pub(crate) async fn require_podcast_read(state: &AppState, headers: &HeaderMap, podcast_id: Uuid) -> Result<(), StatusCode>;
/// The characters XML 1.0 allows: tab, LF, CR, U+0020–U+D7FF, U+E000–U+FFFD, U+10000 and up.
/// `xml_escape` and the sync's `clean_text` both call it.
pub(crate) fn is_xml_char(c: char) -> bool;

/// Puts the caller's token on own feed URLs in sync outputs.
pub(crate) struct FeedLinks { token: Option<String> }
impl FeedLinks {
    /// When `headers` has `X-Rpodder-Canonical-Feeds: 1` (sent by the web UI), returns a
    /// FeedLinks with no token and makes no query. Otherwise it looks at `urls` (every
    /// podcast URL the response will hold). Only when one of them is an own feed URL does
    /// it read the token, creating it on first use with `feed_token(user_id,
    /// &generate_token(), now)`. A user with no provider podcast causes no token query
    /// and no token row.
    pub(crate) async fn for_urls<'a>(state: &AppState, headers: &HeaderMap, user_id: Uuid,
        urls: impl IntoIterator<Item = &'a str>) -> Result<Self, StatusCode>;
    /// An own feed URL becomes `canonical(url)`, plus `"?token=" + token` when there is a
    /// token; any other URL is returned unchanged.
    pub(crate) fn link(&self, url: &str) -> String;
}
```

**The web UI reads canonical URLs.** It reads subscriptions through the same gpodder endpoints as the apps (`getSubscriptions`, `getAllSubscriptions` and `fetchSubscriptions` in `web/src/lib/api.ts`), and compares them with canonical URLs (the `/providers` "Subscribed" state, `holdings`, `podcast.json?url=`). The shared `request` helper (`api.ts:6`), which `strictRequest` (`:507`) and every other API call go through, therefore adds the header `X-Rpodder-Canonical-Feeds: 1`. The header can only remove a token from a response, never grant anything, so it needs no check. CORS does not apply to it: rpodder serves the web UI itself (and Vite proxies the API in development), so its requests are same-origin, and `CorsLayer::permissive()` (`main.rs:647`) would allow the header anyway. Podcast apps do not send it and get the tokened links.

The database stores own feed URLs only in canonical form, without a token: as `podcast_urls.url`, and as the `podcast_ref_url` of subscription changes and episode actions. `FeedLinks::link` adds the token on the way out.

The access rule, in one place: `ProviderRepo::user_can_access(provider_id, user_id)` is true if and only if the provider row has `enabled = true`, the user is active, and either `access = 'all'` or the user is in `provider_users`. Admins get no exception on reads: an admin who wants a provider's podcasts adds themselves. Admin routes under `/api/admin/*` are not filtered.

`generate_token` is `routes::auth::generate_token` (`auth.rs:98`), already `pub(crate)`. `xml_escape` moves from `subscriptions.rs:133` to `helpers.rs` as `pub(crate)`, for the feed route. It also escapes `'` as `&apos;` (today it escapes `& < > "`), and drops the characters XML 1.0 forbids (controls other than tab, LF and CR, and U+FFFE and U+FFFF), so no stored string, whatever its source, can break the feed or the OPML export. What XML 1.0 allows is defined once, in `is_xml_char` (above).

### Call sites

The list comes from `grep -n "normalize_url\|find_by_url\|find_by_id\|find_episode\|episode_access\|get_or_create_for_url" crates/rpodder-server/src/routes/*.rs` on 2026-12-02. The implementer reruns that grep first; a site the grep finds and this table lacks is a gap to fix, not to skip.

| Where | What it does | Change |
|---|---|---|
| `subscriptions.rs:320` `put_device_subscriptions` | stores the device's full set | one `UploadGate`, `accept` per URL. A URL `accept` refuses is not added; but when `podcast_key(url)` is already in the device's current set (`current_urls`, `:331`), it is kept in `new_urls`, so a user who lost access keeps the subscription, as "Auth & ownership" promises, and a full-set PUT never deletes it |
| `subscriptions.rs:412-413` `upload_subscription_changes` | add and remove lists | one `UploadGate`, `accept` for `add`; `podcast_key` for `remove`. `add_urls` and `remove_urls` stay the full `normalize_url` lists, and `update_urls` is computed from them before the loops, as today: stripping a token, or dropping an item, is never reported, and the zip at `:416` stays aligned. The gate runs inside each loop. The remove loop's `find_by_url` (`:428`) and its `propagate_to_sync_group` (`:438`) take the `podcast_key`. A `remove` of an own feed URL whose `own_feed_token` is Some and is not the user's current token (`user_by_feed_token(token)` is not this user: an old link after a reset, or another user's) is skipped in that loop before `find_by_url`, so the subscription stays and nothing is propagated. After a reset a client re-adds the feed with the new link and removes the old one, as the Providers page asks, in either order and in one request or two; both links have the same key, so without this rule the remove of the old link would delete the subscription the new link points to. A remove of the old link alone, from an app that never got the new one (the user unsubscribes there before re-adding the feed), is skipped too: rpodder cannot tell it from the second half of a re-add, since both links have the same key and `subscribe` records nothing for a subscription that already exists (`ON CONFLICT … DO NOTHING`). The subscription then stays on that device, the web UI shows it as subscribed and the sync group keeps it, until the user unsubscribes in the web UI, whose `remove` carries the canonical URL (`webDevice.ts`, `unsubscribe`, on every device that holds it). Nothing is deleted, and an app that later downloads everything (`since=0`) gets it back with the new link. This is accepted: it needs a reset, an app that still holds the old link, and an unsubscribe in that app before the re-add; the opposite rule would delete the subscription in the ordinary re-add. The reset confirmation says so (below), and server test 4 covers it. A full-set `PUT` needs no rule: a set that holds either link keeps the subscription. The add loop's `get_or_create_for_url`, `subscribe` (`:452`) and `propagate_to_sync_group` (`:462`) take the key `accept` returned, so the other devices of a sync group store the canonical URL too; a refused `add` is skipped before any of them |
| `episodes.rs:174` `upload_episode_actions` | podcast of each action | one `UploadGate` per request, `accept` per action; the action is dropped when it returns None. Its `podcast_ref_url` is the returned key. When the key is an own feed URL (a provider podcast), the episode comes from `EpisodeRepo::find_by_url(podcast.id, normalize_url(episode))` instead of `get_or_create_for_url`, and an unknown episode drops the action: uploads never create an episode under a provider podcast. Otherwise `get_or_create_for_url` as today, and the action is also dropped when `accept_episode(episode.podcast_id)` is false (the user's decision) |
| `lists.rs:212` (list upload) | stores URLs in a public list | own feed URLs are always dropped: public lists never hold provider podcasts |
| `subscriptions.rs:691` `holdings ?podcast=` | filter on the user's own subscriptions | `podcast_key` (`download_subscription_changes` has no podcast filter) |
| `episodes.rs:324` `download_episode_actions ?podcast=` and `:476` `positions` | filters on the user's own data | `podcast_key` |
| `directory.rs:243/252` `podcast_data`, `:321/331/356` `podcast_episodes`, `:553/559` `episode_data` | reads by URL | `podcast_key` for the lookup. A podcast that `find_by_url` finds passes `require_podcast_read(&state, &headers, podcast.id)` before `needs_fetch`, `refresh_if_stale` or anything else; `needs_fetch`, `first_read` and `refresh_if_stale` get the key, never the raw input, so a token never reaches their log lines (`first_read` logs its `url` at `warn!` and `error!`, `feed_updater.rs:689-707`). An own feed URL that `find_by_url` does not find (a mistyped id, a podcast that no longer exists) answers 404 before `needs_fetch`, so `first_read` never sees an unknown own URL. A provider podcast that `find_by_url` finds can still reach `first_read(key)` (`needs_fetch` is true while `last_update` is None and the description empty); the updater guard then answers `Skipped` at once, with no fetch, and the key carries no token. The podcasts `first_read` creates are ordinary ones and need no read check |
| `chapters.rs:99` (read), `:169` and `:214` (uploads) | reads and uploads chapters by URL, today with the raw URL; the routes are authenticated | read: `podcast_key`; once `find_by_url` finds the podcast, `require_podcast_access(user, podcast.id)`. Under a provider podcast the episode comes from `EpisodeRepo::find_by_url` (unknown: 404); elsewhere from `get_or_create_for_url` as today, followed by `require_podcast_access(user, episode.podcast_id)` (404). Uploads: one `UploadGate`; an item is dropped when `accept` returns None. Under a provider podcast only an existing episode (`find_by_url`) takes it; elsewhere it is dropped when `accept_episode(episode.podcast_id)` is false |
| `segments.rs:477-494` `find_episode` | shared by `segments.rs:171`, `cache.rs:209` and `:299`, `skips.rs:88`, `analysis_requests.rs:115` | `podcast_key` for the lookup; once the podcast is found, `require_podcast_access(state, user_id, podcast.id)` inside the helper, before its existing private-feed subscriber check |
| `segments.rs:512` `episode_access` | shared by `cache.rs:339` | `require_podcast_access` inside the helper |
| `segment_reports.rs:65` | episode by segment id | `require_podcast_access` |
| `analysis_admin.rs:81`, `admin.rs:694` | admin tools by URL | `podcast_key` only |

Not changed: `propagate_to_sync_group` itself (`helpers.rs:75`), whose two callers above now pass the key, and the copy made when devices join a sync group (`routes/sync.rs:240-280`, `subscribe` with a stored `ref_url`), because it only copies URLs already stored in canonical form between one user's own devices, and every output that returns them goes through `FeedLinks`. Also not changed, because they handle episode URLs or no podcast URL at all: `directory.rs:396`, `segments.rs:489` and `:553`, `episodes.rs:178`, `cache.rs:242`, `settings.rs`, `favorites.rs` (its response has the episode's web `link` and no podcast URL).

Sync outputs that pass podcast URLs through `FeedLinks`. Each handler gains a `headers: HeaderMap` extractor, builds its URL list as today, calls `FeedLinks::for_urls` once with every podcast URL it is about to return, and maps each one through `link` before rendering:
- `get_device_subscriptions` (`subscriptions.rs:264`): the `(url, title)` pairs that `feeds_with_titles` (`:233`) returns; each url goes through `link` before `respond_urls` renders json, txt or opml (`urls_to_opml`, `:78`). `feeds_with_titles` compares titles with the stored canonical `ref_url`, so it runs unchanged before the mapping;
- `get_user_subscriptions` (`:364`): the same;
- `download_subscription_changes` (`:521`): every string in `add` and `remove`;
- `combined_updates`: the `url` of each podcast object in `add`, the URLs in `remove` (and `rem`), and the `podcast_url` of each `EpisodeUpdate` in `updates`, which since 2026.12.0 lists the new episodes of the device's podcasts, as mygpo does;
- `download_episode_actions` (`episodes.rs:284`): the `podcast` field of each `EpisodeActionResponse` (`:366`, from `podcast_ref_url`); `episode` is unchanged.

Web-UI outputs keep the canonical URL, with or without the header, because the browser authenticates with its session: `in_progress`, `positions`, `podcast.json`, `episodes.json`, `holdings` (`subscriptions.rs:671`, its `urls`), `/api/2/me/upgrades` (`admin.rs:767`), the `podcast_url` of the history (`admin.rs:864`, the stored `podcast_ref_url`) and the `url` of `/api/2/me/providers`. Two of them need care:
- `podcast.json` and `episodes.json` echo the caller's input as the podcast `url` (`podcast_to_response(podcast, &params.url)`, `directory.rs:262` and `:417`), and `episode.json` echoes it as `podcast_url` (`podcast_url: params.podcast`, `directory.rs:576`). The three now pass `echo_url(&raw, &key)`, a pure helper in `directory.rs`: it returns `key` (the canonical URL, without a token) when `parse_own_feed(&key)` is Some, and `raw` unchanged otherwise. A tokened input is never sent back, and an ordinary podcast keeps echoing exactly what the client sent (a trailing slash, an upper-case host or an empty fragment included), as today. Server test 6 covers both;
- `subscription_upgrades` (`admin.rs:767`) reads the stored canonical `ref_url` and looks for an `https://` twin in `podcast_urls`. An own feed URL could have one only if the base changed scheme, which the startup guard and `rebase` rule out, so it needs no change.

### The feed route (`providers/feed.rs`)

`GET /feeds/{provider}/{feed}` sits in the `public` router (`main.rs:583-604`), because it authenticates on its own. axum's `Path` has already percent-decoded both segments, and the handler does not decode again.

1. `state.feed_base` None: 404. `feed` must end in `.xml`; the rest is `external_id`. Otherwise 404.
2. **The user**:
   - when the query has `token`: `ProviderRepo::user_by_feed_token`, and nothing else. An unknown token is 401 even if the request also carries a session or Basic credentials, so a stale link fails visibly;
   - without `token`: `middleware::auth::authenticate(state, headers)` (session cookie, then Basic). Basic costs one password hash per feed poll; the docs recommend the token link.

   No user, or an inactive one: **401** with `WWW-Authenticate: Basic realm="rpodder"`.
3. `user_can_access(provider, user.id)` false, which includes an unknown provider: **403**.
4. `canonical = feed_base.feed_url(provider, external_id)`; `PodcastRepo::find_by_url(canonical)` None: **404**.
5. **ETag** `W/"<podcast.updated_at in Unix microseconds>-<podcast.episode_count>"`: microseconds, which both databases keep, so two syncs within one second give different tags. When `If-None-Match` matches: **304**. HEAD is answered by axum's `get` routing, with the same headers and no body.
6. `EpisodeRepo::list_for_podcast(podcast.id, MAX_EPISODES_PER_FEED as i64, 0)` (`feed_updater.rs:49`, 5000, the same cap the store applies), keeping only episodes with a `guid`. The sync always sets one; episodes that an action upload created have none and never appear. The feed keeps the SQL order, which is the same on both databases: `released DESC, created_at DESC, id DESC` (`sqlite.rs:1089`, where NULL sorts lowest and so comes last under `DESC`; `postgres.rs:996` says `NULLS LAST`), so undated episodes come last. Then `EpisodeRepo::primary_urls(&ids)`; an episode without a primary URL is left out.
7. **200** with `Content-Type: application/rss+xml; charset=utf-8`, `Cache-Control: private, max-age=300`, the `ETag`, and a hand-written RSS 2.0 body (no new dependency), escaped with `xml_escape`:
   - `rss version="2.0"` with `xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"`;
   - `channel`: `title`, `link` (the podcast's link, or else the canonical URL), `description`, `language` when set, `itunes:author` when set, `itunes:image href` and `image` (url, title, link) when there is a logo;
   - each `item`: `title`, `guid isPermaLink="false"`, `link` when set, `description`, `pubDate` (RFC 2822) when released is set, `enclosure url length type` (filesize or 0, mimetype or `audio/mpeg`), and `itunes:duration` in seconds when set.

The body is the same for every user: it holds no token. The request span logs only method and path (`main.rs:662`), so tokens never reach rpodder's logs. A reverse proxy in front may log query strings; the admin guide says so, and that Basic Auth avoids it for clients that support it.

### HTTP API

Bodies are JSON. Errors are `{"error":"<code>","message":"<text>"}`: `error` is a machine code, `message` the text for people. This is the rule for new endpoints (the user's decision); `cache.rs`, which puts text in `error`, is left as it is. The 422 codes `invalid_value`, `missing_config` and `unknown_field` add `"fields": [key, …]`, the config keys they are about, so the form can show each message under its field.

**Admin**, in the `admin` router (`main.rs:524-580`); handlers in `routes/providers.rs`. `{id}` routes are registered after the two static paths.

| Method and path | Body | Result |
|---|---|---|
| `GET /api/admin/providers` | none | `AdminProviders` |
| `PUT /api/admin/providers/{id}` | `{"enabled"?: bool, "access"?: "all"\|"users", "users"?: [username], "config"?: {key: value\|null}}` | 200 `AdminProvider`. 404 when no row has this id. 409 `not_loaded` when the plugin is missing and the body has `config` or `enabled: true`. 422 `unknown_user`, `unknown_field`, `invalid_value` or `missing_config` |
| `POST /api/admin/providers/{id}/sync` | none | 202 `AdminProvider` with `syncing: true`: the handler takes the lock with `providers.lock_current(&entry)` and passes the guard to the spawned `sync_provider(…, all_due = true)` (a full read). 404 no row. 409 `not_loaded`, `disabled` (row not enabled) or `busy` (`lock_current` gave None: the lock is held, or an Update or Remove just replaced the entry). 503 `no_base_url` when `state.feed_base` is None |
| `POST /api/admin/providers/install` | `{"repo": "owner/name", "accept": true, "replace_builtin"?: bool}` | 200 `AdminProvider`. 400 `accept_required` or `invalid_repo`. 404 `release_not_found`. 409 `busy` or `replaces_builtin` (the plugin's id is a built-in's and `replace_builtin` is not true; the message names the built-in and says that settings the new plugin does not declare are deleted). 422 `no_asset` (the message names the expected asset), `no_digest`, `checksum_mismatch`, `incompatible` or `id_conflict`. 429 `github_rate_limited`. 502 `github_error` or `download_failed` |
| `POST /api/admin/providers/{id}/update` | none | Like install, from the stored repo; the new binary must report the same id. 409 `not_installed` when the row has no repo; 409 `busy` while that provider syncs |
| `DELETE /api/admin/providers/{id}` | none | 204: takes the entry's `sync_lock` (`try_lock_owned`; busy gives 409 `busy`), stops the process, deletes the file and `{dir}/.state/<file name>/`, clears `install_repo`, `install_tag`, `latest_tag` and `latest_checked_at` (`set_install(id, None, None, now)`), keeps the row and the mappings, and registers the built-in with the same id again if there is one (its reconcile may disable the row, see "Reconcile"). 409 `builtin` for a built-in entry, `not_loaded` when the plugin is missing |
| `POST /api/admin/providers/check-updates` | none | 200 `{"check": UpdateCheck, "list": AdminProviders}`: runs `install::check_updates` now under `update_check_lock` (`try_lock`; held gives 409 `busy`). Failures are in `check.failed` / `check.error` with a 200 |
| `PUT /api/admin/providers/github-token` | `{"token": string\|null}` | 204. Stored in `instance_settings` under `state.github_token` as a JSON string through `InstanceSettingsRepo::apply_settings` (a removal when null). Read with `settings::all_settings` (`settings.rs:343`, private today; it becomes `pub(crate)`). `LiveSettings::load` already skips `state.*` keys (`settings.rs:324-330`). It takes the place of `RPODDER_GITHUB_TOKEN` (`AppConfig::github_token`); a removal goes back to it. A value that is not visible ASCII after trimming gives 400 `invalid_token` (`config::clean_token`) |

```jsonc
// AdminProviders
{ "feeds_enabled": true,                 // state.feed_base.is_some()
  "dir": "./data/providers",
  "github_token_source": null,            // "saved" | "environment" | null; never the token
  "github_token_env": false,              // RPODDER_GITHUB_TOKEN is set
  "providers": [AdminProvider] }          // every row, sorted by id

// AdminProvider
{ "id": "ilpost",
  "name": "Il Post",                     // the id when the plugin is missing
  "version": "0.1.0" | null,             // null when missing
  "origin": "builtin" | "file" | "github" | "missing",
  "repo": "thekoma/rpodder-provider-ilpost" | null,
  "installed_tag": "v0.1.0" | null,
  "latest_tag": "v0.2.0" | null,
  "latest_checked_at": "2026-12-05T10:00:00Z" | null,  // the last successful release read
  "update_available": false,             // latest_tag and installed_tag both set and different
  "process": "running" | "down" | null,  // null unless external
  "process_message": string | null,      // Down's last_error
  "config_version": 1 | null,
  "enabled": false, "access": "all", "users": ["alice"],
  "attention": {"reason": "config_changed", "detail": "channels: needs a value"} | null,
  "config_fields": [ConfigField],        // [] when missing
  "config": {"email": "a@b.c", "password": null},   // one key per schema field, from effective_config; a secret is always null.
                                                    // A value has its kind's JSON type: string (text, select),
                                                    // number, boolean, array of strings (text_list); unset is null.
                                                    // {} when missing: without a schema rpodder cannot
                                                    // tell which stored values are secrets
  "secrets_set": ["password"],           // [] when missing
  "health": {"status": "ok", "message": null, "checked_at": "…"} | null,
  "syncing": false,                      // the entry's sync_lock is held; false when missing
  "last_sync_at": "…" | null, "last_sync_error": string | null,
  "last_sync_report": {"podcasts": 63, "podcasts_invalid": 0, "episodes_new": 12, "episodes_adopted": 0,
                       "episodes_skipped_no_media": 0, "episodes_skipped_foreign": 3} | null,
                                         // the stored SyncReport, read back as a serde_json::Value (SyncReport derives only Serialize); null before a sync reached step 5,
                                         // or when the stored text does not parse
  "podcasts": 63 }                       // this provider's provider_podcasts rows, listed or not
```

`syncing` is `entry.sync_lock.try_lock().is_err()`, read when the response is built. It is true while any sync of that provider runs: the 30-min cycle, Sync now, or one a PUT started.

- `origin`: `builtin` for a built-in entry; for an external one, `github` when the row has `install_repo`, else `file`; `missing` for a row with no entry.
- `health.status` is `ok` or a `ProviderError::kind()`.
- `attention` is present exactly when `disabled_reason` is set. A successful PUT clears it, whether the plugin is saved enabled or not (the admin has seen the notice).
- `users` holds usernames. The handler calls `UserRepo::list_all()` (`repo.rs:35`) once per request and maps the ids from `provider_users` to usernames. A PUT maps the given usernames back to ids with the same list, comparing them case-insensitively as the `{username}` path segment is; a name not in it gives 422 `unknown_user`.

**Errors from inside the handlers**, so every path has one status:

| Source | Status and code |
|---|---|
| Any repo call returns `AppError` (`RegisterError::Db` included) | 500 `internal`; the log has the error, the response a generic message |
| `ProcessProvider::spawn` fails with `Incompatible`, `Crashed` or `Timeout` (install step 6 or 10) | 422 `incompatible`, with the error's text |
| `RegisterError::Invalid` | 422 `incompatible` |
| `RegisterError::Shadowed` | cannot happen in a handler: it only arises when a built-in is registered over an external entry, and DELETE unregisters the external entry first. Mapped to 500 `internal` if it ever does |
| The id checks of install step 7 | 422 `id_conflict` |
| An I/O error writing, renaming or deleting a file in `dir` | 502 `download_failed`, naming the operation |

**Rules for PUT:**
- A key missing from `config` is unchanged.
- For a `secret`, `null` leaves it unchanged, `""` clears it, and any other string sets it. For the other kinds, `null` unsets the stored value (a field with a default then takes the default, see "Effective value"), and any other value must pass `validate_value`, else 422 `invalid_value` naming the key.
- A key not in the schema: 422 `unknown_field`. `users` replaces the whole list, whatever `access` is; an unknown username: 422 `unknown_user`. With `access = "all"` the stored list is kept, unused, and applies again when `access` goes back to `"users"` (the user's decision).
- When the result is `enabled = true` and a required field is absent from `effective_config` of the patched config: 422 `missing_config`, naming the keys. This covers re-enabling after a breaking update.
- `retry` is true when the PUT turns `enabled` from false to true, or when its `config` holds at least one key (the web UI sends only the keys that changed, `formToConfig`). An edit of `access` or `users` alone, or a Save with nothing changed, has `retry` false.
- `update_provider_settings(id, settings, clear_auth = retry, now)` writes the row and the user list in one transaction. It clears `disabled_reason` and `disabled_detail`, and, when the result is `enabled = true` and `clear_auth`, an `auth` health. Rejected credentials are thus sent to the service again only when the admin changes the config, enables the plugin again or presses Sync now; editing the access list does not lift the `auth` skip of `run_cycle`.
- After the write, when `retry` is true, the result is `enabled = true` and `state.feed_base` is set, the handler takes the lock with `providers.lock_current(&entry)` and, when it gets it, spawns `sync_provider` with the guard: with `all_due = true` when `enabled` went from false to true, else with `all_due = false`. With `retry` false no sync is spawned. The lock is taken before the response is built, so the returned `AdminProvider` already has `syncing: true`. When the lock is busy, nothing is spawned and the PUT still succeeds. Fixed credentials therefore show their health within seconds.

**User**, in the `authenticated` router (`main.rs:402-519`):

| Method and path | Result |
|---|---|
| `GET /api/2/me/providers` | Since 2026.12.1-rc.2 (docs/specs/providers-tessere.md), one card per provider: `[{"id", "name", "icon_url", "adds_pages", "total", "followed", "strip"}]`, for the ids from `accessible_providers(user)`. Podcasts come from `provider_podcasts(id)` and one `PodcastRepo::find_by_ids` call for all their ids (see "Data & migrations"), in catalogue order. `followed` lists the podcasts whose id is among the `podcast_id`s of one `SubscriptionRepo::list_for_user` call (`Subscription`, `types.rs:161`), so the URL the subscription was made with, tokened or not, does not matter; each has `url` (canonical) and `feed_url` (plus the user's token). The catalogue itself is paged by `GET /api/2/me/providers/{id}/podcasts`, and `GET /api/2/me/providers/{id}/icon` serves the plugin's icon |
| `POST /api/2/me/feed-token` | `rotate_feed_token(user, generate_token())`; returns `{"token": "…"}` |
| `GET /api/2/me` (exists, `admin.rs:741`) | gains `"providers": !accessible_providers(user).is_empty()` |

### GitHub installer (`providers/install.rs`)

```rust
pub enum InstallError {
    InvalidRepo,               // 400 invalid_repo
    ReleaseNotFound,           // 404 release_not_found
    Busy,                      // 409 busy
    ReplacesBuiltin(String),   // 409 replaces_builtin; the built-in's name
    NotInstalled,              // 409 not_installed (update of a row without a repo)
    NoAsset(String),           // 422 no_asset; the expected asset name
    NoDigest,                  // 422 no_digest
    ChecksumMismatch,          // 422 checksum_mismatch
    Incompatible(String),      // 422 incompatible
    IdConflict(String),        // 422 id_conflict
    GithubRateLimited,         // 429 github_rate_limited
    GithubError(String),       // 502 github_error
    DownloadFailed(String),    // 502 download_failed
    Internal(AppError),        // 500 internal
}
```

Each variant gives the status and code in its comment; the message is the text given in "HTTP API" or the variant's string. `accept_required` is not a variant: the handler answers 400 `accept_required` itself, before it calls `install`, when `accept` is not true.

`install(state, repo: &str, expect_id: Option<&str>) -> Result<Arc<Entry>, InstallError>` holds `install_lock` (`try_lock`; busy gives 409 `busy`):

1. `repo` must match `^[A-Za-z0-9-]{1,39}/[A-Za-z0-9._-]{1,100}$`.
2. `GET {github_api}/repos/{repo}/releases/latest` with `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, `User-Agent: rpodder/<version>`, and `Authorization: Bearer <token>` when a token is saved or set in `RPODDER_GITHUB_TOKEN`. The token is read at each install, update and `check_updates` by `install::github_token`: the saved one (`settings::all_settings`, `settings.rs:343`, key `state.github_token`, a JSON string), else `config.github_token`; there is no cache. A 401 when a token was sent gives `github_error` with a message that says to check the token. A plain `reqwest::Client`, built once per `install` call with a 10 s connect timeout and the redirect policy of step 4; this request has a 30 s timeout. `github_api` comes from the environment, never from a request. 404 gives `release_not_found`; 403 or 429 with `x-ratelimit-remaining: 0` gives `github_rate_limited`; any other non-2xx gives `github_error`. Parse `tag_name` and `assets[].{name, browser_download_url, size, digest}`.
3. `name = repo`'s part after the slash. The asset is `{name}-{OS}-{ARCH}`. Missing, or `size > 100 MiB`: `no_asset`. `digest` missing or not `sha256:<64 hex>`: `no_digest`.
4. Download `browser_download_url` with the client of step 2, which honours `HTTPS_PROXY` (`MediaFetcher` does not; the user's decision), with a 300 s timeout and no `Authorization` header: assets of public repos need none, so the token never leaves the API call of step 2.
   - One predicate guards every URL: `allowed(url)` is true when the scheme is `https`, or when scheme, host and port equal those of `RPODDER_PROVIDERS_GITHUB_API`. The first URL must also have host `github.com` or the API's host (the user's decision); a URL that fails gives `download_failed` before any request.
   - The client's redirect policy (`reqwest::redirect::Policy::custom`) follows at most 5 hops and refuses a hop that fails `allowed`. GitHub redirects to its object storage over https.
   - The body is streamed with `Response::chunk()` into `{dir}/.download-<uuid v7>` while a `sha2::Sha256` (already a dependency of rpodder-server) hashes it. A running total above 100 MiB stops it with `download_failed`; a `Content-Length` above it only stops it earlier. The file is flushed and closed before step 6.
   - The installer test serves the release JSON and the asset from one mock on `http://127.0.0.1:<port>`, set as `RPODDER_PROVIDERS_GITHUB_API`, so the download is on the API's own origin.
5. The SHA-256 from step 4, as lowercase hex, must equal the digest, else delete the file and `checksum_mismatch`.
6. `chmod 0755`. `ProcessProvider::spawn(tmp, SpawnOptions::new({dir}/.state/.download-<uuid>, …))`, read `describe`, `shutdown()`, delete that temporary state dir. A spawn error gives `incompatible`.
7. **Conflicts:**
   - `expect_id` set and different: `id_conflict`;
   - the id is an external entry whose row has another `install_repo`: `id_conflict`, "id X is installed from owner/other";
   - the id is an external entry with no `install_repo` (a hand-placed file): `id_conflict`, "a file in the providers directory already provides X; remove it first";
   - `{dir}/{id}` exists, is not the `path` of the external entry with this id, and the `providers` row for this id does not have `install_repo` equal to this repo (a hand-placed file named like the id that provides another plugin, or that failed to load): `id_conflict`, "a file named X is already in the providers directory; rename or remove it first". The step 10 rename and the `.state/{id}` directory would otherwise take over that file's place and state. When the row does name this repo, the file is this repo's own and is replaced: that is the state after a swap whose start failed in step 10, or after a plugin of this repo stopped loading at startup (a contract bump in a new rpodder, say), and Update is how the admin repairs both;
   - the id is a built-in entry: 409 `replaces_builtin` unless the request had `replace_builtin: true`; then the plugin replaces the built-in, with a warning in the log;
   - the same repo again counts as an update.
8. **Lock.** When an entry with this id exists, take its `sync_lock` (`try_lock_owned`; busy gives 409 `busy`, and the temporary file is deleted), so no call is in flight from here on.
9. **Persist** `ensure_provider(id)`, `set_install(id, Some(repo), Some(tag))` and `set_latest(id, tag, now)`, before the swap. If the swap then fails, the row already names this repo, so Update works and the next Install of the same repo counts as an update (step 7), not as a conflict with a hand-placed file. A database error here deletes the temporary file and returns 500 `internal`; nothing was swapped.
10. **Swap**:
   - shut down the old process, if any;
   - rename tmp to `{dir}/{id}`, which atomically replaces the old file;
   - `ProcessProvider::spawn({dir}/{id}, SpawnOptions::new({dir}/.state/{id}, id))`, then `register(External)`.

   Step 6 already started this exact file, so a failure here is not expected. If it happens anyway, the error is returned (422 `incompatible`, or 500 for a database error), the old entry is unregistered, and the card shows the plugin as not loaded until the admin presses Update or installs again. There is no rollback to the old file.

Every failure deletes the temporary file. `update(state, id)` is `install(state, row.install_repo, Some(id))`.

`check_updates(state)`: for each row with `install_repo`, run step 2 and `set_latest(id, tag_name, now)`, and log at info "provider <id>: update available <tag>" when it differs from `install_tag`. One repo's failure is logged, and the next is tried.

`spawn_update_loop(state)`, started from `cmd_serve`: wait 60 s, then loop over `check_updates` and a sleep of `providers_update_check_hours × 3600 s`.

### Config

New `AppConfig` fields (`config.rs`), parsed like `analysis_daily_mb`; the CLAUDE.md table and `docs/src/getting-started/configuration.md` are updated:

| Env var | Field | Default | Notes |
|---|---|---|---|
| `RPODDER_PROVIDERS_DIR` | `providers_dir: String` | `./data/providers` | External plugin files. In the image this is `/app/data/providers`, created by the Dockerfile and owned by the `rpodder` user. It persists on `sqlite-data` (sqlite profile) or `providers-data` (release profile), and the Helm chart sets it to `/app/data/providers`, on `persistence.data` or `persistence.plugins`; a deployment without a volume there loses installed plugins when the container is recreated, and the admin guide says so. Created at startup with `create_dir_all` when missing |
| `RPODDER_PROVIDERS_GITHUB_API` | `providers_github_api: String` | `https://api.github.com` | For tests |
| `RPODDER_GITHUB_TOKEN` | `github_token: String` | empty | Token for installs and update checks. Trimmed at load, and dropped with a warning when it holds spaces or control characters. A token saved in Settings → Server (`state.github_token`) takes its place. Never logged or returned |
| `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS` | `providers_update_check_hours: u64` | `12` | Clamped to 1–168. Environment or config file, like every `AppConfig` field; not editable in Settings → Server |

`RPODDER_BASE_URL` (field `base_url`, `config.rs:30`, default empty) becomes necessary for provider feeds. When it is empty, startup logs `providers: RPODDER_BASE_URL is not set, provider feeds are off`. The registry still loads, so admins see and configure the plugins, but the sync loop does not start and `feeds_enabled` is false.

## UX flow

### Admin: built-in Il Post

1. A new **Providers** section (`#providers-heading`) comes after Episode cache in /admin. When `feeds_enabled` is false, it shows a banner: "Set RPODDER_BASE_URL to serve provider feeds."
2. The Il Post card shows the name, `ilpost · 0.1.0 · Built in`, a health dot (grey when never checked), "Disabled", and Access "All users".
3. The admin fills in Email and Password. Once a secret is stored, its input's placeholder reads "Saved, leave empty to keep".
4. The admin ticks **Enabled** and presses **Save**: `PUT`, and the sync starts. The card has one **Save**, which sends `enabled`, `access`, `users` and the changed `config` keys (from `formToConfig`) together. While the returned or polled `AdminProvider` has `syncing: true`, the card shows "Syncing…" and polls `GET /api/admin/providers` every 3 s; it stops when `syncing` is false, or after 2 min, when it shows "Still syncing; reload later".
5. The card then shows health "OK", "63 podcasts" and "Last sync: 2 min ago", or the error, such as "Credentials rejected: invalid credentials". Health labels: `ok` "OK", `auth` "Credentials rejected", `limited` "Rate limited", `blocked` "Blocked", `timeout` "Timed out", `crashed` "Plugin crashed", anything else "Error". When `last_sync_report` counts skipped episodes, the card adds one line each: "3 episodes skipped: another podcast already has them" (`episodes_skipped_foreign`), "2 episodes skipped: no audio" (`episodes_skipped_no_media`), and "1 podcast skipped: invalid id" (`podcasts_invalid`).
6. **Access**: an "All users" / "Only these users" radio. "Only these users" shows a checkbox list of users from `getAdminUsers`. The same **Save** applies it.
7. **Sync now** sends `POST …/sync`.
8. **The form follows the plugin's schema**: each field gets the control from the kind table, its label and help, and `*` when required. Errors from `PUT` (`invalid_value`, `missing_config`, `unknown_field`) appear under each field in their `fields` list.
9. **After a breaking update**, the card shows a warning strip in the danger colour: "Disabled after the update to 0.3.0: channels: needs a value. Fill it in and enable the plugin again." It goes away after a successful `PUT` with `enabled: true`.
10. **A missing plugin** (its file was removed by hand): the card shows "Plugin not loaded. Its podcasts and feeds stay, but stop updating until it is installed again." Only Enabled (off) and Access can be changed.

### Admin: a GitHub plugin

1. Under the cards, **Install from GitHub** has:
   - an `owner/repo` field;
   - a required checkbox: "I install this plugin at my own risk. A plugin runs with rpodder's permissions, and I am responsible for the terms of the service it connects to.";
   - **Install**.
2. On success, the new card shows `From owner/repo @ v1.0.0`; on error, the API message is shown inline.
3. When install answers 409 `replaces_builtin`, the form asks "This plugin replaces the built-in <name>. Settings it does not declare are deleted. Replace it?" and, on yes, sends the same request with `replace_builtin: true`.
4. When `update_available` is true, the card shows a brass badge "Update available: v1.1.0" and an **Update** button. A 409 `busy` shows "The plugin is syncing; try again in a few minutes."
5. **Remove** asks "Delete the plugin file? Its podcasts and feeds stay, but stop updating." and sends `DELETE`.
6. **GitHub token (optional, raises the API rate limit)**: a password field with Save and Clear (Clear only for a saved token), and a line saying where the active token comes from (`github_token_source`: saved here, or `RPODDER_GITHUB_TOKEN`). Above the cards, **Check for updates** (`POST check-updates`) with the time of the last read and the result line.

### User

1. When `me.providers` is true, the nav shows **Providers** after Library, linking to `/providers`. `accessible_providers` counts only providers that already have podcasts, so the item appears after the first sync stored some, not when the admin enables the plugin.
2. `/providers` has one group per provider. Each podcast row shows cover, title and description, and two buttons:
   - **Subscribe**, or **Subscribed** linking to the podcast page. Subscribe calls `subscribe(username, url)` from `web/src/lib/webDevice.ts:60`, the helper the Discover pages use, with the canonical `url`. The helper posts the URL unchanged as an `add` subscription change (`webDevice.ts:63-69`), so it goes through `UploadGate` like any client upload, and the user has access;
   - **Copy feed link** copies `feed_url`, with the hint "Paste this in AntennaPod, Kasts or any podcast app. It contains your personal key."

   The cover, title and description of a row link to the podcast page, subscribed or not, and Discover search lists the provider podcasts the user can read: see `docs/specs/provider-search.md`.
3. The page footer has **Reset my feed link**. After the confirmation "Your current links stop working. In your podcast apps, add each feed again with its new link, then remove the old one; syncing does not update them. To stop following a feed, unsubscribe here: removing only the old link in an app keeps you subscribed.", it sends `POST /api/2/me/feed-token` and reloads the list. Sync only sends changes, so a client keeps its old link until the feed is re-added. A client that later downloads everything again (`since=0`, a new device) receives the new link, and may show it next to the old one until the old one is removed. A request that read the token just before a reset may still answer with the old link; it fails with 401 like any old link.
4. A subscribed provider podcast behaves like any other in the web UI: the library, the podcast page (`episodes.json?url=<canonical>`), the player and the analysis.
5. **A client that syncs through gpodder** (AntennaPod, Kasts) gets `https://host/feeds/ilpost/123.xml?token=<its user's token>` in its subscription changes, including for subscriptions made in the web UI, and fetches the feed with it.

### Web UI files

- `web/src/lib/api.ts`:
  - types whose field names are exactly the JSON keys, snake_case included:
    - `ProviderConfigField`: `key`, `label`, `kind` (`'text' | 'secret' | 'number' | 'bool' | 'select' | 'text_list'`), `required`, `help?: string | null`, `default?: unknown`, `options?: {value: string; label: string}[]`;
    - `AdminProviders` and `AdminProvider`: the keys of the JSON in "HTTP API", with `config: Record<string, string | number | boolean | string[] | null>` and `last_sync_report: ProviderSyncReport | null`;
    - `ProviderSyncReport`: the six number fields of `SyncReport`, `podcasts`, `podcasts_invalid`, `episodes_new`, `episodes_adopted`, `episodes_skipped_no_media` and `episodes_skipped_foreign`;
    - `MyProviderPodcast`: `url`, `feed_url`, `title`, `description: string | null`, `logo_url: string | null`, `subscribed: boolean`; `MyProvider`: `id`, `name`, `podcasts: MyProviderPodcast[]`;
  - `MeInfo` gains `providers?: boolean`;
  - functions `getAdminProviders()`, `putAdminProvider(id, patch)`, `syncAdminProvider(id)`, `installAdminProvider(repo, replaceBuiltin = false)` (it always sends `accept: true`, since the form's checkbox is required), `updateAdminProvider(id)`, `deleteAdminProvider(id)`, `putGithubToken(token: string | null)`, `getMyProviders()`, `rotateFeedToken()`. They use the strict helpers, which throw `ApiError` with the server's `message` and `fields` (below).
- `web/src/lib/providers.ts`: pure helpers.
  - `configToForm(fields, config)`: values to form strings; a `text_list` joined with `\n`; a secret as `""`.
  - `formToConfig(fields, form, original)`: the PUT `config` patch. A `text_list` is split on newlines, trimmed, with empty lines dropped; a `number` goes through `Number`, and an empty one is `null`. Only keys whose form value differs from `original` are in the patch, so an untouched form gives `{}`. A secret's form value starts as `""` (`configToForm`), and an empty secret input is left out of the patch (the stored secret is kept); a typed one is sent. The web UI never sends `null` for a secret and offers no way to clear one, which the API's `""` still allows. An empty patch matters: a PUT whose `config` holds a key counts as `retry` ("Rules for PUT").
  - Tested in `web/src/lib/providers.test.ts`, written like `segments.test.ts`: `// @ts-nocheck` on the first line, `node:test` and `node:assert/strict`, and an import from `./providers.ts`. `bun run test` runs `node --test` on the files named in the `test` script of `web/package.json`, so `src/lib/providers.test.ts` is added to that list. Cases: `formToConfig` of an untouched form, with a stored secret, is `{}`; with a typed secret it is `{token: "x"}`; a `text_list` of `" a \n\n b "` changed from `["a"]` gives `["a", "b"]`; a `number` emptied from 5 gives `null`; `configToForm` turns a secret into `""` and a `text_list` into lines.
- `request` (`api.ts:6`) adds the header `X-Rpodder-Canonical-Feeds: 1` to every call (see "Route helpers"); `strictRequest` and every other helper go through it, and no Svelte file calls `fetch` directly.
- `web/src/lib/components/ProviderConfigForm.svelte`, the schema form. It owns no state and makes no call. Props:
  - `fields: ProviderConfigField[]`;
  - `form: Record<string, string | boolean>`, `$bindable`, one entry per field (from `configToForm`);
  - `errors: Record<string, string>`, the message to show under each key;
  - `secretsSet: string[]`, for the "Saved, leave empty to keep" placeholder;
  - `disabled: boolean`.
- `web/src/lib/components/ProvidersAdmin.svelte`, the section. It loads `getAdminProviders()` in `$effect` with the `browser` guard, and keeps per card: `form` (from `configToForm` of that card's `config`), `original` (the same, for `formToConfig`), `enabled`, `access`, `users`, `errors` and `saving`. **Save** calls `putAdminProvider(id, {enabled, access, users, config: formToConfig(fields, form, original)})`. On success it replaces the card with the returned `AdminProvider` and resets `form` and `original` from it. On an `ApiError` with `fields`, it sets `errors` to `fieldErrors(code, fields, message)` from `providers.ts`: each field's own `key: problem` of an `invalid_value`, "Needs a value" for a `missing_config`; on any other error it shows the message above the Save button. When a card has `syncing: true`, one `setInterval` of 3 s refreshes the whole list, and stops when no card is syncing or after 2 min. It is cleared in the `$effect` cleanup. **Sync now**, **Install**, **Update** and **Remove** call their functions and then refresh the list; a card the admin is editing keeps its unsaved edits through Sync now; an Update to a new version starts the card again from the server, since the new version may read the values differently. `web/src/routes/admin/+page.svelte` mounts `<ProvidersAdmin />` after the Episode cache section.
- `ApiError` (`api.ts:495`): the constructor becomes `constructor(status: number, message?: string, fields?: string[])`, so every existing `new ApiError(status)` and `new ApiError(status, message)` call and every `.status` read stay as they are. Today `strictRequest` (`:514`) throws `new ApiError(resp.status)` without reading the body. It now tries `resp.json()` on a non-2xx: when the body is an object with a string `message`, that becomes the error's message, and a string array `fields` becomes `fields`; when the body is empty or not JSON, the error is as today. Existing endpoints mostly answer bare status codes, so their errors do not change.
- `web/src/routes/providers/+page.svelte`: `getMyProviders()` in `$effect` with the `browser` guard. **Subscribe** calls `subscribe(username, url)` and then sets that podcast's `subscribed` to true. **Copy feed link** uses `navigator.clipboard.writeText(feed_url)` and shows "Copied" for 2 s. **Reset my feed link** asks with `confirm(...)`, calls `rotateFeedToken()`, and loads the list again.
- **Mocks first.** Before the web UI step, the Providers admin section, a card with each state (healthy, syncing, credentials rejected, attention after an update, missing plugin, update available), the install form, the access list and the `/providers` page are drawn in the Design canvas in the real DESIGN.md world with real data, and the user approves them. The layout of these components follows the approved mocks; the props and data flow above do not change. The mocks start from these references, and no web UI code is written before the approval: the Episode cache section of /admin (`web/src/routes/admin/+page.svelte`) for the layout of a section and its cards, and the `DESIGN.md` tokens: `danger` and `danger-soft` for the attention strip and a failed health, `brass` and `brass-soft` for the update badge.
- `web/src/lib/auth.svelte.ts` gains `providers` like `episodeCache`: state, a getter, `setProviders(on)`, and localStorage key `rpodder_providers`. `web/src/routes/+layout.svelte` calls `auth.setProviders(me.providers === true)` next to `setEpisodeCache`. The `nav` array (`+layout.svelte:27`) becomes a `$derived` that adds `{ href: '/providers', label: 'Providers', icon: Plug, match: p => p.startsWith('/providers') }` when `auth.providers`.
- `web/vite.config.ts` proxies `/feeds` to the backend.

## Auth & ownership

- **Admin routes** are in the `admin` group: `require_auth_layer`, then `require_admin_layer`.
- **`/api/2/me/providers` and `/api/2/me/feed-token`** are in the `authenticated` group and act only on `AuthUser`.
- **`/feeds/...`** is public and authenticates on its own: the token when the URL has one (an unknown token is 401), else session, else Basic, else 401. A user without access, including for an unknown provider id, gets 403, so a guessed URL tells nothing beyond "forbidden".
- **Guessing and floods.** A token is 64 characters from 36 symbols (36^64 values), so guessing one is infeasible and needs no rate limit. A request with a Basic header costs one password hash, as on every Basic-auth route of rpodder today; rpodder has no auth throttling, and adding one is out of scope here.
- **Tokens:**
  - 64 characters of `[0-9a-z]` from `generate_token()`, one per user, stored in plaintext because they are put back into URLs;
  - a token grants only reading the provider feeds its user may access;
  - deleting a user cascades to the token.
- **IDOR.** Provider ids and external ids are not secrets. Every read resolves the podcast first and is checked by its id (`require_podcast_read`, `require_podcast_access` or `user_can_access`), never by the URL's shape, so another URL of the same podcast cannot bypass it. Uploads go through `UploadGate`, which also decides by the podcast a URL resolves to.
- **A user who loses access** keeps their stored subscriptions, which still appear in their own sync outputs; a full-set PUT keeps them too (see "Call sites"). Their feed fetches get 403, their reads of the podcast get 404, and new uploads naming it are dropped.

## gpodder compatibility

- Feed URLs are plain RSS URLs, so clients need no change.
- **Inputs** go through `podcast_key` or `UploadGate::accept` (see "Call sites"). Uploads stay lenient: a dropped item is skipped silently and the request still succeeds, as mygpo does for URLs it does not accept.
- **`update_urls`** stays as mygpo defines it: computed from `normalize_url` alone, so a client keeps its tokened URL and is never told to rewrite or remove it.
- **Outputs** listed under "Call sites" pass through `FeedLinks`: the stored canonical URL plus the caller's current token. A device that uploaded its own user's link `…/123.xml?token=T` therefore gets exactly that URL back, until the user resets the token (see UX "User", step 3). Another user gets the same canonical URL with their own token. The token a client uploaded is never stored.
- **A client given a URL without a token** gets 401 with a Basic challenge. AntennaPod and gPodder can then send rpodder credentials.

## Data & migrations

Migration `018_providers` (016 is `up_next` and 017 is `sso_subject`, which landed first), in `migrations/postgresql/` and `migrations/sqlite/`, with `.up.sql` and `.down.sql`, and added to the `migrations!` list in `crates/rpodder-db/src/lib.rs:366-382` (the test `compiled_migrations_match_the_migration_files` checks the list). The episode cache uses 014 and 015. Every statement is `IF NOT EXISTS`. SQLite times are fixed-width RFC 3339 text written through `ts()` (`sqlite_analysis.rs`), as in `015`.

**PostgreSQL** (`018_providers.up.sql`):

```sql
-- Provider plugins (docs/specs/provider-plugins.md). Idempotent.
CREATE TABLE IF NOT EXISTS providers (
    id                TEXT PRIMARY KEY,
    enabled           BOOLEAN NOT NULL DEFAULT FALSE,
    access            TEXT NOT NULL DEFAULT 'all' CHECK (access IN ('all', 'users')),
    config            TEXT NOT NULL DEFAULT '{}',   -- JSON object; secrets in plaintext
    settings_rev      BIGINT NOT NULL DEFAULT 0,    -- +1 at each update_provider_settings
    plugin_version    TEXT,                         -- as last registered; NULL before the first registration
    config_version    BIGINT,
    disabled_reason   TEXT CHECK (disabled_reason IN ('config_changed')),
    disabled_detail   TEXT,
    install_repo      TEXT,
    install_tag       TEXT,
    latest_tag        TEXT,
    latest_checked_at TIMESTAMPTZ,
    health            TEXT,                         -- 'ok' or a ProviderError kind
    health_message    TEXT,
    health_checked_at TIMESTAMPTZ,
    last_sync_at      TIMESTAMPTZ,
    last_sync_error   TEXT,
    last_sync_report  TEXT,                         -- JSON of the last SyncReport
    created_at        TIMESTAMPTZ NOT NULL,
    updated_at        TIMESTAMPTZ NOT NULL
);
CREATE TABLE IF NOT EXISTS provider_users (
    provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (provider_id, user_id)
);
CREATE TABLE IF NOT EXISTS provider_podcasts (
    provider_id    TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    external_id    TEXT NOT NULL,
    podcast_id     UUID NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    last_synced_at TIMESTAMPTZ,
    PRIMARY KEY (provider_id, external_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS provider_podcasts_podcast ON provider_podcasts (podcast_id);
CREATE TABLE IF NOT EXISTS feed_tokens (
    user_id    UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    token      TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL
);
```

**SQLite** is the same, with these changes:
- `enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1))`;
- `config_version INTEGER`, `settings_rev INTEGER NOT NULL DEFAULT 0`;
- `TEXT` for every time and every UUID column (`user_id`, `podcast_id`).

**`.down.sql`** (both): `DROP TABLE IF EXISTS feed_tokens; DROP TABLE IF EXISTS provider_podcasts; DROP TABLE IF EXISTS provider_users; DROP TABLE IF EXISTS providers;`.

**Types** in `rpodder-core/src/types.rs`:

```rust
pub enum ProviderAccess { All, Users }                 // "all" / "users"
pub struct ProviderRow {
    pub id: String, pub enabled: bool, pub access: ProviderAccess,
    pub config: String,                                // JSON object text
    pub settings_rev: i64,
    pub plugin_version: Option<String>, pub config_version: Option<i64>,
    pub disabled_reason: Option<String>, pub disabled_detail: Option<String>,
    pub install_repo: Option<String>, pub install_tag: Option<String>,
    pub latest_tag: Option<String>, pub latest_checked_at: Option<DateTime<Utc>>,
    pub health: Option<String>, pub health_message: Option<String>, pub health_checked_at: Option<DateTime<Utc>>,
    pub last_sync_at: Option<DateTime<Utc>>, pub last_sync_error: Option<String>, pub last_sync_report: Option<String>,
    pub created_at: DateTime<Utc>, pub updated_at: DateTime<Utc>,
}
pub struct ProviderSettings { pub enabled: bool, pub access: ProviderAccess, pub config: String, pub users: Vec<Uuid> }
#[derive(Debug, Default, PartialEq)]
pub struct RebaseCounts { pub podcasts: i64, pub subscriptions: i64, pub subscription_changes: i64, pub episode_actions: i64 }
pub struct ProviderPodcastRow { pub provider_id: String, pub external_id: String, pub podcast_id: Uuid,
    pub last_synced_at: Option<DateTime<Utc>>, pub subscribers: i64 }   // podcasts.subscribers is BIGINT
```

**`ProviderRepo`**, a new trait in `rpodder-core/src/repo.rs` (CLAUDE.md's trait count becomes the number of `*Repo` traits there when this lands, after the episode cache). Every method has the form of the other traits, `fn m(&self, …) -> impl std::future::Future<Output = Result<T>> + Send`, shown here as `-> T`:

```rust
fn list_providers(&self) -> Vec<ProviderRow>;
fn get_provider(&self, id: &str) -> Option<ProviderRow>;
fn ensure_provider(&self, id: &str, now: DateTime<Utc>) -> ProviderRow;           // INSERT … ON CONFLICT (id) DO NOTHING, then SELECT
fn update_provider_settings(&self, id: &str, s: &ProviderSettings, clear_auth: bool, now: DateTime<Utc>) -> ();
    // one transaction: the row, then DELETE + INSERT of provider_users; clears disabled_reason
    // and disabled_detail; with enabled = true and clear_auth, also health when it is 'auth';
    // always settings_rev = settings_rev + 1
fn reconcile_provider(&self, id: &str, config: &str, plugin_version: &str, config_version: i64,
    disable_detail: Option<&str>, now: DateTime<Utc>) -> ();
    // Some(detail): enabled = false, disabled_reason = 'config_changed', disabled_detail = detail
fn set_install(&self, id: &str, repo: Option<&str>, tag: Option<&str>, now: DateTime<Utc>) -> ();  // None, None also clears latest_tag and latest_checked_at
fn set_latest(&self, id: &str, tag: &str, checked_at: DateTime<Utc>) -> ();
fn set_health(&self, id: &str, health: &str, message: Option<&str>, at: DateTime<Utc>, if_rev: Option<i64>) -> ();
    // Some(rev): UPDATE … WHERE id = ? AND settings_rev = ?, so nothing is written after a settings change
fn set_sync_result(&self, id: &str, at: DateTime<Utc>, error: Option<&str>, report: Option<&str>) -> ();
    // report: the SyncReport as JSON text; None writes NULL
fn provider_users(&self, id: &str) -> Vec<Uuid>;
fn user_can_access(&self, provider_id: &str, user_id: Uuid) -> bool;
    // SELECT EXISTS (SELECT 1 FROM providers p JOIN users u ON u.id = $2
    //   WHERE p.id = $1 AND p.enabled AND u.is_active
    //     AND (p.access = 'all' OR EXISTS (SELECT 1 FROM provider_users pu
    //          WHERE pu.provider_id = p.id AND pu.user_id = $2)))
fn accessible_providers(&self, user_id: Uuid) -> Vec<String>;   // the same rule, only providers with at least one provider_podcasts row
fn map_podcast(&self, provider_id: &str, external_id: &str, podcast_id: Uuid) -> ();  // upsert on (provider_id, external_id)
fn provider_podcasts(&self, provider_id: &str) -> Vec<ProviderPodcastRow>;           // JOIN podcasts for subscribers
    // sorted in Rust by external_id (String's byte order), so PostgreSQL's collation cannot reorder it
fn provider_for_podcast(&self, podcast_id: Uuid) -> Option<String>;
fn set_podcast_synced(&self, podcast_id: Uuid, at: DateTime<Utc>) -> ();
fn provider_podcast_urls(&self) -> Vec<(Uuid, String, String, String)>;
    // (podcast_id, provider_id, external_id, url): every mapping with its primary podcast_urls row
    // (lowest "order"), ORDER BY podcast_id. The startup guard takes the first row; rebase takes all
fn rebase_feed_urls(&self, pairs: &[(String, String)], apply: bool) -> RebaseCounts;
    // one transaction, four UPDATEs, one per column, each taking all the pairs as a set:
    // podcast_urls.url, subscriptions.ref_url, subscription_changes.ref_url, episode_actions.podcast_ref_url.
    // PostgreSQL binds two text arrays: UPDATE t SET col = p.new
    //   FROM unnest($1::text[], $2::text[]) AS p(old, new) WHERE t.col = p.old
    // SQLite binds one JSON array of [old, new] pairs (UPDATE ... FROM needs SQLite 3.33; the bundled one is newer):
    //   UPDATE t SET col = p.new FROM (SELECT json_extract(value, '$[0]') AS old,
    //   json_extract(value, '$[1]') AS new FROM json_each(?)) AS p WHERE t.col = p.old
    // Each table is read once, whatever the number of pairs. subscription_changes.ref_url and
    // episode_actions.podcast_ref_url have no index, and none is added for a command run by hand.
    // The counts are the rows each UPDATE changed; apply = false rolls the transaction back (the dry run)
fn adopt_episode(&self, episode_id: Uuid, podcast_id: Uuid) -> ();
    // one transaction: UPDATE episodes SET podcast_id; UPDATE episode_fingerprints SET podcast_id
    // WHERE episode_id; UPDATE analysis_jobs SET podcast_id WHERE episode_id
    // (both tables carry podcast_id, 006_audio_analysis.up.sql)
fn feed_token(&self, user_id: Uuid, candidate: &str, now: DateTime<Utc>) -> String;
    // INSERT … ON CONFLICT (user_id) DO NOTHING, then SELECT; a token collision is an error (500)
fn rotate_feed_token(&self, user_id: Uuid, token: &str, now: DateTime<Utc>) -> ();    // upsert
fn user_by_feed_token(&self, token: &str) -> Option<User>;
```

**`PodcastRepo`** gains one method, next to `titles_by_ids` (`repo.rs:167`) and written like it: `fn find_by_ids(&self, ids: &[Uuid]) -> Vec<Podcast>`, the known podcasts in no order (`WHERE id IN (SELECT value FROM json_each(?))` with one bound JSON array on SQLite, `WHERE id = ANY($1)` on PostgreSQL; an empty list makes no query).

**`PodcastRepo::toplist` and `PodcastRepo::search`** keep their signatures (`repo.rs:193`, `:198`). Every query they run gets the clause `NOT EXISTS (SELECT 1 FROM provider_podcasts pp WHERE pp.podcast_id = <id>)`, where `<id>` is `podcasts.id`, or `p.id` where the query aliases the table. It goes in as `WHERE NOT EXISTS (…)` where the query has no `WHERE`, and otherwise as `WHERE (<the existing condition>) AND NOT EXISTS (…)`, with the existing condition in parentheses: the `LIKE` and `ILIKE` fallbacks are `title … OR author … OR description …` chains, and a bare `AND` would bind to their last term only. The queries are: on SQLite, `toplist` with and without a language (`sqlite.rs:562-587`), the FTS query and its `LIKE` fallback in `search` (`:589-640`); on PostgreSQL, the same two in `toplist` and the `tsquery` and `ILIKE` queries in `search` (`postgres.rs:543-590`). The clause sits before `ORDER BY … LIMIT`, so a provider podcast never takes a slot. When the FTS query matches only provider podcasts it now returns nothing, and `search` falls back to `LIKE`, which leaves them out too. `provider_podcasts.podcast_id` has a unique index (`provider_podcasts_podcast`, migration 016), so the clause is one index lookup per row.

The SQL comments above are written for PostgreSQL (`$n` placeholders, a bare boolean `p.enabled`, `EXISTS` decoded as `bool`). Times in the provider tables are compared only in Rust (the due rule, the polling), never as strings in SQL, so the existing mix of `ts()` and `to_rfc3339()` text in SQLite cannot reorder them. The SQLite impl uses `?` placeholders bound in order (so `$2`, used twice, is bound twice), `p.enabled = 1` and `u.is_active = 1`, and decodes `SELECT EXISTS(…)` as an `i64` compared with 1, as the other SQLite impls do.

Implementations: `impl ProviderRepo for SqliteRepo` in a new `crates/rpodder-db/src/sqlite_providers.rs`, and `impl ProviderRepo for PgRepo` in `postgres_providers.rs`, both declared as `mod` in `lib.rs` next to `sqlite_cache` and `postgres_cache`. `with_repo!` already builds `SqliteRepo`/`PgRepo`, so no other wiring is needed. The SQLite impl follows the single-connection rule in `lib.rs:415-421`: a method that holds a transaction runs every query on it.

There is no backfill; the tables start empty.

## Privacy

- **Directory, search, toplist, tags and suggestions**: own feed URLs are private (`is_likely_private_url`), and the funnel `podcasts_to_responses` (`directory.rs:890-900`) already skips private URLs. The funnel runs after the `LIMIT`, though: `toplist` reads `count × 3` rows by subscribers (`directory.rs:202`) and search reads 60 (`:105`, `:163`), so provider podcasts, which most users of an instance may subscribe to (Il Post has about 63), would fill those rows and leave the public lists nearly empty. `PodcastRepo::toplist` and `PodcastRepo::search` therefore leave provider podcasts out in SQL (see "Data & migrations"), and the funnel stays as the second guard for every other private URL. The suggestions (`:665`, `:709`) call `toplist` when the user has no subscriptions or they carry no tags, so they follow; the tag branch runs its own SQL over `podcast_tags`, which holds nothing from providers (below). Providers set no tags (provider categories are out of scope), so tag counts hold nothing from providers.
- **Direct reads** answer 404 without access; see "Call sites". They are checked by podcast id, so every URL of a podcast gets the same answer.
- **Audio analysis**: provider podcasts are private, so their fingerprints are never evidence for other podcasts, and their segments are shown only to subscribers who also have access. Segments, skips and the episode cache already require a subscription for any private feed (`segments::find_episode`, `segments::episode_access`); provider podcasts add the access check on top.
- **Adopted episodes** move from one private feed to a provider podcast, which is also private, so nothing becomes more visible. Public podcasts (judged by their primary URL) never lose a feed episode to a provider; only a stub that an action upload created under a public podcast's URL (title equal to its URL, no guid, type or date, older than 5 min) moves, or a feed episode left in that shape by a failed database write (see "Episodes that belong to another podcast").
- **Provider strings** pass `clean_text` and `clean_url` before they are stored: no `javascript:` or other non-http link reaches the web UI or the analysis fetcher.
- **A feed link with another hostname** (typed by hand, since every link rpodder hands out uses `RPODDER_BASE_URL`) is an ordinary feed URL: a podcast row is created for it, rpodder fetches it like any feed and gets 401 from itself (or the SSRF guard blocks a private address), so the row stays empty. With a `?token=` it is private by the existing token heuristics and is not fetched in the background. The admin guide tells users to copy links from the Providers page.
- **Tokens** never appear in rpodder's logs, in public lists (own feed URLs are dropped from them) or in directory output. A reverse proxy may log them: see "The feed route".
- **Provider credentials** are in plaintext in `providers.config`. Anyone who can read the database already has every session and password hash. They are never logged (`Config` Debug prints keys only), never returned by the API (a secret is always `null`), and never put in a process environment.
- **Episode media URLs** are the provider's public URLs, such as the `www.ilpost.it` mp3 links that ilpostapi already hands to clients as enclosures (`ilpostapi/src/feeds.py:133` and `:219-221`). They behave like any feed's enclosures.
- **External plugins run as rpodder's OS user** and can read anything rpodder can read, including the SQLite file. This is the Home Assistant model. The install checkbox and `docs/src/admin-guide/providers.md` say so. The cleared environment prevents casual leaks of environment secrets; it is not a sandbox.

## Build variants & footprint

- **`--no-default-features`**: no web UI and no Il Post. External plugins still work, because the SDK is not optional.
- **The `web-ui` feature** gets the new page and the admin section. Nothing new needs a `cfg`.
- **Raspberry Pi with SQLite:**
  - each external plugin is one child process, a static binary of typically 5–15 MB resident;
  - two new background tasks: the sync loop, waking every 30 min, and the update check, waking every 12 h by default;
  - for Il Post, a cycle is one `podcasts` request plus one `episodes` read per due podcast (one request of up to 500 episodes for most shows, three for the largest); a due podcast is one with subscribers (every 25 min) or not read for 24 h;
  - the Il Post crate declares its own `reqwest = { version = "0.13", features = ["json", "form", "query"] }` with default features (see "Il Post plugin"); Cargo unifies it with rpodder's reqwest 0.13, so one reqwest and one TLS stack are built.
- **The feed route** reads at most `MAX_EPISODES_PER_FEED` (5000) episodes and serves 304 on an unchanged ETag.
- **Sync outputs** query the feed token only when the response holds an own feed URL; uploads look up each distinct podcast URL once per request (`UploadGate`: one `find_by_url`, plus `provider_for_podcast` when it finds a podcast).
- **Own-URL checks** are string parsing with no query. A read adds one indexed `provider_for_podcast` query, and authenticates only for a provider podcast.
- **PostgreSQL with tens of thousands of podcasts**: the provider tables are small, and `provider_for_podcast` uses the unique index on `podcast_id`.

## Il Post plugin (`rpodder-provider-ilpost`)

Field names and envelopes come from ilpostapi (`~/src/ilpostapi`: `src/auth.py`, `src/api_client.py`, `src/feeds.py`, `example.json`).

- **`describe`**:
  - `id = "ilpost"`, `name = "Il Post"`, `version = CARGO_PKG_VERSION`, `contract = 1`, `config_version = 1`;
  - config: `email` (text, required, "Email") and `password` (secret, required, "Password").
- **HTTP:**
  - `IlPost::new()` takes no arguments: the credentials arrive in the `&Config` of each call. Two builders serve the tests: `with_base_url(url)` (default `https://api-prod.ilpost.it`) and `with_retry_delay(Duration)` (default 10 s);
  - `Cargo.toml` declares `reqwest = { version = "0.13", features = ["json", "form", "query"] }`, keeping reqwest's default features (its default TLS backend), with a 20 s timeout per request. The repo is outside rpodder's workspace and cannot inherit its features; inside rpodder's build, Cargo unifies this with rpodder's own reqwest 0.13, so there is one TLS stack. The static release binaries (musl) are checked when the release workflow is added, before merge;
  - `User-Agent: rpodder-provider-ilpost/<version> (+https://github.com/thekoma/rpodder-provider-ilpost)`;
  - on the data calls, headers `Apikey: testapikey` and `Token: <token>`, as ilpostapi sends them (`auth.py:41`). The login request sends only its form, with neither header, as ilpostapi's login does.
- **Login:**
  - `POST /user/v1/auth/login`, form `{username: email, password}`. The token is at `data.data.token` (`auth.py:24`), cached for 2 h in a `Mutex<Option<(email, password, token, expiry)>>`. The cache is used only when both the email and the password equal the call's config, so a new password, right or wrong, logs in again and `check` reports it within seconds. The password already travels in every call's config, so keeping it in memory adds no exposure; `IlPost` has no `Debug` derive;
  - 401, 403 or a missing token give `Auth("invalid credentials")`;
  - 429 waits the retry delay (10 s) and retries, up to 3 times, then gives `Limited`; any other non-2xx gives `Internal("HTTP <status>")`, without the body.
- **Data calls** (the podcast list and a podcast's episodes):
  - 401 or 403: clear the cached token, log in again and repeat the request once, as ilpostapi's `get_token` does. A second 401 gives `Auth("invalid credentials")`, and so does a second 403 on the podcast list. A second 403 on a podcast's episodes gives `BadRequest("forbidden: <podcast id>")`: the login just succeeded, so the refusal concerns that podcast (one the account is not entitled to, say), and `ends_cycle` is false for it, so the sync goes on with the other podcasts instead of pausing the provider;
  - 429: the login's retries (the retry delay, up to 3 times), then `Limited`;
  - 404 on a podcast's episodes: `BadRequest("unknown podcast")`;
  - any other non-2xx: `Internal("HTTP <status>")`, without the body; a body that does not parse: `Internal("unexpected response")`.
- **`check`**: a login (cached or fresh).
- **Envelopes**: both endpoints answer `{"head": {"data": {"total": N, "pg": n, "hits": h}}, "data": [items]}`: the podcast list (`example.json`), and a single podcast's episodes, whose `head.data.total` ilpostapi reads (`api_client.py:123-124`).
- **Paging** (both endpoints): `?pg={n}&hits=500` for n = 1, 2, … until `n × 500 >= head.data.total` or a page is empty, at most 10 pages (5000 items). When the tenth page is full and `total` is larger, the plugin writes one stderr line with the podcast id (or `list` for the podcast list) and both counts, and returns what it read. rpodder keeps at most 5000 episodes per feed anyway (`MAX_EPISODES_PER_FEED`), and the largest show in `example.json` has 1089. ilpostapi uses the same endpoints with `hits` up to 10000 (`api_client.py:78-98`, `:128`), so 500 is accepted.
- **`podcasts`**:
  - `GET /podcast/v1/podcast/` (`PODCAST_API_BASE_URL`, `config.py:19`; ilpostapi's `fetch_podcasts`, `api_client.py:78`), paged as above;
  - map, with the keys of each item in `example.json`'s `data` array: `id` (number to string), `title`, `description`, `author`, `image`, `link = share_url`, else `url` (null in `example.json`), else None; `language = "it"`.
- **`episodes(podcast, since)`**:
  - `GET /podcast/v1/podcast/{podcast}/` (ilpostapi's `fetch_episodes`, `api_client.py:93`), paged as above, every page. Neither ilpostapi nor `example.json` shows the order of the list, so the plugin does not rely on it: it reads all pages, drops episodes released before `since` (an episode without a date is kept), and sorts the rest newest first;
  - map:
    - `id` (number to string), `guid = share_url` or else None, `title`;
    - `description = content_html`, or else `description`;
    - `link = share_url`;
    - `released = date` (ISO 8601; a naive time is read as `+01:00`, as `feeds.py:190-192` does);
    - `duration = milliseconds / 1000` (integer division, as `feeds.py:203` does), `filesize = size`, `mimetype = "audio/mpeg"`. No sample shows the JSON type of `size` (ilpostapi only writes `str(ep.get("size", "0"))`, `feeds.py:224`), so both fields are read leniently: a JSON number, or a string holding a non-negative integer, gives the value; anything else (missing, null, another string, a negative or fractional number) gives None, and the episode is still mapped. One `deserialize_with` helper serves both fields;
    - `media = episode_raw_url`, with non-ASCII path characters percent-encoded as ilpostapi's `_sanitize_url` does (`feeds.py:29-35`).
  - **Time budget**: the largest show in `example.json` has 1089 episodes, three requests of 500. Even at the 20 s request timeout each, that is 60 s, well inside the 300 s call timeout.
  - **Cost**: every due podcast is read whole, also on the 30-min cycle. That is one request for most shows; the order of the list is unknown, and reading it whole is what makes `since` safe.
- **`media(podcast, episode)`**: the podcast's episode list is paged until the id is found; the answer is `Url { url: episode_raw_url, expires_at: None }`, or `BadRequest("unknown episode")`.
- **Tests** (`wiremock`, hand-written fixtures in `tests/fixtures/` with ilpostapi's field names and no real data; the episode fixture follows ilpostapi's own test data, `tests/test_rss_integration.py:25-60`, with `date` such as `2026-03-20T08:00:00+01:00` and `milliseconds` as a number, and holds `size` once as a number, once as a string and once missing):
  - the lenient numbers: `size` 1234 and `"1234"` both give `filesize = Some(1234)`, a missing one gives None, `"abc"` gives None with the episode still mapped; `milliseconds` 1800999 gives `duration = 1800`;
  - mapping;
  - paging over three pages, the `since` filter (an undated episode kept), and the newest-first sort of an unsorted fixture;
  - the 429 retry, with `with_retry_delay(Duration::from_millis(10))`;
  - the auth failure;
  - the token cache: one login for two calls, and a new login when the password changes;
  - a 401 on a data call: one new login and one retry, which succeeds; a 401 again after the new login: `Auth`;
  - a 403 on a podcast's episodes, again after the new login: `BadRequest("forbidden: <id>")`; a 403 on the podcast list, again after the new login: `Auth`.
- **Manual check before merge**, run by the user, since it needs the real account. The credentials come from the user's exported environment (`ILPOST_EMAIL`, `ILPOST_PASSWORD`), never from chat; `jq` reads them with `env`, so they appear in no command line. After the `cargo build` in the Docker command above, from `~/src/rpodder-provider-ilpost`:

  ```sh
  run() { docker run --rm -i -v rpodder-provider-ilpost-target:/src/target \
            rpodder-rust-tools:bookworm /src/target/debug/rpodder-provider-ilpost; }
  req() { jq -nc --argjson id "$1" --arg m "$2" --arg pod "${3:-}" \
    '{jsonrpc: "2.0", id: $id, method: $m,
      params: ({config: {email: env.ILPOST_EMAIL, password: env.ILPOST_PASSWORD}}
               + (if $pod == "" then {} else {podcast: $pod, since: null} end))}'; }
  out=$(mktemp -d)/ilpost.jsonl
  { req 1 check; req 2 podcasts; } | run > "$out"
  pod=$(jq -r 'select(.id == 2) | .result[0].id' "$out")
  req 3 episodes "$pod" | run | jq -r '.result[0].media' | xargs curl -sI | head -n 5
  ```

  Expected: in `$out`, id 1 is `{"result": {}}` and id 2 a non-empty array of real podcasts; the first episode's `media` answers 200 with an `audio/` content type to a `curl -I` with no headers. That last check confirms the URLs are public.

## Failure modes

| What breaks | What the admin or user sees | API |
|---|---|---|
| An external file fails at startup | No card; the log has `provider file skipped: <name>: <error>` | — |
| A plugin process dies or hangs | Card: process "down" with the last error, and health "Plugin crashed" or "Timed out". The sync cycle of that provider ends; the next call respawns it | `process: "down"`, `process_message`, `health.status` |
| The plugin file was replaced by hand while running | Card: process down, "the plugin file changed from X to Y …; restart rpodder or use Update" | `process: "down"` |
| Contract major ≠ 1, or a `describe` that breaks the schema rules | Install: "incompatible plugin: …". A file in the directory is skipped and logged | 422 `incompatible` |
| Wrong credentials (from `check`, `podcasts` or `episodes`) | Card: "Credentials rejected". That provider's cycle ends, and the loop stops calling the plugin until the settings are saved or Sync now is pressed | `health.status: "auth"` |
| Provider rate limit or block | Card: "Rate limited" or "Blocked"; that provider's cycle ends at the first such answer, and the next cycle tries again | `health.status: "limited"` or `"blocked"` |
| `RPODDER_BASE_URL` empty | Admin banner; no sync; `/feeds/*` gives 404 | `feeds_enabled: false` |
| `RPODDER_BASE_URL` emptied or changed while provider podcasts exist | rpodder refuses to start; the log names the old address and the two fixes (set it back, or `rpodder providers rebase`) | — |
| `rpodder providers rebase` with a stored URL that does not fit | The command stops, names the podcast id, and changes nothing | exit code ≠ 0 |
| `rpodder providers rebase` when another podcast already has a new URL | The command stops, names both podcast ids, and changes nothing | exit code ≠ 0 |
| Feed fetched without a token, with an unknown token (also when the request carries a session or Basic), or by an inactive user | The client asks for credentials | 401 + Basic challenge |
| User without access, unknown or disabled provider | Client: "forbidden" | 403 |
| Unknown external id | — | 404 |
| A provider podcast opened in the web UI without access | "Podcast not found" | 404 |
| Upload naming a provider podcast without access, or one that does not exist | Nothing; the item is dropped | 200 |
| Action or chapter upload, under any podcast URL, for an episode of a provider podcast the user cannot access | Nothing; the item is dropped | 200 |
| GitHub release or asset missing | Inline error naming the expected asset | 404 / 422 |
| Release asset without a digest (uploaded before June 2025) | "The release asset has no SHA-256 digest; upload it again" | 422 `no_digest` |
| GitHub rate limit | "GitHub rate limit reached; set a GitHub token" | 429 |
| Checksum mismatch | "Checksum mismatch, nothing installed" | 422 |
| Providers directory not writable, or mounted noexec | "cannot write the plugin file" or "cannot start the plugin" | 502 `download_failed` / 422 `incompatible` |
| An update that cannot start | Caught before the swap (install step 6): the old version keeps running | 422 `incompatible` |
| Update or Remove while that provider syncs | "The plugin is syncing; try again in a few minutes" | 409 `busy` |
| A GitHub plugin whose id is a built-in's | The form asks to confirm the replacement | 409 `replaces_builtin` |
| Episode without a media URL, or with a non-http one | Skipped and counted | — |
| Episode whose audio URL belongs to a public podcast or another provider podcast | Not stored for the provider podcast; counted and logged | `episodes_skipped_foreign` |
| Episodes skipped by a sync (another podcast owns them, no audio, invalid podcast ids) | The card says how many, from the last sync | `last_sync_report` |
| A feed whose episodes a provider podcast already has (an old ilpostapi feed added after the plugin, or a copy of the provider's feed) | It is not merged into the provider podcast, and its page in rpodder shows no episodes. Podcast apps read the feed directly and are not affected | — |
| A feed link with another hostname | The podcast stays empty: rpodder treats it as an ordinary feed (see "Privacy") | — |
| Plugin update with a new required setting | Plugin disabled; warning in the log and on the card | `attention` |
| Plugin file removed by hand | Card "Plugin not loaded"; feeds keep serving stored episodes | `origin: "missing"` |
| Feed token reset | Old client links get 401 until the feed is re-added | — |

## Verification criteria

**SDK repo** (`cargo test --all-features`):
1. A minimal `describe` JSON with no optional fields parses.
2. `serve_io` over an in-memory duplex with `FakeProvider`:
   - `describe`, `podcasts` and `episodes` give the ids above;
   - `media` for `p1/e1` gives `kind: "url"`, and for `p2/e3` gives `data.kind = "unsupported"`;
   - an unknown method gives `-32601`;
   - a non-JSON line gives `-32700`, and the next request is still answered;
   - a request without `id` gets no reply;
   - bad params give `-32602`;
   - `fail=auth` gives `data.kind = "auth"`.
3. `ProcessProvider::spawn(env!("CARGO_BIN_EXE_rpodder-provider-fake"), opts)` with `call_timeout = 1 s` in a temp work dir:
   - `describe.id == "fake"` and `podcasts` returns 2;
   - `fail=hang` gives `Timeout` and `Down`, and the next call with `fail=none` works and the status is `Running`;
   - `fail=crash` gives `Crashed`, and the next call works.
4. `fake-overrides.json` with `{"contract":2}` makes `spawn` fail with `Incompatible`. With `{"version":"2.0.0"}` written after the first spawn and then a `fail=crash` call, the next call gives `Crashed` with "changed from 1.0.0 to 2.0.0".
5. `Config`'s Debug output contains keys and no values.
6. `validate_value`:
   - each kind accepts its valid examples and rejects the wrong JSON type;
   - a `select` value outside the options is rejected;
   - a `text_list` with 501 items, or with an empty item, is rejected;
   - a required `text_list` that is empty is rejected.
7. `validate_describe` rejects a duplicate key, `options` on a non-select, a select with no options, a `default` of the wrong kind, a `default` on a secret, a reserved id, an empty or blank `name`, and an empty `version`; `FakeProvider::default()` passes. `serve_io` over a fake whose `check` returns `Crashed("x")` answers `-32000` with kind `internal` and message `x`.
8. A sh plugin written by the test into its temp dir answers `describe`; on the next request it starts `sleep 600 &`, writes `$!` to `child.pid` and never answers. With `call_timeout = 1 s` the call gives `Timeout`, and within 1 s the sleep's pid is gone (`kill -0` fails), so the whole group was killed. A variant that writes 1 MiB to stderr before answering gets its answer (the stderr task drains the pipe).
9. A sh plugin answers `media` with `{"jsonrpc":"2.0","id":<id>,"result":{"kind":"tok-123"}}`: the call gives `Crashed`, and its text and `Down.last_error` do not contain `tok-123`.
10. A sh plugin writes `$$` to `self.pid` at start and answers `describe` and `check`. After the test kills that pid with SIGKILL while the plugin is idle, the next `check` succeeds and the status is `Running` (`try_wait` saw the exit).
11. `truncate_line` (pure): a line of 750 `é` (1500 bytes) is cut to 1000 bytes; with a limit of 999 it is cut to 998, at the char boundary; a short line is unchanged.
12. Relative paths: a sh plugin that writes `$HOME` and `$TMPDIR` to `env.txt` in its cwd and answers `describe` is spawned with the work dir `target/spawn-rel/<uuid>` (relative to the crate root, cargo's cwd for tests); `env.txt` appears in that directory, and both values are that directory's absolute path.

**Il Post repo**: the tests listed above, plus the manual check.

**rpodder-core** (unit tests in `own_feeds.rs`, `url.rs` and `privacy.rs`; they use explicit `FeedBase` values and the `*_with` functions, never the global):
1. `FeedBase::new`: `""`, `"not a url"`, `"ftp://h"` and `"http://h/?q"` give None; `"http://h/rp/"` and `"http://h/rp"` build the same URLs.
2. `feed_url` → `parse` round trip for the ids `123`, `a b`, `ä/ö?#%` and a 128-char id. `parse` accepts `HTTP://H:80/…` for base `http://h`, and rejects another host, the other scheme, an extra segment and a missing `.xml`.
3. `canonical` drops `?token=…`. `podcast_key_with` of a tokened own URL is the canonical one; of any other URL it is `normalize_url`.
4. `is_likely_private_url_with(Some(base), own_url)` is true; `is_likely_private_url_with(None, own_url)` gives what the token heuristics alone give.
5. `check_feed_base`: `(None, None)` and `(Some(b), None)` are Ok; `(Some(b), Some(b.feed_url("p","1")))` is Ok; `(None, Some(url))` and `(Some(other), Some(url))` are Err, and the message names the old base, `rpodder providers rebase`, and no token.
6. `base_of_feed_url`: `http://h/rp/feeds/p/1.xml?token=x` gives `http://h/rp`; `http://h/feeds/p/1.xml` gives `http://h`; `http://h/other/1.xml` gives None.

**providers/sync.rs** (unit tests): `clean_url` refuses `javascript:alert(1)`, `ftp://h/x`, a URL of 2049 chars and `http:///nohost`, and keeps `https://h/a.mp3`; `clean_text` drops control characters, U+FFFE and U+FFFF, keeps `\n` and `\t`, and cuts at the limit; the podcast id check refuses `.`, `..`, `""` and a 129-char id; `full_read` on fixed times: last sync 2026-01-01T23:50Z and now 2026-01-02T00:05Z gives true, 10:00 and 10:25 of one day give false, None gives true, and `all_due` gives true.

**routes/helpers.rs** (unit tests): `xml_escape` turns `'` into `&apos;` and `&`, `<`, `>`, `"` into their entities, keeps tab, LF and CR, and drops U+0001, U+FFFE and U+FFFF; `is_xml_char` accepts tab, LF, CR, `é` and U+10000, and refuses U+0001, U+FFFE and U+FFFF.

**providers/install.rs** (unit test): `allowed` accepts `https://objects.githubusercontent.com/x` and the API origin over http (`http://127.0.0.1:<port>/x`), and refuses `http://other.test/x` and `http://127.0.0.1:<other port>/x`; the first-URL rule also refuses `https://other.test/x`.


**rpodder-db** (`crates/rpodder-db/tests/provider_repo.rs`). The `both!` harness of `analysis_repo.rs:230`, with the setup functions it calls, moves to `crates/rpodder-db/tests/common/mod.rs`; both test files start with `#[macro_use] mod common;`. Before merge they also run against PostgreSQL: `RPODDER_TEST_PG_URL` pointing at a throwaway PostgreSQL container started with `COMPOSE_PROJECT_NAME=rpodder-e2e`, after the user's OK.
1. `ensure_provider` is idempotent. `update_provider_settings` replaces the user list and, with `enabled = true`, clears `disabled_*`; it clears an `auth` health with `clear_auth = true` and keeps it with `clear_auth = false`. `reconcile_provider` with a detail disables the row. `set_sync_result` with a report stores it in `last_sync_report`, and one with None writes NULL. `update_provider_settings` adds 1 to `settings_rev`; after it, `set_health(…, Some(<the rev before>))` writes nothing, while `Some(<the current rev>)` and `None` write.
2. `user_can_access` with enabled/disabled, active/inactive, `all`/`users`.
3. `map_podcast` upserts. `provider_podcasts` returns `subscribers` as i64. `provider_for_podcast` and `set_podcast_synced` work.
4. `feed_token` returns the same token for two different candidates; `rotate_feed_token` replaces it; `user_by_feed_token` finds the user; deleting the user removes the token.
5. `accessible_providers` leaves out providers with no podcasts.
6. `adopt_episode` moves the episode, its `episode_fingerprints` row and its `analysis_jobs` row to the new podcast; a `listening_skips` row for that episode keeps the old `podcast_id`.
7. `provider_podcast_urls` is empty with no provider podcast, and gives `(podcast_id, provider, external_id, canonical URL)` after one `map_podcast`.
8. `rebase_feed_urls(pairs, true)` with three pairs rewrites `podcast_urls`, `subscriptions.ref_url`, `subscription_changes.ref_url` and `episode_actions.podcast_ref_url` for the given pairs only (a row whose URL is in no pair keeps it), and returns the counts; `rebase_feed_urls(pairs, false)` returns the same counts and leaves every row as it was. `provider_podcasts` returns rows in byte order of `external_id` (`p10` before `p2`) on both databases.
9. `PodcastRepo::find_by_ids` returns the known podcasts only, and nothing for an empty list.
10. With an ordinary podcast "Shell Ordinary" (language `it`, 1 subscriber) and a provider podcast "Shell Provider" (language `it`, 5 subscribers, one `map_podcast`): `toplist(10, None)`, `toplist(10, Some("it"))`, `search("Shell", 10)` (the FTS path) and `search("hell", 10)` (the `LIKE` path, since FTS matches word prefixes only) each return "Shell Ordinary" and not "Shell Provider". With two more ordinary podcasts (language `it`, 2 and 3 subscribers), `toplist(3, None)` and `toplist(3, Some("it"))` return exactly the three ordinary podcasts, so the provider podcast, which ranks first by subscribers, takes no slot under the `LIMIT`.

**rpodder-server** (`crates/rpodder-server/src/tests/providers.rs`, added as `mod providers;` to `src/tests/mod.rs`, with `TestApp` and the SDK's `FakeProvider`):
1. **Sync**: 2 podcasts, 5 episodes stored (one skipped for missing media), 2 `provider_podcasts` rows; a second `sync_provider` creates nothing new; the `episode_count` values are 3 and 2. After the first sync, `GET /api/admin/providers` shows `last_sync_report` with `podcasts: 2`, `episodes_new: 5` and `episodes_skipped_no_media: 1`.
2. **Sync failures:**
   - `fail=auth`: health `auth` and no podcast stored; `run_cycle` then skips the provider; a config PUT clears the skip;
   - no `token`: `MissingConfig(["token"])`;
   - a held `sync_lock`: the admin sync gives 409 `busy`;
   - `fail=bad_request`, `fail_podcast=p1`: both podcasts are stored, p2's episodes are still stored, the health stays `ok`, and `last_sync_error` names the failure;
   - `fail=limited`, `fail_podcast=p1`: both podcasts are stored, `episodes` is never called for p2, p2 has no episodes, the health is `limited`, and `last_sync_error` names the failure;
   - `fail=auth`, `fail_podcast=p1`: the same with health `auth`; `run_cycle` then skips the provider, and p2 still has no episodes after it;
   - `fail=crash`, `fail_podcast=p1` (in-process `Crashed` from `episodes(p1)`): both podcasts are stored, `episodes` is never called for p2 (rows come in `external_id` order), p2 has no episodes, and the health is `crashed`;
   - an incomplete store: the test adds `CREATE TRIGGER fail_boom BEFORE UPDATE ON episodes WHEN NEW.title = 'Episode 2 (boom)' BEGIN SELECT RAISE(ABORT, 'injected'); END` through `app.repo().pool` and sets `title_suffix` to ` (boom)`; after `sync_provider(…, all_due = true)`, p1 and p2 hold their other episodes, `last_synced_at` is still None for both, and `last_sync_error` is "p1: some episodes could not be stored". After `DROP TRIGGER fail_boom` and `run_cycle`, both podcasts have `last_synced_at` set and an "Episode 2 (boom)";
   - the daily full read: after a first sync, `PUT {config: {title_suffix: " (new)"}}` (the sync it starts reads no episodes, since no podcast is due) and wait until `syncing` is false; then `set_podcast_synced(p1, now − 25 h)` and `set_podcast_synced(p2, now − 30 min)`, and `run_cycle`: p1's titles end in " (new)" (since = None, so the January 2026 episodes are read again), while p2 is not due (no subscribers) and keeps its titles;
   - a `provider_podcasts` row for an external id the fake does not list (`map_podcast("fake", "gone", …)` before the sync): `episodes` is not called for it, so `last_sync_error` stays None.
3. **Feed route:**
   - a valid token gives 200, 3 items for p1, an enclosure equal to the fake media URL, and `Fake &lt;One&gt;` in the title;
   - no token: 401 with `WWW-Authenticate`;
   - a user outside `access = users`: 403; a disabled provider: 403; an unknown provider: 403; an unknown external id: 404;
   - the same `If-None-Match`: 304. After `PUT {config: {title_suffix: " (new)"}}` and `sync_provider(…, all_due = true)`, the ETag differs and the titles end in " (new)";
   - a session cookie without a token: 200; valid Basic credentials without a token: 200;
   - an unknown token with valid Basic credentials: 401;
   - u's token after `UserRepo::set_active(u, false)`: 401; after `set_active(u, true)` again: 200. A deleted user's token (`UserRepo::delete`, which cascades to `feed_tokens`): 401;
   - access revoked (`access = users` without the user) and a matching `If-None-Match`: 403, not 304;
   - an episode without a guid under p1, as an action upload creates them (the test calls `EpisodeRepo::get_or_create_for_url(p1.id, "https://media.test/stub.mp3")` directly, since the upload guard drops such uploads through the API): it is not in the feed;
   - a provider registered with an external id `a b` serves `/feeds/fake/a%20b.xml`;
   - p1 also holds an undated episode (created by the test with `released = None` and a guid): it is the last `<item>`;
   - the body parses with `rpodder_feed::parse_feed` (`parser.rs:30`, the updater's own feed-rs path), so a parse error fails the test. The parsed feed has p1's title, `it` as language and the image; each parsed episode has its guid, the enclosure URL, length 1000, type `audio/mpeg`, the release date and 600 s of duration. The test gives the undated episode, which it creates directly so that `clean_text` never sees it, the title `Raw & <x> "q" 'a' \u{FFFE}`; it parses back as `Raw & <x> "q" 'a' ` (the U+FFFE dropped by `xml_escape`). With `title_suffix` set to ` & "<b>"`, the synced titles parse back exactly as `Episode N & "<b>"`;
   - `TestApp::with_config({"base_url": ""})`: `/feeds/fake/p1.xml` gives 404, `GET /api/admin/providers` has `feeds_enabled: false`, and `POST …/sync` gives 503 `no_base_url`.
4. **Subscriptions:**
   - `POST /api/2/subscriptions/u/dev.json` with `{"add":["http://rpodder.test/feeds/fake/p1.xml?token=<u's token>"]}` gives `update_urls == []`;
   - the database holds one podcast, under the canonical URL;
   - `GET` changes since 0 return the URL with u's token, and `GET /subscriptions/u/dev.opml` contains it;
   - user v, also subscribed, sees v's token;
   - user w, without access, uploading the same URL: 200, and no subscription is stored;
   - with devices `sg1` and `sg2` of u put in one sync group first (`POST /api/2/sync-devices/u.json` with `{"synchronize": [["sg1", "sg2"]]}`), the same tokened `add` uploaded from `sg1` stores the canonical URL as the `ref_url` of both devices' subscriptions (`SubscriptionRepo::list_for_user`), and a `remove` of the tokened URL from `sg1` removes both;
   - `http://rpodder.test/feeds/fake/nope.xml` creates no podcast row;
   - a user subscribed only to ordinary feeds downloads subscriptions and changes, and no `feed_tokens` row is created for them;
   - the same `GET` changes and `GET /subscriptions/u/dev.json` with the header `X-Rpodder-Canonical-Feeds: 1` return the canonical URL, without a token;
   - `GET /subscriptions/u.json`, `/subscriptions/u.opml` and `/subscriptions/u.txt` (`get_user_subscriptions`) contain u's tokened link; `/subscriptions/u.json` with the header has the canonical URL;
   - after `POST /api/2/me/feed-token` as u (a reset), uploading `{"add": [<new link>], "remove": []}` and then `{"add": [], "remove": [<old link>]}` from `sg1` keeps the subscription on `sg1` and `sg2`, and the second upload reports nothing in `update_urls`; one request with both lists does the same; then `{"add": [], "remove": [<new link>]}` removes it from both;
   - a remove of an old link alone, the case "Call sites" accepts: after another reset, `{"add": [], "remove": [<the link before it>]}` from `dev` returns 200 with an empty `update_urls`, the subscription stays on `dev`, and `GET` changes since that upload's `timestamp` return nothing for it; a `remove` of the canonical URL with the header, which is what the web UI's Unsubscribe sends, then removes it;
   - u subscribed through a full-set `PUT /subscriptions/u/dev.json`, then loses access: the same `PUT` again keeps the subscription, and a `PUT` without the URL removes it.
5. **Episode actions and chapters**: an upload with a tokened podcast URL is stored against the canonical podcast; a download returns the uploader's tokened URL. The same upload from a user without access is dropped. After a sync, user w (no access) uploads an action naming the ordinary podcast URL `https://feeds.test/other.xml` and the episode URL `https://media.test/p1/e1.mp3`, which p1 owns: 200, no action is stored, and w's `in_progress` stays empty. A chapter upload from w for the same pair stores nothing, and w's chapter read for it gives 404. A user with access doing the same gets the action stored, on p1's episode. A user with access uploading an action, and a chapter, under p1's own feed URL for `https://media.test/p1/new.mp3`, which p1 does not have: nothing is stored and no episode is created. u, with the tokened link added on `dev`: `GET /api/2/updates/u/dev.json?since=0` (`combined_updates`) returns u's tokened link as the `url` of the podcast in `add` and as the `podcast_url` of each of p1's new episodes in `updates`; with the header `X-Rpodder-Canonical-Feeds: 1` both are the canonical URL.
6. **Directory and access:**
   - `search.json?q=Fake` and the toplist do not list provider podcasts;
   - without access, `podcast.json`, `episodes.json`, `episode.json`, `GET /api/2/me/segments` and the cache prepare give 404;
   - with access, `podcast.json`, `episodes.json` and `episode.json` give 200; `GET /api/2/me/segments` and the cache prepare give 200 once the user is also subscribed, as for any private feed (`find_episode`, `episode_access`);
   - with access, `podcast.json` and `episodes.json` asked with u's tokened feed URL return the canonical URL, without `token=`, as the podcast `url`, and `episode.json?podcast=<the tokened URL>&url=<p1's first media URL>` returns it as `podcast_url`. For an ordinary podcast that the test creates as `https://feeds.test/other.xml` with the episode `https://feeds.test/o1.mp3`, the three asked with `https://FEEDS.test/other.xml` return `https://FEEDS.test/other.xml`, as today;
   - a subscribed user who then loses access gets 404 on `podcast.json`, and still finds the URL, with their token, in their own `GET` subscriptions;
   - `analysis::podcast_is_private` is true for a provider podcast;
   - `podcast.json?url=http://rpodder.test/feeds/fake/nope.xml?token=<u's token>` (URL-encoded) as u: 404, and no podcast row is created;
   - list upload (`lists.rs:212`): after `POST /api/2/lists/u/create.json` with `{"title": "l"}`, `PUT /api/2/lists/u/list/l.json` with `{"podcasts": [<u's tokened feed URL>, "https://feeds.test/other.xml"]}` stores only the ordinary podcast, and `GET /api/2/lists/u/list/l.json` lists only it;
   - segment reports (`segment_reports.rs:65`): with three segments on p1's first episode (`SegmentRepo::replace_for_episode`, as `tests/analysis/reports.rs` seeds them) and w subscribed to the canonical URL directly in the repo (`SubscriptionRepo`, bypassing the gate), `POST /api/2/me/segments/report` with a segment id gives 404 for w, who has no access, and 200 for u, who has access and is subscribed;
   - the filters on the user's own data take u's tokened feed URL like the canonical one: `GET /api/2/episodes/u.json?since=0&podcast=<tokened>` returns u's action on p1, `GET /api/2/me/positions?podcast=<tokened>` returns its position, and `GET /api/2/me/holdings?podcast=<tokened>` lists u's device that holds p1.
7. **Feed updater**: `get_due_podcast_urls` excludes provider podcasts; `update_podcast_feed_forced(<canonical url>)` and `reread_podcast_feed(<canonical url>)` return `Skipped`; for an unknown own URL it creates no podcast; `refresh_if_stale(db, p1.id, <canonical url>, None)` returns `Fresh` (with `last_update` None it would otherwise start a refresh).
8. **External loading** (copies of `tests/docker/fake-provider.sh` in a temp dir):
   - mode 0755 registers `fake-sh` as `External`;
   - a copy without the execute bit, or named `.hidden`, is ignored;
   - a copy edited with `sed` to answer `"contract":2` is skipped;
   - a second copy with the same id is skipped;
   - a copy whose id is changed to `fake` replaces the built-in `fake`, and `DELETE` re-registers the built-in.
9. **Episodes that belong to another podcast** (the fake's media base is `https://media.test`):
   - before the sync, a private podcast `https://feeds.test/x.xml?token=abc` owns an episode with URL `https://media.test/p1/e1.mp3`, a fingerprint row and an analysis job; after it, that episode (same id) belongs to the provider podcast p1, the fingerprint and the job moved too, the feed for p1 lists it, and `episodes_adopted == 1`;
   - a public podcast `https://feeds.test/pub.xml` owns `https://media.test/p1/e2.mp3`, stored with a guid and a release date as a feed read stores it: after the sync it still owns it with its title unchanged, the p1 feed does not list it, and `episodes_skipped_foreign == 1`;
   - a non-http `media` (`javascript:x`, via `with_media_base`) is skipped and counted as no media;
   - before the first sync, an episode-action upload names `https://media.test/p2/e1.mp3` under the public podcast `https://feeds.test/pub.xml`, which creates a stub, and the test backdates its `created_at` by 10 min with raw SQL through `app.repo().pool`: after the sync, the stub (same id) belongs to p2 and the p2 feed lists it;
   - an upload under the same public podcast for `https://media.test/p1/e3.mp3`, not backdated (a stub seconds old, as a feed read leaves a new episode before filling it in): after the sync it still belongs to the public podcast and counts in `skipped_foreign`;
   - a public podcast owns `https://media.test/p2/e2.mp3` with `guid`, `mimetype` and `released` all NULL but a real title ("Real title"): after the sync it still belongs to the public podcast and counts in `skipped_foreign`;
   - an episode action uploaded for the adopted e1 under the old private feed URL is returned by `download_episode_actions` with that old URL in `podcast`, and also by the `?podcast=` filter on the provider feed URL;
   - after the adoption, `feed_updater::store_episodes` on the old private podcast with `Foreign::Share` and an item for `https://media.test/p1/e1.mp3` titled "Old title" leaves the episode under p1 with the provider's title, and counts it in `skipped_foreign`.
10. **Admin API:**
    - a non-admin gets 403;
    - GET returns `token: null` with `"token"` in `secrets_set`;
    - a PUT without `token` keeps it; `""` clears it;
    - enabling with an empty required field: 422 `missing_config` with `fields: ["token"]`; an unknown user: 422 `unknown_user`; an unknown key: 422 `unknown_field` with that key in `fields`;
    - a config-only PUT while enabled returns `syncing: true`; polling `GET` until `syncing` is false then shows `last_sync_at` set;
    - with the entry's `sync_lock` held by the test, `GET` shows `syncing: true` and Sync now gives 409 `busy`;
    - on an enabled row with health `auth` (after a sync with `fail = auth`), a PUT that changes only `access` leaves the health `auth`, returns `syncing: false` and starts no sync; a PUT with `config: {"fail": "none"}` clears it and returns `syncing: true`;
    - a PUT during a sync: with the entry's `sync_lock` held by the test and an `auth` health, a PUT with `config: {"fail": "none"}` returns 200 with `syncing: false` and clears the health; `set_health("fake", "auth", Some("x"), now, Some(<settings_rev read before the PUT>))`, the write the running sync would make, leaves it cleared; after the test drops the guard, `run_cycle` syncs the provider and the health is `ok`;
    - a PUT with `config` for a row whose plugin is missing: 409 `not_loaded`;
    - `PUT {access: "users", users: ["a"]}`, then `PUT {access: "all"}`, then `PUT {access: "users"}`: `GET` shows `users: ["a"]`.
11. **Installer**, against an axum mock on 127.0.0.1 that is also `RPODDER_PROVIDERS_GITHUB_API`, serving the release JSON and the sh script as the asset, with a digest the test computes:
    - a `browser_download_url` on another host: 502 `download_failed`, and no file left;
    - success registers `fake-sh` as `github`;
    - a wrong digest: 422 and no file left;
    - no asset for this OS and ARCH: 422 `no_asset`; no digest: 422 `no_digest`;
    - a hand-placed `fake-sh` file: 422 `id_conflict`;
    - a hand-placed file named `fake-sh` that provides the id `other-sh`: 422 `id_conflict`, and the file is unchanged;
    - with the `providers` row for `fake-sh` naming the mock repo (`set_install("fake-sh", Some(<mock repo>), Some("v1.0.0"))`) and a file `{dir}/fake-sh` that does not start (`exit 1`) and so is not registered, as after a failed swap: `update` succeeds, replaces the file and registers `fake-sh` again;
    - after the mock's tag is bumped, `check_updates()` sets `update_available`;
    - `update` replaces the file;
    - an update whose asset cannot start (`exit 1`) fails at step 6 with 422 and leaves the old file in place and registered;
    - with the entry's `sync_lock` held, `update` and `DELETE` give 409 `busy`;
    - an `Arc<Entry>` for `fake-sh` taken from `entries()` before `update`: afterwards `lock_current` on it gives None (and the row's health is untouched), and `lock_current` on the new `entry("fake-sh")` gives Some; the same old `Arc` after `DELETE` gives None;
    - an asset whose id is `fake` (the built-in registered by the test): 409 `replaces_builtin`; with `replace_builtin: true`, 200 and origin `github`;
    - a leftover `{dir}/.download-x` file is deleted by `load_dir`;
    - `DELETE` removes the file and its state dir.
12. **User API**: `/api/2/me/providers` lists only accessible providers, with the token in `feed_url`; `POST /api/2/me/feed-token` changes the token, and the old one then gives 401.
13. **`reconcile`**, pure:
    - same schema and a valid config: nothing removed, invalid or breaking;
    - a removed field goes to `removed`;
    - a new field with a default gets it; a new optional field without one stays unset;
    - a new required field without a default goes to `breaking`;
    - a stored value that no longer fits (kind changed, or select option gone) goes to `invalid` and is then treated as missing: required with no default → `breaking`, optional → unset.
14. **Reconcile in context**: register the fake at `config_version` 1, enable it with a valid config, then register `FakeProvider::default().with_schema(2, [FakeProvider::default_fields(), vec![channels]].concat())`, where `channels` is a required `text_list`. The stored `token` survives, because the new schema still declares it:
    - the row is disabled with `disabled_reason = 'config_changed'`, and the detail names `channels`;
    - `GET` shows `attention`;
    - `PUT {enabled: true}` gives 422 `missing_config`;
    - `PUT {config: {channels: ["a"]}, enabled: true}` gives 200 and clears `attention`.

15. **Rebase** (`providers::rebase::run(&db, &config, apply)`, the function `cmd_providers` calls):
    - provider podcasts p1 and p2 created under `http://old.test` (`get_or_create_for_url` of `FeedBase::new("http://old.test").feed_url(…)` plus `map_podcast`), with a subscription, a subscription change and an episode action on p1;
    - `run(apply = false)` with `base_url = "http://rpodder.test"` returns `RebaseReport { old_base: Some("http://old.test"), new_base: "http://rpodder.test", applied: false, counts: RebaseCounts { podcasts: 2, subscriptions: 1, subscription_changes: 1, episode_actions: 1 } }`, and every row is as before (the rollback);
    - `run(apply = true)` returns the same counts with `applied: true` and changes those rows; then `check_feed_base` with the new base and the first URL of `provider_podcast_urls()` is Ok, and `/feeds/fake/p1.xml?token=…` gives 200;
    - `run(apply = true)` once more: `applied: false` and zero counts ("already at");
    - a third mapping whose URL has another base: `run` fails, naming its podcast id, and no row changed;
    - a podcast row created directly at `http://rpodder.test/feeds/fake/p2.xml` (not mapped) before the run: `run` fails, naming p2's id and that row's id, and no row changed;
    - `base_url = ""`: `run` fails with "RPODDER_BASE_URL is empty or invalid".
    - `startup_guard`: Ok on a fresh database; after the mappings under `http://old.test`, Ok with that base, and Err with `http://rpodder.test` or None, the message naming `http://old.test` and `rpodder providers rebase`.
16. **Aliases** (a fresh `TestApp`, after a sync of the fake; users u with access and w without):
    - the dedup: a feed served with `serve_xml` (`tests/feed_refresh.rs:352`, which becomes `pub(super)`), whose first item has the enclosure `https://media.test/p1/e1.mp3`. `feed_updater::update_podcast_feed_forced(<its url>)` does not return `Merged`; p1 still has exactly one `podcast_urls` row; the fresh podcast exists, and e1 still belongs to p1 with the provider's title;
    - reads by id: after `PodcastRepo::add_url(p1, "https://feeds.test/alias.xml")` (an alias made by hand), w gets 404 from `podcast.json`, `episodes.json` and `episode.json` with that URL, and u gets 200 from `podcast.json`. A subscription upload of the alias stores nothing, for w and for u;
    - the primary URL: a public podcast `https://feeds.test/pub2.xml` owns `https://media.test/p1/e3.mp3`, stored with a guid and a release date, and gets the second URL `https://feeds.test/pub2.xml?token=zzz` with `add_url`. After a sync it still owns e3, and `episodes_skipped_foreign` counts it;
    - no auth for public podcasts: `podcast.json` for an ordinary podcast with a wrong Basic password gives 200.

**Web** (`cd web && bun run test`, `node --test`; `src/lib/providers.test.ts` is added to the `test` script's file list): `providers.test.ts` covers `configToForm`/`formToConfig` for each kind, including line splitting for `text_list` and the unchanged secret.

**Docker E2E**, `tests/docker/tests/20_providers.sh`, on `sqlite` and `postgres`, with `COMPOSE_PROJECT_NAME=rpodder-e2e` and only after the user's OK.

- `tests/docker/fake-provider.sh`, committed with mode 100755, is the shell plugin. It shows that a plugin can be written in any language:

  ```sh
  #!/bin/sh
  # Test provider plugin: answers rpodder's protocol with canned JSON.
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    method=$(printf '%s' "$line" | sed -n 's/.*"method":"\([a-z]*\)".*/\1/p')
    podcast=$(printf '%s' "$line" | sed -n 's/.*"podcast":"\([^"]*\)".*/\1/p')
    [ -z "$id" ] && continue
    case "$method" in
      describe) result='{"id":"fake-sh","name":"Fake (sh)","version":"1.0.0","contract":1,"config_version":1,"config":[{"key":"token","label":"Token","kind":"secret","required":true}]}' ;;
      check) result='{}' ;;
      podcasts) result='[{"id":"s1","title":"Shell One"},{"id":"s2","title":"Shell Two"}]' ;;
      episodes) result="[{\"id\":\"${podcast}-e2\",\"title\":\"Episode 2\",\"released\":\"2026-01-02T06:00:00Z\",\"media\":\"http://mock-rss:8888/media/tone-${podcast}-e2.wav\"},{\"id\":\"${podcast}-e1\",\"title\":\"Episode 1\",\"released\":\"2026-01-01T06:00:00Z\",\"media\":\"http://mock-rss:8888/media/tone-${podcast}-e1.wav\"}]" ;;
      *) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"method not found"}}\n' "$id"; continue ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
  done
  ```

- `tests/docker/compose.e2e.yml`, an override file, for both `rpodder-sqlite` and `rpodder-release` (the services `run-integration.sh` starts, `docker-compose.yml:90` and `:130`):

  ```yaml
  services:
    rpodder-sqlite:
      environment:
        RPODDER_BASE_URL: http://host.docker.internal:3005
      volumes:
        - ./tests/docker/fake-provider.sh:/app/data/providers/fake-provider:ro
    rpodder-release:
      environment:
        RPODDER_BASE_URL: http://host.docker.internal:3005
      volumes:
        - ./tests/docker/fake-provider.sh:/app/data/providers/fake-provider:ro
  ```

  - `http://host.docker.internal:3005` is the origin the test container uses (`run-integration.sh:116`), so the URLs canonicalize.
  - The file is bind-mounted inside the providers directory, which the Dockerfile now creates owned by `rpodder` and which the `sqlite-data` or `providers-data` volume copies on first use, so rpodder can still create `.state/` next to it. Compose resolves the relative path against the project directory (the first `-f` file's).
  - `environment:` in the override wins over `env_file: .env.oauth`, only for the E2E. The main `docker-compose.yml` keeps the user's own runs unchanged, apart from the `providers-data` volume.
- `run-integration.sh` adds `-f "$ROOT/docker-compose.yml" -f "$ROOT/tests/docker/compose.e2e.yml"` to its compose commands, next to the `compose_profiles` variable it already passes everywhere, as `compose_files`. `ROOT` is the repo root computed from the script's own path (`$(cd "$(dirname "$0")/../.." && pwd)`), so the script works from any directory. Apart from that and the startup-guard check after the tests (below), nothing changes: the plugin is there when rpodder starts.
- Analysis stays on, since `12_segments.sh` and `13_analysis_requests.sh` skip without it and 14 and 16 depend on it. The shell plugin's media URLs are therefore real audio: `http://mock-rss:8888/media/tone-<podcast>-eN.wav`, the address the other suites' rpodder already reaches (`MOCK_FEED_HOST`, `12_segments.sh:11`). In `tests/docker/mock-rss.py` the exact match `elif self.path == "/media/tone.wav":` becomes `elif re.fullmatch(r"/media/tone(-[\w.-]+)?\.wav", self.path):`, still calling `handle_tone()`, so `/media/tone.wav` (`09_web_player.sh:56`) answers as before and every `tone-*.wav` serves the same WAV. A subscription to a shell podcast in step 5 may then queue analysis jobs; they download and decode the tone like any episode, and `20_providers.sh` checks nothing about them. Suite 20 runs after the analysis suites, so its jobs cannot change their counts. It is numbered 20 because `18_podcast_cuts.sh` and `19_up_next.sh` landed first; the harness only sorts the files.
- The bind mount relies on `/app/data/providers` existing in the volume. `run-integration.sh` starts from fresh volumes (`down -v`), which copy it from the image; on an older volume without it, Docker would create it owned by root.
- Steps of `20_providers.sh`. User A is `$RPODDER_USER`, the admin the harness creates (`testuser`, `run-integration.sh:102`), sending `$AUTH_HEADER`. User B is `provider_b`, created as in `16_episode_cache.sh:104-110` (`POST /api/admin/users`; on 409, set the password and activate). `P` below is `.providers[] | select(.id == "fake-sh")` applied to `GET /api/admin/providers`; `wait_until` is the helper at `entrypoint.sh:91`.
  1. `GET /api/admin/providers` as A: 200, `P | .name` is `"Fake (sh)"` and `P | .enabled` is false.
  2. Before the plugin is enabled, A uploads one episode action for the shell plugin's first episode under a private podcast URL: `POST /api/2/episodes/<$RPODDER_USER>.json` with `[{"podcast": "http://mock-rss:8888/feed/private-e2e?token=e2e", "episode": "http://mock-rss:8888/media/tone-s1-e1.wav", "action": "download", "timestamp": "2026-01-01T00:00:00"}]`: 200. That creates a podcast whose URL is private by the token heuristics (so the updater never fetches it) and a stub episode for that media URL.
  3. `PUT /api/admin/providers/fake-sh` as A with `{"enabled": true, "access": "users", "users": ["<$RPODDER_USER>"], "config": {"token": "e2e"}}`: 200. Then `wait_until` polls `GET /api/admin/providers` until `P | .podcasts` is 2 and `P | .syncing` is false. `P | .last_sync_report.episodes_adopted` is 1: the stub of step 2 moved to "Shell One". `GET /api/2/episodes/<$RPODDER_USER>.json?since=0` still returns the action with `podcast` equal to the private URL of step 2 (actions keep their `podcast_ref_url`).
  4. `GET /api/2/me/providers` as A: `.[] | select(.id == "fake-sh") | .podcasts | length` is 2. `FEED` is the `feed_url` and `CANON` the `url` of the podcast titled "Shell One". `curl` of `FEED` with no credentials: 200, and `grep -o '<item>' | wc -l` gives 2 (it counts occurrences, whatever the body's line breaks). `CANON` (no token): 401. `CANON?token=<B's token>`: 403; B's token is `.token` of `POST /api/2/me/feed-token` as B, since without access B has no `feed_url` to read.
  5. `POST /api/2/subscriptions/<$RPODDER_USER>/e2e.json` as A with `{"add": [FEED], "remove": []}`: 200. `GET /api/2/subscriptions/<$RPODDER_USER>/e2e.json?since=0`: `.add` contains `FEED`. `GET /search.json?q=Shell`: no item's `url` starts with `CANON`.
  6. `GET /subscriptions/<$RPODDER_USER>/e2e.opml` and `/subscriptions/<$RPODDER_USER>/e2e.txt` as A contain `FEED`; the `.txt` request with `X-Rpodder-Canonical-Feeds: 1` contains `CANON` and no `token=`.
  7. `POST /api/admin/feeds/update/single?url=<CANON>` as A: 200 and `.status` is `"skipped"`. This checks the wiring in `main`: without the global feed base, the updater would not recognise its own feed, would try to fetch it, and would answer 502 `failed`.
- After the test container, still before the cleanup, `run-integration.sh` checks the startup guard, on both profiles, against the database the tests just filled (it has provider podcasts from step 3). It runs a second `rpodder serve` inside the running service container, with another base and another port, and expects it to stop before it listens:

  ```sh
  # Provider startup guard: the same database under another base must refuse to start.
  guard_rc=0
  guard_out=$(perl -e 'alarm 60; exec @ARGV' docker compose $compose_files $compose_profiles exec -T \
    -e RPODDER_BASE_URL=http://other.test:3005 -e RPODDER_PORT=3999 "$service" rpodder serve 2>&1) || guard_rc=$?
  if [ "$guard_rc" -eq 0 ] || [ "$guard_rc" -eq 142 ] || ! grep -q "rpodder providers rebase" <<<"$guard_out"; then
    echo "FAIL: provider startup guard (exit $guard_rc)"; rc=1
  else
    echo "PASS: provider startup guard"
  fi
  ```

  `$compose_files` holds the two `-f` options above. `perl`'s `alarm` (kept across `exec`) ends the command after 60 s with status 142 if the guard is missing and the second server listens on 3999; that server then dies with the container at the cleanup. The check starts no new container and removes no volume.
  On `postgres`, the E2E is what runs the new SQL through the real router, the server-side SQL of the adoption path included: steps 2 and 3 run `store_episodes` with `AdoptFromPrivate`, `primary_url_is_private` and `podcast_urls_ordered` (raw queries in `analysis/mod.rs`) and `adopt_episode`. The repo tests against `RPODDER_TEST_PG_URL` cover the rest of `ProviderRepo` there, `rebase_feed_urls` included. `rpodder providers rebase` itself is covered by server test 15 and the db tests, not by the E2E, since it runs with rpodder stopped.

**Build and lint**: `cargo fmt --all -- --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`, `cargo build --no-default-features`, and `cd web && bun run build && bun run test`.

**Manual check with Chrome MCP** on `http://localhost:5173`, after the user approved the mocks and the web UI is built, with the backend on :3006 (`RPODDER_BASE_URL=http://localhost:3006`) and a copy of `tests/docker/fake-provider.sh` (mode 0755) in its providers dir. Each bullet passes when the page shows what the bullet lists and the browser console shows no error:
- the admin Providers section, on the "Fake (sh)" card:
  - Token `x`, Enabled, Save: the card shows "Syncing…", then health "OK" and "2 podcasts"; after a reload the Token input is empty, with the placeholder "Saved, leave empty to keep";
  - "Only these users" with the admin ticked, Save, reload: the same user is still ticked;
  - Install with `owner/does-not-exist` and the checkbox ticked: the API's error message appears under the form, and no card is added;
  - the update badge is not checked by hand: it needs a GitHub release, the installer tests cover `update_available`, and the card only renders that field as drawn in the approved mock;
- `/providers`: the nav shows Providers; Subscribe on "Shell One" turns into Subscribed, and the podcast is in the library; Copy feed link shows "Copied", and the copied URL opened in a new tab returns RSS with 2 `<item>`s; Reset my feed link, after the confirmation, lists a new `feed_url`, and the old URL now answers 401;
- the podcast page of "Shell One": its title and the two episodes, "Episode 2" first. Playback is not part of this check: the sh plugin's media URLs are on `mock-rss`, which the browser cannot reach, and nothing in playback is specific to providers (the player loads the episode's URL as for any podcast, and server test 6 covers segments and the cache for a provider podcast). The owner's manual Il Post check plays a real episode.

## Implementation order

Each step ends green. Commits happen only when the user asks.

1. **The SDK repo**: types, protocol, `serve_io`/`run`, `ProcessProvider`, the fake and its bin, tests, `LICENSE-MIT` and `LICENSE-APACHE`, and a README covering the contract, the asset convention, the cleared environment (and the proxy variables it keeps), logging rules, the rule that `check` must reuse a cached login (it runs at every 30-min cycle, so a plugin that logs in each time can get its account locked), and the liability note.
2. **The Il Post repo**: library, binary, tests, `LICENSE`, and the manual check.
3. **rpodder** in a new worktree `~/src/rpodder-worktrees/rpodder-providers`, branch `am/providers`, from the head of `am/rpodder` (the user's decision). The episode cache is already committed there (`a878125`, migrations 014 and 015), so the new migration is 016. First the `providers/` clones, the `/providers/` line in `.gitignore`, `exclude`, the path deps, the temporary Docker lines, and the permanent ones (the runtime `mkdir`, `tini`, the `providers-data` volume, the Helm `RPODDER_PROVIDERS_DIR`). Then:
   1. `own_feeds`, `podcast_key` and `check_feed_base` in rpodder-core, with their tests;
   2. migration 016 and `ProviderRepo` on both databases (with `adopt_episode`), with the repo tests;
   3. the `store_episodes` refactor with `Foreign`, and the feed updater guard;
   4. `Providers` and loading, the global set in `main` before any subcommand, the startup guard in `cmd_serve`, and `rpodder providers rebase`;
   5. sync;
   6. the feed route and tokens. Every new route goes into `api_router` (`main.rs:400`), which `cmd_serve` and `TestApp` share: `/feeds/{provider}/{feed}` in `public` (`:582`), the admin routes in `admin` (`:524`), the user routes in `authenticated` (`:402`);
   7. the route helpers and every call site;
   8. the admin API;
   9. the installer and the update loop;
   10. the mocks in the Design canvas (see "Web UI files"). The web UI is built only after the user approves them; until then this step ends at the mocks, and the other steps do not wait for it. The references in "Mocks first" are what the mocks are drawn from, not a layout to build against; the install form, the access list and the attention strip are laid out in the mocks;
   11. documentation:
       - CLAUDE.md: the config rows, the repo-trait count (counted in `repo.rs` then), the workspace note;
       - `configuration.md`;
       - a new `docs/src/admin-guide/providers.md`: install, access, the liability and OS-user notes, tokens in proxy logs, the token link rather than Basic (one password hash per poll), copying links from the Providers page (another hostname does not work), a volume for `/app/data/providers`, keeping `RPODDER_BASE_URL` stable once providers are used (rpodder refuses to start otherwise) and moving to a new address with `rpodder providers rebase` (rpodder stopped; apps re-add the feeds), turning providers off by disabling the plugins (provider podcasts are never deleted, so afterwards the base can only be kept or rebased), removing plugins that are not used (each stays resident), fixing the base before running any other subcommand, what old app links do after a rebase (a hidden private row; a full-set sync drops the moved subscription) and why rpodder must be stopped for it, the rare rebase stop when another podcast already has a new URL, admins having no read exception (an admin adds themselves to read a provider's podcasts), providers needing one rpodder process per database (two processes run two sync loops, log in to the service twice per cycle and hold different plugin files; with Helm keep `replicas: 1` and use `strategy: Recreate`, so a rollout does not overlap two pods), the startup refusal under systemd (`Restart=on-failure` in `config/rpodder.service` restarts rpodder in a loop with the same log line until the base is fixed; on Kubernetes the pod goes into CrashLoopBackOff), a custom `RPODDER_PROVIDERS_DIR` under systemd having to sit inside `ReadWritePaths=/var/lib/rpodder` (`ProtectSystem=strict`), and moving from ilpostapi feeds (episodes move to the plugin's podcasts; unsubscribe the old feeds; a user without provider access keeps their past plays of moved episodes but cannot record new ones; an old ilpostapi feed added after the plugin shows no episodes in rpodder, since the provider podcast has them);
       - `docs/src/api/admin.md`, `docs/src/api/auth.md` (feed tokens), `docs/src/user-guide/web-ui.md`;
       - `docs/src/getting-started/kubernetes.md` and `deploy/helm/rpodder/README.md`: the providers directory on the PVC, and one instance (critic 6 below);
       - `config/rpodder.example.toml`: a commented `providers_dir` and `providers_update_check_hours`;
       - `docs/API_REFERENCE.md` and the `mkdocs.yml` nav.
4. `/eg-precommit-review` with ponytail, then, after the user's OK, the repo tests against PostgreSQL and the E2E (both with `COMPOSE_PROJECT_NAME=rpodder-e2e`), then the before-merge checklist after the user's OK on GitHub.

## Out-of-scope follow-ups

- rpodder calling `media()`: done in [provider-media.md](provider-media.md) (`File` answers through the shared episode cache, the media route, prefetch, `resolve` from Add feed). Still open there: `Url` answers, and analysis of those episodes.
- A file store that rpodder manages for plugins (the user's request, 2026-12-03, for the next version), so plugins stop managing their own files. Today an external plugin gets `{dir}/.state/<file name>/` as its working directory, `HOME` and `TMPDIR`, on local disk with no size cap and no cleanup, and a built-in gets nothing. The SDK would give each plugin two things. The first is a cache with keys and expiry, backed by the shared episode cache's backend (disk, or S3 in a cloud install), with a namespace and a size cap per plugin. The second is a local scratch directory for temporary work, emptied by rpodder. A `File` answer would be written there and adopted into the episode cache.
- A YouTube plugin (yt-dlp extracting the audio) or a Spotify one needs `File`: rpodder's side is in [provider-media.md](provider-media.md). Its list of channels or shows already fits a `text_list` setting.
- `migrate_config(from_version, config) -> config`, an optional plugin call, so a renamed or removed setting can keep its value. This is Home Assistant's `async_migrate_entry`.
- Remote providers over HTTP, through the same trait and an SDK `serve_http`.
- An admin nav badge when plugin updates are available.
- Detecting podcasts and episodes a provider removed.
- Recognising feed URLs on alias hosts.
- After a rebase, moving podcast apps to the new links automatically (a remove-and-add subscription change per device).
- Deleting provider podcasts, for an instance that stops using providers.
- Counting only subscribers with access in the sync cadence.
- Spawning external plugins lazily, or only for enabled providers.
- Throttling failed Basic-auth attempts, for every route.
- Installing from private GitHub repos, and signature checks (minisign or cosign) of plugin binaries.
- Matching `podcast_ref_url` in the `?podcast=` filter of episode-action downloads, so the old feed's filter still finds the actions of moved episodes.
- A backoff for a provider podcast whose `episodes` call keeps failing, which v1 asks again every cycle.
- Sandboxing external plugins with Landlock or seccomp.
- Per-user credentials ("bring your own account"), for services whose terms forbid sharing.
- Asking Il Post for permission (open question 2 of the brief). Which users the instance serves (open question 1) decides the terms-of-service risk of a shared account. That is the admin's call, and the admin guide says so.

## Revision log

**Errata after the gates closed on revision 17** (wording only, no change to the design): `-32602` carries the fixed message `invalid params` (ponytail's SDK review); the suggestions sentence names the tag branch, and the `first_read` sentence covers a found provider podcast; both from the round-17 critic's notes.

**Revision 17** answers round 16: the critic's 3 points and ponytail's optional N1. The readiness pass found revision 16 implementable. Nothing here needs a decision from the user.

- Critic 1: the E2E now checks the wiring in `main` and `cmd_serve` that the server tests bypass: step 7 of `20_providers.sh` (the admin single-feed update answers `skipped` for an own feed) and a startup-guard check in `run-integration.sh` (a second `rpodder serve` under another base exits with the rebase message before it listens).
- Critic 2: a new `settings_rev` column, which `update_provider_settings` increments; the sync's `set_health` passes the rev it read, so a sync that started before a PUT cannot write `auth` over the new settings. Repo test 1 and server test 10.
- Critic 3: both databases already sort undated episodes last (`NULLS LAST` on PostgreSQL), so the feed keeps the SQL order and `order_items` and its unit test are gone.
- Ponytail N1: Il Post maps a 403 on one podcast's episodes, after a successful new login, to `BadRequest`, so one podcast the account may not open does not pause the provider.

**Revision 16** answers the critic of round 14 and ponytail's change in round 15. The readiness pass found revision 15 implementable. One point (critic 2) is a trade-off taken without the user; it is reversible and listed in the report.

- Critic 1: server test 4 checks `get_user_subscriptions` (`/subscriptions/u.json|.opml|.txt`) and test 5 checks `combined_updates` (`add` and `updates[].podcast`), with and without the canonical header.
- Critic 2: a remove of the old link alone after a reset is skipped like the re-add's remove, since rpodder cannot tell them apart; the call-site table states the outcome, its bound and the way out (Unsubscribe in the web UI), the reset confirmation tells the user, and server test 4 covers it.
- Critic 3: `ends_cycle` (`Auth`, `Limited`, `Blocked`, `Timeout`, `Crashed`) sets the health and ends the provider's cycle from `podcasts` and from `episodes`; an `auth` health then pauses the provider. The fake gains `fail = bad_request` for the per-podcast path; server test 2 covers `bad_request`, `limited` and `auth` with `fail_podcast`. The failure table follows.
- Ponytail F1: the web tests run under `node:test`, not vitest; `providers.test.ts` starts with `// @ts-nocheck` and is added to the `test` script's file list.

**Revision 15** answers round 14: the readiness pass's four questions. Ponytail approved revision 14. Nothing here needs a decision from the user.

- Readiness 1: `formToConfig` leaves out unchanged keys and an empty secret input, so an untouched form sends `config: {}` and does not count as `retry`; web unit cases (`node:test`, revision 16).
- Readiness 2: `sync_provider` returns `SyncError::NoBaseUrl` before step 1 when `state.feed_base` is None.
- Readiness 3: `serve_io` sends a host-only error from the wrapped provider as kind `internal`; SDK test 7.
- Readiness 4: `validate_describe` also requires a non-blank `name` and a non-empty `version`; SDK test 7.

**Revision 14** answers round 13: the readiness pass's three questions. Ponytail approved revision 13. Nothing here needs a decision from the user.

- Readiness 1: `ProcessProvider::spawn` makes the program path and the work dir absolute, so a relative providers dir gives the child an absolute cwd, `HOME` and `TMPDIR`; SDK test 12.
- Readiness 2: `providers_update_check_hours` is set from the environment or the config file, not in Settings → Server, so the example toml keeps it.
- Readiness 3: the Il Post plugin reads `size` and `milliseconds` as a number or a numeric string, since no sample shows the type; fixture and test.

**Revision 13** answers round 12: the critic's 3 points. Ponytail approved revision 12 (its optional clause on a frozen `last_synced_at` is in) and the readiness pass found it implementable. Nothing here needs a decision from the user.

- Critic 1: a subscription `remove` of an own feed link with a token that is not the user's current one (an old link after a reset) is skipped, so removing the old link after re-adding the new one keeps the subscription; `own_feed_token`; server test 4.
- Critic 2: the directory handlers give `needs_fetch`, `first_read` and `refresh_if_stale` the key, and an unknown own URL answers 404 before `first_read`, so no token reaches a log line; server test 6.
- Critic 3: a stub is adopted only when older than 5 min, so a sync between a feed read's create and its update cannot take a public feed's new episode; the remaining case (a failed metadata write) is stated and accepted; server test 9.
- Also: the feed parser's public path is `rpodder_feed::parse_feed`.

**Revision 12** answers round 11: the critic's 4 points. Ponytail approved revision 11 and the readiness pass found it implementable. Nothing here needs a decision from the user.

- Critic 1: a PUT clears an `auth` health and starts a sync only when it enables the plugin or changes its config (`retry`); an access-only edit does neither, so rejected credentials are not retried by it; admin API test.
- Critic 2: an incomplete store (a failed create, update or adoption) leaves `last_synced_at` unchanged, so the podcast is read again with the same `since`, and puts "some episodes could not be stored" in `last_sync_error`; server test 2 injects the failure with a SQLite trigger.
- Critic 3: the E2E creates a stub under a private podcast URL before enabling the plugin and checks `episodes_adopted`, so the adoption path's server-side SQL runs on PostgreSQL.
- Critic 4: server test 6 covers the list upload, segment reports and the `?podcast=` filters with a tokened URL.
- Ponytail (optional, on revision 12): an episode that always fails keeps `last_synced_at` frozen; stated, with its bound.

**Revision 11** answers round 10: ponytail's nit, the readiness pass's two questions and the critic's 3 points. Ponytail approved revision 10. Nothing here needs a decision from the user.

- Ponytail nit: db test 10 checks that `toplist(3)` still returns 3 rows.
- Readiness 1: server test 3 creates its guid-less episode with `EpisodeRepo::get_or_create_for_url`.
- Readiness 2: the E2E script is `20_providers.sh` (renumbered from 18 when rebased onto the listening, cuts and Up next work).
- Critic 1: the `NOT EXISTS` clause wraps the existing condition in parentheses, so the `OR` chains of the `LIKE` and `ILIKE` fallbacks cannot bypass it.
- Critic 2: `Providers::lock_current` takes the lock and checks that the entry is still the registered one, for the cycle, Sync now and the PUT-started sync, so a stale entry from a snapshot never syncs after an Update or Remove; installer test.
- Critic 3: E2E step 3 (step 4 since revision 12) counts `<item>` occurrences, not lines.

**Revision 10** answers round 9: ponytail's one change and its optional one, the readiness pass's question and the critic's 5 points. Nothing here needs a decision from the user.

- Ponytail F1: install step 7 no longer refuses a file at `{dir}/{id}` when the `providers` row names this repo, so Update repairs a failed swap or a plugin that stopped loading; installer test.
- Ponytail (optional): the Helm values set `replicas: 1` and `strategy: Recreate`.
- Readiness: the manual Chrome check has a pass criterion for each bullet and no playback with the sh plugin, with the reason.
- Critic 1: the E2E override keeps analysis on; the shell plugin's media are the mock's tone WAV on port 8888, and `mock-rss.py` serves `tone-*.wav`.
- Critic 2: `toplist` and `search` leave provider podcasts out in SQL on both databases, before the `LIMIT`; db test 10.
- Critic 3: `podcast.json`, `episodes.json` and `episode.json` keep echoing the caller's input, except an own feed URL, which comes back canonical (`echo_url`); server test 6.
- Critic 4: the `combined_updates` field is `podcast` (`EpisodeActionUpdate`).
- Critic 5: `GET /api/2/me/listening` is own history, under the accepted rule.

**Revision 9** answers round 8: the critic's 9 points and the readiness pass's two small notes. Ponytail approved revision 8 with no changes. Nothing here needs a decision from the user.

- Critic 1: plugin stderr is logged with target `rpodder::provider`, inside the default `rpodder=info` filter.
- Critic 2: `--init` on the three Docker test commands, so killed grandchildren are reaped.
- Critic 3: server test 3 parses the feed with `rpodder_feed::parse_feed` and checks every mapped field, escaping and the dropped U+FFFE.
- Critic 4: `providers::startup_guard` holds the guard's glue and server test 15 calls it; the admin guide covers the systemd restart loop and CrashLoopBackOff.
- Critic 5: install step 7 refuses when `{dir}/{id}` is a file that is not this entry's; installer test.
- Critic 6: the admin guide and `kubernetes.md` say providers need one rpodder process (`replicas: 1`, `strategy: Recreate`).
- Critic 7: the updater guard moves to `update_podcast_feed_with`, and `refresh_if_stale` returns `Fresh` for an own URL first; server test 7.
- Critic 8: server test 3 covers inactive and deleted users' tokens; `episodes.json` stops echoing the caller's URL, like `podcast.json`.
- Critic 9: `all_settings` becomes `pub(crate)`; `config/rpodder.example.toml` and the systemd note join the docs.
- Readiness notes: `TestApp::register` takes `Arc<dyn Provider>`; `mod providers;` in `src/tests/mod.rs`.

**Revision 8** answers round 7: the critic's 6 gaps, the readiness pass's 11 questions and ponytail's two asks on revision 7. It needs no new decision from the user; the points stated as accepted are technical and follow the user's earlier decisions.

- Critic 1: both `propagate_to_sync_group` calls in `upload_subscription_changes` take the key, and the gate runs inside the loops, so `update_urls` and its zip are unchanged; server test 4.
- Critic 2: the history (`admin.rs:864`) and favorites join the accepted "own history"; the history's `podcast_url` stays canonical, like the other web-UI outputs.
- Critic 3: a stub seeded on purpose is stated as accepted: the user already had the audio URL.
- Critic 4: the Helm chart sets `RPODDER_PROVIDERS_DIR=/data/providers` on its PVC; its README and `kubernetes.md` say so.
- Critic 5: `rebase_feed_urls` runs one set-based UPDATE per column, so each table is read once; no index is added. Db test 8 uses three pairs.
- Critic 6: a podcast whose `episodes` keeps failing is asked again each cycle, stated as accepted, since setting `last_synced_at` on a failure would make the next `since` skip unread episodes; a backoff is a follow-up.
- Readiness 1: `FakeProvider::with_exit_on_crash()`, called by the bin. 2: branch from the head of `am/rpodder`, where the cache is committed. 3: the web UI waits for the mock approval; the references feed the mocks. 4: `cmd_providers` opens the database like `cmd_analysis` and migrates like `cmd_serve`. 5: `subscribed` compares podcast ids. 6: `users` maps through `UserRepo::list_all()`. 7: the stored report is read back as `serde_json::Value`. 8: `set_install(None, None)` also clears `latest_checked_at`. 9: the E2E steps spell out users, requests and jq paths. 10: the manual Il Post check is an exact script, run by the user. 11: Il Post stops at 5000 items with one stderr line.
- Ponytail P1: `podcast_urls_ordered` is shared by `podcast_is_private` and `primary_url_is_private`. P2: the dedup's "not merged" line is at debug.

**Revision 7** answers round 6: ponytail's two changes and three nits, the critic's 12 gaps and the readiness pass's 9 questions. It needs no new decision from the user; ponytail's S1 is applied without dropping the `github.com` rule for the first download URL, which the user decided (Q16a).

- Critic 1 (aliases, high): the dedup refuses to merge into a provider podcast ("Aliases"); every read checks access by podcast id (`require_podcast_read`, `require_podcast_access`), and `require_url_access` is gone; `UploadGate::accept` decides by the podcast a URL resolves to and never accepts an alias of a provider podcast; adoption reads the owner's primary URL (`primary_url_is_private`), not any of its URLs; server test 16.
- Critic 2: an upload that names a provider podcast attaches only to its existing episodes (`EpisodeRepo::find_by_url`), so users cannot create stubs there; server test 5.
- Critic 3: `last_sync_report` (migration 016, `ProviderRow`, `set_sync_result`, `AdminProvider`, the card's skipped lines, a failure-mode row); server test 1, db test 1.
- Critic 4: the `?podcast=` filter on the old feed URL is stated as an accepted regression, with a follow-up.
- Critic 5: `require_podcast_read` authenticates only for provider podcasts; server test 16.
- Critic 6: `PodcastRepo::find_by_ids`, one query; db test 9.
- Critic 7: the Il Post token cache matches email and password; Il Post test.
- Critic 8: `spawn` retries on `ETXTBSY`; the download is closed before step 6.
- Critic 9: error texts never quote plugin output; SDK test 9.
- Critic 10: the Remove case names `disabled_reason = 'config_changed'`.
- Critic 11: `provider_podcasts` is sorted in Rust; db test 8.
- Critic 12: Basic without a token on the feed route (server test 3); the alias and the dedup (server test 16). CORS is stated in "Route helpers" (same-origin, and permissive anyway) rather than tested: the Rust tests run no browser.
- Readiness 1: the Docker commands for the two repos and the new worktree. 2: `try_wait` before each call; SDK test 10. 3: `effective_config`, used by the sync, the PUT and the API. 4: Il Post data-call errors, with tests. 5: the login sends neither `Apikey` nor `Token`. 6: visual references until the mocks exist. 7: the `both!` harness moves to `tests/common/mod.rs`. 8: `cap_episodes` becomes `pub(crate)`. 9: the two repos' manifests and the SDK's features.
- Ponytail G1: `tini` in the image. S1: one `allowed(url)` predicate for every hop, plus the user's host rule for the first URL; install unit test. Nits: `is_xml_char` shared by `clean_text` and `xml_escape`; stderr cut at a char boundary (`truncate_line`, SDK test 11); `AcceptRequired` leaves `InstallError`.

**Revision 6** answers round 5: ponytail's four changes (F1–F4), the critic's 13 gaps and the readiness pass's 12 questions. The user decided two points on 2026-12-02 ("ok procedi"): Q15a and Q16a.

- **Daily full read** (ponytail F1): `full_read` is true when the last sync is on an earlier UTC day, so subscribed podcasts get it too. Test: sync.rs unit test.
- **Who sets the global** (ponytail F2, critic 3): `main` sets it; `cmd_serve` no longer calls `set_feed_base`; the guide says to fix the base before other subcommands.
- **One rebase method** (ponytail F3, readiness 2): `rebase_feed_urls(pairs, apply)`, the dry run rolls back; `rebase_counts` is gone. Ponytail's optional cut: `any_provider_podcast_url` is gone too, and the guard takes the first row of `provider_podcast_urls`. Tests: db 7–8, server 15.
- **After a rebase** (ponytail F4): stray rows from old links, a full-set sync dropping the moved subscription, and why rpodder must be stopped, all in the guide.
- **Provider episodes under another podcast URL** (critic 1, 10; user: Q15a): `UploadGate::accept_episode` drops action and chapter uploads for an episode whose provider podcast the user cannot access; chapter reads give 404. Past plays stay in the user's history, stated. Tests: server 5.
- **Rebase collision** (critic 2): the command stops when another podcast already has a new URL. Test: server 15.
- **Dev clones** (critic 4): the `~/src` repos are the source of truth; clones follow with `git pull`.
- **Process group and stderr** (critic 5): the child leads its own group, every kill is `killpg`; a task drains stderr. Test: SDK 8.
- **Installer download** (critic 6; user: Q16a): the plain reqwest client that honours the proxy, a host check, https-only redirects, a streaming 100 MiB cap and SHA-256 while streaming. Test: server 11.
- **XML validity** (critic 7): `clean_text` and `xml_escape` drop the characters XML 1.0 forbids; `xml_escape` escapes `'`. Tests: sync.rs, helpers.rs.
- **ETag** (critic 8): microseconds.
- **Analysis in flight during adoption** (critic 9): accepted and stated, with the reanalyse command.
- **E2E** (critic 11, readiness 9): user B and B's token are spelled out; a step checks OPML and txt with and without the header; what PostgreSQL coverage comes from where.
- **Outputs** (critic 12): `feeds_with_titles` pairs are named; `podcast.json` returns the canonical key; `subscription_upgrades` needs no change, with the reason.
- **Smaller points** (critic 13): HEAD through axum; `MAX_PODCASTS_PER_PROVIDER = 2000`; the guide notes that the guard stays armed once provider podcasts exist.
- **Readiness**:
  - 1: the stub's title is compared with the normalized URL;
  - 3: `RebaseReport` is defined;
  - 4: `IlPost::with_retry_delay`;
  - 5: `InstallError` is defined;
  - 6–7: the `config` value types and the `podcasts` count are stated;
  - 8: the TS fields are listed;
  - 10: the installer persists the row before the swap, after taking the lock;
  - 11: the trait count is taken when the code lands;
  - 12: `IlPost::new()` takes no arguments.

**Revision 5** writes down the user's answers after round 4, which hit the 3-revision cap (critic 13 gaps, readiness 7 questions, ponytail APPROVE). The user chose "I'll clarify scope in chat" and answered a grilling session on 2026-12-02 ("1a | 2a con messaggio parlante nei log | 3 ok | 4 a | 5 ok | 6 ok | ok a tutte le proposte", then "ok a tutto").

- **Stubs** (critic 1, readiness 2 and 3; user: 1a): a stub needs `title` equal to its URL as well as NULL `guid`, `mimetype` and `released`; a provider-owned episode is checked first and never moves. Tests: server 9.
- **Base URL changed** (critic 2; user: 2a with a clear log message, then Q11–Q14): the startup message names the old base and both fixes; `rpodder providers rebase [--yes]` rewrites the stored feed URLs, with rpodder stopped; apps re-add the feeds; turning providers off needs no command. Tests: core 5–6, db 8, server 15.
- **Sync-group copy** (critic 3): unchanged, with the reason.
- **History of moved episodes** (critic 4; user: 5a): actions keep their old `podcast_ref_url`, stated. Test: server 9.
- **Edits to old episodes** (critic 5; user: 3): the daily read is a full read. Test: server 2.
- **Subscribers without access** (critic 6; user: 4a): they still count for the cadence, accepted.
- **Subcommands** (critic 7; user: Q10): `main` sets the global before any subcommand, which also keeps `analysis recompute` from treating provider podcasts as public.
- **E2E** (critic 8): analysis off in the override, `-f` paths anchored to the script, the volume note (critic 13).
- **Error convention** (critic 9; user: 7): `error` is a code, `message` is text, for new endpoints.
- **Test seam** (critic 10): kept, as stated in rev 4 (user: Q10).
- **SQLite times** (critic 11): compared only in Rust.
- **`check` and logins** (critic 12): an SDK README rule.
- **Fake crash scope** (readiness 1; user: 9): `fail_podcast` limits `fail` to `episodes` of that podcast; `provider_podcasts` is ordered by `external_id`. Tests: server 2.
- **Users with access "all"** (readiness 4; user: 6): the list is kept. Test: server 10.
- **Test plugins dir** (readiness 5): already in `with_config`; stated in the user's Q10 answer.
- **Long lines** (readiness 6; user: 8): the host returns `Crashed`; `serve_io` answers `-32700` and goes on.
- **`ApiError`** (readiness 7): `constructor(status, message?, fields?)`.
- **Ponytail's optional clause**: `set_feed_base` ignores the `OnceLock::set` error.

**Revision 4** answers round 3: 15 critic gaps, 10 readiness questions and ponytail's three changes.

- **Feed base lost or changed** (critic 1, 15): `cmd_serve` refuses to start when provider podcasts exist and their URL does not parse with the current base (`any_provider_podcast_url`, `check_feed_base`). A table says which callers read the global and which read `state.feed_base` (critic 13). Tests: core 5, db 7.
- **The web UI gets canonical URLs** (critic 2): the shared `request` helper sends `X-Rpodder-Canonical-Feeds: 1`, and `FeedLinks` then adds no token. `holdings` stays canonical. Test: server 4.
- **Call sites** (critic 3): the `:691` row is `holdings`; the `:428` and `:452` calls in `upload_subscription_changes` are named.
- **Stubs from action uploads** (critic 4): an episode no feed filled in (`guid`, `mimetype` and `released` all NULL) is adopted whatever its podcast. Test: server 9.
- **What adoption leaves behind** (critic 5): `listening_skips`, `analysis_podcasts`, subscriptions, `subscription_changes` and the old `episode_count` stay, on purpose. Test: db 6.
- **Feed order** (critic 6): the feed route sorts in Rust, undated episodes last, so both databases give the same feed. Tests: `order_items`, server 3. (Revision 17 removed `order_items`: the SQL already sorts the same on both.)
- **SQLite dialect** (critic 7): placeholders, `= 1` and `EXISTS` as an integer are stated.
- **Full-set PUT** (critic 8): a refused URL that the device already holds is kept. Test: server 4.
- **Il Post's reqwest** (critic 9): the crate declares its own features; musl is checked with the release workflow.
- **Startup** (critic 10): `load_dir` is awaited before the server listens and before any sync, with concurrent spawns, so a replaced built-in never has a sync in flight.
- **Idle plugins** (critic 11): stay resident, accepted and documented; lazy spawning is a follow-up.
- **Basic floods and token guessing** (critic 12): stated in "Auth & ownership"; throttling is a follow-up for every route.
- **Smaller points** (critic 14):
  - the Dockerfile anchor is the `COPY crates/ crates/` line;
  - the nav item appears after the first sync;
  - `Timeout` and `Crashed` set the health.
- **Fake data** (readiness 1, 2): a `title_suffix` setting changes the episodes between syncs; `with_schema` replaces the whole list, and `default_fields()` lets a test add to it.
- **Installer** (readiness 3, 5, 6): the token is read through `all_settings` at each use; the download sends no `Authorization`; MediaFetcher follows `allow_private_addresses`, which TestApp turns on.
- **Web components** (readiness 4): props and data flow of `ProviderConfigForm`, `ProvidersAdmin` and the `/providers` page. 422 bodies carry `fields`, and `strictRequest` reads `message` and `fields`. Mocks in the Design canvas come before the web UI step, by the user's rule for UI work.
- **`syncing`** (readiness 7): `AdminProvider.syncing`; PUT and Sync now take the lock before they answer, and the UI polls until it is false.
- **Counters** (readiness 8): `adopted` is never in `created`; `updated` may include an adopted episode.
- **Il Post keys** (readiness 9): `link = share_url`, else `url`, else None, with the `example.json` keys named.
- **`.gitignore`** (readiness 10): the first development step adds `/providers/`.
- **Ponytail F1**: `Foreign::Share` leaves an episode owned by a provider podcast alone, so a re-read of the old private feed cannot overwrite the provider's metadata. Test: server 9.
- **Ponytail F2**: the effect on a private-feed subscriber without provider access is stated.
- **Ponytail F3**: the `UploadGate` cache unit test is dropped.
- **Routes** (critic 13): the implementation order names `api_router` and the router groups.

**Revision 3** answers round 2: 13 critic gaps, 20 readiness questions, ponytail's five changes and two decisions of the user.

- **Episodes owned by another podcast** (critic 1; user's decision "Prende quelli privati"): `episode_urls.url` is unique across podcasts. The sync now moves an episode from a private feed with `adopt_episode`, and leaves those of public or other provider podcasts alone, counted and logged. `store_episodes` takes `Foreign`, so the feed updater keeps its behaviour. Tests: server 9, db 6.
- **Update and Remove during a sync** (critic 2): both take the entry's `sync_lock` and answer 409 `busy`, so `shutdown` never waits for a call in flight.
- **Sync scope and freshness** (critic 3, 4; readiness 19): only podcasts listed in this cycle get `episodes`; "Sync now" and enabling read everything (`since = None`); the host stores what the plugin returns, undated episodes included.
- **Feed size** (critic 5): the feed lists up to `MAX_EPISODES_PER_FEED` (5000), like the store.
- **Tokens in outputs** (critic 6, 7; readiness 2, 3, 18): `FeedLinks` replaces `personalize`, and creates the token only when a response holds an own feed URL. Each format's mapping is spelled out. The database never stores a client's token. The rotation story is stated, including a full download by a new device.
- **Uploads** (critic 7; readiness 4): `UploadGate` replaces `accept_podcast_url`, with its full contract and a per-request cache.
- **Provider strings** (critic 8): `clean_text` and `clean_url`; ids `.` and `..` are refused.
- **Another hostname** (critic 9; user's decision "Un solo indirizzo"): out of scope, with its consequences in "Privacy" and the failure table.
- **Startup** (critic 10): external plugins load in a background task. Replacing a built-in from GitHub needs `replace_builtin`, and DELETE's reconcile is stated.
- **Docker** (critic 11; readiness 16): the runtime creates `/app/data/providers`, and `rpodder-release` gets a `providers-data` volume. The Docker build after the switch to git dependencies is a before-merge step.
- **Tests** (critic 12; ponytail 3, 4): a foreign-episode test, busy Update and Remove, loss of access, no base URL, access before ETag, wrong token, a lazy token. PostgreSQL repo tests are required before merge. Server test 6 subscribes before expecting 200 on segments and cache. The old test 9 (process failure) is dropped, because SDK tests 3–4 and server test 2 cover it.
- **Smaller points** (critic 13):
  - a present token decides alone;
  - the cost of Basic is noted;
  - DELETE's reconcile effect is stated.
- **Feed base** (ponytail 1; readiness 1, 5): a `OnceLock`, pure `*_with` functions for the core tests, and `AppState.feed_base` for the handlers, so a test can run with feeds off.
- **Installer** (ponytail 2; readiness 14, 15): no `.prev` rollback, since step 6 already started the file; `load_dir` deletes `.download-*` leftovers; a table maps every internal error to a status.
- **E2E** (ponytail 5; readiness 20): the shell plugin is bind-mounted by `compose.e2e.yml`; there is no exec-copy and no restart.
- **Other readiness answers:**
  - repo signatures and `notify_podcast_updated` cited (6);
  - `updated` includes created episodes (7);
  - the media URL identifies an episode (8);
  - Il Post reads every page with `hits=500`, filters by `since` and sorts, since the list order is unknown (9, 10);
  - `Config`'s `Debug` is written by hand (11);
  - one Save per card (12);
  - `AdminProvider` for a missing plugin (13);
  - `subscribe()` posts the canonical URL as is (17).

**Revision 2** answers round 1: 20 critic gaps, 38 readiness questions and ponytail's review.

- **The URL marks a provider podcast.** `FeedBase` moved into rpodder-core as `own_feeds`, and `is_likely_private_url` recognises own feed URLs. Directory hiding, the updater skip and analysis privacy now come from existing code. This fixes the critic's analysis-privacy gap (1) and covers the tag lists (13). It drops `provider_podcast_ids`, the `NOT EXISTS` SQL and `podcast_by_external` (ponytail).
- **Uploads never create provider podcasts.** `accept_podcast_url` drops unknown or inaccessible own URLs, and the updater guard runs before any stub is created (critic 6 and 12; readiness 11).
- **The call-site table** comes from a grep, with the rule to rerun it (critic 5, ponytail G2). The access check sits inside `find_episode` and `episode_access`, which already gate private feeds.
- **Protocol:**
  - two timeouts in `SpawnOptions`;
  - `Running | Down` with respawn on the next call and no backoff;
  - only the version is compared on respawn;
  - exact result and error shapes, and `serve_io` robustness (readiness 4–9; ponytail).
- **Sync:**
  - a crash or timeout ends the provider's cycle (ponytail G3);
  - `auth` health pauses the loop for that provider until the settings change (critic 9);
  - a config change while enabled starts a sync (critic 9);
  - invalid podcast ids are counted;
  - the ETag follows `updated_at`;
  - the time budget is stated (critic 10, 11; readiness 27, 30).
- **Contract trimmed** (ponytail): `Health`/`HealthStatus` replaced by `check → Result<(), ProviderError>`; `Describe.media`, `categories` and the cosmetic caps removed; `ProviderError::kind()` and `detail()` added.
- **Reconcile** (ponytail; critic 8): an invalid stored value is treated as missing, the result is written at every registration, and permanent removal is stated, with the user's words.
- **Installer** (ponytail; critic 11; readiness 14–16): GitHub's asset `digest` replaces `.sha256` sidecars, with the source cited; the conflict rules are spelled out; the swap rolls back; Remove deletes the state dir; the manual check-updates route and the /admin interval setting are dropped.
- **Registry API** (readiness 1, 2, 18): `new`, `register`, `unregister`, `load_dir`, `start`, and `TestApp::register`.
- **Fake data spelled out** (readiness 3, 4, 33): `fake-overrides.json` replaces the env var, which the cleared environment would drop.
- **Data** (critic 2, 3, 16, 17; readiness 19, 20):
  - full PostgreSQL DDL with `BOOLEAN DEFAULT FALSE`;
  - the `migrations!` list;
  - `subscribers: i64`;
  - `ProviderRow` in full;
  - `async` signatures, impl files `*_providers.rs`;
  - repo tests on both backends.
- **Build** (critic 4, ponytail G1): workspace `exclude`, `.dockerignore`, and the bin's `required-features`.
- **Web UI files, API names and the `subscribe` helper** named (readiness 22, 23).
- **Smaller points:**
  - E2E preloads the sh plugin through an override compose file instead of mocking GitHub (ponytail; readiness 10, 34; critic 20);
  - the proxy and certificate variables are passed through (critic 20);
  - the Il Post envelope and the public enclosure are cited from ilpostapi (readiness 35, critic 19);
  - licenses are written now (readiness 38);
  - the release workflow moves to before-merge (ponytail; readiness 37);
  - a missing plugin's feeds keep serving, and its PUT rules are stated (readiness 12, 13);
  - the 401/403/404 order is defined (readiness 31);
  - token rotation and proxy logs are documented (critic 12, 14);
  - `/api/2/me/upgrades` is listed as canonical (critic 15).
