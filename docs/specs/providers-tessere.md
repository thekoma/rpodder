# Providers as tessere

Status: design, rev 7 (2026-12-05).

This is the next release candidate on PR #53 (branch `am/providers-status`):
2026.12.1-rc.2 replaces rc.1. The final 2026.12.1 still waits for the owner's
RC test.

Mocks: boards TessereDefault, TessereOpen, TessereFilter, TesserePhone and
ProviderMark on https://claude.ai/artifact/HMXR67urguST5SmSM3uxyR, approved by
the owner on 2026-12-04. The board generator is outside the repo. This doc
restates the tokens the code needs (see "Visual tokens").

Design check: five goldfish rounds (critic and readiness). At the three-round
cap the owner chose to proceed with the remaining gaps as notes, so the rev 6
fixes were not re-checked. Rev 7 applies the pragmatic review (ponytail):
`Describe` keeps its derived `Debug`, the fake binary takes no icon override,
`icon_data_uri` only builds the string, the icon route uses an immutable
`?v=` URL instead of ETags, `str::trim()` replaces the JS-whitespace parity,
`CatalogKey` has three fields, every followed podcast is sent, route 2 takes a
typed `Query`, the card is remounted instead of tracking a generation,
`highlight` falls back when lowercasing changes the length, and the E2E keeps
the fake's titles. The §Failure modes and footprint text still carry some
repetition, to be trimmed when the spec is next touched.

## Why

`/providers` (2026.12.1-rc.1) shows every provider podcast in one long panel per
provider. Il Post has 81, and a plugin may hold up to 2000
(`MAX_PODCASTS_PER_PROVIDER`, `providers/sync.rs:34`).

The owner's decisions:

- One card per service, with followed podcasts on top.
- The full catalogue closed behind "All N podcasts", with a strip of covers.
  Opened, it shows a letter bar, drawers and 20 rows per page.
- A page filter that searches every card.
- "Add from <service>" only for plugins that resolve pages.
- A plugin-declared icon, with a monogram fallback:
  - after the title in Library rows;
  - as a "From <service>" line in the podcast page header;
  - never on covers.
- Paging and filtering run on the server.
- The icon is a PNG or WebP embedded in describe.
- Icons as in the mocks:
  - Il Post declares a neutral lines glyph drawn for rpodder (PNG, 64×64).
  - YouTube (ytdlp) declares none and shows the monogram "Y".
  - No third-party marks go in the public repos.

## Scope

In:

1. SDK v0.3.0: `Describe.icon`, `parse_icon`, `icon_data_uri`, and
   `with_icon` and `with_id` on the fake provider.
2. rpodder parses the icon at registration and keeps it on `Entry`.
   New route: `GET /api/2/me/providers/{id}/icon`.
3. A new shape for `GET /api/2/me/providers` (cards).
   New route: `GET /api/2/me/providers/{id}/podcasts`, paged, filtered and
   lettered.
4. The server sorts provider catalogues ("Catalogue order").
   - `/api/2/search/all` shares `catalog()`, so its provider matches follow the
     same order (accepted; `docs/specs/provider-search.md` is updated).
5. A `provider` object on `PodcastResponse` in podcast.json, and on the nested
   `podcast` of episodes.json.
6. Web:
   - `/providers` is rebuilt as tessere;
   - Library rows show the mark;
   - the podcast header shows "From <service>".
7. Il Post v0.3.0 on SDK v0.3.0 with the icon; rpodder pins it, since it is
   built in.
   - ytdlp declares no icon, so this feature releases no new ytdlp.
   - ytdlp moves to SDK v0.3.0 with its next change.
8. Tests:
   - SDK unit tests;
   - rpodder unit and route tests;
   - the existing provider route tests rewritten for the new shape;
   - web node tests;
   - an extended Docker E2E;
   - podcast.json called with the personal (tokened) link.
9. The rc.2 version files and the CHANGELOG. Public pushes and tags wait for
   the owner's OK.

Out:

- icons on /status or in admin lists;
- SVG icons;
- anything on covers;
- the /search page layout;
- changes to what resolve does;
- any migration;
- a server cache of catalogues.

## Surfaces touched

### SDK

New worktree `/Users/koma/src/rpodder-provider-sdk-worktrees/tessere`, branch
`am/icon` from `main`.

| File | Change |
|---|---|
| `src/types.rs` | `Describe` gains `icon`; the hand-written `impl Default for Describe` (lines 38-50) sets `icon: None` |
| `src/icon.rs` | new |
| `src/lib.rs` | `pub mod icon;` and `pub use icon::{Icon, ICON_MAX_BYTES, parse_icon, icon_data_uri};` |
| `src/fake.rs` | `with_icon`, `with_id` |
| `Cargo.toml` | `base64 = "0.23"` (default features); rpodder resolves it to 0.23.1 (`Cargo.lock:285`) |

Also version 0.3.0 and the README (an "Icon" section, the fake builders, the tag
example). The SDK has no CHANGELOG; the notes go on the GitHub release.

### rpodder

This worktree, `rpodder-providers-status`.

**Root `Cargo.toml`.** A `[patch]` section, during development only:

```toml
[patch."https://github.com/thekoma/rpodder-provider-sdk"]
rpodder-provider-sdk = { path = "/Users/koma/src/rpodder-provider-sdk-worktrees/tessere" }
[patch."https://github.com/thekoma/rpodder-provider-ilpost"]
rpodder-provider-ilpost = { path = "/Users/koma/src/rpodder-provider-ilpost-worktrees/tessere" }
```

The SDK is declared twice in `crates/rpodder-server/Cargo.toml`, as a
dependency (line 46) and a dev-dependency (line 60), both with the same git
URL, so the one patch entry covers both. The URLs in the patch keys match
those declarations exactly.

The pins stay on the published tags while the patch is in place:
- SDK v0.2.0 at lines 46 and 60;
- Il Post v0.2.1 at line 47.

The patch replaces the source of those dependencies. A git dependency has no
version requirement, so the 0.3.0 worktrees satisfy it, and Cargo never looks
for a v0.3.0 tag that does not exist yet.

The patch section and the `Cargo.lock` written while it is in place are never
committed. "Release sequence" restores both.

**`crates/rpodder-server/Cargo.toml`:**

- at release step 3 only, once the tags exist: SDK tag v0.3.0 (lines 46 and
  60) and Il Post tag v0.3.0 (line 47);
- add `unicode-normalization = "0.1"`, already in `Cargo.lock` as 0.1.25;
- `base64 = "0.23"` (line 38) and `sha2 = "0.11"` (line 44) are already
  there. No `hex` and no `regex` crate is added.

**`providers/mod.rs`:**

- add `pub mod icon;`;
- `Entry` (line 77) gains `pub icon: Option<Arc<ProviderIcon>>`;
- `register` sets it at the `Arc::new(Entry { … })` (line 261) from
  `ProviderIcon::from_describe(&id, &describe)`.

**`providers/icon.rs`** (new): `ProviderIcon`, `from_describe`, `icon_url`.

**`src/filing.rs`** (new; `mod filing;` in `main.rs`): `file_letter`,
`file_key`, `catalog_key`.

**`routes/providers.rs`:**

- `catalog` (line 129) loops over a new `catalog_one`;
- sorting uses `catalog_key`;
- the doc comment above `catalog` (line 125) wrongly says "even one without
  podcasts"; it is corrected to "every accessible provider, which has at least
  one podcast" (`accessible_providers`, `repo.rs:1082`);
- `my_providers` (line 79) returns the new shape;
- new handlers `provider_podcasts` and `provider_icon`;
- new helper `podcast_provider_tag`.

**`routes/helpers.rs`:** `require_podcast_read` (line 286) already looks up
the podcast's provider with `podcast_provider` on every read. It now returns
that id: `Result<Option<String>, StatusCode>`, `Ok(None)` for a podcast no
plugin serves. Its only caller is `find_for_read`.

**`routes/directory.rs`:**

- new `PodcastProvider`;
- `PodcastResponse.provider` (line 48);
- `find_for_read` (line 282) returns a third value, the provider id from
  `require_podcast_read` (`None` when no podcast was found). Its three callers
  are lines 326 (`podcast_data`), 462 (`podcast_episodes`) and 703, which
  ignores it;
- `podcast_data` (line 321) and `podcast_episodes` (line 456) fill
  `provider`.

**`routes/subscriptions.rs:723`** builds `PodcastResponse { url, ..p }` from
`podcasts_to_responses`. Its `p.provider` is `None`, so subscription-sync `add`
entries never carry `provider`. No code change.

