# Settings API

Key-value settings stored per user, as in the [gpodder.net Settings API](https://gpoddernet.readthedocs.io/en/latest/api/reference/settings.html).

```
GET  /api/2/settings/{username}/{scope}.json
POST /api/2/settings/{username}/{scope}.json
```

`scope` is `account`, `device`, `podcast` or `episode`. Every scope except `account` names its object in the query string, and each object keeps its own settings:

| Scope | Query | Object |
|-------|-------|--------|
| `account` | none | the account |
| `device` | `?device={deviceid}` | the device, created on first use as on the other device routes |
| `podcast` | `?podcast={feed URL}` | the podcast |
| `episode` | `?podcast={feed URL}&episode={media URL}` | the episode of that podcast |

`GET` returns the settings object, `{}` when nothing is stored.

`POST` takes `{"set": {...}, "remove": [...]}` (both optional): it stores the keys in `set`, deletes the keys in `remove`, and returns the settings as stored afterwards.

```bash
curl -u myuser:mypass -X POST \
  "http://localhost:3005/api/2/settings/myuser/podcast.json?podcast=https%3A%2F%2Fexample.com%2Ffeed.xml" \
  -H "Content-Type: application/json" \
  -d '{"set": {"auto_download": false}, "remove": ["old_key"]}'
```

```json
{"auto_download": false}
```

**Errors**: `400` for an unknown scope or a missing (or empty) `device`, `podcast` or `episode` parameter; `403` when `{username}` is not the authenticated user; `404` for a podcast or episode rpodder does not know, or a private feed the user does not subscribe to.
