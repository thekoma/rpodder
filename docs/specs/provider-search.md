# Provider podcasts in Discover search, and clickable rows on Providers

Revision 2, 2026-12-04 (ponytail design review: cookie-only caller, title and author only, four fixes). Extends `docs/specs/provider-plugins.md` (branch `am/providers-status`, PR #53).

## Why

Testing the local build with Il Post built in, the owner found an Il Post podcast only through **Providers**, where a row is not clickable, only **Subscribe** is (owner, 2026-12-04: "per trovare quel podcast sono dovuto passare da 'providers' dove non posso fare click su nessuno dei provider solo su subscribe. Non posso cercarli tramite discover."). The owner chose server-side search ("Entrambe, ricerca lato server") and mocks before code.

Today, by design (`provider-plugins.md`, "Data & migrations", `PodcastRepo::search`), provider podcasts are left out of every public list, search included, because the directory is shared and a provider podcast is readable only by users with access to its provider.

## Scope

In:
1. `GET /api/2/search/all` adds a `providers` field: the provider podcasts the caller can read whose title or author matches the query. Only a caller with a session (or, on a private directory, any authenticated caller) with access gets anything.
2. Discover shows these results as one group per provider, headed "From <provider name>", above "On this server", each row linking to the podcast page, with **Subscribe** or **Subscribed**.
3. `/providers`: the cover, title and description of a row link to the podcast page, subscribed or not. The buttons stay.

Out:
- `/search.json`, the toplist, tags, suggestions and `/api/2/search/external` do not change: provider podcasts stay out of them.
- The `local` and `external` fields of `/api/2/search/all` do not change.
- No change to the access rules, the repo traits, the migrations or the feed links.

## Server

### Response

`CombinedSearchResponse` (`crates/rpodder-server/src/routes/directory.rs:154`) gains:

```rust
pub providers: Vec<crate::routes::providers::SearchProvider>,
```

```rust
#[derive(Debug, Serialize)]
pub struct SearchProvider {
    pub id: String,
    pub name: String,
    pub podcasts: Vec<SearchProviderPodcast>,
}

#[derive(Debug, Serialize)]
pub struct SearchProviderPodcast {
    /// The canonical feed URL (`FeedBase::feed_url`), never with a token.
    pub url: String,
    pub title: String,
    pub description: String,
    pub author: Option<String>,
    pub logo_url: Option<String>,
    pub subscribed: bool,
}
```

Example, for `q=morning`:

```json
{
  "local": [],
  "external": [],
  "providers": [
    {"id": "ilpost", "name": "Il Post", "podcasts": [
      {"url": "https://rpodder.example/feeds/ilpost/123.xml", "title": "Morning", "description": "…", "author": "Il Post", "logo_url": "https://…", "subscribed": false}
    ]}
  ]
}
```

`providers` is `[]` when the query is empty after trimming (checked before anything is read), the caller is anonymous or sent only HTTP Basic on a public directory, has no accessible provider, provider feeds are off (`state.feed_base` is `None`), or nothing matches. A provider with no match is left out. The field is always present.

### Who gets results

`search_all` takes `auth_user: Option<Extension<AuthUser>>` and `headers: HeaderMap`, and finds the caller as `analysis_caller` does (`directory.rs:593-596`): the `AuthUser` when a layer set one (the private directory runs `require_auth_layer`, which accepts a session or Basic), otherwise `crate::middleware::auth::session_user(&state, &headers)`, the session cookie only. On a public directory a request with only HTTP Basic gets `providers: []`: resolving Basic costs an argon2 check on every search, and only the web UI, which sends its session cookie, reads this field; API clients have `/api/2/me/providers`. No caller: `providers: []`, and the request still answers 200 with `local` and `external` as today; the public search never answers 401 because of this.

Access is exactly `/api/2/me/providers`: `ProviderRepo::accessible_providers(user_id)`, which applies "All users" / "Only these users" and leaves disabled providers out.

### Shared catalog helper

The loop in `my_providers` (`crates/rpodder-server/src/routes/providers.rs:79-150`) that, for each accessible provider, reads `provider_podcasts`, loads the podcasts with `find_by_ids`, builds the canonical URL and sorts by lowercase title, moves into one function in the same file:

```rust
pub(crate) struct CatalogEntry { pub url: String, pub podcast: Podcast, pub subscribed: bool }
pub(crate) struct Catalog { pub id: String, pub name: String, pub podcasts: Vec<CatalogEntry> }

/// The provider podcasts `user_id` can read, by provider, each sorted by
/// lowercase title. Empty when provider feeds are off.
pub(crate) async fn catalog(state: &AppState, user_id: Uuid) -> Result<Vec<Catalog>, StatusCode>
```

`my_providers` reads the token with `user_feed_token` and maps the catalog to `MyProviderPodcast`, with the same output as today (its test stays green unchanged). `catalog()` itself never calls `user_feed_token`, which creates a token row: a search must not. `search_all` filters it.

### Matching

A podcast matches when the trimmed, lowercased query is a substring of its lowercased title or author. Descriptions are not matched: they hold HTML (`clean_text` keeps it), and on a catalog that `/providers` already lists in full, description matches mostly add noise. Each provider keeps at most 20 matches, in catalogue order since 2026.12.1-rc.2: "#" first, then A to Z, ignoring a leading article, case and accents (`filing.rs`, docs/specs/providers-tessere.md).

### Cost

The catalog is read once per search request: one `accessible_providers` query, then per provider one `provider_podcasts` and one `find_by_ids` (Il Post: 81 podcasts), plus one `SubscriptionRepo::list_for_user`. It runs in `tokio::join!` with the local and external searches. Discover already debounces typing. Anonymous requests do no extra query beyond resolving the caller. Fine on a Raspberry Pi with SQLite; provider catalogs are hundreds of podcasts at most, not tens of thousands.

### Errors

A catalog error is caught inside its own future in the `tokio::join!` (so it cannot fail the local or external search), logged once at `warn` (`provider search failed`, with the error, no URL or query), and gives `providers: []`; the search still answers 200 with its other fields.

### Caching

Since the body can now depend on the caller, `search_all` answers with `Cache-Control: private, no-store` on every response.

### Privacy

- A canonical URL carries no token; tokens never appear in this response.
- Only users with access to the provider see its podcasts or learn that they exist.
- `local` keeps leaving provider podcasts out in SQL, so a provider podcast never shows twice.
- Nothing is logged about the query or the matches.

## Web UI

Mocks first, on the "Provider plugins mocks" Design canvas (https://claude.ai/artifact/HMXR67urguST5SmSM3uxyR, artboards `DiscoverSearch` and `ProvidersLink`), in the DESIGN.md world with the Il Post catalog's real titles: (a) Discover searching "indagini", the "From Il Post" group above "On this server", one row subscribed and one not; (b) `/providers` with a row's hover state showing it is a link. The layout follows the approved mocks; the data flow below does not change. Impeccable context and craft floor before the edits, polish on the rendered page after.

- `web/src/lib/api.ts`: `SearchProviderPodcast` (`url`, `title`, `description: string`, `author: string | null`, `logo_url: string | null`, `subscribed: boolean`) and `SearchProvider` (`id`, `name`, `podcasts`); `CombinedSearchResult` gains `providers: SearchProvider[]` (required: the same binary serves both). `searchAll` returns `{ local: [], external: [], providers: [] }` on a non-2xx.
- `web/src/routes/discover/+page.svelte`:
  - `providerResults = $state<SearchProvider[]>([])`, set from `r.providers` where `localResults` is set, and cleared wherever `localResults` is cleared (feed URL typed, empty query).
  - One `<section>` per provider, before "On this server", headed "From {name}" (`aria-labelledby="provider-{id}-heading"`). Rows like the Podcast Index rows: cover, title, author, description link to `/discover/podcast?url=…`; on the right **Subscribed** (a secondary button linking to the podcast page, `BookmarkCheck` icon, as on `/providers`) when `subscribed` or `added` has the URL, otherwise **Subscribe**, which calls the existing `subscribeUrl(url, title)`.
  - The "nothing found" block shows only when `providerResults`, `localResults` and `externalResults` are all empty.
- `web/src/routes/providers/+page.svelte`: the cover and the title/description block are wrapped in one `<a href="/discover/podcast?url={encodeURIComponent(podcast.url)}" class="group …">`, with the title underlined on hover as in Discover. The **Subscribe** / **Subscribed** and **Copy feed link** buttons stay outside the link.

## Docs

- `docs/src/api/directory.md` (`GET /api/2/search/all`): the `providers` field, who gets it, `Cache-Control: private, no-store`.
- `docs/src/user-guide/web-ui.md`, "Providers": a row opens the podcast page; Discover search also finds the podcasts of your providers, in a group named after the service.
- `docs/src/admin-guide/providers.md:91`: unchanged (it describes what happens when a plugin is off).
- `docs/specs/provider-plugins.md`: in "User" item 2, a pointer to this spec for the row link and the search group.
- `CHANGELOG.md`, Unreleased: one line under the provider plugins.

## Verification

Rust, `crates/rpodder-server/src/tests/providers.rs`, with the existing fake provider ("Fake <One>" p1, "Fake Two" p2; user `u` subscribed to p1):
1. `u` (session cookie) `GET /api/2/search/all?q=two`: `providers` is `[{"id":"fake","name":"Fake","podcasts":[{"title":"Fake Two","url":<base().feed_url("fake","p2")>,"subscribed":false,…}]}]`; `q=one` gives p1 with `subscribed: true`; the body contains no `token=`; the response has `Cache-Control: private, no-store`.
2. Basic Auth only for `u` on the public directory: `providers` is `[]`, status 200.
3. Anonymous: `providers` is `[]`, status 200, `local`/`external` present.
4. With access "Only these users" = [`u`], user `x` gets `[]`; `u` still gets the match.

Docker E2E, `tests/docker/tests/20_providers.sh`, next to the existing `search.json` check: log in with a cookie jar (`-c`, as `18_podcast_cuts.sh` does), then `GET /api/2/search/all?q=Shell` with that cookie has a provider podcast in `.providers[0].podcasts`; the same request without credentials has `.providers == []`. Both SQLite and PostgreSQL.

Gate: `cargo fmt`, `clippy -D warnings` (default and `--no-default-features`), `cargo test`, `bun run build`, web tests, E2E with `COMPOSE_PROJECT_NAME=rpodder-e2e`.

Manual, on the local build with Il Post (port 3009): Discover, type part of an Il Post title: the Il Post group appears with Subscribe; open a row before subscribing: the podcast page lists episodes; on `/providers`, click a row: the same page.