**`main.rs`, near line 606,** gets two routes next to `/api/2/me/providers`:

```rust
.route("/api/2/me/providers/{id}/podcasts", get(routes::providers::provider_podcasts))
.route("/api/2/me/providers/{id}/icon", get(routes::providers::provider_icon))
```

Both paths have two segments after `providers/`, so they never overlap
`/api/2/me/providers/resolve`, which has one segment and is POST only. Route
tests use the real `crate::api_router` (`tests/mod.rs:118`), so these routes
are under test with no copy of the router.

**Tests:**

- New `crates/rpodder-server/src/tests/providers/catalog.rs`, declared with
  `mod catalog;` in `tests/providers.rs` next to `mod resolve;` (line 16).
- The old-shape tests in `tests/providers.rs` are rewritten in place for the
  new shape, keeping what each one checks: lines 1343, 1602, 1624, 1641 and
  1652, which read `.podcasts[…]` and `feed_url` and compare against
  `json!([])`.
  - The check that `feed_url` carries the new token after a reset moves to the
    `followed` rows and to `/podcasts` rows.
- `filing.rs` unit tests.
- `tests/docker/fake-provider.sh`: the describe literal at line 9 gains
  `icon` (see "Docker E2E").
- `tests/docker/tests/20_providers.sh`.

**Web:**

- `src/lib/api.ts`;
- `src/lib/providers.ts` and `providers.test.ts`, both existing (config
  forms, health labels, `resolveOutcome`); the new helpers are appended, and
  the test file is already in the `test` script of `web/package.json`;
- `routes/providers/+page.svelte`, rewritten;
- `lib/components/ProviderCard.svelte` and
  `lib/components/ProviderMark.svelte`, both new;
- `routes/subscriptions/+page.svelte`, the title near line 276;
- `routes/discover/podcast/+page.svelte`, the author line at line 378.

**Docs** (line numbers to be rechecked when editing):

- this file;
- `docs/API_REFERENCE.md`:
  - podcast.json (line 49) gains `provider`;
  - `/api/2/me/providers` (line 154) shows the new shape;
  - the two new routes are listed.
- `docs/specs/provider-plugins.md`:
  - the route table row at line 852;
  - the describe section gains `icon`.
- `docs/specs/provider-search.md`: provider matches are in catalogue order.
- `docs/ARCHITECTURE.md`: one line on the catalogue routes.
- `CHANGELOG.md`.

### Il Post plugin

New worktree `/Users/koma/src/rpodder-provider-ilpost-worktrees/tessere`,
branch `am/icon` from `origin/main`, which is v0.2.1 (`1509c92`), the tag
rpodder pins. The local `main` of `/Users/koma/src/rpodder-provider-ilpost` is
behind at v0.2.0 (`0208660`), so the branch is not taken from it.

- `assets/icon.svg` (the source) and `assets/icon.png` (64×64);
- `describe()` (`src/lib.rs:90-108`) sets `icon`;
- a unit test, `describe_declares_a_png_icon`: `parse_icon` accepts
  `describe().icon` (which also checks the 16 KiB limit) as `image/png`;
- the version moves to 0.3.0 and the README gains an "Icon" section. Il Post
  has no CHANGELOG; the notes go on the GitHub release. The SDK pin
  (`Cargo.toml:15`) stays v0.2.0 under the patch below, and moves to v0.3.0
  once the SDK tag exists (release step 2).

Il Post declares no `sources`, so it never resolves pages and its card has no
add block. That does not change.

Until the SDK tag exists, its own `cargo test` runs with this uncommitted
section in its `Cargo.toml` (the key matches `Cargo.toml:15`), the SDK
worktree mounted read-only at `/sdk` in the cargo container:

```toml
[patch."https://github.com/thekoma/rpodder-provider-sdk"]
rpodder-provider-sdk = { path = "/sdk" }
```

The lock picks the patch up only after `cargo update -p rpodder-provider-sdk`,
which needs the network once (it reads the v0.2.0 tag). That lock is not
committed either.

The SDK worktree needs no patch.

## Interfaces

### SDK

```rust
// Describe, new field after `sources`
/// A square PNG or WebP of at most 16 KiB as a data URI
/// (data:image/png;base64,… or data:image/webp;base64,…), shown beside the
/// plugin's name. Hosts ignore an icon that parse_icon refuses.
#[serde(default, skip_serializing_if = "Option::is_none")]
pub icon: Option<String>,

// icon.rs
pub const ICON_MAX_BYTES: usize = 16 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon { pub content_type: &'static str, pub bytes: Vec<u8> }
pub fn parse_icon(data_uri: &str) -> Result<Icon, String>;
/// `content_type` is "image/png" or "image/webp". Only builds the URI (base64
/// STANDARD); a plugin checks the result with parse_icon in a unit test.
pub fn icon_data_uri(content_type: &str, bytes: &[u8]) -> String;
impl FakeProvider {
    /// Sets describe.icon as given, unchecked.
    pub fn with_icon(mut self, data_uri: &str) -> Self;
    /// Sets describe.id, so a host test can register two fakes.
    pub fn with_id(mut self, id: &str) -> Self;
}
```

`parse_icon` checks, in this order:

1. The prefix is exactly `data:image/png;base64,` or `data:image/webp;base64,`.
   Otherwise: "icon must be a data:image/png or data:image/webp base64 URI".
2. The payload is at most 21848 bytes (4·⌈16384/3⌉), checked before decoding.
   Otherwise: "icon is larger than 16 KiB".
3. The payload decodes with `base64::engine::general_purpose::STANDARD`, which
   requires padding and allows no whitespace. Otherwise: "icon is not valid
   base64".
4. The decoded bytes are not empty and at most 16384. Otherwise: "icon is
   empty" or "icon is larger than 16 KiB".
5. The magic bytes match the prefix. Otherwise: "icon bytes are not a PNG" or
   "icon bytes are not a WebP".
   - PNG: the signature `89 50 4E 47 0D 0A 1A 0A`.
   - WebP: at least 12 bytes, with `RIFF` at 0..4 and `WEBP` at 8..12.

Notes on these checks:

- No message contains the payload.
- A label that does not match the bytes cannot pass. Bytes that pass the magic
  check but do not decode still fail to render in the browser (`nosniff`, so
  there is no sniffing), and the page falls back to the monogram.
- Dimensions are not checked. Hosts draw the icon in a square box with
  `object-fit: contain`.
- `validate_describe` is unchanged: an icon never makes a describe invalid.
- `CONTRACT_MAJOR` stays 1. Old hosts ignore the field (there is no
  `deny_unknown_fields`). New hosts read a missing field as `None`.

Source compatibility: the SDK's own `impl Default for Describe` lists every
field and gains `icon: None`. Every other `Describe` literal already ends with
`..Describe::default()`:

- SDK: `src/fake.rs:42`, `tests/serve.rs:207` and `tests/serve.rs:330`;
- Il Post: `src/lib.rs:98`;
- rpodder: `tests/providers/plugin_cache.rs:261`.

The ytdlp literal (`src/lib.rs:321`) is not rebuilt in this feature. So the
new field breaks no build, and the 0.x minor bump still signals the change.

### rpodder: icon (`providers/icon.rs`)

```rust
/// No Debug derive: it holds the image bytes.
pub struct ProviderIcon {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    /// The first 16 hex characters of the sha256 of `bytes`.
    pub version: String,
}
impl ProviderIcon {
    /// None without an icon. On a parse_icon error: tracing::warn!(provider =
    /// %id, "provider icon ignored: {problem}"); the data never reaches the log.
    pub fn from_describe(id: &str, d: &Describe) -> Option<Self>;
}
/// "/api/2/me/providers/{id}/icon?v={version}"
pub fn icon_url(id: &str, icon: &ProviderIcon) -> String;
```

The hex is `sha2::Sha256::digest(&bytes)` formatted byte by byte with
`format!("{b:02x}")`, as `cache/s3.rs:526` does.

The id can go into a path as is: `validate_describe` limits it to
`^[a-z0-9][a-z0-9-]{0,31}$`.

Memory: each registered plugin keeps `describe.icon` (at most 21870 bytes with
its prefix) and the decoded bytes (at most 16 KiB), so about 38 KB per plugin.

### rpodder: catalogue order (`src/filing.rs`)

