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
```

Requires authentication (Basic auth, session cookie or SSO session). Both URLs are normalized as everywhere else. `episode` is any URL stored for the episode. Asking for an episode that has not been analysed queues it ahead of the background work (limited to 10 such requests per user per hour; beyond that it is queued at the lowest priority).

Returns `404` for an unknown podcast or episode, and for a private-looking feed URL the user is not subscribed to.

**Response**:

```json
{
  "status": "done",
  "reason": null,
  "analysed_duration_ms": 150000,
  "algo_version": 1,
  "segments": [
    {"id": "0193a5c2-7e4f-7a31-9c1d-2b5e8f0a1c44", "start_ms": 800, "end_ms": 12000, "kind": "intro", "confidence": 0.88,
     "reported_by_me": false, "suppressed": false}
  ]
}
```

| Field | Description |
|-------|-------------|
| `status` | One of the values below |
| `reason` | A short code for `failed` and `unsupported`, otherwise `null` |
| `analysed_duration_ms` | Duration of the file that was analysed, or `null`. Compare it with the duration of the copy you play: if it differs by more than a couple of seconds, the positions don't apply |
| `algo_version` | Version of the analysis method that produced the segments, or `null` |
| `segments` | Always returned, whatever the status. `kind` is `intro`, `outro`, `ad` or `unknown`; `confidence` is between 0 and 1. `reported_by_me` is `true` when you reported the segment as wrong; `suppressed` is `true` when 2 users or an admin reported it, and then no client should skip it (see [Reporting a segment](#reporting-a-segment)) |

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

### Reporting a segment

```
POST /api/2/me/segments/report
DELETE /api/2/me/segments/report
```

Body: `{"segment_id": "<id from /me/segments>"}`. Requires authentication. `POST` reports the segment as wrongly marked and `DELETE` withdraws your report; both are idempotent. `DELETE` only removes your own report, so it answers `200` even for a segment you can no longer see.

A segment you reported comes back with `reported_by_me: true` and is left out of your chapters mirror. A segment reported by 2 users, or by an admin, is `suppressed` for everyone. Reports stay with the segment when a re-analysis finds it again (same kind, both edges within a second) and disappear with it otherwise. They are deleted with your account, and other users never learn who reported.

| Case | Response |
|------|----------|
| Report recorded | `200` `{"reported": true}` |
| Report withdrawn (or there was none) | `200` `{"reported": false}` |
| Body is not JSON, or `segment_id` is not a UUID | `400` |
| `POST` only: audio analysis is disabled, the segment is unknown, or it belongs to a private-looking feed you don't subscribe to | `404` |

### `has_segments` in the episode list

`GET /api/2/data/podcast/episodes.json` (see [Directory & Search](directory.md)) returns a boolean `has_segments` on each episode. It is `true` when the episode has at least one stored segment, analysis is enabled, and either the feed is not private-looking or the caller is authenticated and subscribed. Otherwise it is `false`.

### Chapters mirror

`GET /api/2/chapters/{username}.json` appends the episode's intro, outro and ad segments to the user's own chapters, when the feed is not private-looking or the user is subscribed:

- `start` is the segment start in whole seconds rounded down and `end` the end rounded up;
- `label` is `Intro`, `Outro` or `Ad`, and `advertisement` is `true` for ads;
- the user's own chapters come first, then the mirrored ones ordered by start;
- the `since` parameter keeps working: only segments created after it are included. A `since` read only adds chapters: a segment that is later reported, suppressed or dropped by a re-analysis disappears on the next read without `since`;
- segments you reported and suppressed segments are left out.

If a client writes back what it read, the `POST` does not create chapters: an `add` identical to a segment of the episode is ignored, even one that is no longer mirrored because it was reported. Paths, parameters, response shapes and status codes are unchanged.

## Deduplication

rpodder deduplicates episode actions. If a client uploads the same action multiple times (same user + episode + action type + timestamp), only one copy is stored.
