# Episode Cache

By default the web player plays an episode straight from the publisher. With the episode cache on, rpodder keeps one copy of each episode on its own storage and the player plays that copy. It is off by default.

Why you might want it: podcasts that insert different ads for each download (dynamic ad insertion) give the browser and the server different files, so the server can't tell where the segments are in the file you hear. When the player plays the copy rpodder holds, the markers always fit. It also saves a publisher download for every listen after the first.

## What it does

- **One shared copy per episode.** Every user who can reach the episode uses the same file. Nothing is cached per user.
- **Filled two ways.** When a listener plays an episode that isn't cached, rpodder downloads it once and the player starts as soon as the file is stored. When the [audio analysis](audio-analysis.md) downloads an episode (new episodes and the backfill), it keeps its file in the cache too, so the first play of a new episode usually finds it ready.
- **Aligned to the analysed copy.** In the background rpodder compares the cached file with the analysed one, so the markers and skips apply to exactly the file being played.
- **Episodes that can't be analysed, or that didn't come from a feed read, are not cached.** They play from the publisher as before.

Without the audio analysis (a build made with `--no-default-features`), files are still cached and played, but there are no markers.

## Backends

Set `RPODDER_CACHE_BACKEND`:

| Value | Where files go |
|-------|----------------|
| `off` | Nowhere. The default |
| `disk` | `RPODDER_CACHE_DIR` (default `./data/cache`; `/app/data/cache` in the Docker image, inside the data volume). The player gets the file through an authenticated rpodder route |
| `s3` | An S3-compatible bucket. The player gets a presigned link and loads the file from S3 directly |

### S3 setup

1. Create a **private** bucket.
2. Create an access key for it, dedicated to rpodder and limited to that bucket. Don't reuse a key that can reach other buckets.
3. Set:

```bash
RPODDER_CACHE_BACKEND=s3
RPODDER_CACHE_S3_ENDPOINT=https://s3.example.com
RPODDER_CACHE_S3_BUCKET=rpodder-cache
RPODDER_CACHE_S3_REGION=us-east-1
RPODDER_CACHE_S3_ACCESS_KEY=...
RPODDER_CACHE_S3_SECRET_KEY=...
```

Notes:

- rpodder uses path-style addresses (`https://s3.example.com/bucket/key`).
- Presigned links are valid for 6 hours and name one object each. They go to the browser, so the endpoint must be reachable from the browser, over HTTPS when rpodder is served over HTTPS. Using one address for the server and another for the browser isn't supported.
- Keep the secret key in a secret, not in a file in the repository. It is never logged and never returned by an API.
- The **Test** button on the Status page writes and deletes one small object, `episodes/.rpodder-probe-<uuid>`. The key needs `PutObject` and `DeleteObject` under `episodes/`, which the cache needs anyway.
- While a file is being fetched or waiting to be compared, it is also written under `RPODDER_CACHE_DIR/tmp/`, so that directory needs some disk space with the S3 backend too.

If the backend is `s3` and the endpoint, bucket or key is missing, or the cache directory can't be created, rpodder logs an error and runs with the cache off. **Server settings → Episode cache** (the gear in the top bar) says which, and so does the [Status](server-status.md) page, where the cache lamp is Failing.

## Limits and retention

| Setting | Default | Meaning |
|---------|---------|---------|
| `RPODDER_CACHE_RETENTION_DAYS` | `30` | A file not used for this long is deleted (1 to 365) |
| `RPODDER_CACHE_MAX_GB` | `20` | Total size cap in GB (1 to 100000) |
| `RPODDER_CACHE_LOW_SPACE_GB` | `2` | Disk backend only: keep at least this much free on the cache directory's disk; `0` turns it off |

