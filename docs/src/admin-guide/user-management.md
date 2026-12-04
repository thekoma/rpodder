# User Management

## Roles

rpodder has two roles:

- **User** — can sync subscriptions, browse podcasts, manage their own devices and settings
- **Admin** — can do everything a user can, plus manage other users, force feed refreshes, and view server stats

### First user

The first user registered (or created via CLI) automatically becomes an admin, regardless of the registration mode. This ensures you can always bootstrap your instance.

### Promoting users

Admins can promote other users to admin from the Users list in Server settings, or with the API:

```bash
curl -X POST "http://localhost:3005/api/admin/users/someuser/role" \
  -b "sessionid=your-session-cookie" \
  -H "Content-Type: application/json" \
  -d '{"is_admin": true}'
```

## Creating users

### Via CLI

```bash
rpodder user create username password --admin          # admin user
rpodder user create username password                  # regular user
rpodder user create username password --email user@ex  # with email
```

### Via the web UI

Server settings (the gear in the top bar) → **Users** → **+ Create User** → fill in username, password, and optional email.

### Via public registration

If `RPODDER_REGISTRATION=open`, anyone can register at `/register`. If `RPODDER_REGISTRATION=invite`, users must provide an email and click an activation link.

### Via SSO

Users are auto-created on first SSO login. See [SSO guide](sso.md).

## Where the admin tools are

Administrators have two pages of their own, in the top bar: **Status** and, behind the gear, **Server settings**. Your own settings are under **Account**.

### Status

[Status](server-status.md) (`/status`, formerly `/admin`) shows:

- the version, the database and the totals: users, devices, subscriptions, podcasts and episode actions;
- **Refresh all feeds**, which starts an immediate refresh of all feeds in the background;
- every optional feature with its lamp, what it needs and how to turn it on.

### Users

The Users list is at the bottom of Server settings (`/settings`). Each user shows:

- Username, email, status (active/inactive), role (admin badge)
- Device count, subscription count
- Action buttons (for other users, not yourself):
    - **Make admin / Remove admin** — toggle admin role
    - **Set password** — directly set a new password
    - **Reset password** — send a password reset email (requires SMTP + user email)
    - **Deactivate / Activate** — disable/enable login
    - **Delete** — permanently remove the user

### Instance settings

The audio analysis and episode cache limits are in **Server settings**, above the Users list, grouped by feature. A feature that is off has one line there, "Off · needs …", that links to its row on Status. See [Audio analysis](audio-analysis.md) and [Episode cache](episode-cache.md).

## Email (SMTP)

Email is optional. rpodder sends it for two things: the activation link in `invite` registration mode, and the password reset an admin starts for a user (**Reset password**). Without SMTP, both are unavailable, and `invite` mode can't confirm accounts.

Set these variables, or the same keys in lower case in the TOML file:

| Variable | Default | Meaning |
|----------|---------|---------|
| `RPODDER_SMTP_HOST` | | SMTP server. Email is on when this is set |
| `RPODDER_SMTP_PORT` | `25` | SMTP port |
| `RPODDER_SMTP_SECURITY` | `none` | `none`, `starttls` or `tls` |
| `RPODDER_SMTP_USER` | | Username (optional) |
| `RPODDER_SMTP_PASSWORD` | | Password (optional) |
| `RPODDER_SMTP_FROM` | `rpodder@{smtp_host}` | From address. Set it: Status marks Email as Attention until you do |

The **Email (SMTP)** row on [Status](server-status.md) has a **Test** button. It connects to the server, negotiates TLS and logs in, then disconnects. It sends no message. Press it after every change to these variables, and restart first: they are read at start-up.

## Deactivating vs deleting

- **Deactivate**: the user can't log in, but their data (subscriptions, episode actions, devices) is preserved. Useful for temporary suspension. All of the user's sessions are revoked, so after re-activation every app and browser has to log in again
- **Delete**: the user and all their data is permanently removed. Cannot be undone

## Registration modes

| Mode | Behavior |
|------|----------|
| `open` | Anyone can register via `/register` or the API |
| `closed` | Only admins can create users (via CLI, API, or Server settings) |
| `invite` | Anyone can register, but must provide an email. An activation link is sent via SMTP. Account is inactive until clicked |

!!! note
    The first user can always register, even in `closed` or `invite` mode. This prevents lockout on fresh installations.
