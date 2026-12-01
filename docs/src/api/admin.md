# Admin API

All admin endpoints require authentication + admin role. Returns `401` if not authenticated, `403` if not admin.

## Server stats

```
GET /api/admin/stats
```

```json
{
  "users": 3,
  "devices": 5,
  "subscriptions": 42,
  "podcasts": 150,
  "episode_actions": 1234
}
```

## List users

```
GET /api/admin/users
```

```json
[
  {
    "username": "admin",
    "email": "admin@example.com",
    "active": true,
    "is_admin": true,
    "devices": 2,
    "subscriptions": 15
  }
]
```

## Create user

```
POST /api/admin/users
```

**Body**: `{"username": "newuser", "password": "pass", "email": "user@example.com"}`

## Delete user

```
DELETE /api/admin/users/{username}
```

Permanently deletes the user and all their data.

## Activate / deactivate

```
POST /api/admin/users/{username}/activate
POST /api/admin/users/{username}/deactivate
```

Deactivating revokes all of the user's sessions and pending activation or reset links; re-activating does not bring them back.

## Set role

```
POST /api/admin/users/{username}/role
```

**Body**: `{"is_admin": true}`

## Set password

```
POST /api/admin/users/{username}/password
```

**Body**: `{"password": "newpassword"}`

Revokes all of the user's sessions (an admin setting their own password keeps the session making the request). A pending activation link stays valid.

## Send password reset email

```
POST /api/admin/users/{username}/reset-password
```

Sends a password reset email to the user (requires SMTP + user has email).

## Force feed update

```
POST /api/admin/feeds/update
```

Triggers an immediate update of all feeds in the background.

## Force single feed update

```
POST /api/admin/feeds/update/single?url={feed_url}
```

Updates a single feed immediately.

## Audio analysis

### Status

```
GET /api/admin/analysis
```

```json
{
  "enabled": true,
  "workers": 1,
  "daily_cap_bytes": 2147483648,
  "queued": 4,
  "running": 1,
  "done": 36,
  "failed": 2,
  "unsupported": 1,
  "intro": 12,
  "outro": 9,
  "ad": 7,
  "unknown": 1,
  "bytes_today": 523239424,
  "recent_errors": [
    {"episode_title": "Episode 12", "podcast_title": "Example Show", "status": "failed", "reason": "http_403", "updated_at": "2026-12-01T09:14:02Z"}
  ],
  "recent_reports": [
    {"episode_title": "Episode 9", "podcast_title": "Example Show", "kind": "ad", "start_ms": 40000, "end_ms": 60000,
     "reports": 2, "suppressed": true, "last_report_at": "2026-12-01T10:02:11Z"}
  ]
}
```

`daily_cap_bytes` is `null` when there is no cap. `bytes_today` counts the current UTC day. `recent_errors` holds the 10 newest failed or unsupported jobs, with titles and no URLs. `recent_reports` holds the 10 most recently reported segments: `reports` is the number of users who reported it, and `suppressed` is `true` from 2 reports or one by an admin. Who reported is not shown.

### Re-analyse

```
POST /api/admin/analysis/reanalyse?podcast={feed_url}
```

Queues the podcast's analysed, failed and unsupported episodes again. Without `podcast`, it applies to every podcast. An unknown `podcast` returns `404`. Returns `{"requeued": 4}`.

### Purge

```
POST /api/admin/analysis/purge?podcast={feed_url}
```

Deletes segments, fingerprints and jobs of the podcast, or of all podcasts without `podcast`. An unknown `podcast` returns `404`, so a mistyped URL can't purge everything. Returns `{"purged": 4}`. Segments of other podcasts that were derived from the purged evidence stay until those podcasts are analysed again.
