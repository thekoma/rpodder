# Audio Analysis

rpodder can find recurring segments in the podcasts its users subscribe to: intro and outro jingles, and baked-in sponsor reads that repeat from episode to episode. It does this by downloading episode audio, computing [Chromaprint](https://acoustid.org/chromaprint) fingerprints and looking for stretches that match other episodes. The web player draws the result as markers on the seek bar and, per user preference, jumps over them (**Skip jingles** and **Skip ads**, on by default, saved with each account). Skipping happens in the web player only: rpodder never edits or re-serves the audio, and other podcast apps play their files unchanged. Listeners can report wrong segments; see [Reports](#reports).

The feature is on by default and can be turned off with `RPODDER_AUDIO_ANALYSIS_ENABLED=false`. Builds made with `--no-default-features` don't contain it.

## What it does

1. When a user subscribes to a podcast, rpodder queues the newest few analysable episodes (3 by default). Later, each new episode found by the feed updater is queued too. Podcasts nobody subscribes to are not analysed.
2. A worker downloads an episode and decodes it as it arrives, with the audio never written to disk. It keeps the fingerprint and a loudness track, and discards the rest.
3. The fingerprint is matched against the podcast's other recent episodes and, for short repeated spots such as sponsor reads, against other podcasts on the same server.
4. Once a podcast has three analysed episodes, segments are derived and stored. Until then the player shows "Learning this podcast".
5. Opening an episode in the web player moves it to the front of the queue, so the episode you are listening to is analysed first (limited to 10 such requests per user per hour).

Only the fingerprints (about 365 KB per audio hour on SQLite) and the segment times are kept, for the newest 20 episodes of each podcast.

## Copies with different ads

Some hosts insert different ads per download, or per User-Agent. When the file a listener plays differs in length from the analysed one by more than 2 seconds, the web player asks the server to line the two up (a **copy request**), and the markers then follow the listener's copy.

What a copy request does:

1. The player sends the duration of its file and the final URL it plays, after redirects. It sends them only once it knows the file doesn't match the analysed one. The browser first makes one `HEAD` request to find that URL.
2. The server downloads that URL (or, when the URL is not usable, the episode's own URL), fingerprints it and aligns it to the analysed copy: stretches both share are matched, and stretches where they differ are the inserted ads.
3. The listener's markers are the analysed segments moved onto the copy, plus the ads found only in it. Those copy-only ads can be undone but not reported.
4. If the copy came from the server's own URL, its ads (as they differ from the analysed copy) also become ads of the analysed copy, so every listener skips them. A copy fetched from a URL the player sent only serves listeners of that copy.

The server downloads the player's URL only when it has the scheme, host, port and directory of the URL the feed's own redirects lead to, so a listener can't make it fetch an arbitrary address. Redirects after that follow the same rules as any enclosure.

Bounds:

- A user can start 10 copy requests per hour (the same allowance as priority analysis), and 20 requests can be queued or running. Beyond either the player shows "Markers hidden" and tries again later.
- One request runs per episode and length at a time. A failure is remembered for an hour for that episode, length and URL (the server's own, or the one a listener sent), so one listener's bad URL or wrong length doesn't block others, and reopening an episode doesn't download the same copy again.
- Copy downloads use the analysis workers, the rate limit per transfer and the daily download cap. When the cap is reached, copy requests end as `daily_cap`. A copy request runs before queued analysis jobs, but after the one already running.
- At most 4 copies are kept per episode, as small alignment tables (no audio). They are deleted when the episode is analysed again or purged.

Publisher cost: a copy request makes one `HEAD` request through the feed's trackers (and the browser one more) and then one download, which a publisher may count as a download and an ad impression. This happens only when a listener's copy doesn't match, and the download uses the same User-Agent and no forwarded headers.

The Prometheus counter `rpodder_copy_jobs_total{result}` counts finished copy requests by result: `matched`, `same_copy`, `different_copy`, `rejected_url`, `not_aligned`, `daily_cap`, `failed` and `gone`. Refusals made by the endpoint itself (`busy`, or `same_copy` from the file size) are not counted. Logs carry ids and reason codes, never the URL.

## Resource use

These are estimates for a Raspberry Pi 4 with SQLite; the Pi benchmark is still open (see [Release gates](#release-gates-still-open)).

- **CPU**: about 25 to 40 seconds of CPU per hour of audio, on a thread at the lowest priority (`nice 19` on Linux). A 45-minute episode takes roughly 20 to 30 seconds of CPU.
- **Memory**: under 10 MB for decoding, plus about 116 KB per fingerprint compared.
- **Network**: one download per episode, at most 2 MB/s per transfer and 2 GB per UTC day by default. Once the daily cap is reached, only the episode someone is playing is analysed until midnight UTC. The cap is checked when a worker claims a job, so with N workers it can be exceeded by up to N episodes (one episode with the default single worker).
- **Backfill**: when a podcast enters analysis, 3 episodes are queued; later ones are queued as they are published. If some of them fail, up to 3 more are tried so the podcast does not stay in "learning" forever.
- **Startup**: background analysis waits 10 seconds plus a random delay of up to 60 minutes after boot. Analysis of an episode being played starts at once.

On a small machine, leave `RPODDER_ANALYSIS_WORKERS` at 1. On a large PostgreSQL instance with many podcasts, the daily cap is the main brake: lower `RPODDER_ANALYSIS_DAILY_MB`, or turn the feature off.

## Configuration

| Variable | Default | Meaning |
|----------|---------|---------|
| `RPODDER_AUDIO_ANALYSIS_ENABLED` | `true` | Instance switch |
| `RPODDER_ANALYSIS_WORKERS` | `1` | Concurrent downloads and decodes (1 to 8) |
| `RPODDER_ANALYSIS_BACKFILL_EPISODES` | `3` | Newest episodes queued when a podcast enters analysis |
| `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` | `20` | Fingerprints kept per podcast (minimum 3) |
| `RPODDER_ANALYSIS_DAILY_MB` | `2048` | Daily download cap, UTC day (`0` = no cap) |
| `RPODDER_ANALYSIS_MAX_RATE_KB` | `2048` | Rate per transfer in KB/s (`0` = no limit) |
| `RPODDER_ANALYSIS_MAX_EPISODE_MB` | `512` | Give up on larger episodes |
| `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES` | `60` | Random start delay after boot |

The same options are available in the TOML file in lower case (`analysis_workers`, and so on). See [Configuration](../getting-started/configuration.md#audio-analysis).

## The Admin panel card

**Admin → Audio analysis** shows:

- the number of jobs queued, running, done, failed and unsupported;
- the number of segments found, by kind (intro, outro, ad, other);
- "Downloaded today: X MB of Y MB" (or "no daily cap");
- the ten most recent failures with episode, podcast and reason;
- the ten most recently reported segments (see [Reports](#reports));
- a field for a podcast feed URL and buttons **Re-analyse podcast**, **Re-analyse all**, **Purge podcast** and **Purge all**. Purge asks for confirmation. An unknown URL is rejected, never treated as "all".

The same actions exist in the [Admin API](../api/admin.md#audio-analysis) and in the CLI.

## Reports

Detection makes mistakes, so listeners can report a segment as wrongly marked: from the web player's skip menu ("Don't skip this"), or from any client with `POST /api/2/me/segments/report` (see the [Episodes API](../api/episodes.md#reporting-a-segment)).

- A segment you reported is no longer skipped or mirrored into chapters for you. You can withdraw the report at any time.
- A segment reported by 2 users, or by any admin, is **suppressed**: it is skipped for nobody and left out of everyone's chapters. As an admin, one report is enough to switch off a wrong segment for the whole server.
- Reports stay with a segment when a re-analysis finds it again (same kind, both edges within a second). A segment that moves further counts as a new one and starts without reports. Purging a podcast deletes its segments and their reports.
- Deleting an account deletes its reports. Users only ever see whether a segment is suppressed, never who reported it; the admin card shows how many reports a segment has, not by whom.
- The metric `rpodder_segment_reports` counts all reports (one per user and segment).

## CLI

```bash
rpodder analysis status                          # stats as JSON
rpodder analysis reanalyse [--podcast URL]       # queue episodes again (all podcasts without --podcast)
rpodder analysis purge [--podcast URL]           # delete segments, fingerprints and jobs
```

`reanalyse` and `purge` talk to the database directly, so they work whether or not the server is running. A running server picks the queued work up within about a minute. Purging does not recompute the segments other podcasts derived from the purged evidence; those are refreshed as those podcasts are analysed again.

## Privacy

- **Private feeds** (URLs with access tokens) are analysed, for their subscribers only. Their segments are shown only to subscribed users, and their fingerprints are never used as evidence for any other podcast, so one person's paid subscription can't influence what others see.
- **No audio is stored**, cached or served. The player still plays the publisher's file directly.
- **Logs** carry ids and reason codes, not feed or episode URLs. Request logs record the path of a request but no longer its query string.
- **The User-Agent** `rpodder-skipbot/<version> (+https://github.com/thekoma/rpodder/blob/main/docs/bot.md)` identifies the traffic and carries no user or server identifier. [docs/bot.md](https://github.com/thekoma/rpodder/blob/main/docs/bot.md) tells publishers what is fetched and how to opt out (block the User-Agent; a `403` ends analysis of that episode with no retry).
- With `RPODDER_ALLOW_PRIVATE_FEEDS=true`, analysis reaches only enclosures of subscribed feeds, the same reach as the feed fetcher. By default, downloads to loopback, private and link-local addresses are refused.

## Known limits

- **Dynamically inserted ads**: when the publisher inserts different material per download, the copy a listener plays differs from the one that was analysed. If the durations differ by more than 2 seconds, the player first tries to [match its copy](#copies-with-different-ads) and shows "Markers hidden" when it can't. A copy with other ads but the same length as the analysed one is not noticed. Matching needs the browser to read the final address of its copy: when a hop in the publisher's redirect chain sends no CORS headers (seen on The Daily, through a tracker), the browser can't, the server only gets the analysed copy again, and the markers stay hidden.
- **Formats**: MP3, AAC-LC in M4A with the index (`moov`) at the front, FLAC, Vorbis and WAV are decoded. HE-AAC, Opus, and M4A files with a trailing `moov` are unsupported and end as "Format not supported".
- A podcast needs three analysed episodes before it shows markers, and episodes shorter than about 5 seconds, or longer than 6 hours, are not analysed.
- Detection is a heuristic. Expect missed segments and the occasional wrong one. Wrong ones can be [reported](#reports); missed ones can't be marked yet, and boundaries can't be edited.

## Release gates still open

Two checks could not be run before this phase was prepared for release, and the CPU estimate above rests on them:

- a benchmark on a Raspberry Pi 4 with 1 hour of MP3 and 1 hour of AAC-LC (CPU time and peak memory);
- a run of the detector over a real labelled corpus of podcasts to measure precision and recall.
