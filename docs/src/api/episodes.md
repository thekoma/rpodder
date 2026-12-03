# Episodes API

## Upload episode actions

```
POST /api/2/episodes/{username}.json
```

Upload episode actions (play, download, delete, new).

**Body**:

```json
{
  "actions": [
    {
      "podcast": "https://example.com/feed.xml",
      "episode": "https://example.com/episode1.mp3",
      "action": "play",
      "timestamp": "2024-01-15T10:30:00",
      "started": 0,
      "position": 120,
      "total": 3600,
      "device": "phone"
    }
  ]
}
```

!!! note "Kasts compatibility"
    rpodder also accepts a bare array `[...]` without the `{"actions": ...}` wrapper, as Kasts sends actions in this format.

### Action types

| Action | Description |
|--------|-------------|
| `play` | Episode was played. Include `started`, `position`, `total` |
| `download` | Episode was downloaded |
| `delete` | Episode was deleted |
| `new` | Episode was marked as new |

### Fields

| Field | Required | Description |
|-------|:--------:|-------------|
| `podcast` | Yes | Feed URL |
| `episode` | Yes | Episode media URL |
| `action` | Yes | Action type |
| `timestamp` | No | When the action occurred (string or integer epoch) |
| `device` | No | Device ID |
| `started` | No | Play start position (seconds) |
| `position` | No | Current play position (seconds) |
| `total` | No | Total episode duration (seconds) |

**Response**:

```json
{
  "timestamp": 1679000000,
  "update_urls": []
}
```

## Download episode actions

```
GET /api/2/episodes/{username}.json?since={timestamp}
```

Download episode actions since the given timestamp.

**Query parameters**:

| Parameter | Description |
|-----------|-------------|
| `since` | Timestamp (epoch). Only return actions after this time |
| `podcast` | Filter by feed URL |
| `device` | Filter by device ID |
| `aggregated` | If true, only return the latest action per episode |

`since` refers to when rpodder **received** an action, not the action's own `timestamp`, so actions a device uploads late (after listening offline) still reach devices that synced in the meantime. The returned `timestamp` lags the server clock by a minute, so a client may receive a few recent actions twice; applying them again is harmless.

**Response**:

```json
{
  "actions": [
    {
      "podcast": "https://example.com/feed.xml",
      "episode": "https://example.com/episode1.mp3",
      "action": "play",
      "timestamp": "2024-01-15T10:30:00",
      "position": 120,
      "total": 3600,
      "device": "phone"
    }
  ],
  "timestamp": 1679001000
}
```

## Episode history (enriched)

```
GET /api/2/history/{username}.json?page=0
```

Returns episode actions with enriched podcast and episode metadata (titles instead of just URLs). Used by the web UI's History page.

**Response**:

```json
[
  {
    "podcast_title": "Pillole di Bit",
    "podcast_url": "https://www.pilloledib.it/feed/podcast",
    "episode_title": "Episode 350 - Example",
    "action": "play",
    "timestamp": "2024-01-15T10:30:00",
    "position": 120,
    "total": 3600
  }
]
```

## The web player device

The web UI's player reports listening positions as an ordinary device with id `rpodder-web` (caption "Web player", type `other`) when "Sync listening positions" is on in the web UI settings. It uploads standard `play` actions with `started`, `position`, `total` and a fresh timestamp: when you pause, seek, switch episodes, close the player or leave the page, and every 5 minutes while playing. Other clients see these actions with `"device": "rpodder-web"`.

## Segments and chapters

Recurring segments found by [audio analysis](../admin-guide/audio-analysis.md) (intro and outro jingles, repeated sponsor reads) are exposed in three places.

### Segments for one episode

```
GET /api/2/me/segments?podcast={feed_url}&episode={episode_url}
GET /api/2/me/segments?podcast={feed_url}&episode={episode_url}&duration_ms={ms}&copy_url={url}&copy_bytes={bytes}
```

Requires authentication (Basic auth, session cookie or SSO session). Both URLs are normalized as everywhere else. `episode` is any URL stored for the episode. Asking for an episode that has not been analysed queues it ahead of the background work (priority 1; limited to 10 such requests per user per hour, beyond that it is queued at priority 5, the lowest). Priorities: 1 playing, 2 requested episode, 3 new episode, 4 backfill and "the next 5" of a request, 5 low.

Returns `404` for an unknown podcast or episode, and for a private-looking feed URL the user is not subscribed to.

