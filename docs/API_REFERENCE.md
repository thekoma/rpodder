# gpodder API Reference

Complete list of API endpoints that rpodder must implement for full compatibility with gpodder clients (AntennaPod, gPodder, KDE Kasts, etc.).

API specification: https://gpoddernet.readthedocs.io/en/latest/api/

## Phase 1 — Core Sync (MVP)

### Authentication
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| POST | `/api/2/auth/{username}/login.json` | Login with HTTP Basic Auth, returns session | TODO |
| POST | `/api/2/auth/{username}/logout.json` | Destroy session | TODO |

### Subscriptions — Simple API
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/subscriptions/{username}/{deviceid}.{format}` | Get subscriptions for device (txt/opml/json) | TODO |
| PUT | `/subscriptions/{username}/{deviceid}.{format}` | Upload full subscription list for device | TODO |
| GET | `/subscriptions/{username}.{format}` | Get all subscriptions for user | TODO |

### Subscriptions — Advanced API
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/subscriptions/{username}/{deviceid}.json?since=T` | Get subscription changes since T | TODO |
| POST | `/api/2/subscriptions/{username}/{deviceid}.json` | Upload subscription changes (add/remove) | TODO |

### Episode Actions
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/episodes/{username}.json` | Get episode actions (optional: since, podcast, device, aggregated) | TODO |
| POST | `/api/2/episodes/{username}.json` | Upload episode actions | TODO |

### Devices
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| POST | `/api/2/devices/{username}/{deviceid}.json` | Update device data (caption, type) | TODO |
| GET | `/api/2/devices/{username}.json` | Get list of devices | TODO |

## Phase 2 — Directory

### Search & Discovery
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/search.{format}` | Search podcasts | TODO |
| GET | `/toplist/{count}.{format}` | Top podcasts | TODO |
| GET | `/api/2/tags/{count}.json` | Top tags | TODO |
| GET | `/api/2/tag/{tag}/{count}.json` | Podcasts for a tag | TODO |
| GET | `/api/2/data/podcast.json` | Podcast metadata; a provider podcast you can read also carries `provider` (`{"id", "name", "icon_url"}`), as does the `podcast` of `episodes.json` | TODO |
| GET | `/api/2/data/episode.json` | Episode metadata. Tries the URLs as given, then their normalised form. `url` is the episode's primary URL, whichever spelling matched; `link` is its web page (left out when the feed has none); `media` is true when `url` is an audio or video file | Done |
| GET | `/api/2/data/podcast/episodes.json` | Episodes of a podcast; each has a `has_segments` boolean and, for subscribed callers with a session, an `analysis` object and a `cut_map`, with the podcast's `cut_summary` (see Recurring segments) | Done |
| GET | `/suggestions/{count}.{format}` | Podcast suggestions for user | TODO |

## Phase 3 — Advanced Features

### Device Synchronization
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/sync-devices/{username}.json` | Get sync status | TODO |
| POST | `/api/2/sync-devices/{username}.json` | Update sync status | TODO |

### Device Updates (combined endpoint)
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/updates/{username}/{deviceid}.json` | Get combined subscription + episode updates | TODO |

### Settings
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/settings/{username}/{scope}.json` | Get settings (scope: account/device/podcast/episode) | TODO |
| POST | `/api/2/settings/{username}/{scope}.json` | Update settings (set/remove keys) | TODO |

### Podcast Lists
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| POST | `/api/2/lists/{username}/create.{format}` | Create podcast list | TODO |
| GET | `/api/2/lists/{username}.json` | Get all lists for user | TODO |
| GET | `/api/2/lists/{username}/list/{slug}.{format}` | Get podcast list | TODO |
| PUT | `/api/2/lists/{username}/list/{slug}.{format}` | Update podcast list | TODO |
| DELETE | `/api/2/lists/{username}/list/{slug}.{format}` | Delete podcast list | TODO |

### Chapters
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/chapters/{username}.json` | Get chapters for episode | TODO |
| POST | `/api/2/chapters/{username}.json` | Add/remove chapters | TODO |

