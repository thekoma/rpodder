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

## Instance settings

### Read

```
GET /api/admin/settings
```

```json
{
  "analysis": {
    "daily_mb": {"value": 4096, "config": -1, "source": "admin", "min": -1, "max": 1000000},
    "backfill_episodes": {"value": 10, "config": 10, "source": "config", "min": 1, "max": 50}
  },
  "cache": {
    "max_gb": {"value": 20, "config": 20, "source": "config", "min": 1, "max": 100000}
  },
  "fixed": {"analysis_enabled": true, "analysis_workers": 1, "analysis_start_delay_max_minutes": 60, "cache_backend": "s3"}
}
```

Every editable setting appears, only some are shown above. `analysis` has `backfill_episodes`, `episodes_per_podcast`, `daily_mb`, `user_daily_mb`, `max_rate_kb` and `max_episode_mb`; `cache` has `retention_days`, `max_gb`, `low_space_gb` and `enabled` (the cache switch: `1` on, `0` off). Values are in the unit of their name. `value` is what is in effect, `config` what the environment or config file says, and `source` is `admin` when a value was saved here and `config` otherwise. `-1` and `0` are shown as stored (for `daily_mb` they mean no cap). `fixed` lists settings that can only be changed through the configuration.

### Change

```
PUT /api/admin/settings
```

```json
{"analysis": {"daily_mb": 4096}, "cache": {"max_gb": null}}
```

Both groups are optional. An integer sets a value; `null` removes the saved value, so the configuration value applies again. The change applies without a restart and returns `200` with the same body as `GET`. Errors write nothing:

| Status | Meaning |
|--------|---------|
| `400` `{"error": "invalid body"}` | The body isn't JSON |
| `400` `{"error": "…", "field": "cache.max_gb"}` | Unknown group or name, a value that isn't an integer or `null`, or one outside its range |
| `500` | Database error |

## Episode cache

```
GET /api/admin/cache
```

```json
{
  "backend": "disk",
  "problem": null,
  "where": "/app/data/cache",
  "entries": 38,
  "bytes": 13312000000,
  "preparing": 0,
  "oldest_used": "2026-11-20T08:12:00Z",
  "free_bytes": 52000000000,
  "limits": {"retention_days": 30, "max_bytes": 21474836480, "low_space_bytes": 2147483648},
  "warning": {"at": "2026-12-01T03:00:00Z", "deleted": 4, "freed_bytes": 900000000, "reason": "max_gb", "still_low": false}
}
```

`problem` is `null` or says why the cache is off despite being configured: incomplete S3 settings, invalid S3 endpoint or bucket ("S3 settings invalid: …"), a cache directory that can't be written, or an unknown backend (reported as `backend: "off"`). `where` is the directory or bucket, never a key. `free_bytes` is `null` for S3 and when the cache is off. `warning` is the last cleanup that deleted files for space, or `null` (always `null` when the cache is off); `reason` is `max_gb` or `low_space`. All admin routes need an admin account (`401`, `403`).