The last three parameters are optional and are for a client whose copy of the file is not the analysed one (see [Copies with different ads](#copies-with-different-ads)):

| Parameter | Description |
|-----------|-------------|
| `duration_ms` | Duration of the copy the client plays, 1 to 21 600 000 |
| `copy_url` | The final URL of that copy, after redirects, at most 2 048 characters |
| `copy_bytes` | The `Content-Length` of that URL, at least 1 |

A value that doesn't parse or is out of range is ignored; it never causes a `400`.

**Response**:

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

| Field | Description |
|-------|-------------|
| `status` | One of the values below |
| `reason` | A short code for `failed` and `unsupported`, otherwise `null` |
| `analysed_duration_ms` | Duration of the file that was analysed, or `null`. Compare it with the duration of the copy you play: if it differs by more than a couple of seconds, the positions don't apply |
| `algo_version` | Version of the analysis method that produced the segments, or `null` |
| `segments` | Always returned, whatever the status. `kind` is `intro`, `outro`, `ad` or `unknown`; `confidence` is between 0 and 1. `reported_by_me` is `true` when you reported the segment as wrong; `suppressed` is `true` when 2 users or an admin reported it, and then no client should skip it (see [Reporting a segment](#reporting-a-segment)). `reportable` is `false` for an ad found only in the copy the client plays: it can't be reported (the report endpoint answers `404` for its id) |
| `podcast_id` | The podcast's id; absent when analysis is off. Per-podcast skip preferences are stored under `rpodder_skip_ads:<podcast_id>` and `rpodder_skip_jingles:<podcast_id>` in the account settings; a missing key means the account setting applies |
| `copy` | `null`, or the state of the copy the client asked about: `{"status": "matched" \| "pending" \| "unavailable", "reason": …}` (see below). Always `null` when the request has no `duration_ms` |

**Statuses**:

| `status` | Meaning |
|----------|---------|
| `disabled` | Audio analysis is turned off on this server |
| `queued` | Waiting for a worker |
| `running` | Being analysed |
| `learning` | Analysed, but the podcast has fewer than 3 analysed episodes, so no segments are derived yet |
| `done` | Analysed. `segments` may still be empty |
| `failed` | Analysis failed, with a `reason` such as `network`, `timeout`, `http_403`, `too_large`, `too_long`, `decode_error` or `forbidden_address` |
| `unsupported` | Can't be analysed, with a `reason`: `not_audio`, `unsupported_format`, `unsupported_codec`, `empty_audio`, `not_subscribed` (nobody on this server subscribes to the podcast) or `not_in_feed` (the episode is known only from a client's episode action, not from the podcast's feed) |

### Counting skips

```
POST /api/2/me/skips
```

Records that the web player skipped segments for this user. The player sends one report when a skip toast closes without **Undo**; the counters feed listening statistics. Requires authentication; there is no username in the path.

```json
{"podcast": "https://example.com/feed.xml", "episode": "https://example.com/ep12.mp3",
 "skipped": [{"kind": "ad", "seconds": 15}, {"kind": "intro", "seconds": 8}]}
```

`podcast` and `episode` are looked up as for `/api/2/me/segments`. `skipped` has 1 to 3 entries, one per kind; `kind` is `ad`, `intro` or `outro` (`unknown` is refused) and `seconds` is a whole number from 1 to 43,200.

| Status | Meaning |
|--------|---------|
| `204` | Counted. No body |
| `400` | The body isn't a JSON object of that shape, `skipped` has 0 or more than 3 entries, a `kind` is unknown or repeated, or `seconds` is out of range |
| `401` | Not authenticated |
| `404` | Unknown podcast or episode, or a private feed the user isn't subscribed to |
| `413` | Body too large |

The server keeps, per user, podcast, UTC day and kind, the sum of `seconds` and a count `skips` of the reports that included that kind. One jump over two ads in a row is one report, so it counts once. The day is the UTC day on which the server received the report. The counters belong to the user, are deleted with the account, and are never shown to others. Analysis doesn't need to be on for the call to be accepted; with analysis off the player never sends it.

### Listening stats

```
GET /api/2/me/listening?period=30d|year|all
```

The signed-in user's listening stats, as the web UI's History → Listening view shows them. Requires authentication; there is no username in the path. `period` is `30d` (the last 30 UTC days, by day), `year` (this UTC year, by month) or `all` (by month, or by year when the first activity is more than 24 months back). It defaults to `year`; any other value is `400`.

```json
{
  "from": "2026-01-01",
  "unit": "month",
  "buckets": [
    { "start": "2026-01-01", "listened_seconds": 111600, "ad_seconds": 1920 }
  ],
  "totals": {
    "listened_seconds": 1483200,
    "browser_seconds": 219600,
    "ad_seconds": 33900,
    "intro_outro_seconds": 7800,
    "skips": 1342,
    "finished_episodes": 318,
    "finished_podcasts": 27
  },
  "skips_since": "2026-12-02",
  "podcasts": [
    { "id": "0190…", "title": "Passa dal BSMT", "listened_seconds": 345600, "browser_seconds": 64800, "ad_seconds": 11100 }
  ]
}
```

- `from` is the first day counted, `null` for `all`. `buckets` lists every day, month or year of the period (`unit`), zeros included.
- Listening time comes from the `play` actions every client uploaded. A stretch is the play actions of one episode, device and `started`, worth `min(position, total) − started` seconds: 0 without `started`, at most 12 hours. A `total` of 30 seconds or less counts as unknown. It counts on the UTC day of its first action in the period.
- An episode is finished when a stretch reaches within 30 seconds of its known `total`.
- Days are UTC, like the skip counters.
- `skips_since` is the first day skips were counted for this user (see [Counting skips](#counting-skips)), `null` if none.
- `browser_seconds` counts the web player's listening time from that day on; it is what "ads per hour heard" divides by.
- `podcasts` has one row per podcast played or skipped in the period, most listened first. It carries titles and ids, never a feed or episode URL; `title` is empty for a feed not fetched yet.

| Status | Meaning |
|--------|---------|
| `200` | The stats |
| `400` | Unknown `period` |
| `401` | Not authenticated |

### Copies with different ads

Some hosts insert different ads per download, so the file a client plays can differ in length from the analysed one, and the analysed positions don't apply to it. A client that sees this (its duration differs from `analysed_duration_ms` by more than 2 seconds) asks again with `duration_ms`, and with the final URL of the file it plays as `copy_url` and that URL's `Content-Length` as `copy_bytes`. The server then fetches that copy and aligns it to the analysed one. The `copy` field answers:

| `copy.status` | Meaning |
|---------------|---------|
| `pending` | The copy is queued or being fetched. Ask again in a few seconds |
| `matched` | The copy is aligned. `analysed_duration_ms` is the copy's duration, and `segments` hold the analysed segments moved onto the copy (same ids, so reports carry over) plus ads found only in that copy, with `reportable: false` |
| `unavailable` | The copy can't be used. `reason` says why |

`copy` is `null` when the request has no valid `duration_ms`, the episode has no finished analysis, or `duration_ms` is within 2 seconds of the analysed duration.

`reason` is `null` unless the status is `unavailable`:

| `reason` | Meaning |
|----------|---------|
| `same_copy` | The client's file is the analysed one, measured differently (for example a VBR estimate): `copy_bytes` equals the analysed file's size, or the server fetched the client's `copy_url` and found it identical |
| `different_copy` | The server got a copy of another length than the client's (the host picked other ads). The result is remembered for an hour for that length and `copy_url` |
| `rejected_url` | `copy_url` was not usable (see below); the server fetched its own copy instead and it did not match |
| `not_aligned` | The two copies share too little audio |
| `daily_cap` | The daily download cap is reached (see [Audio analysis](../admin-guide/audio-analysis.md)) |
| `failed` | The download, decoding or storage failed, or the analysed fingerprint is gone |
| `busy` | The per-user limit (10 requests per hour, shared with priority analysis) or the queue limit (20 requests) was hit. Ask again later |

`copy_url` is used only when it has the scheme, host, port and directory of the URL the server reaches from the episode's own enclosure URL, and has no user info, encoded slash or backslash, or `.`/`..` segment. The server never logs or stores it. The copy of an episode is kept (up to 4 per episode) until the episode is analysed again or purged.

### Reporting a segment

```
POST /api/2/me/segments/report
DELETE /api/2/me/segments/report
```

Body: `{"segment_id": "<id from /me/segments>"}`. Requires authentication. `POST` reports the segment as wrongly marked and `DELETE` withdraws your report; both are idempotent. `DELETE` only removes your own report, so it answers `200` even for a segment you can no longer see.

A segment you reported comes back with `reported_by_me: true` and is left out of your chapters mirror. A segment reported by 2 users, or by an admin, is `suppressed` for everyone. Reports stay with the segment when a re-analysis finds it again with both edges within a second, even under another label, and disappear with it otherwise. They are deleted with your account, and other users never learn who reported.

| Case | Response |
|------|----------|
| Report recorded | `200` `{"reported": true}` |
| Report withdrawn (or there was none) | `200` `{"reported": false}` |
| Body is not JSON, or `segment_id` is not a UUID | `400` |
| `POST` only: audio analysis is disabled, the segment is unknown, or it belongs to a private-looking feed you don't subscribe to | `404` |

### `has_segments` in the episode list

`GET /api/2/data/podcast/episodes.json` (see [Directory & Search](directory.md)) returns a boolean `has_segments` on each episode. It is `true` when the episode has at least one stored segment, analysis is enabled, and either the feed is not private-looking or the caller is authenticated and subscribed. Otherwise it is `false`.

### Analysis state in the episode list

For an authenticated, subscribed caller identified by the session cookie (or by any credentials when the directory is behind login), each episode of `GET /api/2/data/podcast/episodes.json` also has an `analysis` object. It is left out for anonymous callers, non-subscribers, Basic-auth callers on a public directory, and when analysis is off.

```json
"analysis": {"state": "done", "analysable": true, "segments": 3}
```

| Field | Description |
|-------|-------------|
| `state` | `none` (no job), `queued`, `running`, `waiting`, `learning`, `done`, `failed` or `unsupported` |
| `analysable` | `false` when the episode isn't in the feed or isn't audio |
| `segments` | Number of stored segments, for `learning` and `done` |
| `reason` | For `failed` and `unsupported`, the reason code; for `waiting`, `user_cap` or `instance_cap` |
| `resumes_at` | For `waiting`, the next 00:00 UTC (RFC 3339) |

`waiting` means a queued job is held until the next UTC day because the instance cap (`instance_cap`) or the daily cap of the user who asked (`user_cap`) is used up. `learning` means analysed, with fewer than 3 analysed episodes in the podcast.

### Requesting analysis

```
POST /api/2/me/analysis/requests
```

Queues an episode, and optionally the next ones, for analysis. Requires authentication and a subscription to the podcast.

```json
{"podcast": "https://example.com/feed.xml", "episode": "https://example.com/ep12.mp3", "following": 5}
```

`following` is optional (default 0) and is an integer from 0 to 5: how many later dated episodes of the feed to queue too. The clicked episode is queued at priority 2 and the following ones at priority 4. Episodes that already have a job are left alone, and the request does not promote an existing job.

**Response** (`200`):

```json
{"result": "queued", "queued": 6, "deferred": null}
```

| Field | Description |
|-------|-------------|
| `result` | `queued` (at least one job was added), `already` (nothing to add: all have jobs), or `unsupported` (the clicked episode can't be analysed and nothing else was queued) |
| `queued` | Number of jobs added |
| `deferred` | `null`, or `{"reason": "user_cap" \| "instance_cap", "resumes_at": "<RFC 3339>"}` when the jobs are held until the next UTC day by a daily cap |

**Errors**:

| Status | Meaning |
|--------|---------|
| `400` | Body isn't a JSON object with string `podcast` and `episode`, or `following` isn't an integer from 0 to 5 |
| `401` | Not authenticated |
| `403` | The podcast is public and the user isn't subscribed |
| `404` | Analysis is off, the podcast or episode is unknown, or the feed is private and the user isn't subscribed |
| `429` | The user already has 20 requested jobs waiting. Nothing is queued |

### Episode cache

Used by the web player when the [episode cache](../admin-guide/episode-cache.md) is on (`episode_cache` in `GET /api/2/me`). All routes need authentication. An entry has no owner: whoever may play the episode may use it.

```
POST /api/2/me/cache
{"podcast": "https://example.com/feed.xml", "episode": "https://example.com/ep12.mp3"}
```

Prepares the episode's cache entry, downloading it if needed. `podcast` and `episode` are looked up as for `/api/2/me/segments`.

```
GET /api/2/me/cache?podcast={feed_url}&episode={episode_url}
```

Looks up the entry without starting a download. Both parameters are required (`400` `{"error": "invalid query"}` otherwise). Besides the views below it can answer `{"state": "none"}`: there is no entry, or its file is gone.

```
GET /api/2/me/cache/{id}
```

Returns the entry's current view (`ready`, `preparing` or `failed`). A ready entry counts as used; a stalled `preparing` entry is queued again, and if the queue is full it becomes `failed` with `busy`. A malformed or unknown id and an entry the user may not use give `404`. When the cache is off (no backend, or switched off in Settings → Server) the answer is `{"state": "off"}` for any id, so a player waiting on a download moves to the publisher.

**Views**:

```json
{"state": "ready", "id": "0193…", "url": "/api/2/me/cache/0193…/audio", "expires_at": null, "match": "aligned"}
{"state": "preparing", "id": "0193…", "received": 12000000, "total": 36355497}
{"state": "failed", "id": "0193…", "error": "download"}
{"state": "off"}
{"state": "none"}
```

| State | Meaning |
|-------|---------|
| `ready` | `url` plays the file: a path on this server (disk backend) or a presigned S3 link, in which case `expires_at` is when it stops working (6 hours) and `GET /api/2/me/cache/{id}` returns a fresh one. `match` is `identical` (the same as the analysed copy), `aligned` (differs, aligned to it), `unmatched` (couldn't be aligned) or `pending` (not compared yet) |
| `preparing` | Being downloaded. `received` is 0 while it waits in the queue; `total` is `null` when the publisher doesn't say |
| `failed` | `error` is `too_large`, `download`, `store`, `busy` or `off` (the cache was switched off during the download). A later `POST` starts the download again |
| `off` | The cache is off, misconfigured or switched off in Settings → Server, or this episode isn't cached (not analysable, or not from a feed read) |
| `none` | Only for the `GET` lookup: no entry yet |

Views never contain the publisher's address or who started the download.

**Statuses**:

| Status | Meaning |
|--------|---------|
| `200` | A `ready`, `failed`, `off` or `none` view |
| `202` | `POST`: the entry is `preparing`, whoever started it |
| `400` | `POST`: `{"error": "invalid body"}`, the body isn't a JSON object with string `podcast` and `episode`. `GET` lookup: `{"error": "invalid query"}` |
| `404` | `{"error": "not found"}`: unknown episode or id, or a private feed the user isn't subscribed to |
| `429` | `POST`: `{"error": "too many downloads in progress"}`, the user already started 2 that are still running |
| `503` | `POST`: `{"error": "busy"}`, the download queue is full |

```
GET /api/2/me/cache/{id}/audio
```

Disk backend only (`404` with S3, where the player uses the presigned `url`): the file itself, after the same access check. Range requests answer `206`; `Accept-Ranges: bytes` is always sent. `Content-Type` is the entry's type, `Content-Disposition` is `inline`, `Cache-Control` is `private, max-age=0`, and `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox` are set. Anonymous requests get `401`; the cache off, a malformed id, no access, an entry that isn't ready and a missing file give `404`.

**Segments for a cached file.** `GET /api/2/me/segments` accepts an optional `cache={id}`. When the entry is ready and belongs to the episode, the response describes the cached file: segments are moved onto it, `analysed_duration_ms` is the file's duration, `copy.status` is `matched`, `pending` (no segments yet, poll again) or `unavailable` (`not_aligned`), and the response has `"cache_entry": true`. In any other case (unknown or foreign id, entry not ready) the id is ignored and the response is the usual one without `cache_entry`.

### Chapters mirror

`GET /api/2/chapters/{username}.json` appends the episode's intro, outro and ad segments to the user's own chapters, when the feed is not private-looking or the user is subscribed:

- `start` is the segment start in whole seconds rounded down and `end` the end rounded up;
- `label` is `Intro`, `Outro` or `Ad`, and `advertisement` is `true` for ads;
- the user's own chapters come first, then the mirrored ones ordered by start;
- the `since` parameter keeps working: only segments created or relabelled after it are included (a relabelled segment comes back with its new label). A `since` read only adds chapters: a segment that is later reported, suppressed or dropped by a re-analysis disappears on the next read without `since`;
- segments you reported and suppressed segments are left out.

If a client writes back what it read, the `POST` does not create chapters: an `add` identical to a segment of the episode is ignored, even one that is no longer mirrored because it was reported. Paths, parameters, response shapes and status codes are unchanged.

## Deduplication

rpodder deduplicates episode actions. If a client uploads the same action multiple times (same user + episode + action type + timestamp), only one copy is stored.