```rust
/// The steps of the web's fileLetter (format.ts:104), close enough: the
/// providers page reads only the server's letters, so the two sides never
/// have to agree.
/// 1. `str::trim()`;
/// 2. strip one leading "the", "a" or "an" (ASCII, any case) when at least
///    one whitespace char follows, and all whitespace after it
///    ("  a Ok" → "Ok", "Another" stays). Hand-written, no regex crate;
/// 3. NFD;
/// 4. take the first char, uppercase it, and keep the first char of the
///    result ("ß" → "S");
/// 5. 'A'..='Z' gives that letter; anything else gives "#" ("Ł", "Ø", "9",
///    "(" → "#").
pub fn file_letter(title: &str) -> String;
/// Steps 1-2, then to_lowercase().
pub fn file_key(title: &str) -> String;
/// The catalogue sort key, compared field by field:
/// 1. false for "#", true for a letter (so "#" comes first);
/// 2. the letter;
/// 3. the base key: NFD of file_key without the chars that
///    unicode_normalization::char::is_combining_mark accepts, compared as
///    String (code points).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CatalogKey(bool, String, String);
pub fn catalog_key(title: &str) -> CatalogKey;
```

The web's `fileLetter` is unchanged. On this page it only draws the
provider-name monogram.

`catalog_key` deliberately does not reproduce the web's `compareCatalog`,
which uses ICU `localeCompare`. It is a code-point order on accent-free,
lowercase keys:

- Inside "#", punctuation sorts before digits, and digits before non-Latin
  letters.
- Titles that differ only by case or accent follow their canonical url.

The providers page uses only the server's order. The Library keeps
`compareCatalog` and `groupByLetter`, so the same titles can sort a little
differently on the two pages (accepted).

`catalog_one` sorts with
`list.sort_by_cached_key(|e| (catalog_key(&e.podcast.title), e.url.clone()))`.
Each key is computed once per row, so a 2000-podcast catalogue costs 2000 NFD
passes per request rather than one per comparison. Equal titles keep a stable
order by canonical `url`, and `letters[].offset` never moves between two
requests on the same data.

### rpodder: catalogue loading (`routes/providers.rs`)

```rust
pub(crate) struct CatalogEntry { pub url: String, pub podcast: Podcast, pub subscribed: bool } // unchanged
pub(crate) struct Catalog { pub id: String, pub name: String, pub podcasts: Vec<CatalogEntry> } // unchanged

/// One provider's podcasts that exist (its provider_podcasts rows, then one
/// find_by_ids), in catalogue order. `name` is the registered describe.name,
/// or `id` when the plugin is not registered.
async fn catalog_one(
    state: &AppState,
    feed_base: &FeedBase,
    id: &str,
    subscribed: &HashSet<Uuid>,
) -> Result<Catalog, AppError>;
```

`FeedBase` is `rpodder_core::own_feeds::FeedBase` (`own_feeds.rs:24`, with
`feed_url(&self, provider, external_id)` at line 51). Handlers take it from
`state.feed_base: Option<FeedBase>` (`state.rs:33`), and `None` means
provider feeds are off.

- `catalog()` keeps its signature and job: feeds off returns `[]`, then
  `accessible_providers` and one `list_for_user`. It now calls `catalog_one`
  for each id. `search()` keeps calling `catalog()`.
- Search pays no extra for the new order. The old sort lowercased both titles
  on every comparison, about 2·n·log₂n allocations, or some 44 000 for 2000
  titles. The cached keys cost n key builds per catalogue.
- URLs come from `feed_base.feed_url(id, external_id)`, as today.
- Access is per provider: `user_can_access` and `accessible_providers` grant
  every podcast of that provider.
- `total` is the length of `catalog_one(...).podcasts`.

### rpodder: routes

All routes are in the `require_auth_layer` group (`main.rs:566-615`).

#### 1. `GET /api/2/me/providers`

The old body is replaced. Only the web UI reads it.

```rust
pub struct MyProvider {
    pub id: String,
    pub name: String,
    pub icon_url: Option<String>,
    pub adds_pages: bool,
    pub total: usize,
    pub followed: Vec<MyProviderPodcast>,
    pub strip: Vec<String>,
}
pub struct MyProviderPodcast {
    pub url: String,
    pub feed_url: String,
    pub title: String,
    pub description: String,
    pub author: Option<String>,
    pub logo_url: Option<String>,
    pub subscribed: bool,
}
```

- `icon_url` is `icon_url(id, icon)` when the registered entry has an icon.
  It is null when the entry has none or the plugin is not registered.
- `adds_pages` is true when all of these hold. They are the conditions under
  which resolve can work for this plugin (`providers/resolve.rs:124-160`):
  - the entry is registered;
  - its `describe.sources` is not empty;
  - not (`describe.media` and `state.cache_on().is_none()`).

  A plugin whose health is `auth` still shows the form, and the user gets
  resolve's "unavailable" message. Il Post has no `sources`, so its
  `adds_pages` is false; ytdlp's is true while the cache is on.
- `followed` holds every subscribed entry, in catalogue order. A user's own
  subscriptions bound it, and the web counts it with `followed.length`.
  - The description is stored as is and may hold HTML. The web shows it with
    `plainText` and `line-clamp-2`.
  - `feed_url` is `format!("{}?token={token}", url)`, as today.
- `strip` holds the `logo_url` of the first 7 entries in catalogue order that
  have one, followed or not.
