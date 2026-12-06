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
  "images": {
    "max_mb": {"value": 512, "config": 512, "source": "config", "min": 16, "max": 100000}
  },
  "fixed": {"analysis_enabled": true, "analysis_workers": 1, "analysis_start_delay_max_minutes": 60, "cache_backend": "s3"}
}
```

Every editable setting appears, only some are shown above. `analysis` has `backfill_episodes`, `episodes_per_podcast`, `daily_mb`, `user_daily_mb`, `max_rate_kb` and `max_episode_mb`; `cache` has `retention_days`, `max_gb`, `low_space_gb` and `enabled` (the cache switch: `1` on, `0` off); `images` has `max_mb` and `retention_days` (the [image cache](#image-cache)). Values are in the unit of their name. `value` is what is in effect, `config` what the environment or config file says, and `source` is `admin` when a value was saved here and `config` otherwise. `-1` and `0` are shown as stored (for `daily_mb` they mean no cap). `fixed` lists settings that can only be changed through the configuration.

### Change

```
PUT /api/admin/settings
```

```json
{"analysis": {"daily_mb": 4096}, "cache": {"max_gb": null}}
```

Every group is optional. An integer sets a value; `null` removes the saved value, so the configuration value applies again. The change applies without a restart and returns `200` with the same body as `GET`. Errors write nothing:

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

## Image cache

```
GET /api/admin/images
```

```json
{
  "on": true,
  "problem": null,
  "backend": "disk",
  "where": "/app/data/image-cache",
  "usage": {"images": 412, "bytes": 31457280}
}
```

`on` is `false` when the cache could not start, and `problem` then says why: `RPODDER_IMAGES_DIR` clashes with `RPODDER_CACHE_DIR`, the directory can't be written, the signing key can't be stored in the database, or the S3 settings are incomplete or invalid. `backend` is `disk` or `s3` (`null` when off); `where` is the directory, or `<endpoint>/<bucket>/images/` for S3, never a key. `usage` counts the stored covers (each with its two sizes) and their bytes, read from the database even when the cache is off. The limits are in [Instance settings](#instance-settings), group `images`. See [Image cache](../admin-guide/images.md).

## Provider plugins

Configure, install and remove [provider plugins](../admin-guide/providers.md). Errors from these endpoints have a body `{"error": "<code>", "message": "<text>"}`: `error` is a fixed code, `message` a text for people. The `422` codes `invalid_value`, `missing_config` and `unknown_field` add `"fields": ["<key>", …]`, the setting keys they are about. A database error is `500` `internal`, with a generic message.

### List

```
GET /api/admin/providers
```

```json
{
  "feeds_enabled": true,
  "dir": "./data/providers",
  "github_token_source": null,
  "github_token_env": false,
  "providers": [
    {
      "id": "ilpost",
      "name": "Il Post",
      "version": "0.1.0",
      "origin": "builtin",
      "repo": null,
      "installed_tag": null,
      "latest_tag": null,
      "latest_checked_at": null,
      "update_available": false,
      "process": null,
      "process_message": null,
      "config_version": 1,
      "enabled": true,
      "access": "users",
      "users": ["alice"],
      "attention": null,
      "config_fields": [
        {"key": "email", "label": "Email", "kind": "text", "required": true, "help": null, "default": null, "options": []},
        {"key": "password", "label": "Password", "kind": "secret", "required": true, "help": null, "default": null, "options": []}
      ],
      "config": {"email": "user@example.com", "password": null},
      "secrets_set": ["password"],
      "health": {"status": "ok", "message": null, "checked_at": "2026-12-03T09:00:12Z"},
      "syncing": false,
      "last_sync_at": "2026-12-03T09:01:40Z",
      "last_sync_error": null,
      "last_sync_report": {"podcasts": 63, "podcasts_invalid": 0, "episodes_new": 12, "episodes_adopted": 0,
                           "episodes_skipped_no_media": 0, "episodes_skipped_foreign": 3},
      "podcasts": 63
    }
  ]
}
```

- `feeds_enabled` is `false` when `RPODDER_BASE_URL` is not set: plugins can be configured, but nothing syncs and the feeds answer `404`. `dir` is `RPODDER_PROVIDERS_DIR`. `github_token_source` says where the active GitHub token comes from: `saved` (saved with the route below), `environment` (`RPODDER_GITHUB_TOKEN`) or `null` (none). `github_token_env` says whether the variable is set. The token itself is never returned.
- `providers` has one entry per plugin rpodder has registered, sorted by `id`, including plugins whose file is gone.
- `origin` is `builtin`, `file` (a file in the providers directory), `github` (installed from `repo`), or `missing` (no plugin is loaded for this row). For a missing plugin, `name` is the id, `version` and `config_version` are `null`, `config_fields`, `secrets_set` and `config` are empty, and `syncing` is `false`.
- `installed_tag` is the release installed from GitHub, `latest_tag` the newest release the update check found. `update_available` is `true` when both are set and differ.
- `process` is `running` or `down` for an external plugin, `null` for a built-in; `process_message` is the last error of a process that is down.
- `config` has one key per field of `config_fields`, with the value in effect: the saved value, else the field's default, else `null`. A secret is always `null`; `secrets_set` lists the secrets that have a value.
- `attention` is set when an update disabled the plugin, for example `{"reason": "config_changed", "detail": "channels: needs a value"}`. Only a successful `PUT` that leaves the plugin enabled clears it.
- `health.status` is `ok`, or the kind of the last error: `unsupported`, `auth`, `limited`, `blocked`, `bad_request`, `internal`, `timeout`, `crashed` or `incompatible`. `health` is `null` before the first check.
- `syncing` is `true` while a sync of this plugin runs.
- `last_sync_report` counts what the last sync did: podcasts listed and podcasts skipped for an invalid id, new and adopted episodes, and episodes skipped because they have no audio link or belong to another podcast. It is `null` before a sync got that far.
- `podcasts` counts the plugin's podcasts, listed in the last sync or not.

Each item of `config_fields` has `key`, `label`, `kind`, `required`, `help`, `default` and `options` (a list of `{"value", "label"}`, for `select` only). The value of a setting has the JSON type of its kind:

| `kind` | JSON value | Rules |
|--------|------------|-------|
| `text` | string | At most 2048 characters; when required, not empty after trimming |
| `secret` | string | At most 4096 characters; when required, not empty |
| `number` | number | Finite |
| `bool` | boolean | |
| `select` | string | One of the `options` values |
| `text_list` | array of strings | At most 500 items, each 1 to 2048 characters after trimming; when required, at least one item |

### Change settings

```
PUT /api/admin/providers/{id}
```

```json
{"enabled": true, "access": "users", "users": ["alice"], "config": {"email": "user@example.com", "password": "<password>"}}
```

Every key is optional. Returns `200` with the plugin's entry, as in the list.

- **`config`**: a key that is left out stays as it is. For a `secret`, `null` keeps the saved value, `""` clears it, and any other string sets it. For other kinds, `null` removes the saved value, so the default applies again, and any other value must fit its kind.
- **`access`** is `all` or `users`. **`users`** holds usernames, compared without regard to case, and replaces the whole list whatever `access` is. With `access` set to `all` the list is kept, unused, and applies again when `access` goes back to `users`.
- **Retry and sync.** When the plugin ends up enabled, a request that turned `enabled` from `false` to `true`, or whose `config` holds at least one key, clears an `auth` health and, when `RPODDER_BASE_URL` is set, starts a sync: reading every episode when it enabled the plugin, recent episodes otherwise. The response then already has `syncing: true`. When a sync is already running, none is started and the request still succeeds. A request that changes only `access` or `users` starts no sync and leaves an `auth` health in place.
- A request that leaves the plugin enabled clears `attention`.

| Status | Meaning |
|--------|---------|
| `404` `not_found` | No plugin with this id |
| `409` `not_loaded` | The plugin is missing, and the body has `config` or `enabled: true` |
| `422` `unknown_field` | A `config` key the plugin doesn't declare (in `fields`) |
| `422` `invalid_value` | A value that doesn't fit its kind (in `fields`) |
| `422` `missing_config` | The plugin would be enabled with a required setting that has no value (in `fields`). This is also the answer when a plugin disabled by an update is enabled again before the new setting is filled in |
| `422` `unknown_user` | A username in `users` that doesn't exist |

### Sync now

```
POST /api/admin/providers/{id}/sync
```

Starts a sync that reads every episode, and returns `202` with the plugin's entry and `syncing: true`. Poll the list until `syncing` is `false`.

| Status | Meaning |
|--------|---------|
| `503` `no_base_url` | `RPODDER_BASE_URL` is not set; checked before the id |
| `404` `not_found` | No plugin with this id |
| `409` `not_loaded` | The plugin is missing |
| `409` `disabled` | The plugin is not enabled |
| `409` `busy` | A sync is already running, or the plugin was just updated or removed |

### Install from GitHub

```
POST /api/admin/providers/install
```

```json
{"repo": "owner/rpodder-provider-example", "accept": true}
```

Downloads the asset `<repo name>-<os>-<arch>` of the repository's latest release, checks it against the SHA-256 digest GitHub publishes, starts it once to read its description, then installs and starts it. `accept: true` confirms that the administrator installs the plugin at their own risk. `replace_builtin: true` confirms that the plugin may replace a built-in plugin with the same id. Returns `200` with the new plugin's entry.

| Status | Meaning |
|--------|---------|
| `400` `accept_required` | `accept` is not `true` |
| `400` `invalid_repo` | `repo` is not `owner/name` |
| `404` `release_not_found` | The repository has no release |
| `409` `busy` | Another install, update or removal is running, or the plugin with this id is syncing |
| `409` `replaces_builtin` | The plugin's id is a built-in's and `replace_builtin` is not `true`. The message names the built-in and says that settings the new plugin does not declare are deleted |
| `422` `no_asset` | No asset for this system, or one larger than 100 MiB. The message names the expected asset |
| `422` `no_digest` | The asset has no SHA-256 digest (assets uploaded before June 2025); upload it again |
| `422` `checksum_mismatch` | The download doesn't match the digest. Nothing is installed |
| `422` `incompatible` | The file doesn't start, or isn't a valid plugin for this rpodder |
| `422` `id_conflict` | The id is installed from another repository, provided by a file placed by hand, or a file with that name is already in the providers directory |
| `429` `github_rate_limited` | GitHub's API rate limit; save a GitHub token |
| `502` `github_error` | Another error from the GitHub API |
| `502` `download_failed` | The download failed or went to a host that isn't allowed, or a file in the providers directory couldn't be written, renamed or deleted |

The first download URL must be on `github.com` (or the API's own host), and every redirect must use HTTPS or stay on the API's own origin. The GitHub token, when saved, goes only to the API call, never to the download.

### Update

```
POST /api/admin/providers/{id}/update
```

Installs the latest release of the repository the plugin was installed from, with the same answers as an install. The new file must report the same id (`422` `id_conflict` otherwise). `404` `not_found` for an unknown id; `409` `not_installed` when the plugin wasn't installed from GitHub; `409` `busy` while it syncs. A new version that can't start is caught before the old file is replaced, and the old version keeps running.

### Remove

```
DELETE /api/admin/providers/{id}
```

Stops the plugin and deletes its file and its state directory. Its settings, podcasts and feeds stay; the feeds keep serving the stored episodes. If a built-in plugin has the same id, it is registered again, and its settings are checked as after an update. Returns `204`.

| Status | Meaning |
|--------|---------|
| `404` `not_found` | No plugin with this id |
| `409` `busy` | The plugin is syncing, or an install, update or removal is running |
| `409` `builtin` | Built-in plugins can't be removed; disable them instead |
| `409` `not_loaded` | The plugin is missing |
| `422` `incompatible` | The built-in plugin with the same id couldn't be registered again |
| `502` `download_failed` | The plugin file couldn't be deleted. The plugin keeps running, now listed as a file rather than a GitHub install; send `DELETE` again. A state directory that can't be deleted is only logged |

### GitHub token

```
PUT /api/admin/providers/github-token
```

```json
{"token": "<github token>"}
```

Saves the token used for GitHub API calls, to raise its rate limit. It takes the place of `RPODDER_GITHUB_TOKEN`; `{"token": null}` or a blank token removes it, and the variable applies again if set. A token with spaces or control characters is refused with `400` `invalid_token`. Returns `204`. The token is write-only: the list only says where the active one comes from.

### Check for updates

```
POST /api/admin/providers/check-updates
```

Reads the latest release of every plugin installed from GitHub now, as the background check does every `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS`. Returns `200`:

```json
{
  "check": {"checked": 1, "updates": 1, "failed": [], "error": null},
  "list": {"feeds_enabled": true, "dir": "./data/providers", "github_token_source": null, "github_token_env": false, "providers": []}
}
```

- `checked` counts the plugins whose release was read, and `updates` those of them with a newer release (their card has `update_available`).
- `failed` has one `{"id", "code", "message"}` per plugin that could not be checked, with the install error codes (`github_rate_limited`, `release_not_found`, `github_error`, or `internal`). A token GitHub refuses gives a `github_error` whose message says to check the token.
- `error` is set, with an empty `id`, when the check could not start.
- `list` is the same as `GET /api/admin/providers`; each card has `latest_checked_at`, the last time its release was read.

`409` `busy` while another check runs, including the background one.
