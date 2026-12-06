# Episode page and a direct Up next button (revision 4)

Revision 2 answered the round-1 critic (B1-B17) and readiness (C1-C20) findings. Revision 3 answered round 2: the manager's rulings (R1-R6), the critic (D1-D9) and readiness (E1-E15). Revision 4 answers round 3: the critic (F1-F7) and readiness (G1-G6). Each answer cites its finding in brackets. After revision 4 the owner chose to implement without another review round.

## Why

The owner's request, 2026-12-05: "no c'è modo al momento di vedere per intero i dettagli di una puntata senza prima mandarla in play. Voglio poterla aprire e vedere i dettagli e sempre sulla puntata e il uso elenco voglio poter aggiungerla alla coda senza passare dal dot menu."

Today the full description of an episode shows only for the episode in the player: `EpisodeDetails.svelte` reads `player.episode` and is mounted in `NowPlayingPanel.svelte:26` and in the phone sheet of `MiniPlayer.svelte:387`. The podcast page row clamps the description to two lines (`web/src/routes/discover/podcast/+page.svelte:500`), and `plainText` (`web/src/lib/format.ts:124`) flattens every description into one block without paragraphs or links. "Play next" and "Add to Up next" live only in the ⋯ menu (`EpisodeMenu.svelte`; items at `+page.svelte:154-162`).

## Owner decisions (2026-12-05, relayed by the manager session)