- The list holds the providers of `accessible_providers` (`repo.rs:1082`):
  enabled, the user allowed, and at least one row in `provider_podcasts`
  (`sqlite_providers.rs:366`, the same on PostgreSQL). That includes a
  provider whose plugin is no longer registered.
  - A plugin with no podcast yet is not listed, and has no card. The
    `providers` flag of `/api/2/me` (`has_providers`, `providers.rs:348`)
    uses the same call, so the Providers link is hidden until some provider
    has a podcast.
  - The first podcast of a plugin that resolves pages comes from Add feed on
    Discover or the Library (`AddFeed.svelte`, which already tries resolve
    first), or from a sync. This does not change here (see "Out-of-scope
    follow-ups").
- The list is `[]` when feeds are off. `has_providers` (`providers.rs:348`)
  gains the same check: it returns false when `state.feed_base` is `None`.
  Otherwise the Providers link would open an empty page.
- The feed token is created if missing (`user_feed_token`). The repo call is an
  upsert: `ON CONFLICT (user_id) DO NOTHING` then a select
  (`sqlite_providers.rs:547`, and the same on PostgreSQL). Concurrent first
  calls therefore converge on one token.
- The web shows a card when `total > 0`. `total` can be 0 for a listed
  provider only if its rows point at podcasts that no longer exist.

#### 2. `GET /api/2/me/providers/{id}/podcasts?offset=&limit=&q=`

The handler takes
`Query<PageQuery { offset: Option<u32>, limit: Option<u32>, q: Option<String> }>`:

- `offset` defaults to 0;
- `limit` defaults to 20 and is clamped to 1..=100;
- `q` is trimmed and cut to its first 200 chars; empty means no filter;
- a value that is not a `u32` gets axum's plain-text 400. Only the web calls
  this route, and it never sends one.

Behaviour:

- `q` matches when the `to_lowercase()` title or author contains the
  `to_lowercase()` q, as `search()` does (`providers.rs:219-230`).
- 404 `not_found` "no provider has this id" (the existing `ApiError::not_found()`) when feeds are off or
  `user_can_access(id, user)` is false. An unknown id and another user's
  provider give the same bytes, so ids cannot be probed. An accessible but
  unregistered provider answers normally.
- The feed token is created if missing, through the same upsert as route 1.
  The page has already loaded route 1 before any card asks, so in practice the
  token exists.

200:

```rust
pub struct ProviderPodcastsPage {
    pub total: usize,
    pub matched: usize,
    pub offset: u32,
    pub limit: u32,
    pub podcasts: Vec<CatalogRow>,
    pub letters: Vec<LetterOffset>,
}
pub struct CatalogRow {
    pub url: String,
    pub feed_url: String,
    pub title: String,
    pub author: Option<String>,
    pub logo_url: Option<String>,
    pub subscribed: bool,
    pub letter: String,
}
pub struct LetterOffset { pub letter: String, pub offset: usize }
```

- `total` counts the catalogue; `matched` counts the list after `q`.
- `podcasts` is `matched_list[offset .. min(offset + limit, matched)]`. It is
  empty when `offset >= matched`.
- `letter` is `file_letter(title)`.
- `letters` gives the index of the first row of each letter in the matched
  list, from titles only. It is computed with or without `q`; the web
  ignores it under a filter.

#### 3. `GET /api/2/me/providers/{id}/icon`

Feeds play no part. The server ignores `?v=` and any other query string.

- 404, with an empty body and no extra headers, when any of these holds:
  - the user has no access (`user_can_access`);
  - the plugin is not registered;
  - its `icon` is None.
- 200 with the bytes and these headers:
  - `Content-Type`: the icon's type;
  - `Cache-Control: private, max-age=31536000, immutable`, since the page
    always asks with `?v=`, which changes with the bytes;
  - `X-Content-Type-Options: nosniff`.

#### 4. podcast.json and episodes.json

```rust
// directory.rs
#[derive(Debug, Serialize)]
pub struct PodcastProvider { pub id: String, pub name: String, pub icon_url: Option<String> }
// PodcastResponse, new last field
#[serde(skip_serializing_if = "Option::is_none")]
pub provider: Option<PodcastProvider>,

// routes/helpers.rs, changed return type
/// Ok(None) for a podcast no plugin serves; Ok(Some(provider_id)) once the
/// caller may read that provider's podcast. Errors as today (404, 500).
pub(crate) async fn require_podcast_read(
    state: &AppState,
    headers: &HeaderMap,
    podcast_id: Uuid,
) -> Result<Option<String>, StatusCode>;

// routes/directory.rs, changed return type
/// (podcast, url for needs_fetch and friends, provider id of the podcast)
async fn find_for_read(
    state: &AppState,
    headers: &HeaderMap,
    raw: &str,
) -> Result<(Option<Podcast>, String, Option<String>), StatusCode>;

// routes/providers.rs
/// None for None. Some(id): name and icon_url from the registered entry, or
/// name = id and icon_url None when the plugin is not registered. Reads only
/// the in-memory registry: no database query, no error.
pub(crate) async fn podcast_provider_tag(
    state: &AppState,
    provider_id: Option<&str>,
) -> Option<PodcastProvider>;
```

`podcast_to_response` sets `provider: None`. The directory, search, toplist,
suggestions and subscription sync therefore never carry it.

`podcast_data` and `podcast_episodes` take the provider id from
`find_for_read` and call `podcast_provider_tag(&state, provider_id.as_deref())`.
The id stays right after their `first_read` or `refresh_if_stale` branches:

- When a podcast was found, those branches update the same row (same id), so
  its provider mapping is unchanged.
- When none was found, an own feed URL is already 404 in `find_for_read`.
  Any other URL becomes an ordinary podcast through `first_read`, which no
  plugin serves.

They build the response as
`PodcastResponse { provider, ..podcast_to_response(podcast, &echo) }`. In
episodes.json the field sits only on the nested `podcast`.

The tag appears for any URL that `find_for_read` resolves to the podcast and
`require_podcast_read` lets through: canonical, tokened, or another stored URL.

Cost: no query is added. `require_podcast_read` already runs
`provider_for_podcast` on every podcast.json and episodes.json read (on the
unique index `provider_podcasts_podcast`,
`migrations/*/018_providers.up.sql:40`). The tag reuses that result and reads
the registry in memory.

### Web

`api.ts`:

```ts
export interface PodcastProvider { id: string; name: string; icon_url: string | null }
export interface MyProviderPodcast { url: string; feed_url: string; title: string; description: string; author: string | null; logo_url: string | null; subscribed: boolean }
export interface MyProvider { id: string; name: string; icon_url: string | null; adds_pages: boolean; total: number; followed: MyProviderPodcast[]; strip: string[] }
export interface ProviderCatalogRow { url: string; feed_url: string; title: string; author: string | null; logo_url: string | null; subscribed: boolean; letter: string }
export interface ProviderCatalogPage { total: number; matched: number; offset: number; limit: number; podcasts: ProviderCatalogRow[]; letters: { letter: string; offset: number }[] }
export async function getProviderPodcasts(id: string, p: { offset?: number; limit?: number; q?: string }): Promise<ProviderCatalogPage>;
// PodcastInfo and the episodes response's podcast gain: provider?: PodcastProvider
```

`getProviderPodcasts` uses `strictJson`, so a non-2xx answer throws
`ApiError`. The caller handles 401 and 403 with `sessionExpired`.

`providers.ts` gains two constants, moved from `providers/+page.svelte:14,16`
unchanged: `COPY_HINT` and `COPIED_MS`. It also gains these pure functions,
tested in `providers.test.ts`:

- `drawerTags(rows: {letter: string}[], prevLetter: string | null): boolean[]`.
  True where a row's letter differs from the row before it. The first row is
  compared with `prevLetter`.
- `highlight(text: string, q: string): {text: string; hit: boolean}[]`. Finds
  the first match of `q` in `text`, ignoring case, and splits `text` into at
  most three parts around it. The parts always join back into `text`:
  - it lowercases both with `toLowerCase()` (not the locale variant);
  - when the lowered text's length differs from `text`'s ("İ" lowers to two
    units), or `q` is empty, or nothing matches, it returns one part with
    `hit: false`, so a mark never lands on the wrong characters;
  - otherwise it slices `text` at the `indexOf` of the lowered `q`.

  The card renders the parts as Svelte text, `{part.text}`, inside `<mark>`
  when `hit`. It never uses `{@html}`, because titles and authors come from
  feeds (see "Gates").
- `moreCount(total: number, shown: number): number`, which is
  `Math.max(0, total - shown)`: `moreCount(81, 7)` is 74, `moreCount(81, 3)`
  is 78.
- `monogram(name: string): string`, which is `fileLetter(name)`.
- `footerText(start: number, shown: number, matched: number): string`:
  - start 0 gives "{shown} of {matched}": "20 of 81", "40 of 81" after one
    "Show 20 more", "81 of 81" once all are loaded;
  - otherwise "{start+1}–{start+shown} of {matched}": "41–60 of 81", or
    "61–81 of 81" on the last page.
- `appendPage(rows, page)` appends the page's rows whose url is not listed yet.
- `markSubscribed(rows, url)` returns a copy of `rows` with the row of `url`
  replaced by a copy whose `subscribed` is true.
- `matchSummary(q: string, ids: string[], results: Record<string, number | 'pending' | 'failed'>): string | null`.
  It considers only `ids`, the cards currently shown:
  - null when `q` is empty, or when any of those ids has no entry or is
    `'pending'`;
  - otherwise "N podcasts match “q”" ("1 podcast matches “q”"), with N the sum
    of the numbers. A failed card adds nothing: it shows its own "Couldn't
    filter" line.

`ProviderMark.svelte`:

- Props: `{ provider: PodcastProvider; size: 'mark' | 'card' | 'line' }`.
- `let failed = $state(false)`, reset by an `$effect` that reads `icon_url`.
- With `icon_url` and not `failed`: an `<img src={apiUrl(icon_url)} alt="">`
  the size of the box, with the box's radius and `object-fit: contain`, on no
  background (the PNG carries its own). Its `onerror` sets `failed`.
- `apiUrl(path)` is new in `api.ts`, exported: `${API_BASE}${path}` (`api.ts:5`),
  as `cacheAudioUrl` (`api.ts:1084`) already does for the disk cache's audio.
  With the default empty `VITE_API_BASE` it returns the path unchanged. A UI
  served from another origin would also need the session cookie sent to that
  origin. That is the same limit as the cached audio, and this feature does
  not change it.
- Otherwise the monogram: a box of the same size with
  `bg-brass-soft text-brass border border-rule font-bold`, centred letter.
- `mark` has `role="img"`, and `aria-label` and `title` set to "From {name}".
  `card` and `line` are `aria-hidden="true"`, because the name sits beside
  them.

`ProviderCard.svelte`, the tessera:

- Props:
  `{ provider: MyProvider; query: string; onmatched: (id: string, r: number | 'pending' | 'failed') => void; onchanged: () => void }`.
- It owns the catalogue state, the filter state, the add form, subscribing and
  copying.
- It imports what the page imports today (`providers/+page.svelte:4-16`), with
  no props for them:
  - `auth`, `isAuthError` and `sessionExpired` from `#lib/auth.svelte.js`
    (`auth.username` for `subscribe`);
  - `subscribe` from `#lib/webDevice.js`;
  - `notify` and `notifyError` from `#lib/toast.svelte.js`;
  - `getProviderPodcasts` and `resolveProviderUrl` from `#lib/api.js`;
  - `plainText` from `#lib/format.js`;
  - `Cover`.

  `COPY_HINT` and `COPIED_MS` move out of the page, whose copy of them goes,
  and are exported from `providers.ts` for the card to import.
- It calls `onchanged()` after a successful add or subscribe. The page then
  reloads `/api/2/me/providers` and passes the new `provider`.
- The page remounts it (UX step 6) after a token reset and whenever its
  `total` changes, so it never resets itself.

### Visual tokens

From the boards, following DESIGN.md "Reading Room Catalog".

| Element | Tokens |
|---|---|
| Card | `catalog-card` (app.css:239): panel, `rule` border, the 3px red top rule |
| Card header | flex, gap 12px, padding 16px 20px 12px. Name is an h2, 18px/1.3, bold, -0.01em. Counts sit right, 14px `text-ink-2`; numbers in the `data` class (mono, tabular), `text-brass` |
| `card` mark | 32×32, radius 6, monogram 16px |
| `line` mark | 20×20, radius 4, monogram 12px |
| `mark` mark | 16×16, radius 3, monogram 10px, `margin-left: 6px`, `vertical-align: -2px` |
| Following | h3, 14px, semibold, `text-ink-2`, padding 4px 20px 2px |
| Followed rows | grid `56px minmax(0,1fr) auto`, gap 16px, padding 12px 20px; `card-rule` between rows. Cover `md` (56px). Title semibold. Description 14px `text-ink-2` `line-clamp-2`. `btn btn-secondary` "Subscribed" (a link to `/discover/podcast?url={encodeURIComponent(row.url)}`) or "Subscribe", plus "Copy feed link" |
| Toggle | full-width button, padding 14px 20px, `rule-strong` top border, 15px semibold. Lucide `ChevronRight` / `ChevronDown`, 18px |
| Strip | right-aligned row, gap 4px. Covers 28×28, radius 3, `rule` border. "+N" in mono, 12px, semibold, brass. Each cover is a plain `<img alt="" loading="lazy" decoding="async">` with `object-cover`, not `Cover.svelte`, whose sizes stop at 36px and whose radius is 4px. `strip` holds only URLs that exist, so there is no placeholder; an image that fails hides itself through `onerror`, and the "+N" stays. All of `strip` (up to 7) is rendered; covers from the 4th carry `max-sm:hidden`. Two "+N" spans: `moreCount(total, strip.length)` with `max-sm:hidden`, and `moreCount(total, Math.min(3, strip.length))` with `sm:hidden`. CSS only, no JS. The Tailwind `sm` breakpoint is 640px |
| Letter bar | `nav aria-label="Jump to a letter"`, always 27 slots, "#" then A-Z. Flex-wrap, gap 2px, padding 0 20px 12px 52px. A letter in `letters` is a `button`: min 24px, mono, 13px, semibold, brass. Any other letter is a `span aria-hidden="true"` in `text-ink-3` at opacity .45 |
| Compact rows | flex, gap 12px, padding 8px 12px 8px 0. A 44px guide column holds the drawer `tag` (app.css:370). Cover `list` (40px). Title semibold with ellipsis; author 13px `text-ink-2`. `btn btn-secondary` Subscribe or Subscribed, plus an icon-only copy button (`aria-label="Copy feed link for {title}"`). A drawer's first row has a `rule-strong` top border, the others `card-rule` |
| Footer | padding 12px 20px 16px, `rule-strong` top border, 14px `text-ink-2`. "Show 20 more" is a `btn btn-secondary` on the right |
| Match | `<mark>`, brass-soft background, inherited colour |
| Add block | section, padding 14px 20px 18px, `rule-strong` top border. h3 14px semibold `text-ink-2`. Url `field` plus `btn btn-primary` "Add feed", max-width 640px. `hint` |
| Phone (390px) | card header padding 14px 16px 10px; counts "81 · 2 followed"; strip with 3 covers and "+78"; rows keep the 56px cover, with the buttons wrapping under the text |

The Il Post icon, `assets/icon.svg`:

- 64×64, a rounded square (rx 12) filled `#26302b`;
- the Lucide "audio-lines" paths (`M2 10v3 M6 6v11 M10 3v18 M14 8v7 M18 5v13
  M22 10v3`), stroked `#f0f5f1`, round caps, inside
  `<g transform="translate(14 14) scale(1.5)">`. The 24-unit box becomes
  36px, centred, and `stroke-width="2"` sits on the group, so it scales too:
  3px on the 64px canvas.

`assets/icon.png` is rendered from it in a throwaway container, because the
host has no rsvg. From the Il Post worktree:

```sh
docker run --rm -v "$PWD/assets:/work" -w /work debian:bookworm-slim sh -c \
  'apt-get update -qq && apt-get install -y -qq librsvg2-bin >/dev/null && rsvg-convert -w 64 -h 64 icon.svg -o icon.png'
sips -g pixelWidth -g pixelHeight assets/icon.png   # 64 and 64
```

The unit test `describe_declares_a_png_icon` runs `parse_icon` on every
build, which checks the 16 KiB limit. `describe()` sets
`icon: Some(icon_data_uri("image/png", include_bytes!("../assets/icon.png")))`.
The SVG carries Lucide's ISC notice, since the bars are its "audio-lines".

## UX flow

### Page

1. `/providers` loads `/api/2/me/providers` once, with `$effect`, the
   `browser` guard and a plain `loaded` flag, as today (`+page.svelte:30-35`).
   It then shows, in order:
   - the h1 "Providers";
   - the filter field (label "Filter podcasts", placeholder "Filter by title
     or author", lucide `Search` icon);
   - the status line;
   - the cards;
   - the token reset block and the footer, as today.

   With no card shown, today's empty state shows. Cards exist only after this
   load, so no card request precedes it.
2. The page keeps three values:
   - `input`, the field's text;
   - `query`, the trimmed input. It takes a non-empty value 300 ms after the
     last keystroke, and an empty value at once, so clearing the field
     restores the cards without a wait (step 18);
   - `results`, the card results.

   `results` is cleared when `query` changes, which hides the status line
   until the new query settles. Typing and erasing back to the current query
   within the delay changes nothing, so the line stays.
3. After a token reset (`resetLink`), the page sets the list to null, which
   unmounts every card, and reloads `/api/2/me/providers`, so no row keeps a
   link with the old token even when the reload fails. A reload that fails
   after an add or a subscribe keeps the cards and shows the toast
   "Couldn't refresh your providers. Reload the page to see the latest.". After an add or a subscribe (`onchanged`),
   it only reloads the list.
4. Each card has `id="provider-{id}"`. After the first load, when
   `location.hash` is `#provider-{id}`, the page scrolls that card into view
   with `document.getElementById`. Ids are `[a-z0-9-]`, so nothing needs
   escaping. When no shown card has that id, nothing happens.

### Requests inside a card

5. Each card keeps two request counters, "catalogue" and "filter". Starting a
   request increments that counter and remembers its value; the answer applies
   only if the counter has not moved since. Nothing is aborted: a stale answer
   is dropped. Two counters, not one, so that a filter request never drops a
   catalogue answer the user returns to when the filter is cleared.
6. The page renders each card inside
   `{#key p.total}`. A token reset (step 3) or a reload with a new `total`
   remounts the card: rows, `start`, `letters`,
   counts and the add form start over, the catalogue closed. An active filter
   fetches again at once (step 15), so no row keeps an old token in
   `feed_url`.

   So a podcast added from this card, or by a sync seen on reload, shows up in
   the rows, `letters` and counts. A subscribe made in another tab shows only
   after the page reloads (accepted).

### Card without a filter

7. Cards come in the order of the list, which is provider id order
   (`accessible_providers` sorts the ids in Rust on both databases:
   `sqlite_providers.rs:373`, `postgres_providers.rs:357`). The header shows
   the `card` mark, the name and the counts: "81 podcasts · 2 followed" (from
   `followed.length`), "1 podcast". With no followed podcast the "· N followed"
   part is left out.

   The word "podcasts" (or "podcast") is a span with `max-sm:hidden`, so a
   phone reads "81 · 2 followed" and, under a filter, "4 of 81". CSS only.
8. When `followed` is not empty, "Following" lists those rows.
9. The toggle "All 81 podcasts" sits below, with `aria-expanded` and
   `aria-controls`. It carries the strip, with "+74" on desktop and 3 covers
   and "+78" on a phone (see "Visual tokens").
10. The first open after a mount fetches
    offset 0 and limit 20 in the catalogue slot. While it loads, the body
    shows the "Loading…" line (step 11). The card then shows:
    - the letter bar;
    - compact rows, with tags from `drawerTags(rows, null)`;
    - the footer `footerText(start, rows.length, matched)`;
    - "Show 20 more" while `start + rows.length < matched`.
11. "Show 20 more" fetches `offset = start + rows.length` and adds the result
    with `appendPage`. The tags of the new rows are computed against the last
    row already shown. While it loads, the button is disabled and reads
    "Loading…".

    Loading states, in the catalogue and the filter alike:
    - With rows already shown, a request that will replace them (a letter, a
      new query) keeps them visible at `opacity-60`, with `aria-busy="true"`
      on the list, until the answer replaces them.
    - With no rows yet, the body shows one line, "Loading…" (catalogue) or
      "Filtering…" (filter), in `text-ink-2`.

    "Try again", after a failed catalogue or filter request, repeats it
    with the same offset, limit and `q`. The rows already loaded stay.
12. A letter fetches `offset = letters[i].offset` and limit 20. It replaces
    the rows, even rows loaded with "Show 20 more", sets `start` to that
    offset and the tags to `drawerTags(rows, null)`. The footer then reads
    "{start+1}–{start+shown} of {matched}".

    This is a jump, not a scroll: the list shows that letter onward. The rows
    before it are reached only through "#", or the first letter present, which
    brings `start` back to 0. There is no "show earlier", as on the approved
    TessereOpen board.

    A letter clicked while "Show 20 more" is loading supersedes it: the
    later answer applies (step 5).
13. Closing hides the list and keeps `start`, the rows and `letters`.
    Reopening shows them without fetching.

### Card with a filter

`query` is not empty.

14. "Following", the toggle and the letter bar are hidden.
    - The counts read "4 of 81 podcasts" once the filter has answered, and "0
      of 81 podcasts" when nothing matched.
    - They read "81 podcasts" while it is pending or after it failed.
15. The card reports `'pending'` and fetches `q`, offset 0 and limit 20 in the
    filter slot. Every shown card has `total > 0`, so every card fetches. On
    success it reports `matched`, then shows:
    - compact rows with drawer tags. `highlight` runs on both the title and
      the author, so a match only in the author marks the author and leaves
      the title plain;
    - the footer and "Show 20 more". The filter slot has no letters, so it
      always starts at 0: "Show 20 more" fetches `offset = rows.length`, the
      footer is always `footerText(0, rows.length, matched)`, and new rows'
      tags follow the last row shown.
16. With no match, the card shows "No {name} podcast matches “{q}”.".
17. On failure it reports `'failed'` and shows "Couldn't filter {name}." with
    "Try again". 401 or 403 calls `sessionExpired`.
18. Clearing the filter puts the card back as it was, open or closed, with the
    same start and rows. The filter rows are dropped.
19. The status line is a `p role="status"`. It shows
    `matchSummary(query, idsOfShownCards, results)` when that is not null.

### Card actions

20. Subscribe, from any row, calls `subscribe(username, row.url)` as today.
    - On success: `markSubscribed` updates that url in the catalogue rows and
      in the filter rows, the toast "Subscribed to {title}" shows, and
      `onchanged()` runs.
    - On failure: the toast "Couldn't subscribe to {title}, try again." shows,
      and the rows stay as they were.

    Subscribed rows show a "Subscribed" link to the podcast page.
    Unsubscribing is not offered here, as today.
21. "Copy feed link" copies `row.feed_url` as today (`COPY_HINT`, the
    `COPIED_MS` check mark).
22. With `adds_pages`, the "Add from {name}" block shows:
    - a url input labelled "{name} page address";
    - an "Add feed" button;
    - the hint "Paste a page address from {name}. Everyone who can use {name}
      here can then follow it."

    Submitting calls `resolveProviderUrl(url)`. That resolve is global: the
    server picks the plugin by the page's host among every plugin the user can
    use (`resolve.rs:124-160`), not only this card's. This is accepted, and the
    card handles it like this:
    - `added`: `subscribe(username, feedUrl)`, the toast "Added to your
      library from {provider}", then `onchanged()`. The reload brings a new
      `total`, so the page remounts the card (step 6), closing its catalogue
      and clearing the input. `{provider}` is the name the server returns, so a
      page that belongs to another plugin is named correctly. That plugin's
      card picks up the new podcast on the reload, through its changed
      `total` (step 6);
    - `not_mine` (no plugin claims the host, or the plugin turned the page
      down): inline "No plugin here can add this address.";
    - `error`: the message, inline.

    If subscribing fails after `added`, the inline message is "Couldn't
    subscribe, try again." The button is disabled while busy. The block is a
    section with a top rule, not a nested card.
23. A provider whose plugin is no longer registered still gets a card when
    `total > 0`. It shows the name = id, the monogram and no add block; its
    catalogue works.

### Elsewhere

24. Library (`subscriptions/+page.svelte`, near line 276): `sub.info` comes only
    from podcast.json, because `getAllSubscriptions` returns URLs. When
    `sub.info?.provider` is set, `ProviderMark size="mark"` follows the title.
    It never goes inside the `line-clamp-2` span, where a two-line title would
    clip it together with its label. The title span (line 276) moves into a
    row:

    ```svelte
    <span class="flex items-start gap-1.5 min-w-0">
      <span class="font-semibold leading-snug line-clamp-2 group-hover:underline min-w-0">{sub.title}</span>
      {#if sub.info?.provider}<span class="shrink-0 pt-[3px]"><ProviderMark provider={sub.info.provider} size="mark" /></span>{/if}
    </span>
    ```

    A short title keeps the mark right after its text. A long one keeps it at
    the end of its first line. In this placement `mark` drops its
    `margin-left` and `vertical-align`, and the row's gap and padding replace
    them.
25. Podcast page (`discover/podcast/+page.svelte`, line 378): when
    `podcast.provider` is set, a link to `/providers#provider-{id}` sits below
    the author. It is inline-flex, gap 8px, 14px, `text-ink-2`, margin-top
    6px, and holds `ProviderMark size="line"` and "From {name}".

A loaded `icon_url` stays until the next load. An open page shows the old icon
after a plugin Update that changed only the icon (accepted).

## Auth and ownership

- Every new route is under `/api/2/me/*` in `require_auth_layer`.
  - Cookie, Basic and OAuth sessions behave the same.
  - An anonymous request gets 401 from the layer.
  - There is no `{username}` segment.
- `/podcasts` and `/icon` check `user_can_access(id, user)`.
- The list uses `accessible_providers`, which leaves disabled providers out.
- `subscribed` comes only from the caller's `list_for_user`.
- podcast.json and episodes.json add `provider` only after `find_for_read`
  (`directory.rs:282`) has applied `require_podcast_read` (`helpers.rs:286`,
  404 for anonymous callers on a private podcast).

## gpodder compatibility

`/api/2/data/podcast.json` is a mygpo endpoint. It gains one optional field,
left out for podcasts no plugin serves, so the JSON of public podcasts is
unchanged.

No mygpo client calls `/api/2/me/*`, and episodes.json is rpodder-only.
Subscription sync is unchanged (no `provider` in `add`). No path, status code
or format changes.

## Data and migrations

None.

- `provider_for_podcast` (`repo.rs:1101`, both impls), `provider_podcasts`,
  `accessible_providers`, `user_can_access` and `feed_token` already exist.
- The icon lives in memory on `Entry` and is read again from describe at each
  registration (start, install, update).

## Privacy

- `feed_url`, which carries the token, appears only in the caller's own
  responses, as today.
- The strip holds cover URLs that the browser loads from the publisher, as
  covers already are.
- No feed, enclosure or tokened URL is logged. The icon warning carries the
  provider id and the problem.
- The directory, toplist, search, suggestions and subscription sync never carry
  `provider`. A route test checks search and toplist.
- The icon is sent with `Cache-Control: private`.

## Build variants and footprint

- `--no-default-features`: no new cfg. Il Post drops out, the rest stays.
- unicode-normalization and base64 are already in the dependency tree.

Each `/podcasts` request loads one provider's catalogue in full, then returns
a slice:

1. `provider_podcasts`;
2. `find_by_ids` for up to 2000 full podcast rows, descriptions included;
3. the user's subscriptions;
4. a sort of up to 2000 items.

With no cache, the filter repeats this once per card per settled keystroke.
The 300 ms debounce and skipped cards with `total` 0 limit the repeats; a
superseded request still runs to the end, and its answer is dropped. Each request costs what today's single
`/api/2/me/providers` costs, since that reads every provider at once.

Paging repeats it too: every "Show 20 more" and every letter is one request.
For a plugin at the 2000 limit on a Raspberry Pi with SQLite, each click
therefore reads 2000 podcast rows, descriptions included, and sorts them with
cached keys (see "Catalogue order"). Today's plugins hold 81 podcasts (Il
Post) and a handful (ytdlp), so the cost is accepted, and
`MAX_PODCASTS_PER_PROVIDER` stays 2000. A lighter projection query (titles,
authors and logos only) is a follow-up for the day a plugin holds thousands.

- `my_providers` keeps today's load and sends far less JSON: at most 50
  followed rows and 7 URLs per provider, instead of every podcast with its
  description.
- podcast.json and episodes.json add no query (route 4).
- There is no background task.

## Failure modes

| Situation | What happens |
|---|---|
| Feeds off | the list is `[]` and today's empty state shows; `/podcasts` answers 404; `/icon` still answers by access and icon, but no page asks for it |
| A plugin with no podcast yet | no card (route 1); its first podcast comes from Add feed on Discover or the Library, or from a sync |
| Provider disabled while the page is open | `/podcasts` and `/icon` answer 404: the card shows "Couldn't load the podcasts." and the monogram; the next reload drops the card |
| Catalogue page fails | the card shows "Couldn't load the podcasts." and "Try again", which repeats the failed request (step 11); loaded rows stay; 401 or 403 calls `sessionExpired` |
| A `provider_podcasts` row points at a podcast that no longer exists | `catalog_one` drops it (`filter_map`, as `catalog` does today); `total` in the list and in `/podcasts` both count only existing podcasts, so they agree |
| Filter fails for one card | step 17; the other cards carry on; `matchSummary` leaves that card out of the sum |
| Icon missing, invalid or 404, or the `<img>` fails | the monogram shows |
| Plugin removed while the page is open | `/podcasts` keeps answering while its rows are accessible; `/icon` answers 404 and the monogram replaces the image |
| Invalid icon in describe | a warning in the log; the plugin registers anyway |
| Token reset | steps 3 and 6: everything reloads, and no row keeps the old token |
| Requests in flight overtake each other | step 5: only the latest request of each counter applies |
| Sync between two pages | duplicates are dropped by url (`appendPage`); a row may be skipped (accepted); the next reload with a new `total` remounts the card (step 6) |
| Add from fails | step 22 |

## Verification criteria

### SDK (`cargo test` in the SDK worktree)

`parse_icon` accepts:

- the 1×1 PNG `iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==`;
- a minimal WebP built in the test (`RIFF`, the size, `WEBP`, a `VP8L` chunk).

It refuses:

- image/svg+xml, image/jpeg and `data:IMAGE/PNG`;
- `!!!`, a payload with a newline, and an empty payload;
- 16385 bytes;
- a payload of 21852 characters (refused by length);
- PNG bytes under the webp prefix, and the reverse.

Each refusal that can hold text carries `SECRETMARKER`, and no message contains
it.

Other checks:

- `icon_data_uri` round-trips a PNG and a WebP through `parse_icon`.
- `Describe::default().icon` is `None`.
- A describe without an icon serializes with no `icon` key, and a describe
  JSON with `icon` deserializes.
- `FakeProvider::default().with_icon(x).describe().icon == Some(x)`.
- `FakeProvider::default().with_id("other").describe().id == "other"`.

### rpodder unit tests

`filing.rs`:

- `file_letter`:

  | Title | Letter |
  |---|---|
  | "The Daily" | D |
  | "Élite" | E |
  | "  a Ok" | O |
  | "ß" | S |
  | "99% Invisible" | # |
  | "Øresund" | # |
  | "Łódź" | # |
  | "(Untitled)" | # |
  | "" | # |
  | "Another Round" | A (no article stripped) |
  | "An Hour" | H |

- sorting by `catalog_key`
  `["zeta", "Beta", "Élan", "(Untitled)", "'Til Dawn", "The Alpha", "2 Dope Queens", "ezio", "#1 show", "Ørsted"]`
  gives
  `["#1 show", "'Til Dawn", "(Untitled)", "2 Dope Queens", "Ørsted", "The Alpha", "Beta", "Élan", "ezio", "zeta"]`.
- The `q` match: q "İST" matches the title "İstanbul" (Rust lowercases both
  the same way).

### rpodder route tests (`tests/providers/catalog.rs`)

Setup:

- `TestApp::new()`, which has no episode cache.
- The fake registered with
  `app.register(Arc::new(FakeProvider::default().with_icon(PNG).with_sources(&["example.org"])))`
  and enabled through the `enable` / `settings` helpers of
  `tests/providers.rs`, which the child module can see.
- About 30 podcasts made with `provider_podcast(app, ext)`, given titles,
  authors and logos with `PodcastRepo::update`. The titles cover "#", several
  letters, an accented title and two equal titles.
- Subscriptions made through the subscriptions API with the user's cookie.
- A new helper in `catalog.rs`, `mapped_podcast(app, provider_id,
  external_id) -> Podcast`. It does what `provider_podcast`
  (`tests/providers.rs:60`) does for "fake", for any provider id:
  `ensure_provider`, `get_or_create_for_url(base().feed_url(..))`,
  `map_podcast`.
- A provider whose plugin is not registered: "ghost", with podcasts from
  `mapped_podcast(app, "ghost", …)` and enabled for all with
  `settings_of(app, "ghost", true, ProviderAccess::All, vec![], json!({}))`
  (`tests/providers.rs:504`).
- A media plugin: a second fake
  `FakeProvider::default().with_id("fakemedia").with_file_media(b"x").with_sources(&["media.example"])`,
  registered on the same cache-less `TestApp`, with one podcast from
  `mapped_podcast` and enabled with `settings_of`.

`my_providers`:

- `total`;
- `followed` holds only subscribed podcasts, in catalogue order, with `author`;
- `strip` has at most 7 entries, in catalogue order, skipping podcasts with no
  logo;
- `adds_pages`:
  - true for "fake";
  - still true for "fake" after
    `repo.set_health("fake", "auth", Some("x"), now, None)`;
  - false for "fakemedia" (cache off);
  - false on a separate `TestApp` whose "fake" is registered without
    `with_sources`;
- `icon_url` ends with `?v=` and 16 hex characters; it is null without an icon;
- no `podcasts` key;
- "ghost" is listed with name "ghost", `icon_url` null and `adds_pages` false;
- the list is in provider id order ("fake", "fakemedia", "ghost");
- after `settings_of(app, "fake", false, …)`, "fake" is not listed;
- feeds off gives `[]`, and `GET /api/2/me` gives `providers: false`.

`/podcasts`:

- 20 rows by default;
- `limit=0` gives 1 row, and `limit=500` gives 100;
- an offset past the end gives `[]`;
- a 201-character q filters with its first 200 chars;
- `q` matches title and author regardless of case;
- `matched` and `total` are correct;
- each `letters[i].offset` points at the first row of that letter in the full
  list;
- `feed_url == url + "?token=" + token`, including after
  `POST /api/2/me/feed-token`, when it carries the new token;
- `subscribed` is correct;
- the 404 bodies are byte-identical for a user without access and for an
  unknown id;
- feeds off gives 404;
- no auth gives 401;
- the first call creates the user's feed token;
- "ghost" answers 200;
- a disabled "fake" (`settings_of(app, "fake", false, …)`) gives 404 with the
  same bytes as an unknown id.

`/icon`:

- 200 with `content-type: image/png`,
  `cache-control: private, max-age=31536000, immutable`,
  `x-content-type-options: nosniff` and the PNG bytes;
- the same 200 for `?v=anything` and for no query string;
- 404 in each of these cases:
  - no access;
  - "fake" disabled;
  - "ghost";
  - a plugin without an icon;
  - a plugin whose icon is `data:image/png;base64,!!!` (that plugin is still in
    `state.providers`).

podcast.json and episodes.json:

- A provider podcast carries `provider.id`, `provider.name` and
  `provider.icon_url`, in podcast.json and on the nested `podcast` of
  episodes.json.
- A "ghost" podcast carries `provider.name` "ghost" and `provider.icon_url`
  null.
- A public podcast has no `provider` key.
- `GET /api/2/data/podcast.json?url=<percent-encoded canonical URL + "?token=" + the user's token>`
  with the subscriber's cookie gives 200 with `provider`.
- The same request with no cookie and no Basic gives 404.
- The canonical URL without the token, with the cookie, gives 200 with
  `provider`.

The rewritten tests at `tests/providers.rs:1343`, 1602, 1624, 1641 and 1652
pass on the new shape.

The `/api/2/search/all` test (`tests/providers.rs:1677`) passes unchanged,
since its matches are single. It gains a check on two matches in catalogue
order.

### Web (`bun run test`)

- `drawerTags`;
- `highlight`:
  - no match and empty q give one plain part;
  - `highlight("The Daily", "daily")` marks "Daily";
  - `highlight("İstanbul", "ist")` gives one plain part (lowercasing changes
    the length);
  - the parts always join back into the input;
- `moreCount`: `(81, 7)` is 74, `(81, 3)` is 78, `(2, 7)` is 0;
- `monogram`;
- `footerText`: "20 of 81", "40 of 81", "81 of 81", "41–60 of 81",
  "61–81 of 81";
- `appendPage`: drops duplicates;
- `markSubscribed`: returns a new array, leaves the input unchanged, returns
  `[]` for `[]` (a card whose catalogue was never fetched), and returns an
  equal copy when the url is absent;
- `matchSummary`: empty q, pending, a missing id, the sum, the singular, a
  failed card left out of the sum, and an id not shown being ignored.

### Docker E2E

Run `20_providers.sh` on sqlite and postgres, with
`COMPOSE_PROJECT_NAME=rpodder-e2e`, only after asking.

- `fake-provider.sh`'s describe literal gains
  `"icon":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="`.
- Section "4. The user's feeds" (`20_providers.sh:75-80`): the assertion
  "providers: my providers list both podcasts" and the two `jq` lines that read
  `FEED` and `CANON` from `.podcasts[]` are replaced by:
  - on `mine` (`/api/2/me/providers`), for `PROV_ID`: `.total == 2`,
    `.followed == []`, and `.icon_url` starting with
    `/api/2/me/providers/fake-sh/icon?v=`;
  - `FEED` and `CANON` read from `.podcasts[0].feed_url` and `.url` of
    `/api/2/me/providers/${PROV_ID}/podcasts?q=Shell%20One`.

  The rest of section 4 is unchanged.
- Section "5. A subscription with the tokened link" (`20_providers.sh:106`):
  after the assertion "providers: subscribe with the tokened link", a new
  read of `/api/2/me/providers` asserts `(.followed | length) == 1` and
  `.followed[0].feed_url == FEED` for `PROV_ID`.
- The new checks below go in a new section "8. Catalogue pages and the icon",
  after section 7.
- `/podcasts?limit=1` gives one row, and `matched == 2`, `total == 2`.
- `q=Shell%20One` gives `matched == 1` (used for `FEED` in section 4).
- `q=zzz` gives `matched == 0`.
- `/icon`:
  - 200 with `content-type: image/png`;
  - 200 with `?v=anything`.
- User B gets 404 on `/podcasts` and `/icon`.
- podcast.json with `FEED` and the user's credentials gives 200 with
  `.provider.id == "fake-sh"`; without credentials it gives 404.

Two podcasts are enough here:

- The SQL behind the catalogue (`provider_podcasts`, `find_by_ids`) is
  unchanged and already runs on both databases.
- Sorting, paging and letters happen in Rust on the rows it returns. The route
  tests cover them with 30 podcasts.
- The E2E checks the wiring and the PostgreSQL path.

### Gates

- `cargo fmt --all -- --check`
- `cargo clippy --workspace -- -D warnings`
- `cargo test --workspace`
- `cargo build --no-default-features`
- `(cd web && bun run build && bun run test)`
- `grep -n '{@html' web/src/lib/components/ProviderCard.svelte web/src/lib/components/ProviderMark.svelte web/src/routes/providers/+page.svelte`
  prints nothing.

`ProviderIcon` has no `Debug`. A `{:?}` of a `Describe` prints the icon's
data URI, which is public plugin art, and nothing logs one.

### Browser walkthrough

Setup:

- The Vite dev server on :5173 proxies to a backend on :3006.
- The backend runs in the Rust container used for cargo, with `/Users/koma/src`
  mounted at the same path so the `[patch]` paths resolve:
  `RPODDER_PORT=3006`, `-p 3006:3006`,
  `RPODDER_DATABASE_URL=sqlite:///data/rpodder.db`.
- `/data` holds a copy of the scratch demo DB (82 Il Post and ytdlp podcasts;
  not in the repo) at
  `/private/tmp/claude-501/-Users-koma-src-rpodder-worktrees-rpodder/8585595a-3332-4f3f-84ec-176c0d1c1790/scratchpad/demo-db/rpodder.db`.
- `RPODDER_BASE_URL=http://localhost:3009`, the base its provider podcasts were
  stored with, so the start-up guard accepts it.
- Audio is muted.

Pass criteria, each compared against its board:

- [ ] Default: two cards. Il Post shows "81 podcasts · N followed" and the strip
  with "+74". YouTube shows the "Y" monogram and the add block.
- [ ] Open: 20 rows with drawer tags. "Show 20 more" gives "40 of 81". The
  letter "T" jumps, and the footer reads "N–M of 81". "#" returns to "20 of
  81". Close and reopen without a network request.
- [ ] Filter "tienimi": 4 Il Post rows with `<mark>`. YouTube shows "No YouTube
  podcast matches". The status line reads "4 podcasts match “tienimi”".
  Clearing the filter restores the open catalogue.
- [ ] Subscribe from a filter row: the row turns "Subscribed", Following gains
  it, and after clearing, the catalogue row is "Subscribed" too.
- [ ] Token reset: copying a link afterwards gives the new token.
- [ ] 390 px: matches TesserePhone, with no horizontal scroll.
- [ ] Library: the mark after Il Post titles, with "From Il Post" on hover and
  to screen readers; on a two-line title the mark stays visible at the end of
  the first line.
- [ ] Podcast header: "From Il Post" opens `/providers#provider-ilpost`, which
  scrolls to the card.
- [ ] Keyboard: Tab reaches the filter, the toggle (Enter and Space toggle it,
  and `aria-expanded` follows), each present letter, the row buttons and "Show
  20 more", with focus visible. Absent letters are skipped.
- [ ] Dark mode keeps the tokens.
- [ ] The console stays clean.

Impeccable: the craft floor before UI edits, polish after. Ponytail reviews the
code.

## Release sequence

1. Build in order, each in its own worktree: SDK v0.3.0, then Il Post v0.3.0,
   then rpodder. rpodder builds against the other two through the uncommitted
   `[patch]`.
2. Gate: the owner's OK to push the SDK and Il Post `am/icon` branches, merge
   them, and tag v0.3.0.
   - I ask once the unit and route tests pass, before the Docker E2E, because
     the image build fetches dependencies by tag.
   - The PostgreSQL path is therefore verified only after this OK.
   - With the OK, in this order:
     1. SDK: push, merge, tag v0.3.0.
     2. Il Post: drop its patch and move its SDK pin (`Cargo.toml:15`) to
        v0.3.0. Then run `cargo update -p rpodder-provider-sdk`, run
        `cargo test`, commit, push, merge and tag v0.3.0.
3. Then:
   1. Remove the `[patch]`.
   2. Move the pins to the tags.
   3. Run `cargo update -p rpodder-provider-sdk -p rpodder-provider-ilpost`,
      which rewrites `Cargo.lock` to the git sources.
   4. Run a clean build and the tests.
   5. Run the E2E.
   6. Set the version files to 2026.12.1-rc.2 everywhere AGENTS.md lists them:
      - `Cargo.toml`;
      - the four `rpodder-*` entries in `Cargo.lock`;
      - `web/package.json`;
      - the `CHANGELOG.md` heading;
      - `deploy/helm/rpodder/values.yaml` image tag;
      - `Chart.yaml` `appVersion`;
      - `deploy/compose/base.yaml` image.
   7. Push the branch and the rc.2 tag after the owner's OK.

## Out-of-scope follow-ups

- The icon on /status and in Server settings.
- The mark in Home, Up next and search results.
- A projection query for catalogues of thousands.
- A card, with its add block, for an accessible plugin that has no podcast yet.
  It needs a repo method in both databases listing accessible providers
  without the `EXISTS` on `provider_podcasts`, and a decision on the
  `providers` flag and the Providers link.
- The line-clamp bug on other pages.
- Sorting the Library on the server.
- ytdlp moves to SDK v0.3.0 with its next change.