An administrator can change all three in **Server settings → Episode cache** without a restart (see [Configuration](../getting-started/configuration.md#episode-cache)). A change applies at the next cleanup pass: within 15 minutes, or sooner, because a pass also runs after a download finishes and after the analysis adds a file.

Cleanup runs every 15 minutes:

1. Files unused past the retention are deleted, and so are files of episodes that no longer exist.
2. While the total is over the maximum, or the free space is under the low-space threshold, the least recently used files are deleted. A file used in the last 10 minutes is never deleted for space, and at most 20 files are deleted per pass for low space.
3. If anything was deleted for space, **Server settings → Episode cache** shows the last such pass: how many episodes, how much space, and whether the disk is still low. The cache lamp on Status shows Attention for 24 hours after such a pass, and while the disk stays low.

"Used" means a user played it or the analysis used it. An analysed episode enters the cache with its last-used time set to when it was analysed. So when the cache is at its maximum, files listened to long ago go before freshly analysed files that nobody has played yet, and an analysed episode nobody plays is among the first to go. If something other than rpodder fills the disk, low-space cleanup keeps freeing space, 20 files per pass, until the cache is empty.

Space taken by downloads in progress (at most 2 at a time, plus up to 4 files waiting to be compared) isn't counted against the maximum. A single episode is limited by `RPODDER_ANALYSIS_MAX_EPISODE_MB`.

### Sizing the volume

Give the disk cache a volume of its own: `persistence.cache` in the [Helm chart](../getting-started/kubernetes.md#persistence-per-feature), or `cache-disk.yaml` with [compose](../getting-started/docker.md#turning-features-on). Make it `RPODDER_CACHE_MAX_GB` plus 5 GB: the 2 GB low-space margin and 3 GB of headroom for downloads in progress. With the default cap of 20 GB, that is a 25 GB volume. If you raise `RPODDER_CACHE_LOW_SPACE_GB`, add the difference.

With the S3 backend, the cache directory holds only downloads in progress. A few GB is enough; in Kubernetes an `emptyDir` will do.

## In Server settings

**Server settings → Episode cache** (the gear in the top bar, administrators only) shows the backend and where files are (or the problem), a bar of the space used against the maximum, the free disk space and the threshold kept free (disk backend), the number of cached episodes, how many are being prepared, the oldest use, the cleanup warning if there is one, and the form for the three limits with the same ↺ reset as the analysis limits. The cache row on [Status](server-status.md) shows its lamp and the reason, with a link to Server settings.

## Turning it off

The first row of the card, **Play episodes from this server**, switches the cache on and off for everyone, with no restart. When it is off:

- the web player plays every episode from the publisher, and the server stores no new episodes;
- the analysis downloads each episode and decodes it in memory, without keeping it or reading stored files;
- skip markers come from the analysed copy again, so on shows that insert different ads for each listener they may land less exactly.

Stored episodes are not deleted at once. Each one goes `RPODDER_CACHE_RETENTION_DAYS` after its last use, and the maximum size and the free-space threshold keep applying, until the cache is empty. To free the space sooner, lower **Keep unused episodes** (down to 1 day): the next cleanup pass, within 15 minutes, applies it. The bar and the counts show what is left.

Ticking the box again plays what is still stored and keeps new episodes. Episodes analysed while it was off are compared with their stored file again, so their markers fit.

`RPODDER_CACHE_ENABLED=false` sets the default, which the checkbox overrides until you set it back to the configuration value. `RPODDER_CACHE_BACKEND=off` removes the cache entirely: it needs a restart, and files already stored stay where they are, because nothing cleans them up.

## What listeners see

While an episode is being prepared, the play button turns into a progress ring ("Preparing the episode · 35%") and playback starts when the file is stored. A **Play from the publisher** button plays it at once the old way. If preparing fails, the player says so and offers **Try again** and **Play from the publisher**. See the [web interface](../user-guide/web-ui.md#when-the-episode-cache-is-on).

## Privacy

- **Private feeds**: an entry is used only by subscribers of that exact feed address. Other users get "not found". A presigned S3 link already handed out stays valid for up to 6 hours after someone unsubscribes.
- Nobody is told who started a download.
- **No URLs in logs**: feed, enclosure and S3 addresses never reach the logs. Errors carry the entry's id.
- Files are stored under a random id and an extension, not under the title or address. The S3 bucket is private.
- Files from disk are served only with a safe audio or video type, `nosniff` and a sandbox policy, so a hostile file can't run script on rpodder's address.
- Results of the analysis already show to everyone who follows a podcast; with the cache, an analysis can come from a file someone else played.

## The listener User-Agent

Downloads the cache makes for a listener use the same User-Agent as rpodder's feed fetches, `rpodder/<version> (+https://github.com/thekoma/rpodder)`, not the analysis bot's. Downloads made by the analysis keep the `rpodder-skipbot` User-Agent described in [docs/bot.md](https://github.com/thekoma/rpodder/blob/main/docs/bot.md); when the cache is on, the file the analysis downloaded is kept and may be the one people then play.

## Raspberry Pi

- Analysis downloads what it downloads today. With the cache on it also writes that file to `tmp/` while decoding (disk) or uploads it afterwards (S3).
- The cache fills with every analysed episode, bounded by the maximum, the retention and the low-space threshold. On a small SD card or a small disk, lower `RPODDER_CACHE_MAX_GB` and raise `RPODDER_CACHE_LOW_SPACE_GB`.
- A first play of an episode the analysis didn't cover costs one download, then one decode on a single background thread after playback has started. On disk there is no second copy of the file. If the analysis already has the file, there is no further download and no second decode.
- With S3, the Pi's disk is only used for `tmp/`.

## Failure modes

| What happens | What the listener sees |
|--------------|------------------------|
| Cache off, or the episode can't be analysed | Plays from the publisher as before |
| The user already has 2 downloads in progress, or the queue is full | "Couldn't prepare the episode", **Play from the publisher** |
| Download fails or the file is too large | Same, with **Try again** |
| S3 unreachable when storing | Same; the temporary file is removed |
| The file was evicted while paused | The player prepares it again and resumes at the same position |
| A link near expiry | The player refreshes it by itself |
| Episode not analysed yet | Plays the file; markers appear after the analysis |
| No analysis possible, or the files can't be aligned | Plays the file with markers hidden |
| Low disk space | Least recently used files are deleted; warning in Server settings, and Attention on Status |