1. Opening an episode leads to a dedicated page, `/discover/episode?podcast=<feed url>&url=<episode url>`, reachable from the podcast list (the title), History, Continue listening, Up next and the player.
2. Descriptions show paragraphs and clickable http(s) links, built from the feed HTML by our own allowlist: no `{@html}` of feed HTML, no new dependency. Now playing gets the same treatment.
3. One visible "Add to Up next" icon button next to ⋯ on each row and on the episode page; once queued it shows a check (see the round-3 refinement below for the labelled button's text). "Play next" stays in the menu.
4. Clicking "In Up next" again removes the episode from Up next (toggle), with the toast "Removed from Up next".
5. The server rule stays (`up_next.rs:105-109`: only followed podcasts can be queued). For a podcast the user does not follow, the button shows disabled with the reason "Follow the podcast to queue its episodes".
6. The direct button goes on the podcast page list and the episode page only.
7. A History row opens the episode page; the episode page links to its podcast.
8. Mocks approved as they are: https://claude.ai/artifact/5r6nEujYMh584GbJ4Z2eLY (boards Main, Rows, Phone, NowPlaying).

Manager rulings:
- Round 1, following from decisions 1 and 7:
  - History gets `episode_url` from the server [B1, C1].
  - `episode.json` gains `media` and `link` [B2, C5].
  - The Docker E2E runs on both profiles, started by the manager with the owner's OK.
- Round 2:
  - History URLs are canonicalised server-side, so no feed token reaches the page URL [R1].
  - A history row whose episode is not in the catalog gets `episode_url: ""` [R2].
  - The Up next button stays in place, disabled with "Playing now", for the episode in the player [R3]. This refines the approved mock; the manager tells the owner.
  - The button's accessible name is stable, and `aria-pressed` carries the state [R4].
  - The implementer runs the browser walk on its own throwaway instance [R5].
  - The two real descriptions are committed as test fixtures [R6].
- Round 3 (the owner, asked by the manager):
  - Revision 4 folds in the round-3 findings, then implementation starts without another review round.
  - Accepted deviation: the phone player bar gets no link to the episode page. The whole bar is the button that opens the sheet, and the link lives in the sheet title and in the desktop Now playing panel.
- Round 3 refinement of the approved mock, for the manager to relay: the labelled Up next button on the episode page keeps the visible text "Add to Up next" in both states. When queued, the check icon, the success tint and `aria-pressed="true"` show the state, instead of the text "In Up next". This keeps the accessible name equal to the visible text (WCAG 2.5.3, Label in Name) [F4].

## Scope

In:
- Additive server fields: `episode_url` on the episode-history items (with `podcast_url` and `episode_url` canonicalised); `media` and `link` on `GET /api/2/data/episode.json`.
- New route `web/src/routes/discover/episode/+page.svelte`.
- A rich-description renderer: pure module `web/src/lib/showNotes.ts` (unit-tested under `node --test`) and `web/src/lib/components/ShowNotes.svelte`, used on the episode page and in `EpisodeDetails.svelte`.
- `web/src/lib/components/UpNextButton.svelte` and a shared `web/src/lib/queue.ts` for the add/remove calls and their toasts.
- `web/src/lib/episodeLink.ts` (`episodeHref`).
- Links to the episode page from the podcast row title, History rows, Continue listening, the Up next list, the desktop player bar, the phone player sheet and the Now playing panel.

Out:
- The cut map, the analysis badge and the analysis menu items stay on the podcast row; the episode page does not show them (follow-up).
- Per-episode artwork (Feature B, image cache); the page shows the podcast logo, as the player does.
- The Up next list's ⋯ menu and drag order are unchanged; History, Continue listening and Up next get no direct queue button.
- No migration.

## Server changes

### 1. History: `episode_url`, canonical URLs [B1, B17, R1, R2]

`crates/rpodder-server/src/routes/admin.rs:853-863`: `EpisodeHistoryItem` gains, after `episode_title`:

```rust
/// The episode's primary URL in the catalog (lowest `order`), in its
/// canonical form; "" when the episode has no URL, or when this URL or the
/// podcast URL looks like it carries a token.
pub episode_url: String,
```

The value is the catalog's primary URL, not the URL the client reported [F2]:
- The client's `episode_ref_url` may never resolve through `episode.json`: another scheme, a query, or a URL the feed has since replaced.
- The primary URL is the one `episodes.json` lists and `episode.json` answers with, so the History link always opens a page that exists while the episode is in the catalog.

Both SQL branches of `episode_history` (PostgreSQL `admin.rs:899-911`, SQLite `:934-946`) add one column after the title, a correlated subquery on the indexed `episode_urls(episode_id)`:

```sql
COALESCE((SELECT eu.url FROM episode_urls eu WHERE eu.episode_id = e.id
          ORDER BY eu."order" LIMIT 1), '') AS episode_url
```

When the join finds no episode, `e.id` is NULL and the subquery gives `''`. `HistRow` gains one `String` in the same position, and both `.map(...)` closures go through one shared function, `history_item(row)`:
1. `(podcast_url, own_podcast) = canonical_link_own(&pu)`; `(episode_url, own_episode) = canonical_link_own(&eu)` (`routes/helpers.rs`): the canonical form of an own feed or media URL, and whether the URL is own.
2. `episode_url = ""` when either holds [F3, owner decision after the round-1 review]:
   - the podcast URL is not own and `is_likely_private_url_with(None, &podcast_url)` (the full token heuristics, `None` so the own-feed rule does not flag it);
   - the episode URL is not own and `has_token_query(&episode_url)` (`rpodder-core/src/privacy.rs`): a token-like query parameter (`token=`, `key=`, `auth=`…), the query only.
   - Own URLs skip both checks: canonical, they carry no token, and an own id in the path (`/feeds/<provider>/<podcast>/media/<episode>`) may be long.
   - The episode URL gets only the query check because media hosts put long ids in their paths (a Dovetail or Megaphone UUID); the full heuristic flagged them and took the link away from most real feeds (found in the browser walk).
   - A third-party paid feed (a tokened feed URL, or a `?token=` on its media URL) gets no episode link, and its History row falls back to the podcast page, as all History rows do today.

How often the empty value occurs [R2]:
- `episode_actions.episode_id` is `NOT NULL REFERENCES episodes(id) ON DELETE CASCADE` (`migrations/sqlite/001_initial.up.sql:182`, the same in PostgreSQL), so the join always finds the episode, and every stored episode has at least one URL. The empty value from the SQL is defensive.
- In practice the empty value comes from step 2.
- In every case the web History row falls back to the podcast page, without a hint. That is today's behaviour for every row.

Canonical URLs [R1]:
- `routes/helpers.rs` gains:
  ```rust
  /// An own feed or own media URL in its canonical form (no token, no query),
  /// any other URL unchanged; and whether `url` is an own URL.
  pub(crate) fn canonical_link_own(url: &str) -> (String, bool)
  ```
  built on a private `own_canonical(url) -> Option<String>` (`feed_base()`, then `canonical` or `canonical_media`).
- `FeedLinks::link` (`helpers.rs`) uses `own_canonical` for its canonical step, so the rule exists once.
- `episode_url` and `podcast_url` both go through it.
- Own media episodes are stored under their canonical URL (`own_feeds.rs:133-138`), and uploads store canonical podcast keys (`podcast_key` through the gate). So for own URLs this is a guarantee more than a change.
- With step 2 of `history_item`, no feed token reaches `/discover/episode?…` from History, whatever is stored.
- The web pages already work with the token-free form:
  - the web client sends `X-Rpodder-Canonical-Feeds: 1` (`web/src/lib/api.ts:20`), so its subscriptions and holdings come back canonical;
  - `podcast.json` and `episode.json` look a podcast up through `podcast_key`, which canonicalises own feed URLs;
  - an own media episode is stored in `episode_urls` under `FeedBase::media_url`, exactly the form `canonical_media` gives (`own_feeds.rs:133-138`), so `episode.json` finds it at the first lookup.
- Additive: no existing field changes. The route is rpodder-only (`/api/2/history/{username}.json`, not a mygpo endpoint).

### 2. `media` and `link` on `episode.json` [B2, B17, C5, D4]

In `crates/rpodder-server/src/routes/directory.rs`:
- `EpisodeResponse` (`:77`, used only by `episode_data`) gains:
  ```rust
  /// The episode's web page (`<link>`), when the feed gives one.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub link: Option<String>,
  /// Whether the episode's primary URL is a media file rather than its web page
  /// (the rule of the episode list).
  pub media: bool,
  ```
- `primary_is_media` (`:431`) is split so both endpoints share one rule. Its unit test `primary_is_media_cases` (`:1140`) keeps passing unchanged.
  ```rust
  pub(crate) fn is_media(mimetype: Option<&str>, link: Option<&str>, primary: &str) -> bool {
      mimetype.is_some() || link.map(normalize_url).as_deref() != Some(primary)
  }
  pub(crate) fn primary_is_media(episode: &Episode, primary: &str) -> bool {
      is_media(episode.mimetype.as_deref(), episode.link.as_deref(), primary)
  }
  ```
- `episode_row` (`:681`) selects the episode's primary URL in place of the matched `eu.url`, with the subquery History uses: `(SELECT p.url FROM episode_urls p WHERE p.episode_id = e.id ORDER BY p."order" LIMIT 1)`, the lowest `"order"` as `primary_urls` reads it. No extra query, no id parse [ponytail round 1].
- `episode_data` (`:720`):
  - keeps `link` instead of discarding it as `_link`;
  - answers `url: primary` [F1];
  - sets `media: is_media(mimetype.as_deref(), link.as_deref(), &primary)` [D4];
  - returns `link` as stored (`None` when empty).

`url` changes from "the alias the lookup matched" to "the episode's primary URL" [F1].
- For an episode with one URL, which is almost every episode, nothing changes.
- An episode found through an older or secondary URL now answers with the URL the catalog lists. The page then plays, queues, keys progress and reads positions on that URL, the same one the podcast page uses for that episode.
- This matches mygpo, whose `data/episode.json` returns the episode's own URL, not the requested one.
- `episode_data_falls_back_to_normalised_urls` keeps passing: there the matched URL is the primary.

mygpo's `data/episode.json` documents `link` among its fields, so `link` uses mygpo's name; `media` is a new rpodder field. Both are additive.

### Server tests [B17, E3, E4, E5, R1, R2]

The tests below are new.

`crates/rpodder-server/src/tests/directory_access.rs`, next to `episode_data_falls_back_to_normalised_urls` (`:122`): `episode_data_reports_media_and_link`.
- Seeding follows that test (`PodcastRepo::get_or_create_for_url`, `EpisodeRepo::get_or_create_for_url`, `EpisodeRepo::update`), with a secondary URL inserted by raw SQL on the SQLite pool: `INSERT INTO episode_urls (id, episode_id, url, "order") VALUES (?, ?, ?, 1)`.
- One podcast `https://feeds.example.com/media.xml`, with three episodes:

  | Episode | stored URLs (order) | mimetype | link | lookup `url=` | expected |
  |---|---|---|---|---|---|
  | A | `https://media.example.com/a.mp3` (0) | `audio/mpeg` | `https://example.com/a` | `…/a.mp3` | `media: true`, `link: "https://example.com/a"` |
  | B | `https://example.com/b` (0) | none | `https://EXAMPLE.com/b/` | `https://example.com/b` | `media: false` (link equals the URL after normalisation), `link` as stored |
  | C | `https://example.com/c` (0), `https://media.example.com/c-old.mp3` (1) | none | `https://example.com/c` | `…/c-old.mp3` (the secondary) | `media: false` (computed on the primary), `url: "https://example.com/c"` (the primary) |

- One more check: an episode with no link has no `link` key in the JSON.

New file `crates/rpodder-server/src/tests/history.rs`, registered in `src/tests/mod.rs` [G5].
- It goes through `TestApp`'s router, so the real `admin.rs` SQL runs, unlike `tests/admin_integration.rs:178`, which runs a copy of the query.
- `TestApp` sets the process-wide feed base to `http://rpodder.test` once, and every test sets the same value (`own_feeds.rs`, `set_feed_base`). The URLs these tests use are on other hosts, so `canonical_link_own` leaves them unchanged whatever the test order.
- Tests:
  - `history_returns_the_primary_episode_url`:
    1. Seed the podcast `https://feeds.example.com/h.xml` and an episode with the primary URL `https://media.example.com/h1.mp3` (order 0), plus the secondary `https://media.example.com/h1-old.mp3` (order 1, raw SQL as above).
    2. The user posts one `play` action with `app.post_json(cookie, "/api/2/episodes/{user}.json", …)`, for the podcast and for the secondary spelling `https://MEDIA.example.com/h1-old.mp3`, position 30.
    3. `app.get(cookie, "/api/2/history/{user}.json")`.
    4. Expected: `episode_url == "https://media.example.com/h1.mp3"` (the primary), `podcast_url == "https://feeds.example.com/h.xml"`, and `episode_title` is the episode's title.
    5. `episode.json` with that `episode_url` answers 200.
  - `history_hides_the_episode_url_of_tokened_feeds` [F3]: an action on the podcast `https://feeds.example.com/paid.xml?token=0123456789abcdef` gives `episode_url == ""`. The same action on a feed without a token gives a non-empty one.
  - `history_keeps_own_urls_with_long_ids` [round-1 review]: own feed and media URLs with a 32-character id, stored with `?token=abc`, come back canonical, and the episode URL is kept.
  - `history_checks_only_the_query_of_third_party_episode_urls` [round-1 review]: a third-party media URL with a UUID in its path keeps its link; one with `?token=` loses it.
  - `privacy.rs` unit test `token_query_reads_only_the_query`.

`crates/rpodder-server/src/tests/providers/media.rs`: `history_canonicalises_own_urls_and_the_episode_page_finds_them` [R1].
1. `synced_media()`, a user, `subscribe_p2`.
2. Insert a `play` action through `EpisodeActionRepo::create` for the episode of `media_episode(app, "p2", "e3")`, with `podcast_ref_url: canon("p2") + "?token=abc"`. This simulates a row written before uploads were canonicalised.
3. Read the history:
   - `episode_url == e3_url()` and `podcast_url == canon("p2")`;
   - neither contains `token`;
   - `episode_url` is not empty: canonical own URLs pass the token check.
4. `GET /api/2/data/episode.json?podcast=<podcast_url>&url=<episode_url>`, both from step 3: 200, `media: true`, `url == e3_url()`.

Docker E2E: new `tests/docker/tests/22_episode_page.sh` [D3, E6].
- It runs on both profiles; PostgreSQL is the only check of its SQL.
- 22 is the next free number (the list ends at `21_provider_media.sh`). If a parallel branch takes 22 first, this file is renumbered when the branches merge.
- It reuses the mock's `/feed/player`, whose "Player ep3" item has a `<link>` and no enclosure (`mock-rss.py:376-382`).
- Variables as in `09_web_player.sh:6-18`: `MOCK_FEED_HOST`, `MOCK_PUBLIC`, `PLAYER_FEED="${MOCK_FEED_HOST}/feed/player"`, and `FEED_ENCODED`.
- Steps:
  1. Subscribe (`subscriptions/${RPODDER_USER}/${DEVICE}.json`, `add: [PLAYER_FEED]`). This is idempotent when 09 ran first.
  2. `wait_until` the three "Player ep" items are indexed, with the `episodes_ready` check of `09_web_player.sh:45-47`.
  3. Read both URLs from `/api/2/data/podcast/episodes.json?url=${FEED_ENCODED}`:
     - `EP1=$(… | jq -r '.episodes[] | select(.title == "Player ep1") | .url')`, which equals `${MOCK_PUBLIC}/media/tone.wav`;
     - `EP3=$(… | jq -r '.episodes[] | select(.title == "Player ep3") | .url')`, which equals `${MOCK_PUBLIC}/page/ep3`.
  4. `episode.json?podcast=${FEED_ENCODED}&url=<EP1 encoded>`: `assert_json '.media' 'true'`, and `'.url'` equals `EP1`.
  5. `episode.json` for `EP3`: `.media` is `false`, and `.link` equals `EP3`.
  6. `episode.json` for `EP1` with a `/` appended still answers 200 (the normalised fallback), and its `.url` equals `EP1`, the primary URL, not the spelling sent [F1].
  7. Post a `play` action for `EP1` (no timestamp, so the server uses now) to `/api/2/episodes/${RPODDER_USER}.json`, with the literal body [G3]:
     ```json
     {"actions":[{"podcast":"${PLAYER_FEED}","episode":"${EP1}","action":"play","position":5,"started":0,"total":180}]}
     ```
     Then read `/api/2/history/${RPODDER_USER}.json` and select that row with `jq --arg u "$EP1" '[.[] | select(.episode_url == $u)][0]'`. A select, not `.[0]`, so actions from earlier test files cannot break it. The row must [F6]:
     - exist;
     - have `.podcast_url` equal to `PLAYER_FEED`;
     - have `.episode_title` equal to "Player ep1".
- The manager starts the run (`COMPOSE_PROJECT_NAME=rpodder-e2e ./tests/docker/run-integration.sh all`) after the owner's OK. The implementer stops and asks.

`docs/API_REFERENCE.md` [G4]:
- the `data/episode.json` row (`:50`) mentions `link`, `media`, and `url` as the primary URL;
- a new row for `GET /api/2/history/{username}.json` goes next to the other rpodder-only routes. It reads: "Your episode actions, newest first, 50 per page (`?page=`), with podcast and episode titles and the episode's primary URL (`episode_url`, empty for tokened feeds)".

## Web interfaces

### Module import style [D9]

- Modules run by `node --test` import their neighbours relatively with the `.ts` suffix: `upNextLogic.ts:5` imports `./playerLogic.ts`.
- Modules that use runes (`*.svelte.ts`) and the modules that import them import relatively without a suffix: `upNext.svelte.ts:15-18`.
- Components use `#lib/….js`, as `PlayButton.svelte:3-5` does.
- Of the new files, `showNotes.ts`, `showNotes.fixtures.ts` and `episodeLink.ts` follow the node rule. `queue.ts` imports rune stores, is not node-tested, and follows the `upNext.svelte.ts` rule.

### `web/src/lib/episodeLink.ts` [C16]

```ts
export function episodeHref(podcastUrl: string, episodeUrl: string): string {
  return `/discover/episode?podcast=${encodeURIComponent(podcastUrl)}&url=${encodeURIComponent(episodeUrl)}`;
}
```

The module has no imports. It also exports `TOKEN_PARAMS`, `hasTokenQuery(url)` (the server's `has_token_query` list, query only) and `episodeLink(podcastUrl, episodeUrl): string | null`, which every title link uses (see Links). `showNotes.test.ts` tests `episodeHref` with one case (both values round-trip through `URLSearchParams`, including a URL with `?`, `&` and `#`), and `hasTokenQuery` and `episodeLink` with a tokened, a missing and a UUID-path URL, and an empty podcast URL. A further test reads `crates/rpodder-core/src/privacy.rs` and asserts that `TOKEN_PARAMS` equals the Rust list, names and length, so a name added on one side fails the build of the other [ponytail round 1].

### `web/src/lib/api.ts` [B3, C2, C3]

- `EpisodeData` (`:1068`) becomes:
  ```ts
  export interface EpisodeData {
    title?: string; url?: string; podcast_title?: string; podcast_url?: string;
    description?: string | null; released?: string | null; duration?: number | null;
    filesize?: number | null; mimetype?: string | null; media?: boolean;
  }
  ```
  The server's `link` is not in the type: the web reads it nowhere (a non-media episode's `url` already is its page) [ponytail round 1].
- `getEpisodeData` stays as it is (null on any failure), for `EpisodeDetails.svelte`.
- New, for the episode page:
  ```ts
  /** The episode, or an ApiError (404 = not in the catalog or not readable by the caller). A network failure throws as fetch does. */
  export function fetchEpisode(podcastUrl: string, episodeUrl: string): Promise<EpisodeData> {
    return strictJson<EpisodeData>(`/api/2/data/episode.json?podcast=${encodeURIComponent(podcastUrl)}&url=${encodeURIComponent(episodeUrl)}`);
  }
  ```
- `HistoryItem` (`:183`) gains `episode_url: string`.

The web app has no shared `handleAuth` [C3]. The episode page follows the podcast page: `isAuthError(e)` (`auth.svelte.ts:142`) and `sessionExpired(auth.username)` (`:136`), only when `auth.loggedIn`.

### `web/src/lib/showNotes.ts` [B8, C15, C17, D9, E7-E10]

```ts
import { plainText } from './format.ts';

export type Inline = { text: string; href?: string };      // href present = a link
export type Block = { kind: 'p' | 'h' | 'li'; parts: Inline[] };
export interface NodeLike {
  nodeType: number;                 // 1 element, 3 text; anything else is ignored
  nodeName: string;                 // compared lower-cased (the DOM gives "P", the test helper may give "p")
  nodeValue: string | null;         // text nodes
  childNodes: ArrayLike<NodeLike>;
  getAttribute?(name: string): string | null;
}
export const MAX_INPUT = 100_000;   // characters; longer input is cut there before parsing
export const MAX_BLOCKS = 400;      // at most this many blocks are returned
export function looksLikeHtml(raw: string): boolean
export function decodeEntities(text: string): string
export function safeHref(raw: string | null | undefined): string | null
export function linkify(text: string): Inline[]
export function blocksFromText(text: string): Block[]
export function blocksFromTree(root: NodeLike): Block[]
export function showNotes(raw: string | null | undefined): Block[]
```

Every function is exported so the tests can reach it; only `showNotes` is used by the component [E10].

#### `showNotes(raw)`

1. If `raw` is empty or only whitespace, return `[]`.
2. If `raw` is longer than `MAX_INPUT`, cut it to `MAX_INPUT` characters, then back off so the cut never falls inside a tag or an entity [F5]:
   - if the cut text has a `<` after its last `>`, cut again just before that `<`;
   - then, if it has an `&` after its last `;` and within its last 32 characters, cut again just before that `&`.
3. If `!looksLikeHtml(raw)`, return `blocksFromText(decodeEntities(raw))`.
4. Otherwise, with `DOMParser` available, return `blocksFromTree(new DOMParser().parseFromString(raw, 'text/html').body)`.
5. Without `DOMParser` (never in the browser), return `blocksFromText(plainText(raw))`.

#### `looksLikeHtml(raw)` [D9]

The test is `/<\/?[a-z][a-z0-9-]*(\s[^<>]*)?\/?>/i.test(raw)`: true when the text holds at least one complete tag, opening or closing.
- Plain text with a stray `<` ("a < b", "x<y", "<3") takes the plain path and keeps all its text.
- Text such as "x<y and z>w" looks like a tag and takes the HTML path, where the parser drops `<y and z>`. This is accepted as rare.

#### `decodeEntities(text)` [E10, F5]

In the browser, the browser decodes, so both paths decode every HTML entity alike:
- `decodeEntities` parses `'<textarea>' + text.replace(/<\/textarea/gi, '&lt;/textarea') + '</textarea>'` with `DOMParser` and returns the textarea's `value`.
- A textarea's content is RCDATA: entities are decoded and tags are never parsed. So "x<y" stays text, and `&eacute;` becomes "é", as it would on the HTML path.
- Invalid numeric references follow the HTML rules: `&#0;`, a surrogate, or a value above 0x10FFFF becomes U+FFFD.

Without `DOMParser` (only under `node --test`), a fixed subset:
- named entities: `&amp; &lt; &gt; &quot; &#39; &apos; &nbsp;`; `&nbsp;` becomes U+00A0;
- numeric entities: `&#NNN;` and `&#xHH;` become `String.fromCodePoint(n)`. When `n` is 0, falls in the surrogate range 0xD800-0xDFFF, or is above 0x10FFFF, the entity stays as written;
- any other `&…;` stays as written.

The node tests check the subset; the browser walk checks the browser path (check 3).

#### `blocksFromText(text)` [E8]

- Split on every match of `/\n[ \t]*\n/`.
- In each piece, collapse whitespace and trim it (whitespace as defined under `flush()`).
- Each non-empty piece becomes one `p` block, whose parts are `linkify(piece)`; empty pieces are dropped.
- At most `MAX_BLOCKS` blocks.

#### `safeHref(raw)`

1. Trim `raw`.
2. Parse it with `new URL(value)` and no base. Relative paths and protocol-relative `//host/x` throw here and give `null`.
3. The protocol must be `http:` or `https:`.
4. The URL must have no username and no password: `http://user:pass@host/` gives `null`, so the link stays text.
5. Return `url.href`, which `URL` normalises: lower-case host, and a `/` path on a bare origin.

Anything else gives `null`.

#### `linkify(text)`

`linkify` runs on text only, never on a link's text, so a link never holds another link.
- It matches `/https?:\/\/[^\s<>"']+/gi`.
- From the end of each match, it strips:
  - trailing characters among `.,;:!?'"`;
  - a trailing `)` while the match holds more `)` than `(`. So `https://en.wikipedia.org/wiki/Foo_(bar)` keeps its `)`, and `(see https://x.org/a)` drops it.
- A match whose `safeHref` is not null becomes `{ text: match, href: safeHref(match) }`.
- The text around matches stays as text parts, unchanged, with no trimming or dropping (`flush()` does that).

#### `blocksFromTree(root)`

The walk keeps the output list, one open accumulator `{ kind, parts }` (kind starts as `p`), and a depth counter `inContainer`, which is above 0 inside `h1`-`h6` or `li`.

Whitespace means the characters JavaScript's `\s` matches, which include U+00A0, so `&nbsp;` collapses and trims like a space. A `<p>&nbsp;</p>` spacer gives no block [E9].

`flush()`, in order [E7, E9]:
1. Join adjacent text parts into one.
2. Replace each text part by `linkify(text)`.
3. In every text part, replace each whitespace run with one space. A text part of exactly `" "` stays, so `L(a) T(" ") L(b)` keeps its space and links are never glued together.
4. If the first part is text, trim its start; if the last part is text, trim its end.
5. Drop text parts that are now `""`.
6. If the block holds a link, or a text part with a non-space character, and the output holds fewer than `MAX_BLOCKS` blocks, push it.
7. Reset the accumulator to `{ kind: 'p', parts: [] }`.

The walk stops as soon as the output holds `MAX_BLOCKS` blocks, and the final flush obeys the same limit. Input with 401 non-empty paragraphs gives exactly 400 blocks: the first 400.

Text nodes [E8]:
- Outside a container (`inContainer === 0`), the value is split on every match of `/\n[ \t]*\n/`. Each piece is appended, with a `flush()` between consecutive pieces. Empty pieces add nothing, and their flushes drop as empty blocks.
- Inside a container, the value is appended whole. Its newlines become spaces at step 3.

Children are walked by index, `for (let i = 0; i < children.length; )`. Every handler returns the index of the next child to visit: `i + 1`, except `br` [F5].

Elements, by lower-cased name:
- Skipped with their subtree: `script style template noscript iframe object embed svg math head title img video audio picture source`, plus the form controls `form button input label select option textarea` [F5]. Feed notes have no use for a form; skipping them keeps a stray "Submit" or option list out of the notes.
- `a`: `href = safeHref(getAttribute('href'))`.
  - With an href, the link text is the text of every descendant text node in document order, skipping the subtrees of the skip list, with a space for each `br` and at the edges of each block, heading or `li` child (so `one<br>two` reads "one two"), then whitespace collapsed and trimmed [G2, round-2 review]. If that is empty, the text is the href. The walk appends `{ text, href }` and does not descend.
  - Without one, the walk reads its children as ordinary text.
- `br` [F5]:
  - `brRun(children, i)` scans forward from `i` and counts the `br` elements in a run.
  - The run continues over whitespace-only text nodes between `br`s, and ends at the first other node.
  - It returns `{ count, next }`, where `next` is the index after the run's last `br`. A whitespace-only text node after the last `br` is not consumed.
  - The walk sets `i = next`, so each `br` is counted once.
  - `count` 1 appends a space. `count` 2 or more calls `flush()` outside a container, and appends a space inside one.
- `h1`-`h6`:
  - Outside a container: `flush()`, set kind `h`, `inContainer++`, walk the children, `inContainer--`, `flush()`.
  - Inside a container: append a space, walk the children, append a space.
- `li`: as a heading, with kind `li`. A `li` inside a `li` (a nested list) is walked as text of the outer one, so nesting is flattened.
- Block elements `p div blockquote section article header footer ul ol dl dt dd table thead tbody tr td th pre figure figcaption address center hr`:
  - Outside a container: `flush()`, walk the children, `flush()`.
  - Inside a container: append a space, walk the children, append a space.
  - So a table gives one `p` per cell, in document order, and a `dl` one `p` per `dt` and per `dd` [F5]. Feeds use tables for layout, not data, and a linear reading keeps the text. `pre` loses its line breaks, as everything does at step 3.
- Any other element (`strong b i em span font u small sup sub code mark …`): walk the children. No attribute is read.

At the end of the walk, `flush()` once more. Headings and list items can hold links.

`Block`s carry only `text` and `href`, so no attribute, style or handler from the feed can reach the page.

#### Fixtures: `web/src/lib/showNotes.fixtures.ts` [C15, R6, E1, E2]

```ts
import type { Block } from './showNotes.ts';
export const darknet: { raw: string; expected: Block[] } = { raw: `…`, expected: [ … ] };
export const invisible: { raw: string; expected: Block[] } = { raw: `…`, expected: [ … ] };
```

- `raw` is the `description` of `episode.json`, copied byte for byte from the test instance, then committed [G1].
  - Darknet Diaries is 2228 characters and 99% Invisible 1503.
  - Both are public feed text. Their feed and episode URLs carry no token, and the answer was read without credentials.
- The file is test-only: `showNotes.test.ts` imports it, the browser walk imports it in the dev server, and no shipped module imports it, so Vite never bundles it [F7].
  - About 8 KB in all. svelte-check type-checks it like any `.ts` file under `src/`, which costs nothing noticeable.
- `expected` is the list below, hand-checked against the HTML parser's tree. `L(text, href)` is `{ text, href }`; `T(text)` is `{ text }`.

`darknet`: Darknet Diaries, "183: S1REN" (`<p>…</p><p><br></p><h3>Sponsors</h3><p>…<br><br>…<br><br>…</p><p><a>…</a><br><br></p><h3>Sources</h3><p>…</p>`), 10 blocks:
1. `p`: T("S1REN breaks into some of the most secure places in the U.S., and companies pay her to do it. But sometimes the doors she opens lead to things she wishes she'd never seen.")
2. `p`: T("S1REN's Personal Site: "), L("SirenSecurity.io", "https://sirensecurity.io/")
3. `p`: T("S1REN's Discord Server: "), L("discord.gg/BMe2zaNYDh", "https://discord.gg/BMe2zaNYDh")
4. `h`: T("Sponsors"). The `<p><br></p>` before it is empty and gives no block.
5. `p`: T("Support for this show comes from "), L("Ramp", "https://ramp.com/darknet"), T(". Ramp is a financial operations platform bringing spending visibility and control to AI. With Ramp, you can see spending across AI providers and set real-time controls and guardrails by team and model. Stop guessing where your AI spend is going. Get started with Ramp. Learn more at "), L("ramp.com/darknet", "https://ramp.com/darknet"), T(".")
6. `p`: T("Support for this show comes from "), L("ThreatLocker", "https://threatlocker.com/Darknet"), T(". ThreatLocker is a Zero Trust Platform that gives organizations control over what can run and what users and devices can access. It combines prevention with real time detection and automated response, helping security teams stop unauthorized activity and quickly contain compromised machines. Learn how ThreatLocker can strengthen your defenses at "), L("threatlocker.com/Darknet", "https://threatlocker.com/Darknet"), T(".")
7. `p`: T("Support for this show comes from "), L("Tracebit", "https://tracebit.com/darknet"), T(". Tracebit specializes in deception technology, designed to make your environment fight back against AI agents. Planting decoys across your cloud, fake credentials and secrets that nothing legitimate ever touches, the tools incorporate \"digital bombs\" designed to trip up, delay and disrupt AI hackers. Read the research at "), L("tracebit.com/darknet", "https://tracebit.com/darknet"), T(".")
8. `p`: L("View all active sponsors.", "https://darknetdiaries.com/sponsors/"). The trailing `<br><br>` flushes an empty block, which gives nothing.
9. `h`: T("Sources")
10. `p`: T("Full list of sources on the show page: "), L("https://darknetdiaries.com/episode/183/", "https://darknetdiaries.com/episode/183/")

`invisible`: 99% Invisible, "100 Objects #27: Desert Storm Trading Cards" (`<p>…</p><p>…</p>\n<p><p>…<br /><br />…</p></p><br/> <p>…</p>`). The parser closes the outer `<p>` when the inner one opens, and turns the stray `</p>` into an empty `<p></p>`. 5 blocks:
1. `p`: T("In the 1990s, a new pack of trading cards landed in shops across America. But the cards didn't have basketball stars or Star Wars characters. They featured generals, fighter jets, and politicians – all drawn from a real war that was still being fought. Producer "), L("Ramtin Arablouei", "https://www.ramtinarablouei.com/"), T(" (co-creator of the NPR show, "), L("Throughline", "https://www.npr.org/podcasts/510333/throughline"), T(") tells the story of the Desert Storm trading cards, and how entertainment, patriotism, and 24 hour news came together to change how we consume war.")
2. `p`: L("A History of the United States in 100 Objects", "https://99pi.org/100"), T(" is a production of "), L("99% Invisible", "https://99percentinvisible.org/"), T(" and "), L("BBC Studios", "https://www.bbcstudios.com/"), T(".")
3. `p`: T("Subscribe to SiriusXM Podcasts+ to listen to new episodes of 99% Invisible ad-free and a whole week early.")
4. `p`: T("Start a free trial now on Apple Podcasts or by visiting "), L("siriusxm.com/podcastsplus", "http://siriusxm.com/podcastsplus."), T(".")
5. `p`: T("Hosted by Simplecast, an AdsWizz company. See "), L("pcm.adswizz.com", "https://pcm.adswizz.com/"), T(" for information about our collection and use of personal data for advertising.")

The href in block 4 keeps the publisher's trailing dot: hrefs are only normalised by `URL`, never edited.

Two checks use the fixtures [B9]:
- The node test builds trees of the same shape by hand, with two helpers in the test file, and checks `blocksFromTree` against `expected` [G6]:
  - `el(name, attrs = {}, children = [])` returns `{ nodeType: 1, nodeName: name.toUpperCase(), nodeValue: null, childNodes: children, getAttribute: (n) => attrs[n] ?? null }`;
  - `txt(value)` returns `{ nodeType: 3, nodeName: '#text', nodeValue: value, childNodes: [] }`.
  - `nodeName` is upper-cased as the DOM gives it, so the test exercises the lower-casing.
- The browser walk runs the real `raw` through `showNotes` (so through `DOMParser`) and checks it against the same `expected`.

### `web/src/lib/components/ShowNotes.svelte` [C19]

Props: `{ raw?: string | null; blocks?: Block[]; size?: 'base' | 'sm'; headingLevel?: 3 | 4 }`.
- `blocks` takes notes the caller already parsed: the episode page and `EpisodeDetails.svelte` parse once (`notes = $derived(showNotes(description))`), use `notes.length` to decide whether to show the section, and pass `blocks={notes}`.
- `headingLevel` defaults to 3. Now playing passes 4, because its own title is an `h3`.
- There is no clamp prop: the row keeps its own two-line summary.
- `blocks = $derived(given ?? showNotes(raw))`, where `given` is the `blocks` prop.

It renders inside `<div class="flex flex-col gap-3 max-w-[70ch] leading-[1.65] {size === 'sm' ? 'text-sm text-ink-2' : 'text-[0.9375rem] text-ink'}">`:
- consecutive `li` blocks → one `<ul class="list-disc pl-5 flex flex-col gap-1">` of `<li>`;
- `h` → `<svelte:element this={'h' + headingLevel} class="text-sm font-bold text-ink mt-2">`;
- `p` → `<p>`;
- each part → `{#if part.href}<a href={part.href} target="_blank" rel="noopener noreferrer nofollow" class="underline underline-offset-[3px] decoration-rule-strong hover:decoration-current hover:text-primary">{part.text}</a>{:else}{part.text}{/if}`.

Nothing else renders text from the feed, and the component has no `{@html}` [B9]. With no blocks it renders nothing; callers write their own empty line.

### `web/src/lib/queue.ts` [B5, C8]

```ts
import { addUpNext, removeUpNext, upNext } from './upNext.svelte';
import { indexOfUrl } from './upNextLogic';
import { notify, notifyError } from './toast.svelte';
export async function queueEpisode(podcastUrl: string, episodeUrl: string, at: 'next' | 'end'): Promise<void>
export async function unqueueEpisode(episodeUrl: string): Promise<void>
export function queuedIndex(episodeUrl: string): number   // indexOfUrl(upNext.items, episodeUrl)
```

- `queueEpisode` is the body of today's `+page.svelte:143-150`, with the toasts unchanged: "Plays next", "Added to Up next", "Already in Up next", "Up next is full (N episodes)", "Couldn't add to Up next".
- `unqueueEpisode`:
  1. `i = queuedIndex(url)`.
  2. If `i < 0`, do nothing: the store changed meanwhile.
  3. Otherwise `await removeUpNext(upNext.items[i].episode_id)`, then `notify('Removed from Up next')`.
  - On failure the store shows its own "Couldn't update Up next" toast (`upNext.svelte.ts:150`).
- The podcast page imports `queueEpisode` from here for "Play next", and its local copy is deleted.

### `web/src/lib/components/UpNextButton.svelte` [B6, B7, C7, R3, R4]

Props: `{ podcastUrl: string; episodeUrl: string; title: string; playable: boolean; followed: boolean; labelled?: boolean }`. It reads `auth`, `player` and `upNext` directly.

Derived values:
- Rendered only when `auth.loggedIn && playable`.
- `inPlayer = !!player.episode && normalizeUrl(player.episode.url) === normalizeUrl(episodeUrl)`, as in `PlayButton.svelte:13`.
- `queued = queuedIndex(episodeUrl) >= 0`. `indexOfUrl` normalises both sides. While `upNext.state !== 'ready'`, `queued` is false and the button offers Add; if the episode was already queued, the server answers `unchanged`.
- `reason` (it applies to adding only):
  - `queued` → `null`: taking a listed episode out always works, followed or not, in the player or not [round-1 review];
  - `!followed` → "Follow the podcast to queue its episodes";
  - else `inPlayer` → "Playing now";
  - else `null`.
  The episode in the player is never in Up next, because starting an episode takes it out of the list.
- `busy`: true while a call runs.

Accessibility [R4]:
- One `<button type="button">` in every state. The accessible name never changes, and `aria-pressed={queued}` carries the state.
  - Row variant: `aria-label="Add {title} to Up next"`. There is no visible text, so Label in Name does not apply. A screen reader reads "Add 183: S1REN to Up next, toggle button, not pressed" or "…, pressed", the usual toggle pattern: pressed means added.
  - Labelled variant: no `aria-label`. The visible text "Add to Up next" is the accessible name in both states [F4], so the name contains the visible text exactly (WCAG 2.5.3), and voice users say what they see. When queued, the icon becomes the check, the button takes the success tint, and `aria-pressed="true"`.
- Unavailable (`reason !== null`) or `busy`: `aria-disabled="true"`, never `disabled`, so the button keeps its focus and stays announced. `.btn[aria-disabled='true']` (`app.css:266`) already gives the disabled look.
- With a reason:
  - `title={reason}`;
  - a click calls `notify(reason)`, which screen readers hear through the toast region's `aria-live="polite"` (`Toasts.svelte:6`);
  - both variants point `aria-describedby` at their own visually hidden `<span class="sr-only">` holding the reason. On the episode page a screen reader may hear the follow reason twice (the button, then the visible line); one rule in one place is worth it [ponytail round 1].
- While `busy`, a click does nothing.

States:
- Not queued: icon `ListPlus` from `@lucide/svelte`. A click calls `queueEpisode(podcastUrl, episodeUrl, 'end')`.
- Queued: icon `ListChecks` in `text-success`, background `bg-panel-2`, and `title="In Up next: press to remove"`. A click calls `unqueueEpisode(episodeUrl)`.

Variants:
- Row: `btn btn-quiet btn-sm btn-icon`, 30 px, the size of the ⋯ next to it.
- Labelled: `btn btn-secondary`, 36 px (`.btn` height 2.25rem), and 44 px tall on phones through `max-sm:h-11`, as in the Phone board.

svelte-check accepts `aria-disabled` and `aria-pressed` on a `<button>`. Any a11y warning that svelte-check prints for the new files gets fixed, not ignored [B16].

### `PlayButton.svelte`: optional label [C4, E11]

New optional prop `label?: string`. Without it, nothing changes.

With a label, it renders `<button class="btn btn-primary max-sm:h-11 gap-2">`:
- height 36 px (`.btn`), and 44 px on phones;
- the icon (`Play` or `Pause`, `w-4 h-4`), then the text: `label`, or "Pause" while this episode is playing;
- `aria-label`: "Pause" while playing, else "{label} {episode.title}" (for example "Resume 183: S1REN"), which starts with the visible text;
- no `title`;
- not playable: `disabled` with the existing `.btn:disabled` look (`app.css:265`), and the text "No audio file".

## UX flow

### Episode page `/discover/episode?podcast=P&url=U` [B4, B10-B16, C4-C14, D5, D6]

Layout:
- The page lives in the Discover section. `web/src/routes/discover/+layout.svelte:33` becomes `onPodcast = $derived(page.url.pathname.startsWith('/discover/podcast') || page.url.pathname.startsWith('/discover/episode'))`, so the Discover title and tabs are hidden, as on the podcast page.
- The layout's own private-directory redirect (`:16-23`) applies unchanged. When the server says `public_directory: false`, a visitor who arrives logged out goes to the login page.
- The page width is the root layout's `main` (`routes/+layout.svelte:222`, `max-w-6xl`). The page adds nothing wider.

Params: `P = page.url.searchParams.get('podcast')` and `U = page.url.searchParams.get('url')`, already decoded by `URLSearchParams`. If either is missing or blank, the page shows the missing state without a request [C12].

Load: one `$effect` with the `browser` guard (never `onMount`), keyed on `P`, `U`, `auth.username` and a `retry` counter. Each run:
1. Resets the page state before any request [D6]:
   - `episode = null`, `info = null`, `followed = false`;
   - `positions = new Map()`;
   - `state = 'loading'`, so the skeleton shows on every change of `P` or `U`, not only on the first load.
2. `const seq = ++loadSeq;`. Every async result below is dropped when `seq !== loadSeq`, the stale-response guard of `EpisodeDetails.svelte:38-41` [B13].
3. `fetchEpisode(P, U)`:
   - 200 → `episode`, `state = 'ready'`;
   - `ApiError` 404 → `state = 'missing'`;
   - `isAuthError(e) && auth.loggedIn` → `sessionExpired(auth.username)` (a 401 from a dead session cookie);
   - anything else (5xx, network) → `state = 'error'`.
4. In parallel with step 3: `getPodcastInfo(P)` (`api.ts:110`, null on failure), for `logo_url` and `author`. When it returns null, the card uses `episode.podcast_title` and the monogram cover (`Cover` with `src` null), and there is no retry [C10].
5. Logged in only, after step 3 succeeds:
   - `fetchHoldings(auth.username, P)` (`webDevice.ts:191`), then `followed = (h.held.get(normalizeUrl(P))?.size ?? 0) > 0`. This is the rule of `+page.svelte:238`, keyed on `P` as that page keys on its `?url=` [C11]. On failure `followed = false`: the button shows disabled, and the server would refuse anyway.
   - Positions, read as in `+page.svelte:214-228`: `getWebSettingsCached(username).syncPositions`, then `podcastPositions(username, P, sync)`, then `positions.get(normalizeUrl(episode.url))` [B14, D5]. The read is bounded by what the user has played, not by the podcast's size:
     - the local part filters this browser's saved positions (`positions.ts:74-79`);
     - the remote part is `GET /api/2/me/positions?podcast=`, "latest play position of every episode of one podcast the user has played" (`episodes.rs:530-550`), so one row per episode the user started in that podcast;
     - a podcast with thousands of episodes and five played ones sends five rows. A narrower endpoint is not needed.
   - The root layout already runs `adoptUpNext` for the signed-in user; the page only reads `upNext`.

States:
- Loading:
  - `aria-busy="true"` on the main column;
  - skeletons, with the existing `skeleton` class in `app.css`: `<div class="skeleton h-5 w-40">` for the back link, `<div class="skeleton h-40 w-full">` for the card, and three `<div class="skeleton h-4 w-full">` for the notes [C19].
- Missing:
  - `<h1>` "Episode not found";
  - the line "This episode isn't in rpodder's catalog, or you can't read its podcast. It may have left the feed.";
  - when `P` is set, a link "Open the podcast" to `/discover/podcast?url={encodeURIComponent(P)}`.
  - 404 covers both "unknown" and "no read access", because `find_for_read` answers 404 without access (`directory.rs:291-295`) [B10].
- Error: `<p role="alert">` "Couldn't load the episode." and a `btn btn-secondary btn-sm` "Try again". The button bumps `retry`, which re-runs the effect with a new `seq` [B13].
- Loaded, as the approved Main and Phone boards:
  - Back link `← {episode.podcast_title}` to `/discover/podcast?url={encodeURIComponent(linkPodcast)}`. It always goes to the podcast page, never `history.back()` [C14].
  - A `catalog-card` holding:
    - `Cover size="panel"`: 96 px, and 72 px below `sm` through `max-sm:w-[72px] max-sm:h-[72px]`;
    - `<h1 class="text-[1.75rem] max-sm:text-xl font-bold leading-tight tracking-[-0.02em]">`;
    - the podcast link, plus ` · {author}` when known;
    - the meta line `<p class="data text-xs text-ink-2">`. It shows the release date (`formatDate(r) || formatDate(r.slice(0,10))`, as `EpisodeDetails.svelte:57-58`) [B15] and `formatDuration(duration)`. It also shows the stamp, by the row's rule (`+page.svelte:330-332`) with the row's classes (`:512-514`): `played` gives `<span class="stamp text-success">Played</span>`, and `started` gives `<span class="stamp text-red">{minutesLeft(position, total)} min left</span>`. Progress comes from `shownProgress(episode.url, episode.duration, known)` (`progress.svelte.ts:13`), so it follows the live player [B14, C5].
  - The actions row, `flex flex-wrap gap-2`, in this order:
    1. Play: `PlayButton` with `label = started ? 'Resume' : 'Play'`, and `playable = isPlayable({ url: episode.url, media: episode.media, mimetype: episode.mimetype })` (`playerLogic.ts:44`).
       - The player episode is `{ url: episode.url, title: episode.title, podcastUrl: linkPodcast, podcastTitle: episode.podcast_title, imageUrl: info?.logo_url ?? null, duration: episode.duration }`. `PlayerEpisode.imageUrl` is `string | null | undefined` (`player.svelte.ts:45`) [E13].
       - Logged out, `PlayButton` renders nothing, as today.
    2. `UpNextButton labelled`, with `followed`.
    3. The ⋯ `EpisodeMenu` [C9]:
       - its one item is "Play next" → `queueEpisode(linkPodcast, episode.url, 'next')`;
       - the item is present only when the user is logged in, follows the podcast, the episode is playable, and it is not in the player;
       - with no item, the menu is not rendered (`{#if items.length}`, as `+page.svelte:483`).
    4. Download or open, outside the menu, as `<a>` links (menu items are buttons). The row's rule applies (`+page.svelte:486-498`): only when `isSafeMediaUrl(episode.url)` [C9, E12].
       - `episode.media` → `<a href={episode.url} download target="_blank" rel="noopener noreferrer" class="btn btn-quiet max-sm:h-11 max-sm:w-11 max-sm:px-0" aria-label="Download {episode.title}">`, holding `<Download class="w-4 h-4" />` and `<span class="max-sm:hidden">Download</span>`;
       - otherwise → the same `<a>` without `download`, with `aria-label="Open the web page of {episode.title}"`, holding `<ExternalLink class="w-4 h-4" />` and `<span class="max-sm:hidden">Open episode page</span>`;
       - below `sm`, the text is hidden and the link is a 44 px square icon button; its `aria-label` names it at every width.
  - The reason line, under the actions, only when the user is logged in and does not follow the podcast: `<p class="text-[0.8125rem] text-ink-2">Follow the podcast to queue its episodes.</p>`, and not while the episode is queued (removing it works). In the "Playing now" case there is no visible line, because the Pause button already shows it.
  - The notes panel `<section class="panel p-6 max-sm:p-4" aria-labelledby="notes-h">`:
    - it holds `<h2 id="notes-h" class="text-base font-bold mb-3.5">Episode notes</h2>` and `<ShowNotes raw={episode.description} />`;
    - with no blocks, the panel shows "This episode has no description." in `text-ink-2`.

`<svelte:head><title>` [B16]:
- loaded → `{title} · {podcast_title} · rpodder`;
- loading → `Episode · rpodder`;
- missing → `Episode not found · rpodder`;
- error → `Episode · rpodder`.

`linkPodcast` is `episode.podcast_url` when present, else `P`. For an own feed URL the server echoes the canonical token-free URL (`echo_url`, `directory.rs:322`, used at `:739`) [B11].

### Podcast page row [E13]

- The title `h3` holds `<a href={episodeHref(dataUrl, ep.url)} class="hover:underline underline-offset-[3px]">` when `ep.url` is set, and plain text otherwise.
- The actions cluster keeps its wrapper `<div class="flex items-center shrink-0 -mt-1 -mr-1">` (`+page.svelte:482`). Its children, in order:
  1. `<UpNextButton podcastUrl={dataUrl} episodeUrl={ep.url} title={ep.title} playable={isPlayable(ep)} followed={isSubscribed} />`, only when `ep.url` is set. `isSubscribed` is at `:34`.
  2. the existing `{#if menu.length}<EpisodeMenu …/>{/if}`;
  3. the existing Download or Open link (`:486-498`), unchanged.
- `episodeMenu` (`:154`) keeps "Play next" under its current guard (`auth.loggedIn && isSubscribed && isPlayable(ep) && !loaded`) and drops "Add to Up next". The analysis items are unchanged.
- The two-line summary stays.

### Other links to the episode page [B12, C6, C18]

Each link is built with `episodeLink(podcastUrl, episodeUrl)` (`episodeLink.ts`), which returns `episodeHref(...)`, or `null` when the podcast URL or the episode URL is empty (History's SQL can give an empty podcast URL) or `hasTokenQuery` finds a token-like query parameter (the same list as the server's `has_token_query`). With `null` the title stays plain text, and a History row keeps its podcast link.
- History (`history/+page.svelte:121`): the row's `<a>` goes to `episodeHref(item.podcast_url, item.episode_url)`. With an empty `episode_url`, it still goes to the podcast page.
- Continue listening (`ContinueListening.svelte:61`): the title `<p>` becomes an `<a>` to `episodeHref(r.item.podcast_url, r.item.episode_url)`.
- Up next list (`UpNextList.svelte:251`): the title `<p>` becomes an `<a>` to `episodeHref(item.podcast_url, item.episode_url)`. The drag handle and ⋯ are untouched, and the link sits outside the handle. A new optional `onOpen` prop runs when the link is followed; the phone sheet passes `() => { expanded = false; }`, so the sheet closes as it does for its own links.
- Desktop player bar (`MiniPlayer.svelte:179`, the `md:flex` block): the title `<p>` becomes an `<a>` to `episodeHref(ep.podcastUrl, ep.url)`.
- Phone player bar (`MiniPlayer.svelte:157-175`): no link, a deviation the owner accepted. The whole bar is the button that opens the sheet, and a link inside a button is invalid.
- Phone sheet (`MiniPlayer.svelte:293`): the `h2` title holds an `<a>` that also sets `expanded = false`, as the podcast link under it does (`:294`).
- Now playing panel and sheet (`EpisodeDetails.svelte`):
  - the non-compact `h3` title (`:65`) is wrapped in an `<a>`;
  - the description `<p>` (`:74`) becomes `<ShowNotes raw={data?.description} size="sm" headingLevel={4} />`.
  - The notes sit in a `<section>` under their own `h3` "Episode notes", a sibling of the Cuts `h3`. Without it, the notes' first paragraph read as part of the Cuts section above them (found in the browser walk). Notes without blocks show nothing, as before.
  - When `getEpisodeData` returns null, the panel shows what it shows today: title, podcast, the player's length, no date and no notes [F7]. The title link still works.

## Auth & ownership

There is no new route.
- `episode.json` and `podcast.json` keep their access rules: `find_for_read` tries the key, then the raw URL, and `require_podcast_read` answers 404 without access.
- Private and provider podcasts are readable only by a signed-in subscriber. Anyone else gets the missing state.
- History stays behind `require_auth_layer`, with the case-insensitive `{username}` check (`admin.rs:880`). `episode_url` only adds the caller's own data.
- Up next writes go through the existing authenticated routes, which check the subscription.

## gpodder compatibility

`data/episode.json` gains `link`, a field mygpo documents for this endpoint, and `media`, rpodder's own. Both are additive: no field is renamed or removed, and the status codes are unchanged. History is rpodder-only. Clients see no change in behaviour.

## Data & migrations

None. The new values come from existing columns: `episodes.link`, `episodes.mimetype`, `episode_urls."order"` and `episode_actions.episode_ref_url`.

## Privacy [B11, R1, F3]

Own provider feeds:
- Their tokens never reach an episode-page link.
- History canonicalises both URLs (`canonical_link_own`).
- The rest of the web app receives own URLs canonical (`X-Rpodder-Canonical-Feeds: 1`).

Third-party paid feeds, whose URLs carry a token rpodder did not issue (a Patreon-style `?token=`, a long random path segment):
- History builds no episode link for them (`history_item` step 2), so their token stays out of *episode page* links only. The row keeps today's podcast link, `/discover/podcast?url=<feed URL>`, and that link still carries the token, as it always has: the rule changes which page opens, not whether the feed URL shows [ponytail round 1; the owner's rule stands].
- On the podcast row, Continue listening, Up next and the player, `episodeLink` builds no link when the episode URL has a token-like query parameter [round-1 review]; the title stays text.
- Otherwise the episode link carries the same feed URL that each surface's podcast link already carries today (`ContinueListening.svelte`, `MiniPlayer.svelte`, `EpisodeDetails.svelte`, `history/+page.svelte`), so the feed URL adds no new exposure. A token hidden in a media URL's path is not detected, as for the podcast links.
- Both URLs stay on the user's own instance: the browser history, and the server's access log, which the SPA fallback (`web_ui.rs:38`) does not add to.
- Detecting tokens in podcast links across the web app stays a follow-up.

