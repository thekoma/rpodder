# Authentication API

## Login

```
POST /api/2/auth/{username}/login.json
```

Authenticates via HTTP Basic Auth and returns a session cookie.

**Headers**: `Authorization: Basic base64(username:password)`

**Response**: `200 OK` with `Set-Cookie: sessionid=...`

```bash
curl -X POST "http://localhost:3005/api/2/auth/myuser/login.json" \
  -H "Authorization: Basic $(echo -n myuser:mypass | base64)" \
  -c cookies.txt
```

## Logout

```
POST /api/2/auth/{username}/logout.json
```

Invalidates the session cookie.

```bash
curl -X POST "http://localhost:3005/api/2/auth/myuser/logout.json" \
  -b cookies.txt
```

## Register

```
POST /api/2/register
```

Create a new account. Behavior depends on the registration mode:

- `open`: always succeeds
- `closed`: returns 403
- `invite`: requires email, sends activation link

**Body**:

```json
{
  "username": "newuser",
  "password": "mypassword",
  "email": "user@example.com"
}
```

**Response**:

```json
{"status": "active", "is_admin": false}
```

Or for invite mode:

```json
{"status": "pending_activation", "message": "Check your email to activate your account"}
```

!!! note
    If no active users exist, registration always succeeds and the first user becomes admin.

## Current user info

```
GET /api/2/me
```

Returns info about the authenticated user.

**Response**:

```json
{
  "username": "myuser",
  "email": "user@example.com",
  "is_admin": true,
  "is_active": true,
  "episode_cache": false,
  "providers": false
}
```

`episode_cache` is `true` when the server's [episode cache](../admin-guide/episode-cache.md) is configured and switched on. The web player uses it to decide whether to prepare episodes through `/api/2/me/cache`.

