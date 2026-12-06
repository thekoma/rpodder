# Provider Plugins

Some services publish podcasts only to logged-in subscribers. A provider plugin logs in to such a service with an account you configure, lists its podcasts and episodes, and rpodder serves each podcast as an RSS feed to the users you allow. Users subscribe in the web UI, or paste their personal feed link into any podcast app.

rpodder ships one plugin, **Il Post** (`ilpost`), compiled in. Other plugins are executable files: rpodder starts them when it starts and talks to them over their standard input and output, so adding one needs no rebuild. You can install one from a GitHub release, or put the file in the providers directory yourself.

Builds made with `--no-default-features` don't include Il Post. External plugins still work in them.

## Before you start

- **Set `RPODDER_BASE_URL`** to the address your users and their apps reach rpodder at, for example `https://rpodder.example.com`. Feed links are built from it. Without it, plugins load and can be configured, but nothing is synced and `/feeds/…` answers 404. The Providers section of the Admin page says so.
- **Choose that address for good.** Once provider podcasts exist, rpodder refuses to start if it changes. See [Keeping the address stable](#keeping-the-address-stable).
- **Run one rpodder process per database.** See [One rpodder per database](#one-rpodder-per-database).

## Responsibility

rpodder does not distribute, review or recommend third-party plugins, and keeps no list of them. You install a plugin yourself, from a repository you name. The install form asks you to confirm that you do so at your own risk, and that you are responsible for the terms of the service the plugin connects to.

- A plugin uses one account, the one you enter, for every user you give access to. Whether the service's terms allow that depends on who your instance serves: a household, a group of friends, or the public. That decision is yours. rpodder has no per-user credentials.
- A plugin's settings, passwords included, are stored in plaintext in the database. Anyone who can read the database can read them, as they can already read every session and password hash. They are never logged, never returned by the API and never put in a process environment.

### Plugins run as rpodder's user

An external plugin is an ordinary process running as the same operating-system user as rpodder. It can read anything rpodder can read, the SQLite database file included. This is the model Home Assistant uses for custom integrations. Install only plugins you trust.

rpodder starts each plugin with an empty environment, plus:

- `PATH=/usr/local/bin:/usr/bin:/bin` and `LANG=C.UTF-8`;
- `HOME` and `TMPDIR`, set to the plugin's own state directory, which is also its working directory;
- `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and their lowercase forms, `SSL_CERT_FILE`, `SSL_CERT_DIR` and `TZ`, when rpodder has them.

The database URL, the S3 keys and the OAuth secret therefore never reach a plugin through its environment. This prevents casual leaks. It is not a sandbox.

The SHA-256 check of a GitHub download (see [From GitHub](#from-github)) proves that the file arrived as GitHub stored it. It does not prove who built it.

## Configuring a plugin

Server settings (the gear in the top bar) has a **Providers** section, above the Users list, with one card per plugin. A card shows the plugin's name, id, version and origin (built in, a file in the providers directory, or a GitHub repository), whether it is enabled, who can use it, its health and its last sync.

1. Fill in the settings. The form comes from the plugin: Il Post asks for an email and a password. Required settings are marked. Passwords and other secrets are write-only: once saved, the field stays empty and says the value is saved. Leave it empty to keep the stored value.
2. Choose who can use the plugin (see [Access](#access)).
3. Turn on **Enabled** and save. The first sync starts at once and reads every episode. The card shows that it is syncing, then the result.

On an enabled plugin, saving changed settings starts a sync too. Saving only the access list does not. **Sync now** reads every episode again, so it also picks up changes to old episodes.

A plugin can declare these kinds of setting: text, secret, number, switch, a choice from a list, a list of text lines (one item per line, such as channel addresses), and a multi-line secret (such as an exported cookies file), which is write-only like the other secrets.

### Health and last sync

| Health | Meaning | What rpodder does |
|--------|---------|-------------------|
| OK | The login works | Syncs every 30 minutes |
| Credentials rejected | The service refused the account, at a sync, a download or an Add feed | Stops this plugin (syncs, downloads and Add feed) until you change its settings, enable it again or press **Sync now**, so repeated attempts don't get the account locked |
| Rate limited, Blocked | The service refused the requests | Ends that sync; the next one, 30 minutes later, tries again. Downloads ahead (see [Episodes the plugin downloads](#episodes-the-plugin-downloads)) wait for it |
| Timed out | The plugin didn't answer within 5 minutes (10 seconds when it starts) | Stops the plugin and ends that sync; the next call starts the plugin again |
| Plugin crashed | The plugin exited, or sent something rpodder can't read | The same |
| Error | The login check failed for another reason | Ends that sync; the next one tries again |

An error on a single podcast leaves the health as it is. The card shows it as the error of the last sync, and that podcast is read again in the next sync.

The card also shows how many podcasts the plugin has, when it last synced, the first error of that sync, and what the sync skipped: episodes that another podcast already has, episodes without audio, and podcasts with an invalid id. For an external plugin it shows whether the process is running, and its last error when it is down.

### After a plugin update

rpodder stores each plugin's version, the version of its settings form, and the settings. Each time a plugin is registered (at startup, after an install or an update, and when **Remove** brings a built-in back):

- settings the plugin no longer declares are deleted, and so are stored values that no longer fit their setting;
- new settings take their default;
- a new required setting without a default disables the plugin, if it was enabled. The card shows a warning that names the setting, and the log says `provider <id> disabled after an update: <detail>`. Fill in the setting, turn **Enabled** back on and save.

Deleted settings are not kept. A setting the plugin renamed loses its value, and you enter it again.

### A missing plugin

When a plugin's file is gone (removed by hand, say), its card says that the plugin is not loaded. Its podcasts and feeds stay, and the feeds keep serving the episodes already stored, but nothing updates until the plugin is back. Only **Enabled** (off) and the access list can be changed.

## Access

Each plugin is open to **all users** or to **only these users**, a list you choose. A user can use a plugin's podcasts when all of these hold:

- the plugin is enabled;
- the user's account is active;
- the plugin is open to all users, or the user is on its list.

**Administrators have no exception.** An administrator who wants to read a plugin's podcasts adds themselves to the list, or opens the plugin to all users. The admin pages and the admin API are not affected.

Switching to "all users" keeps the list. It applies again when you switch back.

For a user without access:

- the plugin's podcasts don't appear: their pages answer "not found", and they are never in the public directory, search, toplist, tags or suggestions;
- the feed answers 403 Forbidden;
- subscription, episode-action and chapter uploads that name the podcasts, or their episodes, are dropped without an error.

A user who loses access keeps the subscriptions already stored, so their apps still list them, but the feeds answer 403 and the pages "not found".

Users see a **Providers** item in the navigation once they can use at least one plugin that has podcasts, that is after its first sync. See [Web interface](../user-guide/web-ui.md#providers).

## Feed links

Each user has a personal link for every provider podcast:

```
https://rpodder.example.com/feeds/ilpost/123.xml?token=<token>
```

The token is 64 random lowercase letters and digits, one per user. It grants reading only the provider feeds that user can access, nothing else in the account. Users copy their links from the **Providers** page. Apps that sync through the gpodder API (AntennaPod, Kasts) receive them on their own, with their user's token, also for podcasts subscribed in the web UI. rpodder never stores the token a client uploads: it keeps one address per podcast and adds each user's own token on the way out.

### Copy links from the Providers page

rpodder recognises its own feeds only under `RPODDER_BASE_URL`. A link typed by hand with another host name, a LAN address or the other scheme (`http` instead of `https`) is an ordinary feed to rpodder: it fetches it like any feed, is refused by itself, and the podcast stays empty. Tell users to copy links from the Providers page.

### Why the token link and not Basic auth

A feed link without a token answers 401 with a Basic challenge. Apps such as AntennaPod and gPodder can then send the user's rpodder username and password, and the feed works. The token link is still the one to use:

- it works in every app, including apps that can't send credentials;
- with Basic, every poll of every feed costs rpodder one password hash; a token is a database lookup;
- the token grants reading feeds only, while Basic sends the account password with every poll.

### Tokens in proxy logs

rpodder logs only the method and path of a request, never its query string, so tokens never reach its logs. A reverse proxy in front of rpodder may log full URLs, query strings included, and with them the tokens. Configure it not to log query strings for `/feeds/`, or keep its logs as private as the database. Apps that use Basic auth avoid the problem, at the cost above.

### Resetting a feed link

A user can reset their link on the Providers page, for example after sharing it by mistake. Every old link of that user then answers 401. Syncing does not tell apps the new link, so in each app the user adds the feed again with the new link, then removes the old one.

Removing only the old link in an app keeps the subscription in rpodder, because rpodder can't tell it from the second half of a re-add. To stop following a feed, the user unsubscribes in the web UI. A device that later downloads all subscriptions again (a new device, say) receives the new link, and may show it next to the old one until the old one is removed.

## Installing plugins

### From GitHub

In the Providers section, **Install from GitHub** takes a repository as `owner/repo`, and your confirmation (see [Responsibility](#responsibility)). rpodder then:

1. reads the repository's latest release through the GitHub API;
2. picks the asset named `<repo>-<os>-<arch>`, with the names Rust uses for the system and the processor: for the repository `owner/rpodder-provider-example`, `rpodder-provider-example-linux-x86_64` or `rpodder-provider-example-linux-aarch64`;
3. downloads it over HTTPS from GitHub, at most 100 MiB, and checks it against the SHA-256 digest GitHub publishes for the asset;
4. starts it once to read its id, name and version, then stops it;
5. moves it into the providers directory, as a file named after the plugin's id, starts it and registers it.

If step 4 fails, nothing is replaced. Plugin authors publish statically linked (musl) binaries for amd64 and arm64, as the SDK asks, so one file runs on any Linux host. Only public repositories are supported. The download goes through `HTTPS_PROXY` when it is set.

| Problem | What the form shows |
|---------|--------------------|
| No release | That the release was not found |
| No asset for this system, or one over 100 MiB | The name of the expected asset |
| An asset uploaded before June 2025, which has no digest | The release asset has no SHA-256 digest; upload it again |
| The download doesn't match the digest | Checksum mismatch, nothing installed |
| The file doesn't start, or isn't a valid plugin | Incompatible plugin, with the reason |
| GitHub's rate limit | GitHub rate limit reached; set a GitHub token |
| GitHub refuses the token | GitHub refused the token; check the token in Server settings or `RPODDER_GITHUB_TOKEN` |
| The providers directory isn't writable, or is mounted `noexec` | Cannot write the plugin file, or cannot start the plugin |

**Replacing a built-in.** A plugin whose id is a built-in's (an `ilpost` plugin from GitHub, say) replaces the built-in after you confirm. Settings the new plugin does not declare are deleted. Removing it later brings the built-in back.

**Conflicts.** The install is refused when the plugin's id is already installed from another repository or provided by a file you placed yourself, or when a file named like the id is already in the providers directory. Remove or rename it first. Installing the same repository again counts as an update.

**Updates.** rpodder checks each installed repository for a new release every `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS` hours (12 by default), the first time a minute after it starts. The card then offers the new version with an **Update** button. **Check for updates**, at the top of the section, checks now and says how many plugins it checked, how many have an update, and which could not be checked and why. An update must have the same id. **Update** and **Remove** don't interrupt a sync: while one runs, they answer that the plugin is syncing, and you try again a few minutes later. An update that can't start is caught before anything is replaced, and the old version keeps running.

**GitHub token.** Anonymous calls to the GitHub API have a low rate limit. To raise it, set `RPODDER_GITHUB_TOKEN`, or save a token in the Providers section; a saved token takes the place of the variable, and **Clear** goes back to it. A token without any permission is enough. It is write-only: the page only says where the active token comes from. rpodder sends it to the GitHub API only, never with the downloads.

### By hand

Copy an executable file into the providers directory and restart rpodder. At startup rpodder loads every regular file there that has an execute bit and whose name doesn't start with `.`. A file that fails is skipped with `provider file skipped: <name>: <error>` in the log, and gets no card.

- A file with the same id as a built-in replaces it, with a warning in the log.
- When two files have the same id, the first by file name is loaded and the other is skipped.
- Each plugin gets its own state directory, `.state/<file name>/` in the providers directory: its working directory, `HOME` and `TMPDIR`.
- Names starting with `.` are reserved: `.state/`, and the `.download-*` files of an install in progress, which rpodder deletes at startup.
- If you replace a plugin's file while rpodder runs, the running process keeps the old version. When rpodder next has to start the plugin again (after a crash, say) and finds another version, it stops it, and the card says that the plugin file changed. Restart rpodder, or use **Update** for a plugin installed from GitHub. A new version is only taken at startup or through **Update**, so its settings are always checked first.

Each line a plugin writes to its standard error is logged at `info`, with the target `rpodder::provider` and the field `plugin=<file name>`, cut to 1000 bytes. The default log filter shows them.

### Removing plugins you don't use

Every external plugin that loaded runs from startup to shutdown, even while disabled, typically with 5 to 15 MB of memory each. Remove the ones you don't use. **Remove** on a card stops the plugin and deletes its file and its state directory. Its podcasts and feeds stay, but stop updating.

A built-in plugin can't be removed; disable it instead. Removing a plugin that replaced a built-in brings the built-in back, with its settings checked as [after an update](#after-a-plugin-update).

## The providers directory

`RPODDER_PROVIDERS_DIR`, `./data/providers` by default, holds the external plugin files and their state. rpodder creates it at startup when it is missing. It must be writable by rpodder and allow running files (not mounted `noexec`). Built-in plugins don't use it.

Keep it on persistent storage, or plugins you installed disappear when the container is recreated:

| Setup | Directory | Kept on |
|-------|-----------|---------|
| Docker image | `/app/data/providers`, created by the image and owned by the `rpodder` user | A volume at `/app/data` or `/app/data/providers` |
| Compose, `sqlite` profile | `/app/data/providers` | The `sqlite-data` volume, mounted at `/app/data` |
| Compose, `release` profile | `/app/data/providers` | The `providers-data` volume |
| Helm chart | `/app/data/providers` (the chart sets `RPODDER_PROVIDERS_DIR`) | The data volume (`persistence.data`), or `persistence.plugins` when the data volume is off (PostgreSQL). With neither, installed plugins are lost at every restart |
| systemd (`config/rpodder.service`) | `/var/lib/rpodder/data/providers`: the default, relative to `WorkingDirectory=/var/lib/rpodder` | `/var/lib/rpodder` |

**systemd.** The unit runs with `ProtectSystem=strict` and `ReadWritePaths=/var/lib/rpodder`, so rpodder can write only under `/var/lib/rpodder`. A custom `RPODDER_PROVIDERS_DIR` must sit inside it, or be added to `ReadWritePaths=`.

### On the Status page

The **Provider plugins** row of [Server Status](server-status.md#provider-plugins) has a lamp for the plugins as a whole. It turns **Failing** with "Not loaded: …" when a plugin installed from GitHub is enabled but did not load at start-up. On Kubernetes this usually means the plugin file was lost with the container: keep the data volume on, or turn on `persistence.plugins` when the data volume is off, then install the plugin again. Both Compose setups already keep the directory on a volume, so there "Not loaded" means a plugin that no longer starts: its card in Server settings says why and offers **Update**.

The row also checks at start-up that this directory is writable, and lists a volume for it as "Not checked", because the server cannot tell a volume from the container's own disk. Its **How to turn it on** section shows the Helm values that set `RPODDER_BASE_URL`.

## Keeping the address stable

A provider podcast is private only because its feed address sits under `RPODDER_BASE_URL`. If that address changed while provider podcasts exist, their stored feed addresses would look like ordinary public feeds: the public directory could list them, the feed updater would fetch them, and the audio analysis would use them as evidence for other podcasts. So once provider podcasts exist, `rpodder serve` refuses to start, before it listens, when `RPODDER_BASE_URL` is empty or differs from the address they were created under. The log says:

```
rpodder cannot start: provider podcasts were created for https://old.example.com, but RPODDER_BASE_URL is now https://rpodder.example.com. Their feed URLs would no longer be recognised as private, so they could appear in the public directory. To fix it, either set RPODDER_BASE_URL back to https://old.example.com, or move the provider feeds to the new address with "rpodder providers rebase" (stop rpodder first; podcast apps must add the feeds again). See docs/src/admin-guide/providers.md.
```

When the variable is unset or invalid, the message says `RPODDER_BASE_URL is empty or invalid` instead.

- **Under systemd**, `Restart=on-failure` in `config/rpodder.service` restarts rpodder every 5 seconds, and the journal shows the same line each time, until the address is fixed.
- **On Kubernetes**, the pod goes into `CrashLoopBackOff`, and its log shows the line.

To get out, set `RPODDER_BASE_URL` back to the old address, or move the feeds with `rpodder providers rebase` (below).

**Fix the address before you run any other subcommand.** Only `rpodder serve` checks it. Other subcommands, such as `rpodder analysis recompute`, run with whatever address is set, and with a wrong one they treat provider podcasts as public.

### Moving to a new address

`rpodder providers rebase` moves the provider feeds from the old address to the current `RPODDER_BASE_URL`. It rewrites the provider podcasts' feed addresses, and the same addresses in subscriptions, subscription changes and episode actions. Episode audio links, play history and everything else stay as they are.

1. Stop rpodder. The command can't tell whether a server is running. A running server keeps the old address in memory, so until it restarts it would treat the rewritten addresses as public feeds: listed in the directory, fetched by the feed updater, and used as analysis evidence.
2. Set `RPODDER_BASE_URL` to the new address.
3. Run `rpodder providers rebase`. This is a dry run: it prints the old and the new address and how many podcasts, subscriptions, subscription changes and episode actions would change, then `run again with --yes to apply`. Nothing changes.
4. Run `rpodder providers rebase --yes`. It prints what it changed.
5. Start rpodder.

Like `serve`, the command runs the database migrations first when `RPODDER_RUN_MIGRATIONS` is on. It prints `nothing to move` when there are no provider podcasts, and `already at <address>` when they already use the new address.

With Docker Compose, stop the service, set the new address in its `environment:` (the shipped `rpodder-sqlite` service has no `RPODDER_BASE_URL`, so edit `docker-compose.yml` or add an override file), and run the command in a one-off container with the same image and volume (the image's entry point is `rpodder`):

```bash
docker compose --profile sqlite stop rpodder-sqlite
docker compose --profile sqlite run --rm rpodder-sqlite providers rebase
docker compose --profile sqlite run --rm rpodder-sqlite providers rebase --yes
docker compose --profile sqlite up -d rpodder-sqlite
```

On Kubernetes, scale the deployment to 0 first, and run the command in a one-off pod with the same image, environment and volume.

**Old app links after a rebase.** Podcast apps keep the old links, which stop working. Users add the feeds again from the Providers page, as after a link reset, and remove the old ones. rpodder doesn't move apps to the new links. Until a user does this, two things can happen, and neither is a bug:

- The app's next sync may upload the old link. It is no longer one of rpodder's own feeds, so rpodder stores it as an ordinary podcast: private because of its `?token=`, never fetched, and listed nowhere.
- An app that uploads its whole subscription list at once drops the moved subscription from that device in that step, because its list no longer holds the new address. The user subscribes again from the Providers page, or adds the new link to the app.

**When the command stops.** It changes nothing and exits with an error when:

- `RPODDER_BASE_URL` is empty or invalid;
- a stored feed address doesn't share the old address of the others, or doesn't have the shape of a provider feed. The message names the podcast id;
- `podcast <id> cannot move: podcast <other id> already has the new URL`. This is rare: it happens only if a client once sent that exact new address, without a token, while it was not one of rpodder's own feeds, so an ordinary podcast holds it. Removing that podcast is a manual step: rpodder has no route or command that deletes a podcast. Back up the database, run `DELETE FROM podcasts WHERE id = '<other id>';` (its subscriptions, episodes and other rows go with it), and run the command again. In the `sqlite3` shell, run `PRAGMA foreign_keys = ON;` first: the shell starts with foreign keys off and would leave orphaned rows.

## Turning providers off

Disable the plugins and leave `RPODDER_BASE_URL` as it is. The provider podcasts stay private, their feeds answer 403, and nothing is synced. Then [remove the plugins](#removing-plugins-you-dont-use) you no longer need, since each one stays resident while it is loaded.

There is no way to delete provider podcasts yet, so the startup check stays in force: keep the address, or move it with `rpodder providers rebase`.

## One rpodder per database

Run exactly one rpodder process against a database that uses providers. Two processes would run two sync loops, log in to each service twice per cycle, and each hold their own plugin files.

The Helm chart sets `replicas: 1` and `strategy: Recreate`; keep both, so a rollout stops the old pod before it starts the new one. Do the same with your own manifests.

## Moving from ilpostapi

If your users followed Il Post podcasts through ilpostapi feeds (private feeds with a token in the address), the Il Post plugin takes their episodes over:

- When the plugin syncs a podcast, each episode whose audio link rpodder already holds under a private feed moves to the plugin's podcast, with its play history, episode actions, fingerprints, analysis and cached file. Episodes of public podcasts never move; the card counts them as skipped.
- Users subscribe to the plugin's podcasts from the Providers page, add the new links to their apps, then unsubscribe from the old ilpostapi feeds in the web UI and in their apps. rpodder doesn't remove those subscriptions itself.
- Episode actions keep the feed address they were uploaded with, the old ilpostapi one. A download of episode actions filtered with `?podcast=` on the old address no longer returns the moved episodes; a download without the filter, as AntennaPod and Kasts make it, still does.
- A user without access to the plugin keeps their past plays of moved episodes in their history, shown with the plugin's titles, but can't record new plays or chapters for them, and no longer sees them on the old podcast's page in the web UI. Their podcast apps read the old feed from ilpostapi directly and are not affected.
- An ilpostapi feed added after the plugin has synced shows no episodes in rpodder, because the plugin's podcast already has them. Podcast apps read that feed directly and are not affected.
- The old podcast's episode count stays too high until its feed is read again.
- An episode that was being analysed while it moved may keep part of that analysis under the old podcast. `rpodder analysis reanalyse --podcast <provider feed address>` analyses the plugin's podcast again.

Once no app uses the old feeds, ilpostapi can be stopped.

## How syncing works

- The sync runs every 30 minutes, the first time 30 seconds after startup, and only when `RPODDER_BASE_URL` is set.
- For each enabled plugin it checks the login, lists the podcasts (at most 2000 per plugin), and reads the episodes of each podcast that is due: one never read, one with subscribers last read more than 25 minutes ago, or any podcast last read more than 24 hours ago.
- The first read of each podcast on each UTC day, **Sync now**, and enabling a plugin read every episode, so changes to old episodes are picked up. The other reads take recent episodes only.
- Episodes without an audio link are skipped and counted, unless the plugin downloads the audio itself and the episode cache is on (see [Episodes the plugin downloads](#episodes-the-plugin-downloads)). Each feed lists up to 5000 episodes, newest first.
- A podcast a user added from **Add feed** is read even when the plugin does not list it, as long as someone follows it.
- Podcasts and episodes a service stops listing are kept, and their feeds keep serving them.
- The background feed updater never fetches provider podcasts: the sync alone keeps them up to date.

## Episodes the plugin downloads

Some plugins have no public audio link for their episodes (a YouTube channel, say): the plugin downloads the audio itself. rpodder keeps those files in the [episode cache](episode-cache.md), so these plugins need it on (`RPODDER_CACHE_BACKEND` set to `disk` or `s3`). With the cache off, their episodes are skipped as for any episode without audio.

- In the feed, the audio link of such an episode points to rpodder: `https://rpodder.example.com/feeds/<plugin>/<podcast>/media/<episode>?token=<token>`. Podcast apps receive it with their user's token, like the feed link.
- The first request for an episode that is not in the cache yet starts its download, when the user follows the podcast, and answers `503` with `Retry-After: 30`; apps try again later. Once the file is in the cache, every user with access plays it, and the web player plays it like any cached episode.
- rpodder downloads the newest episodes of every followed podcast ahead, one at a time, while the cache has nothing else to download: 3 per podcast by default, set with `RPODDER_CACHE_PREFETCH_EPISODES` or in **Settings → Server** (0 = only when someone plays them). These downloads count toward the daily download cap of the audio analysis (`RPODDER_ANALYSIS_DAILY_MB`); downloads for a listener don't.
- The files follow the cache's rules: the size limit of an episode (`RPODDER_ANALYSIS_MAX_EPISODE_MB`), the retention and the size cap. A downloaded-ahead episode nobody plays is deleted at the end of the retention, and downloaded again if it is still among the newest. After a failed download, a podcast app is told to come back an hour later.
- These episodes are not analysed for recurring segments yet.

### Adding pages from Add feed

A plugin can declare the sites it handles. When a user pastes the address of a page on one of them (a channel, say) in **Add feed**, the plugin turns it into a podcast, and the user subscribes to it. The podcast is shared like every provider podcast: everyone with access to the plugin can follow it, and the sync keeps it up to date while someone follows it. Each user can add 20 pages an hour, and a plugin holds at most 2000 podcasts. An address no plugin handles is added as an RSS feed, as before.

## Privacy

- Provider podcasts are never in the public directory, search, toplist, tags or suggestions.
- Their fingerprints are never used as evidence for other podcasts. Their segments, skips and cached files are shown only to subscribers who also have access.
- A feed's content is the same for every user and holds no token.
- Tokens never appear in rpodder's logs or in the directory. A reverse proxy may log them; see [Tokens in proxy logs](#tokens-in-proxy-logs).
- Episode audio links are the service's own public links. Podcast apps and the web player load them from the service, as for any feed. The exception is a plugin that downloads the audio itself: its links point to rpodder, carry the user's token like feed links, and the file is served from the episode cache to users with access only.

## Configuration

| Variable | Default | Meaning |
|----------|---------|---------|
| `RPODDER_BASE_URL` | | The public address. Required for provider feeds, and must stay the same once provider podcasts exist |
| `RPODDER_PROVIDERS_DIR` | `./data/providers` (`/app/data/providers` in the Docker image) | External plugin files and their state |
| `RPODDER_PROVIDERS_UPDATE_CHECK_HOURS` | `12` | How often to look for new releases of plugins installed from GitHub, in hours (1 to 168) |
| `RPODDER_PROVIDERS_GITHUB_API` | `https://api.github.com` | The GitHub API the installer calls. Meant for tests |
| `RPODDER_GITHUB_TOKEN` | | Optional GitHub token for installs and update checks; a token saved in the Providers section takes its place |
| `RPODDER_CACHE_PREFETCH_EPISODES` | `3` | Newest episodes of each followed podcast downloaded ahead, for plugins that download the audio themselves (0 to 50). Editable in **Settings → Server** |

The same options are available in the TOML file in lower case (`providers_dir`, and so on). Only `RPODDER_CACHE_PREFETCH_EPISODES` can be changed in **Settings → Server**, and the GitHub token: a token saved in the Providers section takes the place of `RPODDER_GITHUB_TOKEN`. See [Configuration](../getting-started/configuration.md#provider-plugins) and the [Admin API](../api/admin.md#provider-plugins).

## Writing a plugin

A plugin is any executable that reads JSON-RPC 2.0 requests, one per line, on its standard input, and writes one reply per line on its standard output. The calls rpodder makes are `describe`, `check`, `podcasts` and `episodes`, and two optional ones: `media`, which writes an episode's audio to a file rpodder names, for episodes without a public audio link, and `resolve`, which turns a page address on one of the sites the plugin declares into a podcast. rpodder runs these two on a separate process of the plugin, started for that call only. Without `media`, episodes without a public audio link are skipped. The Rust crate `rpodder-provider-sdk` implements the protocol, and its README documents the contract and the release asset names. A plugin can be written in any language: the test plugin `tests/docker/fake-provider.sh` is a shell script. A plugin must never print credentials, tokens or private links, since its standard error goes to rpodder's log.

## Failure modes

| What happens | What you see |
|--------------|--------------|
| A plugin file fails at startup | No card; `provider file skipped: <name>: <error>` in the log |
| A plugin hangs or crashes | The card shows the process down with its last error, and the health "Timed out" or "Plugin crashed". That plugin's sync ends; the next call starts it again |
| A plugin's file was replaced while rpodder runs | The card shows the process down: the plugin file changed; restart rpodder or use **Update** |
| Wrong credentials | "Credentials rejected". The plugin is paused until you change its settings, enable it again or press **Sync now** |
| The service limits or blocks the account | "Rate limited" or "Blocked". The next sync tries again |
| A plugin update adds a required setting | The plugin is disabled, with a warning on its card and in the log |
| A plugin's file was removed by hand | "Plugin not loaded". Its feeds keep serving the stored episodes |
| `RPODDER_BASE_URL` is empty | A notice in the Providers section; no sync; `/feeds/…` answers 404 |
| `RPODDER_BASE_URL` changed or emptied while provider podcasts exist | rpodder refuses to start; the log names the old address and both fixes |
| An update that can't start | Caught before anything is replaced; the old version keeps running |
| **Update** or **Remove** during a sync | The plugin is syncing; try again in a few minutes |
| A feed link with another host name | The podcast stays empty in rpodder |
| A feed fetched without a token, with an old or unknown token, or by an inactive user | 401: the app asks for credentials |
| A user without access fetches a feed | 403 |
| A plugin that downloads the audio itself, with the episode cache off | Its episodes are skipped; Add feed says the episode cache is off |
| An episode's audio is not in the cache yet | Podcast apps get 503 with `Retry-After`; the download starts when a follower asks for it |
| A download fails | 503 for an hour, then the next request tries again |