Notes links:
- Show-notes links open with `rel="noopener noreferrer nofollow"`, so a publisher's site does not receive the rpodder page URL as a Referer.
- A link with credentials in it (`user:pass@host`) stays text.

## Build variants & footprint

- Rust: three fields, two helpers, and a primary-URL subquery in the existing `episode.json` query (indexed); `--no-default-features` is unaffected.
- Web: no new dependency. The parser walks one description per page view: a few KB, capped at 100 000 characters and 400 blocks. The positions read is bounded by the episodes the user played in that podcast.

## Failure modes

- `episode.json` answers 404 → the missing state. A 401 with a session → login. Any other failure → the error state with Try again.
- `podcast.json` fails → the title comes from `episode.json`, with the monogram cover and no author.
- Holdings fail → the button shows disabled with the follow reason.
- Adding to Up next fails → today's toasts. Removing fails → the store's "Couldn't update Up next" toast and a reload of the list.
- Junk markup with no text → "This episode has no description."
- A podcast URL that matches only in its normalised form → `episode.json` falls back as today.

## Verification criteria [B9, B16, C20, R5]

Automated:
- Rust: `episode_data_reports_media_and_link`, `history_returns_the_primary_episode_url`, `history_hides_the_episode_url_of_tokened_feeds`, `history_keeps_own_urls_with_long_ids`, `history_checks_only_the_query_of_third_party_episode_urls` and `history_canonicalises_own_urls_and_the_episode_page_finds_them`, plus the whole suite.
- Web unit tests: `web/src/lib/showNotes.test.ts`, appended to the explicit file list in the `"test"` script of `web/package.json:10`. It covers:
  - `looksLikeHtml`: `"a < b"`, `"x<y"` and `"<3"` false; `"<p>a</p>"`, `"a<br/>b"` and `"</p>"` true;
  - `decodeEntities` (the subset without `DOMParser`): the named set, `&#233;` and `&#xE9;` decoded; `&#0;`, `&#xD800;`, `&#x110000;` and an unknown `&foo;` left as written;
  - the `MAX_INPUT` cut: a cut inside `<a href=…` backs off to before the `<`, and a cut inside `&amp` backs off to before the `&`;
  - `blocksFromText`: several blank-line paragraphs in one text, single newlines, entities (`&amp;` keeps paragraphs), a bare URL with a trailing `.` or `)`, a Wikipedia `(…)` URL, and `javascript:` text that stays text;
  - `safeHref`: http, https, and an upper-case host normalised; `javascript:`, `data:`, `mailto:`, relative and `//host` give null;
  - `linkify`: two URLs in one text, and a text with none;
  - `blocksFromTree`:
    - `p`, a lone `br`, and `br br`;
    - `br br` inside a `li` and inside an `h3`;
    - a heading holding a link;
    - a `li` holding a `p`, and a nested `li`;
    - an anchor without text, and an anchor with a bad href walked as text;
    - two links separated by one space keep `T(" ")` between them;
    - `<p>&nbsp;</p>` gives no block, and NBSP inside text collapses to a space;
    - `script`, `style`, `button` and `select` skipped, including inside an `a`;
    - `br`, whitespace, `br`, whitespace, then text: one paragraph break, and the text keeps no leading space;
    - a two-cell table row gives two blocks;
    - text directly under `body` around a `p`;
    - one text node with three blank-line-separated pieces and an empty piece, giving three blocks;
    - 401 `<p>` children giving exactly 400 blocks, the last one being the 400th paragraph;
  - `darknet` and `invisible` from `showNotes.fixtures.ts`, as hand-built trees;
  - the `episodeHref` round-trip.
