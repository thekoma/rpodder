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
    "scaled_logo_url": "https://rpodder.example/api/2/images/3f9c…?u=https%3A%2F%2Fexample.com%2Flogo.jpg&w=160",
    "cover_url": "/api/2/images/3f9c…?u=https%3A%2F%2Fexample.com%2Flogo.jpg",
    "author": "John Doe",
    "language": "en"
  }
]
```

`logo_url` is the publisher's image, as the feed gives it. `scaled_logo_url` and `cover_url` point at rpodder's own copy (see [Covers](#covers)); every podcast object of the directory, the toplist, the tags, `podcast.json`, `episodes.json` and the subscription updates carries them.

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

Searches [Podcast Index](https://podcastindex.org/) only. In these results (and in `external` of the combined search and in trending), `logo_url` is rpodder's copy of the image, a relative `/api/2/images/…` URL, when the image cache runs. Requires `RPODDER_PODCASTINDEX_KEY` and `RPODDER_PODCASTINDEX_SECRET` to be configured. Returns an empty array if not configured.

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
| `cover_url` | The episode's own image (the item's `<itunes:image>`, `<media:thumbnail>` or image `<media:content>`), as a relative URL of rpodder's copy. Absent when the item has none: show the podcast's `cover_url` instead. `episode.json` carries it too. |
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

## Covers

```
GET /api/2/images/{mac}?u={source}&w={width}
```

rpodder serves podcast logos and episode covers itself (rpodder extension). It fetches each source image once, stores it at 600 and 160 px (JPEG, or PNG when the image has transparency; never enlarged) and answers from its copy. Take these URLs from the `cover_url`, `scaled_logo_url` and Podcast Index `logo_url` fields; don't build them: `mac` is a signature of `u` made with a key only the server knows.

| Parameter | Description |
|-----------|-------------|
| `u` | The source image URL |
| `w` | `600` (the default) or `160` |

The route is public, also when the directory is private, so `<img>` tags and podcast clients can load it. `HEAD` works too.

| Status | Meaning |
|--------|---------|
| `200` | The image, with `Cache-Control: public, max-age=604800, stale-while-revalidate=86400` |
| `302` | rpodder could not fetch or decode the source (an error from the publisher, an HTML page, a format it can't read such as SVG or AVIF): a browser loading an image (`Sec-Fetch-Dest: image`, or no `Sec-Fetch-Dest` and an `Accept` with `image/` but without `text/html`) is sent to the original |
| `404` | A wrong signature, or the same failure as `302` for any other request (with `max-age=300`), or the image cache is off |
| `400` | A correct signature with a `w` other than `160` or `600` |
| `503` | Too many requests at once, or the image is still being prepared after 3 seconds (both with `Retry-After: 2`), or a database or storage error |

A failed source is tried again later: after 5, 15, 60 and then 360 minutes for errors that may pass (a timeout, a `429`), and after 6 hours, 1 day and then 3 days for lasting ones (a `404`, an image that can't be decoded).

`scaled_logo_url` is absolute and present only when the server knows its address (`RPODDER_BASE_URL`); `cover_url` is relative and meant for the web interface. When the image cache is off (see the [admin guide](../admin-guide/images.md)), `cover_url` is the original image URL and `scaled_logo_url` is left out.
