# Directory & Search API

These endpoints are public (no authentication required) unless the server sets
[`RPODDER_PUBLIC_DIRECTORY=false`](../getting-started/configuration.md#registration): then they need a
session cookie or Basic Auth, and answer `401` without one.

## Search (local)

```
GET /search.json?q={query}
```

Searches the local podcast database. Uses PostgreSQL `tsvector` or SQLite FTS5 with fuzzy prefix matching.

**Response**: array of podcast objects

```json
[
  {
    "url": "https://example.com/feed.xml",
    "title": "My Podcast",
    "description": "A great podcast",
    "website": "https://example.com",
    "subscribers": 5,
    "logo_url": "https://example.com/logo.jpg",
    "author": "John Doe",
    "language": "en"
  }
]
```

## Combined search (local + Podcast Index)

```
GET /api/2/search/all?q={query}
```

Searches both the local database and Podcast Index in parallel. Deduplicates results (external podcasts that already exist locally are filtered out).

`providers` lists the [provider](../admin-guide/providers.md) podcasts that the caller can read and whose title or author contains the query (case-insensitive), grouped by provider, at most 20 per provider in title order. It is filled only for a request with a session cookie (the web UI), or for any authenticated request when the directory is private (`RPODDER_PUBLIC_DIRECTORY=false`); otherwise it is `[]`. Each `url` is the podcast's canonical feed URL, without a token: the web UI subscribes and opens the podcast page with it. Provider podcasts never appear in `local`. Every response carries `Cache-Control: private, no-store`.

**Response**:

```json
{
  "local": [
    {"url": "...", "title": "...", "subscribers": 5, ...}
  ],
  "external": [
    {"url": "...", "title": "...", "source": "podcastindex", ...}
  ],
  "providers": [
    {"id": "ilpost", "name": "Il Post", "podcasts": [
      {"url": "https://rpodder.example/feeds/ilpost/123.xml", "title": "...", "description": "...", "author": null, "logo_url": "...", "subscribed": false}
    ]}
  ]
}
```

## External search only

```
GET /api/2/search/external?q={query}
```

Searches [Podcast Index](https://podcastindex.org/) only. Requires `RPODDER_PODCASTINDEX_KEY` and `RPODDER_PODCASTINDEX_SECRET` to be configured. Returns an empty array if not configured.

**Response**: array of external podcast objects

```json
[
  {
    "title": "My Podcast",
    "url": "https://example.com/feed.xml",
    "description": "A great show",
    "author": "Jane Doe",
    "logo_url": "https://example.com/cover.jpg",
    "language": "en",
    "source": "podcastindex"
  }
]
```

## Trending

```
GET /api/2/trending?lang={lang}&max={max}
```

Returns trending podcasts from [Podcast Index](https://podcastindex.org/). Requires Podcast Index API keys to be configured.

| Parameter | Default | Description |
|-----------|---------|-------------|
| `lang` | (all) | Language filter: `en`, `it`, `de`, `es`, `fr`, etc. |
| `max` | `20` | Maximum results (1-50) |

**Response**: array of external podcast objects (same format as external search).

## Toplist

```
GET /toplist/{count}.json
```

Top podcasts by subscriber count on this instance.

## Podcast data

```
GET /api/2/data/podcast.json?url={feed_url}
```

Get metadata for a specific podcast. If the podcast has no metadata yet, rpodder fetches the feed on-demand.

For a provider podcast you can read, the answer, like the `podcast` of `episodes.json`, also names its plugin (rpodder extension):

```json
"provider": { "id": "ilpost", "name": "Il Post", "icon_url": "/api/2/me/providers/ilpost/icon?v=1f2e3d4c5b6a7980" }
```

`icon_url` is `null` when the plugin declares no icon. Other podcasts have no `provider` key. A provider podcast asked without credentials answers `404`, even with a tokened link.

## Episode data

```
GET /api/2/data/episode.json?podcast={feed_url}&url={episode_url}
```

Get metadata for a specific episode. The `podcast` and `url` values are tried as given first; when nothing matches, rpodder tries their normalised form (for example without a trailing slash), so a client that kept a slightly different URL still finds the episode.

## Podcast episodes

```
GET /api/2/data/podcast/episodes.json?url={feed_url}&page=0&per_page=30
```

Paginated episode list for a podcast.

Each episode carries, besides `title`, `description`, `released`, `duration` and `mimetype`:

| Field | Description |
|-------|-------------|
| `url` | The episode's primary URL: its enclosure (media file), or its `<link>` page when the feed item has no enclosure. This is the URL clients use as `episode` in episode actions. |
| `media` | `true` when `url` is a media file, `false` when it is a web page. |
| `has_segments` | `true` when audio analysis found recurring segments (intro, outro, ad, other) in the episode. Always `false` when analysis is turned off, and for feeds whose URL looks private unless the caller is logged in and subscribed. Details in [Episodes](episodes.md). |
| `analysis` | The episode's analysis state (`state`, `analysable`, `segments`, `reason`, `resumes_at`). Present only for a caller subscribed to the podcast: known by its session cookie, or by any login when the directory is behind login. Left out otherwise. Details in [Episodes](episodes.md#analysis-state-in-the-episode-list). |
| `cut_map` | The episode's stored segments, for drawing them on its row: `duration_ms` (the analysed file's length, or `null`) and `cuts`, each with `start_ms`, `end_ms`, `kind`, `reported_by_me` and `suppressed`. Same condition as `analysis`; absent when the episode has no segments. |

For a caller subscribed with a session (or any authenticated caller when the directory is private), when analysis is on, the response also carries `cut_summary`, on every page: the podcast's `podcast_id`; `episodes`, its episodes from feed reads; `analysed`, how many of them are analysed; `analysed_ms`, their analysed length; and `ad_ms`, `intros` and `outros`, the ad time and the intros and outros found in them, leaving out segments you reported and suppressed ones.

Requesting the first page (`page=0`) of a podcast whose feed hasn't been checked for an hour re-reads the feed first, waiting up to 4 seconds. If the feed takes longer, the response carries `"refreshing": true` and the update finishes in the background: ask again a few seconds later for the new episodes. The same podcast is re-read this way at most once every 10 minutes.

## Tags

```
GET /api/2/tags/{count}.json
```

Top tags by usage count.

```
GET /api/2/tag/{tag}/{count}.json
```

Podcasts for a specific tag.

## Suggestions

```
GET /suggestions/{count}.json
```

Personalized podcast suggestions based on the authenticated user's subscriptions. Finds podcasts with similar tags that the user hasn't subscribed to yet. Requires authentication.