- `grep -rn '{@html' web/src` stays empty; the gate runs it.
- `cargo fmt --all -- --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace` and `cargo build --no-default-features`:
  - they run in Docker with `-e CARGO_INCREMENTAL=0`;
  - they use a target volume of this worktree's own, `rpodder-episode-details-target`.
- `bun run build`, `bunx svelte-check` and `bun run test` (the `node --test` list) run in `oven/bun:1` with `web/` mounted.
- The Docker E2E `22_episode_page.sh` runs on sqlite and postgres, started by the manager.

Browser walk [R5]. The implementer runs it on the throwaway instance for this branch. The implementer may rebuild that instance's own image and container, and never touches another session's.

Setup:
- `docker build -t rpodder:episode-details .`, then recreate the container `rpodder-episode-details` on `127.0.0.1:3013`. It keeps the volume `rpodder-episode-details-data` and sets `RPODDER_BASE_URL=http://localhost:3013`.
- The volume holds an admin account that follows Darknet Diaries, 99% Invisible and The Changelog.
- A media-free episode for check 8 [F6]:
  - Start the mock feed server as `rpodder-episode-details-mock` (`python:3-slim`, running `tests/docker/mock-rss.py` mounted read-only, with `MOCK_PUBLIC_URL=http://rpodder-episode-details-mock:8888`).
  - Put it on a user-defined network `rpodder-episode-details-net` with the instance, and set `RPODDER_ALLOW_PRIVATE_FEEDS=true` on the instance only, so it may read a feed on a private address.
  - Follow `http://rpodder-episode-details-mock:8888/feed/player`; its "Player ep3" has no enclosure.
  - The mock container and the network are removed after the walk. They are named for this branch and touch nothing else.