`providers` is `true` when you can use at least one [provider plugin](../admin-guide/providers.md) that already has podcasts. The web UI then shows its Providers page. See [Provider feeds and feed tokens](#provider-feeds-and-feed-tokens-rpodder-extension).

## Listening progress (rpodder extension)

Used by the web player. Both endpoints require authentication and only ever return the caller's own data.

```
GET /api/2/me/in-progress?limit=20
```

Episodes you started and have not finished ("continue listening"), newest first. For each episode it takes your latest `play` action from any device and keeps it when the position is past 0, more than 30 seconds remain (using the action's `total`, else the episode duration), and the episode was not marked unplayed (`new`) afterwards. `limit` defaults to 20 and is clamped to 1–50.

```
GET /api/2/me/positions?podcast={feed_url}
```

Your latest `play` position for every episode of one podcast, finished or not. An unknown podcast returns `[]`.

**Response** (both):

```json
[
  {
    "podcast_url": "https://example.com/feed.xml",
    "podcast_title": "Example",
    "podcast_logo_url": "https://example.com/logo.png",
    "episode_url": "https://example.com/ep1.mp3",
    "episode_title": "Episode 1",
    "mimetype": "audio/mpeg",
    "position": 1234,
    "total": 3600,
    "timestamp": "2026-10-12T10:00:00",
    "device": "phone"
  }
]
```

Titles are `null` when rpodder only knows the URL (the episode or podcast was first seen in an action upload).

## Subscriptions by podcast (rpodder extension)

```
GET /api/2/me/holdings
GET /api/2/me/holdings?podcast={feed_url}
```

Which of your devices are subscribed to each podcast. The web UI uses it to show subscription state and to pick the devices to unsubscribe. Requires authentication; only your own devices are listed.

A podcast can be known by several URLs (say a `.rss` and a bare variant of the same feed, which rpodder merges once it reads them): one device may have subscribed with one of them and another device with a second. Each entry groups them: `urls` are the URLs your devices subscribed with, `devices` the device ids. With `podcast`, only the podcast that URL is an address of is returned, and the URL is added to `urls`. The URL is normalized and looked up the way subscription uploads look it up, so removing it from the devices listed (`POST /api/2/subscriptions/{username}/{deviceid}.json` with `remove`) unsubscribes every one of them. A URL that is not a podcast address, or a podcast none of your devices holds, returns `[]`.

**Response:**

```json
[
  {
    "urls": ["https://example.com/feed.rss", "https://example.com/feed"],
    "devices": ["phone", "laptop"]
  }
]
```

## Change password

```
POST /api/2/me/password
```

**Body**:

```json
{
  "old_password": "current",
  "new_password": "newpass123"
}
```

`old_password` may be omitted only by a session opened through SSO (SSO-created accounts have a random password nobody knows); otherwise the request returns 403 `{"error": "current password required"}`.

On success every other session of the user is revoked: other browsers and apps that use cookies must log in again. The session making the change stays logged in (with Basic Auth there is none to keep). A pending activation link stays valid.

## Password reset (request)

```
POST /api/2/password-reset
```

**Body**: `{"email": "user@example.com"}`

Always returns 200 (anti-enumeration). Sends email if account exists and SMTP is configured.

## Password reset (confirm)

```
POST /api/2/password-reset/confirm
```

**Body**: `{"token": "token-from-email", "new_password": "newpass123"}`

On success every session of the user is revoked, so all web browsers and apps that use cookies must log in again (Basic Auth clients just use the new password). Reset and activation tokens are single-purpose: sending one as the `sessionid` cookie returns 401.

## HTTPS upgrades

```
GET /api/2/me/upgrades
```

Lists subscriptions that have an HTTPS alternative available.

**Response**:

```json
[
  {
    "http_url": "http://example.com/feed.xml",
    "https_url": "https://example.com/feed.xml",
    "title": "My Podcast"
  }
]
```

## Provider feeds and feed tokens (rpodder extension)

[Provider plugins](../admin-guide/providers.md) serve podcasts from services that need a login. Each provider podcast has an RSS feed on rpodder, which only users with access to that plugin can read.

### Feed tokens

Every user has one feed token: 64 characters of `[0-9a-z]`, created the first time a response needs it. It is stored in plaintext, because rpodder puts it back into URLs. It grants only reading the provider feeds its user can access, and is deleted with the user. A personal feed link is the feed's URL with `?token=<token>`:

```
https://rpodder.example.com/feeds/ilpost/123.xml?token=<token>
```

### The feed

```
GET /feeds/{provider}/{feed}
```

`{feed}` is the podcast's id at the provider followed by `.xml`, percent-encoded. `HEAD` works too. The caller is identified in this order:

1. When the URL has `token`, by the token alone. An unknown token answers `401`, even when the request also carries a session cookie or Basic credentials, so an old link fails visibly.
2. Otherwise by the session cookie, then by HTTP Basic. Basic costs one password hash per request; the token link avoids it.

| Status | Meaning |
|--------|---------|
| `200` | The feed: `Content-Type: application/rss+xml; charset=utf-8`, `Cache-Control: private, max-age=300` and an `ETag` |
| `304` | `If-None-Match` matches the current `ETag` |
| `401` | No credentials, an unknown token, or an inactive user. Carries `WWW-Authenticate: Basic realm="rpodder"` |
| `403` | The user can't use this plugin, or the plugin is unknown or disabled |
| `404` | No such podcast, `{feed}` doesn't end in `.xml`, or `RPODDER_BASE_URL` is not set |

rpodder checks the address first, then the caller (`401`), then access (`403`), then the podcast (`404`), and only then the `ETag`, so a user who lost access gets `403`, never `304`. The body is RSS 2.0 with the iTunes namespace, the same for every user, with no token in it. It lists up to 5000 episodes, newest first and undated ones last.

### Episode audio from a plugin

```
GET /feeds/{provider}/{podcast}/media/{episode}
```

Some plugins download the audio themselves, for episodes without a public link. In their feeds, the enclosure of such an episode points to this route, with your token in the link you got (the feed body itself carries no token: rpodder adds yours to these links when it serves the feed with a token, and the `ETag` then ends in `-t`). The file comes from the [episode cache](../admin-guide/episode-cache.md), which these plugins need. `HEAD` works too, and the caller is identified as for the feed.

| Status | Meaning |
|--------|---------|
| `200` / `206` | The file is in the cache (disk): `Content-Disposition: inline`, `Range` supported. Every user with access gets it |
| `302` | The file is in the cache (S3): `Location` is a presigned URL |
| `503` + `Retry-After: 30` | Not in the cache yet. A `GET` from a user who follows the podcast starts the download; while it runs, the same answer. A `HEAD` never starts one |
| `503` + `Retry-After: 120` | The download could not start: the daily download cap is reached, or the queue is full |
| `503` + `Retry-After: 3600` | The last download failed less than an hour ago |
| `503` | The episode cache is off |
| `401`, `403` | As for the feed |
| `404` | No such podcast or episode, or the file is not in the cache and you don't follow the podcast |

Responses carry `Cache-Control: private`, `private, no-store` for the `503`s.

### Add a page from a plugin's site

```
POST /api/2/me/providers/resolve
{"url": "https://www.youtube.com/@example"}
```

A plugin can declare the sites it handles. When one you can use handles the page's host, it turns the page into a provider podcast, shared like the plugin's other podcasts, and rpodder reads its episodes. The answer gives the feed to subscribe to; the web UI's **Add feed** does this before trying the address as RSS.

```json
{
  "feed_url": "https://rpodder.example.com/feeds/ytdlp/UC123.xml",
  "title": "Example channel",
  "provider": "YouTube",
  "episodes_ready": true
}
```

`feed_url` has no token. `episodes_ready` is `false` when another sync of the plugin was running: the episodes follow. Errors are `{"error": "<code>", "message": "<text>"}`:

| Status | `error` | Meaning |
|--------|---------|---------|
| `404` | `no_provider` | No plugin you can use handles this address, or it is not an http(s) URL. Try it as RSS |
| `422` | `not_resolvable` | The plugin cannot add this page |
| `409` | `provider_full` | The plugin already holds 2000 podcasts |
| `429` | `rate_limited` | More than 20 pages in an hour |
| `502` | `provider_unavailable` | The plugin is not running, or the service refused its credentials (which stops the plugin until the admin saves new settings) |
| `503` | `cache_off` | The plugin downloads the audio itself and the episode cache is off |

### Your provider podcasts

```
GET /api/2/me/providers
```

One entry per plugin you can use that has podcasts, in plugin id order: a summary of its catalogue, with every podcast you follow. Not paged; the catalogue itself is the next route.

```json
[
  {
    "id": "ilpost",
    "name": "Il Post",
    "icon_url": "/api/2/me/providers/ilpost/icon?v=1f2e3d4c5b6a7980",
    "adds_pages": false,
    "total": 81,
    "followed": [
      {
        "url": "https://rpodder.example.com/feeds/ilpost/123.xml",
        "feed_url": "https://rpodder.example.com/feeds/ilpost/123.xml?token=<token>",
        "title": "Example Show",
        "description": "…",
        "author": "Example Author",
        "logo_url": "https://example.com/cover.jpg",
        "subscribed": true
      }
    ],
    "strip": ["https://example.com/cover.jpg"]
  }
]
```

- `icon_url` is the plugin's icon (below), or `null` when it declares none or is not installed any more.
- `adds_pages` is `true` when the plugin turns page addresses into podcasts (`POST /api/2/me/providers/resolve`).
- `total` counts the catalogue; `followed` lists the podcasts one of your devices holds, whichever of the two URLs it subscribed with, in catalogue order.
- `strip` holds up to 7 cover URLs from the start of the catalogue.
- `url` is the feed's address without a token: use it to subscribe or to open the podcast. `feed_url` is your personal link, for podcast apps. `author` and `logo_url` may be `null`.

The list is empty while provider feeds are off (no `RPODDER_BASE_URL`).

### A provider's catalogue

```
GET /api/2/me/providers/{id}/podcasts?offset=0&limit=20&q=
```

A page of one plugin's podcasts in catalogue order: titles filed under "#" first, then A to Z, ignoring a leading "the", "a" or "an", case and accents.

- `limit` is 20 by default, at most 100; `offset` starts at 0.
- `q` keeps the podcasts whose title or author contains it, ignoring case; it is cut at 200 characters.

```json
{
  "total": 81,
  "matched": 81,
  "offset": 0,
  "limit": 20,
  "podcasts": [
    {
      "url": "https://rpodder.example.com/feeds/ilpost/123.xml",
      "feed_url": "https://rpodder.example.com/feeds/ilpost/123.xml?token=<token>",
      "title": "Example Show",
      "author": "Example Author",
      "logo_url": "https://example.com/cover.jpg",
      "subscribed": false,
      "letter": "E"
    }
  ],
  "letters": [{ "letter": "#", "offset": 0 }, { "letter": "A", "offset": 3 }]
}
```

`matched` counts the podcasts that match `q` (all of them without it); `letters` gives the offset where each letter starts among them. A plugin you can't use, an unknown id and provider feeds turned off all answer `404`.

### A provider's icon

```
GET /api/2/me/providers/{id}/icon
```

The PNG or WebP the plugin declares, with `Cache-Control: private, max-age=31536000, immutable` and `X-Content-Type-Options: nosniff`. The `?v=` of `icon_url` changes with the image, so a new icon gets a new URL; the route ignores it. `404` with an empty body when the plugin declares no icon, is not installed, or you can't use it.

### Reset your feed token

```
POST /api/2/me/feed-token
```

Replaces your token and returns `{"token": "<token>"}`. Every link with the old token answers `401` from then on. Apps don't learn the new link by syncing: add each feed again with its new link, then remove the old one.

### Feed links in sync requests and responses

The database keeps one URL per provider podcast, without a token.

- **Uploads.** Subscription changes, full subscription lists, episode actions and chapters may name a provider feed with or without a token: rpodder strips the token. Stripping it is never reported in `update_urls`, so a client keeps the link it has. An item that names a provider podcast you can't use, or one that doesn't exist, is dropped silently and the request still succeeds. Uploads never create provider podcasts or their episodes. Public podcast lists never hold provider feeds.
- **Removing an old link.** A `remove` of a provider feed link whose token is not your current one (an old link after a reset) is ignored, so re-adding the feed with the new link and removing the old one keeps the subscription, in either order. To unsubscribe, remove the URL without a token, as the web UI does, or the current link.
- **Downloads.** The gpodder sync outputs add your own token to provider feed URLs: `GET /subscriptions/{username}/{deviceid}.{format}`, `GET /subscriptions/{username}.{format}` (json, txt and opml), `GET /api/2/subscriptions/{username}/{deviceid}.json`, `GET /api/2/updates/{username}/{deviceid}.json` (`add`, `remove` and the `podcast` of each action) and `GET /api/2/episodes/{username}.json` (the `podcast` of each action). A response that holds no provider feed reads no token and creates none.
- **`X-Rpodder-Canonical-Feeds: 1`.** With this request header, the outputs above return provider feed URLs without a token. The web UI sends it on every request. It can only remove a token from a response, never grant anything.
- **Web UI endpoints** always return the URL without a token: in-progress, positions, holdings, `/api/2/me/upgrades`, the history, and the `url` of `/api/2/me/providers`. `podcast.json`, `episodes.json` and `episode.json` asked with a tokened provider feed URL return it without the token; any other URL is echoed as sent.
- Episode actions keep the podcast URL they were uploaded with. After a provider plugin took over an episode from another private feed, the action's `podcast` is still that feed's URL.

## SSO

```
GET /auth/sso/login      → redirects to OIDC provider
GET /auth/sso/callback   → handles OAuth callback
GET /auth/sso/info       → returns SSO configuration status
```

`/auth/sso/login` sets a short-lived `rpodder_sso_state` cookie (10 minutes, path `/auth/sso`) holding the `state` sent to the provider and the login's PKCE verifier. The authorization request carries `code_challenge` (S256) and a `nonce`. The callback returns 400 unless the provider echoes the same `state`, so a login must finish in the browser that started it. With two login tabs open at once, only the most recent one completes. When `RPODDER_BASE_URL` is set and the login starts on another host (for example the LAN IP), `/auth/sso/login` first redirects to `{BASE_URL}/auth/sso/login?canonical=1`, so the cookie lives on the host the provider returns to. If the provider reports an error instead of a code (the user denied access), the callback returns 401.

The callback sends the verifier with the code and requires an ID token in the token response. It returns 401 unless the token's `iss` is the provider's issuer, its `aud` holds the client id, it has not expired (60 seconds of leeway) and its `nonce` matches; the signature is not checked, as OIDC allows for a token received straight from the token endpoint over TLS. Claims come from the userinfo endpoint when the provider has one, and its `sub` must equal the ID token's (otherwise 401). The account is the one linked to that `sub`. A first SSO login creates the account, or links an existing account with the same name only when the browser holds a session of that account, or the account is active and in its SSO grace (set at the upgrade to 2026.12: until its latest SSO session from before would expire). Otherwise the callback returns 403 with a page that asks the user to sign in with the password and use SSO again. See [SSO](../admin-guide/sso.md#accounts-and-identities).