### Favorites
| Method | Endpoint | Description | Status |
|--------|----------|-------------|--------|
| GET | `/api/2/favorites/{username}.json` | Get favorite episodes | TODO |

## Recurring segments (rpodder extension)

Not part of the gpodder API. Intro and outro jingles and repeated sponsor reads found by audio analysis. Details: [Episodes API](src/api/episodes.md#segments-and-chapters).

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/2/me/segments?podcast={url}&episode={url}` | Segments and analysis status for one episode (authenticated). Optional `duration_ms`, `copy_url` and `copy_bytes` ask for the segments moved onto the client's own copy of the file; the response names the `podcast_id` |
| POST | `/api/2/me/cache` | Prepare the shared cache entry of an episode: `{"podcast": "…", "episode": "…"}` → `200` ready/off/failed view, `202` preparing; `400`, `404`, `429`, `503` (authenticated) |
| GET | `/api/2/me/cache?podcast={url}&episode={url}` | Look up the entry without starting a download (`ready`, `preparing`, `failed`, `off`, `none`) |
| GET | `/api/2/me/cache/{id}` | The entry's view; ready entries return a playable `url` (a presigned S3 link carries `expires_at`); `{"state":"off"}` when the cache is off |
| GET | `/api/2/me/cache/{id}/audio` | Disk backend: the cached file, with Range |
| GET | `/api/2/me/segments?…&cache={id}` | Segments for the cached file; the response has `cache_entry: true` when the id was used |
| GET | `/api/admin/settings` | Admin: analysis, cache and image limits with their source, range and default |
| PUT | `/api/admin/settings` | Admin: change limits, `{"analysis": {"daily_mb": 4096}, "cache": {"max_gb": 40}}`, or switch the cache off with `{"cache": {"enabled": 0}}`; `null` resets one to the configuration value |
| GET | `/api/admin/cache` | Admin: cache backend, usage, limits and the last cleanup warning |
| GET | `/api/admin/images` | Admin: image cache state (`on`, `problem`, `backend`, `where`) and usage (`images`, `bytes`) |
| POST | `/api/2/me/skips` | Count segments the player skipped: `{"podcast": "…", "episode": "…", "skipped": [{"kind": "ad\|intro\|outro", "seconds": n}]}` (1 to 3 kinds) → `204` (authenticated; `400`, `404`). Counters per user, podcast, UTC day and kind |
| GET | `/api/2/me/listening?period=30d\|year\|all` | Your listening stats: audio hours from your synced play actions, ad and intro/outro time skipped in the browser, buckets by day, month or year, and one row per podcast (authenticated; `period` defaults to `year`, others → `400`) |
| POST | `/api/2/me/segments/report` | Report a segment as wrongly marked: `{"segment_id": "…"}` → `{"reported": true}` (authenticated, idempotent) |
| DELETE | `/api/2/me/segments/report` | Withdraw your report, same body → `{"reported": false}` |
| POST | `/api/2/me/analysis/requests` | Queue an episode (and up to 5 following ones) for analysis: `{"podcast": "…", "episode": "…", "following": 0..5}` → `{"result": "queued\|already\|unsupported", "queued": n, "deferred": null\|{"reason", "resumes_at"}}` (authenticated, subscribed; `400`, `403`, `404`, `429` when 20 requested jobs already wait) |
| GET | `/api/2/me/up-next` | Your Up next list in order: `{"items": [{"episode_id", "podcast_id", "podcast_url", "podcast_title", "podcast_logo_url", "episode_url", "title", "duration", "released", "analysis"?}], "max": 500}`. Items of podcasts you no longer follow are left out (authenticated) |
| POST | `/api/2/me/up-next` | Add an episode: `{"podcast": "…", "episode": "…", "at": "next\|end"}` → the list with `"result": "added\|moved\|unchanged"` (`next` moves a listed episode to the front, `end` leaves it). `400` bad body, `403` not subscribed, `404` unknown episode, `409` the list holds 500, `422` the episode has no media file |
| PUT | `/api/2/me/up-next` | Reorder: `{"episode_ids": ["…"]}` → the list. Listed ids take the order given, unknown ids are ignored, stored ids left out keep their order after them; the last write wins (`400` above 1000 ids) |
| DELETE | `/api/2/me/up-next/{episode_id}` | Remove one episode → the list (idempotent; `400` bad id) |
| DELETE | `/api/2/me/up-next` | Clear the list → the empty list |
| GET | `/api/2/history/{username}.json` | Your episode actions, newest first, 50 per page (`?page=`), with podcast and episode titles and the episode's primary URL (`episode_url`, empty for tokened feeds) (authenticated) |
| GET | `/api/2/chapters/{username}.json` | Also returns segments as chapters (`Intro`, `Outro`, `Ad`), except ones you reported and suppressed ones; a `POST` that writes them back is ignored |
| GET | `/api/admin/analysis` | Admin: queue, segment and download statistics, and the 10 most recently reported segments |
| POST | `/api/admin/analysis/reanalyse?podcast={url}` | Admin: queue episodes again (all podcasts without `podcast`) |
| POST | `/api/admin/analysis/purge?podcast={url}` | Admin: delete segments, fingerprints and jobs (all podcasts without `podcast`) |

`GET /api/2/me/segments` response:

```json
{
  "status": "done",
  "reason": null,
  "analysed_duration_ms": 150000,
  "algo_version": 1,
  "segments": [
    {"id": "0193a5c2-7e4f-7a31-9c1d-2b5e8f0a1c44", "start_ms": 800, "end_ms": 12000, "kind": "intro", "confidence": 0.88,
     "reported_by_me": false, "suppressed": false, "reportable": true}
  ],
  "copy": null
}
```

`status` is one of `disabled`, `queued`, `running`, `learning`, `done`, `failed`, `unsupported`. `reason` explains `failed` and `unsupported` (for example `not_subscribed`, `not_in_feed`, `not_audio`, `unsupported_format`, `http_403`). `kind` is `intro`, `outro`, `ad` or `unknown`. `reported_by_me` says you reported the segment; `suppressed` says 2 users or an admin did, and then no client should skip it. `reportable` is `false` for an ad found only in the client's own copy; reporting it answers `404`.

`copy` is `null` unless the request carried a valid `duration_ms` that differs from `analysed_duration_ms` by more than 2 seconds on a finished analysis. Then it is `{"status": …, "reason": …}`: `pending` (queued or being fetched, ask again), `matched` (`analysed_duration_ms` is the copy's duration and the segments are moved onto it, plus copy-only ads) or `unavailable` with a `reason` of `same_copy`, `different_copy`, `rejected_url`, `not_aligned`, `daily_cap`, `failed` or `busy`. `duration_ms` is 1 to 21 600 000 ms, `copy_url` is the final URL of the client's file (at most 2 048 characters), `copy_bytes` its `Content-Length`; invalid values are ignored. See [Episodes API](src/api/episodes.md#copies-with-different-ads).

The report endpoints answer `400` for a body that is not JSON or a malformed `segment_id`, and `404` when analysis is disabled, for an unknown segment, or for a segment of a private-looking feed you don't subscribe to.

## Covers (rpodder extension)

rpodder serves podcast logos and episode covers from its own copy, resized to 600 and 160 px. Details: [Directory API](src/api/directory.md#covers).

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET, HEAD | `/api/2/images/{mac}?u={source}&w=160\|600` | A cover from the image cache (public). `200` image, `302` to the original for a browser image load when the source can't be fetched, `404` otherwise or for a wrong signature, `400` bad `w`, `503` busy |

Fields that point at it: `cover_url` (relative) and `scaled_logo_url` (absolute, 160 px, with `RPODDER_BASE_URL`) on podcast objects, including the `add` of subscription updates, where `logo_url` stays the publisher's URL; `cover_url` on the episodes of `episodes.json`, `episode.json`, `/api/2/me/in-progress` and `/api/2/me/up-next` when the feed item has its own image; `logo_url` of Podcast Index results (external search, combined search, trending).

## Provider plugins (rpodder extension)

Not part of the gpodder API. Feeds of podcasts that a provider plugin reads from a service behind a login, and the admin endpoints that configure the plugins. Details: [Authentication API](src/api/auth.md#provider-feeds-and-feed-tokens-rpodder-extension), [Admin API](src/api/admin.md#provider-plugins), [admin guide](src/admin-guide/providers.md).

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET, HEAD | `/feeds/{provider}/{feed}` | RSS 2.0 feed of one provider podcast; `{feed}` is `<external id>.xml`. Caller from `?token=<feed token>` alone when present (an unknown token is `401`), else session cookie, else Basic. `200` with `ETag` and `Cache-Control: private, max-age=300`; `304` on a matching `If-None-Match`; `401` with `WWW-Authenticate: Basic realm="rpodder"` (no credentials, unknown token, inactive user); `403` (no access, unknown or disabled provider); `404` (unknown podcast, no `.xml`, or `RPODDER_BASE_URL` not set). Public route |
| GET, HEAD | `/feeds/{provider}/{podcast}/media/{episode}` | Audio of an episode whose plugin downloads it itself (no public audio link); these links appear in the plugin's feeds with the caller's token. Same caller rules as the feed. A file in the episode cache: `200` (`Range` → `206`, `Content-Disposition: inline`) from disk, or `302` to a presigned URL with S3; every reader with access gets it. Not in the cache: a follower's `GET` starts the download → `503` with `Retry-After: 30` (also while it is downloading), `120` at the daily cap or a full queue; `HEAD` never starts one (`503`, `Retry-After: 30`); a non-follower gets `404`; a download that failed less than an hour ago → `503` with `Retry-After: 3600`. `401`, `403` as the feed; `404` unknown podcast or episode; `503` with the episode cache off. `Cache-Control: private` (`private, no-store` on `503`). Public route |
| POST | `/api/2/me/providers/resolve` | `{"url": "<page address>"}` → `200` `{"feed_url", "title", "provider", "episodes_ready"}`: the plugin that declares the page's site turns it into a shared provider podcast; `feed_url` is canonical (subscribe to it); `episodes_ready` is false while another sync holds the plugin (the episodes follow). `404` `no_provider` (no plugin you can access handles the host, or not an http(s) URL; Add feed then tries it as RSS); `422` `not_resolvable`; `409` `provider_full` (2000 podcasts); `429` `rate_limited` (20 an hour per user); `502` `provider_unavailable` (the plugin is not running, or refused its credentials, which stops it); `503` `cache_off` (a plugin that downloads the audio, with the episode cache off) (authenticated) |
| GET | `/api/2/me/providers` | One entry per provider you can access that has podcasts, in id order: `[{"id", "name", "icon_url", "adds_pages", "total", "followed": [{"url", "feed_url", "title", "description", "author", "logo_url", "subscribed"}], "strip": ["<cover url>"]}]`. `followed` holds the podcasts you subscribe to; `url` is the canonical feed URL, `feed_url` the same with your token; `strip` up to 7 covers (authenticated) |
| GET | `/api/2/me/providers/{id}/podcasts` | A page of one provider's catalogue in catalogue order ("#", then A-Z, ignoring a leading article, case and accents): `?offset=` (0), `?limit=` (20, at most 100), `?q=` (title or author, at most 200 characters) → `{"total", "matched", "offset", "limit", "podcasts": [{"url", "feed_url", "title", "author", "logo_url", "subscribed", "letter"}], "letters": [{"letter", "offset"}]}`. `404` for a provider you can't access, or with provider feeds off (authenticated) |
| GET | `/api/2/me/providers/{id}/icon` | The plugin's PNG or WebP icon, `Cache-Control: private, max-age=31536000, immutable`; `?v=` is ignored. `404` with an empty body when there is none or you can't access the provider (authenticated) |
| POST | `/api/2/me/feed-token` | Replace your feed token → `{"token": "…"}`; links with the old token answer `401` (authenticated) |
| GET | `/api/2/me` | Gains `"providers": true\|false`: you can access at least one provider that has podcasts |
| GET | `/api/admin/providers` | Admin: `{"feeds_enabled", "dir", "github_token_source": "saved"\|"environment"\|null, "github_token_env", "providers": [AdminProvider]}`, every plugin row sorted by id |
| PUT | `/api/admin/providers/{id}` | Admin: `{"enabled"?, "access"?: "all"\|"users", "users"?: [username], "config"?: {key: value\|null}}` → `200` AdminProvider; `404` `not_found`; `409` `not_loaded`; `422` `unknown_user`, `unknown_field`, `invalid_value`, `missing_config` |
| POST | `/api/admin/providers/{id}/sync` | Admin: sync now, reading every episode → `202` AdminProvider with `syncing: true`; `503` `no_base_url` (checked first); `404` `not_found`; `409` `not_loaded`, `disabled`, `busy` |
| POST | `/api/admin/providers/install` | Admin: `{"repo": "owner/name", "accept": true, "replace_builtin"?: bool}` → `200` AdminProvider; `400` `accept_required`, `invalid_repo`; `404` `release_not_found`; `409` `busy`, `replaces_builtin`; `422` `no_asset`, `no_digest`, `checksum_mismatch`, `incompatible`, `id_conflict`; `429` `github_rate_limited`; `502` `github_error`, `download_failed` |
| POST | `/api/admin/providers/{id}/update` | Admin: install the latest release of the stored repo, same id; answers as install, plus `404` `not_found`, `409` `not_installed` and `409` `busy` |
| DELETE | `/api/admin/providers/{id}` | Admin: stop the plugin, delete its file and state; keeps its settings, podcasts and feeds → `204`; `404` `not_found`; `409` `busy`, `builtin`, `not_loaded`; `422` `incompatible` (the built-in it uncovers can't be registered again); `502` `download_failed` (the file can't be deleted; the plugin keeps running) |
| PUT | `/api/admin/providers/github-token` | Admin: `{"token": string\|null}` → `204`; `null` or a blank string removes it (`RPODDER_GITHUB_TOKEN` applies again); `400` `invalid_token` (spaces or control characters); write-only |
| POST | `/api/admin/providers/check-updates` | Admin: read the latest release of every plugin installed from GitHub now → `200` `{"check": {"checked", "updates", "failed": [{"id", "code", "message"}], "error": {…}\|null}, "list": AdminProviders}`; `409` `busy` while another check runs |

Errors of these endpoints are `{"error": "<code>", "message": "<text>"}`; `invalid_value`, `missing_config` and `unknown_field` add `"fields": [key, …]`.

**Feed URLs in sync traffic.** Inputs strip the token from rpodder's own feed URLs, so the database holds one URL per provider podcast. The gpodder sync outputs (`/subscriptions/…`, `/api/2/subscriptions/…`, `/api/2/updates/…`, `/api/2/episodes/…`) add the caller's own token. The request header `X-Rpodder-Canonical-Feeds: 1`, which the web UI sends on every request, makes them return the canonical URL without a token. A `remove` of an own feed URL whose token is not the caller's current one is ignored.

## Response Format Notes

### Subscription changes response
```json
{"add": ["http://feed1.xml"], "remove": ["http://feed2.xml"], "timestamp": 1234567890}
```

### Episode actions response
```json
{
  "actions": [
    {
      "podcast": "http://example.com/feed.rss",
      "episode": "http://example.com/ep1.mp3",
      "guid": "ep1-guid",
      "action": "play",
      "device": "my-phone",
      "timestamp": "2024-01-01T12:00:00",
      "started": 0,
      "position": 120,
      "total": 3600
    }
  ],
  "timestamp": 1234567890
}
```

### Device list response
```json
[{"id": "my-phone", "caption": "My Phone", "type": "mobile", "subscriptions": 42}]
```

### Sync status response
```json
{"synchronized": [["dev1", "dev2"]], "not-synchronized": ["dev3"]}
```

### Settings response
```json
{"setting_key": "value", "another_key": "value"}
```

### Supported formats
- **json** — Primary format, always supported
- **opml** — For subscription import/export
- **txt** — Plain text, one URL per line (subscriptions only)