- The Vite dev server, pointed at that instance, is used for the fixture check.
- Browser audio is muted before any playback.
- rpodder has no UI base-path setting: the SPA is served at `/` (`web_ui.rs`, no `paths.base` in `web/vite.config.ts`). Episode links are root-absolute, like the existing `/discover/podcast?url=` links [F6].

| # | Check | Passes when |
|---|---|---|
| 1 | Open "183: S1REN" from each entry point: podcast row title, History row (after a play action), Continue listening, Up next list, desktop bar title, phone sheet title, Now playing title | Each lands on `/discover/episode?podcast=…&url=…` with the title "183: S1REN" in the `h1`. The player state does not change: nothing starts, and an episode already playing keeps playing. |
| 2 | Reload `/discover/episode?…` on the embedded build (`:3013`) | The same page renders after the reload, with no 404 from the server. |
| 3 | Fixture check in the dev server console: `const m = await import('/src/lib/showNotes.ts'); const f = await import('/src/lib/showNotes.fixtures.ts');` | `JSON.stringify(m.showNotes(f.darknet.raw)) === JSON.stringify(f.darknet.expected)`, and the same for `invisible`; both print `true`. Also, `m.showNotes('Caf&eacute; &amp; more\n\nx<y')` gives two `p` blocks, "Café & more" and "x<y" (the browser `decodeEntities`). |
| 4 | Notes links on the S1REN page: `[...document.querySelectorAll('section[aria-labelledby=notes-h] a')]` | There are 10 links, one per link part of `darknet.expected`, and `.every(a => a.target === '_blank' && a.rel === 'noopener noreferrer nofollow')` returns `true`. |
| 5 | Up next toggle on the episode page and on the podcast row of a followed podcast | Add: the toast "Added to Up next", `aria-pressed="true"`, the check icon, and the episode at the end of the Up next list. Click again: the toast "Removed from Up next", `aria-pressed="false"`, and the episode gone from the list. The accessible name is the same in both states. |
| 6 | Unfollow 99% Invisible, then open one of its episodes and its podcast row | The button shows `aria-disabled="true"`. A click shows the toast "Follow the podcast to queue its episodes", and no request goes to the Up next API (Network panel). The episode page shows the reason line. Follow it again afterwards. |
| 7 | Play an episode, then look at its row and its page | The Up next button stays in place with `aria-disabled="true"` and the title "Playing now". The layout does not shift between before and after playback (same `getBoundingClientRect` of the ⋯ button). |
| 8 | Non-media episode: "Player ep3" of the mock feed, opened from its podcast row | The page shows "Open episode page", linking to the mock's `/page/ep3`, and no Play or Up next button. Its row shows no Up next button. |
| 8b | History alias: post a `play` action for "Player ep1" with its URL plus `/` (API call from the console), then open its History row | The row opens `/discover/episode?…&url=<the primary URL without the slash>`, and the page loads. |
| 9 | Missing state: `/discover/episode?podcast=<a followed feed>&url=https://example.com/nope.mp3`, and `/discover/episode` with no params | "Episode not found" in the `h1`. The first also has an "Open the podcast" link to that feed. The second makes no request to `episode.json`. |
| 10 | Error state: stop the container with the page open on S1REN, press Try again, start the container, press Try again | With the container stopped: "Couldn't load the episode." in an `alert`. After the restart, the page loads. |
| 11 | Param change: from S1REN, open another episode through a link | The skeleton shows, and the old title never appears under the new URL. |
| 12 | Desktop 1280 and phone 390, light and dark | Each of the four renders matches the approved boards' layout: card, actions row, and notes panel. Phone targets are 44 px tall, and nothing overflows horizontally (`document.documentElement.scrollWidth === innerWidth`). |
| 13 | Keyboard only on S1REN | The Tab order is back link, podcast link, Play, Up next, ⋯, Download, then the notes' links. Every stop shows a focus ring, and Space or Enter acts on each button. |
| 14 | impeccable polish on the rendered episode page, the podcast row and the Now playing notes, at both widths and in both themes | The polish findings are fixed, or listed in the report with a reason. |
| 15 | Cleanup | `rpodder-episode-details-mock` and `rpodder-episode-details-net` are removed, `RPODDER_ALLOW_PRIVATE_FEEDS` is off again on the instance, and the instance's volume is kept. |

