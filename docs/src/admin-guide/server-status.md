# Server Status

**Status** is the page where an administrator sees which optional features of the server are on, what each one needs, and how to turn one on. It is at `/status`, in the top bar for administrators only. The old `/admin` address redirects to it.

Server settings sit behind the gear in the top bar (`/settings`). Its **Images** section shows where the [image cache](images.md) keeps covers, the space they use and its two limits. Your own settings (profile, theme, web player, export, password) are under **Account** (`/account`).

## What the page shows

The top card is the core of the server:

- the version and build, and the database (the file path for SQLite; PostgreSQL shows no path, because its address holds credentials);
- the feed updater, with **Refresh all feeds**;
- totals: users, devices, subscriptions, podcasts and episode actions.

Below it, the features come in four groups, one row each:

| Group | Features |
|-------|----------|
| Audio | Episode cache, Audio analysis |
| Access | Single sign-on, Email (SMTP), Registration, Public directory |
| Integrations | Podcast Index search, Provider plugins |
| Operations | Metrics, Web UI |

A row has a lamp, a one-line reason (with "· 3 min ago" when the state has a start time), and a list of what the feature needs. "Needs" lines must be met for the feature to work. "Better with" lines are optional. A row can also have:

- a **Settings** link, to the feature's section in Server settings (Episode cache, Audio analysis and Provider plugins);
- a **Test** button, for features that talk to something outside rpodder (see [The Test button](#the-test-button));
- a **How to turn it on**, **How to change it** or **How to fix it** section with [recipes](#recipes).

A feature that is switched off is a compact row. Its requirements are inside **How to turn it on**. A feature that the build doesn't contain shows "Not in this build", with no Test and no recipe.

## Lamp states

| Lamp | Meaning |
|------|---------|
| Off | The feature isn't configured, or is switched off. Nothing is wrong. |
| On | The feature is configured and nothing needs doing. |
| Attention | The feature works or can work, but something wants a look. |
| Failing | The feature is configured and doesn't work. |
| Not in this build | The binary was built without the feature (a dashed border). |

Colour is never the only signal: every lamp has a glyph and a word.

**Attention** means a condition you can fix at your own pace. Examples:

- the episode cache is low on disk space ("Low disk space: 1.4 GB free, margin 2.0 GB"), or deleted copies for space in the last 24 hours;
- the daily analysis download cap is reached ("resumes at 00:00 UTC");
- a feature is configured but a requirement is missing, such as SSO without a base URL ("Needs a public base URL for the callback (RPODDER_BASE_URL)");
- `RPODDER_REGISTRATION` holds a value that isn't `open`, `closed` or `invite`, so sign-up is open.

**Failing** means there is evidence that the feature doesn't work:

- the cache could not start (its problem is shown, ending "Fix it and restart.");
- storing an episode failed in the last 24 hours;
- the last Test failed (the reason reads "Test: Unreachable", "Test: Rejected" or "Test: Misconfigured").

A failure clears only through evidence: a later Test that passes, or, for the cache, a stored episode. A Test result is kept until the next Test or a restart. A store failure older than 24 hours is ignored, so an idle cache doesn't stay Failing for ever.

!!! note
    When a Test passes but the cache failed at start-up, the lamp stays Failing until you restart. The reason then ends "The Test passes now: restart to apply."

## Provider plugins

The **Provider plugins** row says whether the [provider plugins](providers.md) work. It reads the plugin list and the plugins loaded at start-up, and never calls a plugin.

| Lamp | When | Example reason |
|------|------|----------------|
| Failing | A plugin installed from GitHub is enabled but did not load at start-up, usually because its file was lost with a container that had no volume | "Not loaded: youtube" |
| Off | No plugin is installed, or none is enabled and none has an update notice | "No plugins installed", "Installed, none enabled: Il Post" |
| Attention | A plugin is enabled but `RPODDER_BASE_URL` is not set, so its feeds have no address | "Needs a public base URL for feed links (RPODDER_BASE_URL)" |
| Attention | A plugin wants a look: its last check failed, its process is down, its last sync failed, or an update disabled it until you fill in its settings | "YouTube: Credentials rejected · 12 min ago" |
| On | Plugins are enabled and none needs anything | "Enabled: Il Post, YouTube" |

When several plugins want a look, the reason names the first and counts the rest ("… (+1 more)").

The row lists three requirements:

- **Needs** a public base URL for feed links (`RPODDER_BASE_URL`). Plugin feeds point at rpodder itself, so it needs its own public address.
- **Better with** a writable directory at the plugins path, to install plugins. The server checks it at start-up. The built-in plugins work without it.
- **Better with** a volume holding that directory, so installed plugins survive a restart. The server cannot tell a volume from the container's own disk, so this line always reads "Not checked". [Provider plugins](providers.md#on-the-status-page) says which volume holds them in each deployment.

Plugins have no Test: each plugin's card in Server settings has **Sync now**. The row's **Settings** link opens the Providers section of Server settings.

## The Test button

**Test** checks that a feature can reach what it depends on, with the configuration the server started with. It runs on request only, never in the background, and takes at most 10 seconds. The outcome shows next to the button:

| Outcome | Meaning |
|---------|---------|
| OK | The check passed. The card shows "Last test: OK" and the time. |
| Unreachable | The server could not be reached, or answered with a 5xx error. This can be temporary, so try again. |
| Rejected | The other side refused the credentials or the permissions (for example 401 or 403, or a mail login that fails). For the disk cache: the directory can't be written. |
| Misconfigured | A setting is missing or wrong (an unknown cache backend, an S3 endpoint without a bucket, an issuer whose discovery document lacks the endpoints, a TLS mismatch). |
| Could not check | The Test didn't finish in time. |

Unreachable, Rejected and Misconfigured all make the lamp **Failing**, with "Test: …" as the reason. A later passing Test clears it.

**Could not check** is not a result. It is not recorded, and the lamp stays as it was. The card says "Could not check. Try again."

A Test is available only for a configured feature. It uses the settings from the environment or the configuration file, not the limits edited in Server settings, so a cache that is switched off in Server settings, or that failed to start, can still be tested. Tests exist for the episode cache, single sign-on, email and Podcast Index search.

## What the Test touches

Each Test contacts only a host you configured. Nothing is sent to rpodder's authors, and no Test logs an address, a key or an error text.

| Feature | What it does |
|---------|--------------|
| Episode cache, disk | Creates `RPODDER_CACHE_DIR/tmp` if needed, writes one byte to a file there and deletes it. |
| Episode cache, S3 | Uploads a 1-byte object with `PutObject`, then deletes it with `DeleteObject`. |
| Single sign-on | Requests `<issuer>/.well-known/openid-configuration` and checks that it names an authorization and a token endpoint. No sign-in happens. |
| Email (SMTP) | Connects to `RPODDER_SMTP_HOST`, negotiates TLS as `RPODDER_SMTP_SECURITY` says, logs in when `RPODDER_SMTP_USER` is set, then closes the connection. No message is sent. |
| Podcast Index search | Sends one search for "rpodder" to `api.podcastindex.org`, signed with your key and secret. |

Redirects are not followed, so a 3xx counts as a wrong setting. The requests carry the User-Agent `rpodder/<version>`.

### The S3 probe

The key needs `PutObject` and `DeleteObject` under `episodes/`, which the cache needs anyway. The probe object is named `episodes/.rpodder-probe-<uuid>`, so a policy limited to `episodes/*` passes the Test exactly when it lets the cache work.

If the process stops between the upload and the delete, or the DELETE is refused, one 1-byte object named `episodes/.rpodder-probe-…` stays behind. Nothing removes it, because the cache never lists the bucket. It is safe to delete by hand.

## Recipes

Every feature that can be switched on has a recipe: what to set, in the form you deploy with. The section's title says what it is for: **How to turn it on** for an Off feature, **How to change it** for an On or Attention one, **How to fix it** for a Failing one (open by default).

The episode cache has two recipes, **Disk volume** and **S3 bucket**; the section opens on the one your `RPODDER_CACHE_BACKEND` names. A recipe has up to three tabs, each with a **Copy** button:

- **Helm**: a values file for the [Helm chart](../getting-started/kubernetes.md). It sets the volume, the port or the environment the feature needs. Secrets come from a Kubernetes Secret (`valueFrom.secretKeyRef`), never as plain values.
- **Compose**: for the disk cache only, an override file that adds the cache volume to the [compose setup](../getting-started/docker.md). Everything else for compose goes in the `.env` file that `base.yaml` loads, which is the Env tab.
- **Env**: the `KEY=value` lines. Secret values read `change-me`: replace them. Set them as environment variables, in Helm under `controllers.rpodder.containers.main.env`, or in compose in the `.env` file next to `base.yaml`.

The cache has two recipes, Disk volume and S3 bucket, chosen above the tabs. Web UI has none, because it is a build choice.

After changing the settings, restart rpodder. Then press **Test** on the card, or, for a feature without a Test, wait for the card to turn On.

## The Status badge

The **Status** tab in the top bar shows a brass number: how many features are in Attention or Failing. It is hidden at zero. It is shown to administrators only. On a phone it sits on the account menu instead, because the tab bar has no Status tab. It updates when the page loads, after a Test, and after a save in Server settings. Screen readers hear "1 feature needs attention" or "N features need attention".

## The metric

With the [metrics server](../getting-started/configuration.md#metrics) on, `rpodder_feature_state` reports the same states to Prometheus. Each feature has four series, one per state, and exactly one of them is 1:

```
# HELP rpodder_feature_state State of each feature; exactly one state per feature is 1
# TYPE rpodder_feature_state gauge
rpodder_feature_state{feature="cache",state="off"} 0
rpodder_feature_state{feature="cache",state="on"} 1
rpodder_feature_state{feature="cache",state="attention"} 0
rpodder_feature_state{feature="cache",state="failing"} 0
```

The `feature` label is one of `cache`, `analysis`, `sso`, `email`, `registration`, `directory`, `podcast_index`, `metrics` and `web_ui`. A feature the build doesn't contain reports `off`. To alert on trouble, use `rpodder_feature_state{state="failing"} == 1`, or `state=~"attention|failing"` to match the badge.
