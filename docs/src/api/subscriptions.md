# Subscriptions API

## Simple API

### Get device subscriptions

```
GET /subscriptions/{username}/{deviceid}.{json|opml|txt}
```

Returns the current list of subscriptions for a device.

**JSON response**: array of feed URLs

```json
["https://example.com/feed1.xml", "https://example.com/feed2.xml"]
```

**OPML response**: one `<outline type="rss">` per feed, whose `text` and `title` carry the podcast title once rpodder has read the feed (the URL until then). OPML responses are sent with `Content-Disposition: attachment; filename="rpodder-{username}-{deviceid}.opml"` (`rpodder-{username}.opml` for the all-devices list), so browsers save them as files.

### Replace device subscriptions

```
PUT /subscriptions/{username}/{deviceid}.{json|opml|txt}
```

Replaces all subscriptions for a device.

**JSON body**: array of feed URLs

```json
["https://example.com/feed1.xml", "https://example.com/feed2.xml"]
```

### Get all user subscriptions

```
GET /subscriptions/{username}.{json|opml|txt}
```

Returns all subscriptions across all devices (deduplicated).

## Advanced API (delta sync)

### Upload subscription changes

```
POST /api/2/subscriptions/{username}/{deviceid}.json
```

Upload add/remove changes. This is what podcast clients typically use.

**Body**:

```json
{
  "add": ["https://example.com/new-feed.xml"],
  "remove": ["https://example.com/old-feed.xml"]
}
```

**Response**:

```json
{
  "timestamp": 1679000000,
  "update_urls": []
}
```

The `timestamp` should be stored and sent back as the `since` parameter in subsequent download requests.

### Download subscription changes

```
GET /api/2/subscriptions/{username}/{deviceid}.json?since={timestamp}
```

Download changes since the given timestamp.

**Response**:

```json
{
  "add": ["https://example.com/new-feed.xml"],
  "remove": ["https://example.com/old-feed.xml"],
  "timestamp": 1679001000,
  "update_urls": []
}
```

## Combined updates

```
GET /api/2/updates/{username}/{deviceid}.json?since={timestamp}
```

Returns the device's subscription changes and the new episodes of its podcasts in one request, as mygpo does. `since` defaults to 0, and an unknown device is created as on the other device routes.

- `add`: the podcasts the device subscribed to since `since`, as podcast objects (the shape of the directory's results, with `url` the URL the device subscribed with).
- `remove` and `rem`: the URLs the device unsubscribed from. mygpo documents `remove` and sends `rem`; rpodder sends both.
- `updates`: for each podcast the device subscribes to, those of its 5 newest episodes released after `since`, or first seen by rpodder after it (an episode found when rpodder next read the feed). `status` is the user's latest action on the episode from any device (`download`, `play`, `delete`, `new`), or `new` when there is none. `released` is `YYYY-MM-DDTHH:MM:SS` in UTC (episodes without a release date are not listed), and `website` is `null` when the feed gives no link.

**Response**:

```json
{
  "add": [
    {
      "url": "https://example.com/feed.xml",
      "title": "My Podcast",
      "description": "…",
      "website": "https://example.com",
      "subscribers": 12
    }
  ],
  "remove": ["https://example.com/old-feed.xml"],
  "rem": ["https://example.com/old-feed.xml"],
  "updates": [
    {
      "title": "Episode 6",
      "url": "https://example.com/ep6.mp3",
      "podcast_title": "My Podcast",
      "podcast_url": "https://example.com/feed.xml",
      "description": "…",
      "website": "https://example.com/ep6",
      "released": "2026-12-01T06:00:00",
      "status": "new"
    }
  ],
  "timestamp": 1679001000
}
```

mygpo's `include_actions` parameter is ignored: mygpo itself never added the episode action it describes.

## Device sync propagation

If devices are in a sync group, subscription changes are automatically propagated. Subscribe on device A, and device B will see the new subscription on next sync.