`docs/src/user-guide/web-ui.md` changes in two places [C19, E15]:
- A new section before "#### Up next":

  > #### Episode page
  >
  > Click an episode's title to open its page without playing it. You can do this on its podcast page, in History, in Continue listening, in the Up next list, in the player bar, in the phone player or in the Now playing panel. The page shows the cover, the podcast, the date, the length, where you stopped, and the episode's full notes, with their paragraphs and links; the links open in a new tab. From there you can play or resume the episode, add it to Up next, download it (or open its web page when it has no audio file), or go back to the podcast.

- The second and third sentences of the Up next paragraph (`:112`), replaced:

  > Add an episode with the list button next to its **⋯**, on its podcast page or on its own page: it goes at the end of the list, and pressing the button again takes it out. **Play next**, in the **⋯** menu, puts it first, or moves it to the front if it is already listed. The button is greyed out for the episode in the player, and for podcasts you don't follow, since only their episodes can be queued.

## Out-of-scope follow-ups

- Cut map and analysis actions on the episode page.
- Per-episode artwork (Feature B).
- A direct queue button in History, Continue listening and Up next.
- Detecting tokened third-party feed URLs in the web app's podcast links (see Privacy).
- A hint on History rows that fall back to the podcast page.
- The `total` of `episodes.json` reads 0 for the three feeds on the test instance. It was seen while preparing the mocks and is not investigated here.
