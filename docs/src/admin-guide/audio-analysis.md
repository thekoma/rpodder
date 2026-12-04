# Audio Analysis

rpodder can find recurring segments in the podcasts its users subscribe to: intro and outro jingles, and baked-in sponsor reads that repeat from episode to episode. It does this by downloading episode audio, computing [Chromaprint](https://acoustid.org/chromaprint) fingerprints and looking for stretches that match other episodes. The web player draws the result as markers on the seek bar and, per user preference, jumps over them (**Skip jingles** and **Skip ads**, on by default, saved with each account and adjustable per podcast). Skipping happens in the web player only: rpodder never edits or re-serves the audio, and other podcast apps play their files unchanged. Listeners can report wrong segments; see [Reports](#reports).

The feature is on by default and can be turned off with `RPODDER_AUDIO_ANALYSIS_ENABLED=false`. Builds made with `--no-default-features` don't contain it.

## What it does

1. When a user subscribes to a podcast, rpodder queues the newest few analysable episodes (10 by default). Later, each new episode found by the feed updater is queued too. Podcasts nobody subscribes to are not analysed.
2. A worker downloads an episode and decodes it as it arrives, with the audio never written to disk. It keeps the fingerprint and a loudness track, and discards the rest.
3. The fingerprint is matched against the podcast's other recent episodes and, for short repeated spots such as sponsor reads, against other podcasts on the same server.
4. Once a podcast has three analysed episodes, segments are derived and stored. Until then the player shows "Learning this podcast".
5. Opening an episode in the web player moves it to the front of the queue, so the episode you are listening to is analysed first (limited to 10 such requests per user per hour).

Users can also ask for an episode to be analysed from the podcast page; see [Requests from the podcast page](#requests-from-the-podcast-page).

Only the fingerprints (about 365 KB per audio hour on SQLite) and the segment times are kept; see [Fingerprints of old episodes](#fingerprints-of-old-episodes) for how many.

## How segments are found

An intro, outro or sponsor read is a stretch of audio that recurs. rpodder looks for it in two places:

- **In the same podcast**: a stretch that comes back in at least 2 other episodes of the podcast. One that appears in most of them and sits near the start or end is an intro or outro jingle; otherwise a recurring stretch of 15 seconds or more is an ad.
- **In another podcast on the same server**: one other podcast is enough, for a stretch between 10 and 120 seconds. This catches a promo or sponsor spot that runs in several shows. A match that is only cross-podcast and longer than 120 seconds is dropped, so two feeds that carry the same episode, or a long shared programme, aren't skipped. The same goes for matches with one other episode at a constant offset that add up to more than 120 seconds: that is the same programme in two feeds, and it is ignored.

Evidence from another podcast decides the label: a stretch that recurs across podcasts is an **ad** even at the very start or end of an episode, where a stretch found only within one podcast would be an intro or outro. A network ident shared by two shows is therefore labelled ad. Both are skipped by default, so listeners see no difference in what is skipped.

Within one podcast, a recurring stretch in the intro or outro zone is also labelled **ad** when at least 2 other episodes carry it in their middle. For this, a peer's intro or outro zone counts as at least 120 seconds (at most half of that peer), so short clips don't fake a middle, and the peer's match must cover most of the region (at least 15 seconds and at least half of it), so a short sting reused as a bumper doesn't count. The times it is heard mid-episode, over all those peers, must also be at least a quarter of the peers that carry it at all: a campaign plays in several ad breaks of the long episodes, while recap episodes replay the theme once, so they don't count. A show that plays its whole theme several times in the middle of its long episodes is labelled ad too; both labels are skipped by default. That is a campaign spot that happened to run at the start or end, not the show's own intro.

**Limit on skipping.** The segments of an episode that can be skipped add up to at most 30% of its duration, but never less than 90 seconds, and that floor is never more than 60% of the episode. When they add up to more, the least certain ones are dropped first.

**Learned pre-roll slot.** Some hosts put a different ad before the show's own ident in every episode. If an episode's first recognised segment starts between 8 and 120 seconds in, and a neighbour episode in the same podcast has an ad found by recurring audio covering at least 70% of the time before the same ident, the stretch from 0 to that point is marked as an ad in this episode too, even though it matched nothing. The position is what is learned, not the audio. These segments have a low confidence (0.4): they are the first to go when the cap applies, and a learned pre-roll never teaches another episode. An episode learns the slot only when its segments are recomputed after the neighbour's ad is found. If that ad comes from a podcast analysed later, the episode picks the slot up the next time one of its neighbours is analysed.

**Existing segments.** The rules are applied whenever an episode's segments are recomputed from the stored matches: when a neighbouring episode is analysed, or after a request. rpodder does not download anything again for it, and the analysis version is unchanged. Segments of podcasts that nobody analyses again stay as they were; `rpodder analysis recompute` re-derives them on demand.

## Requests from the podcast page

Any user subscribed to a podcast can open the **⋯** menu of an episode on its page and choose **Analyse**, or **Analyse this and the next 5**. This is how a back catalogue gets analysed: rpodder never sweeps old episodes on its own.

- The clicked episode is queued at priority 2 ("soon"). It starts at once, even before the start delay after a boot has passed. The next five dated episodes of the feed are queued at priority 4, in publication order, ahead of automatic backfill. Episodes that already have a job are left alone, and a request never promotes someone else's job.
- A user can have at most 20 requested jobs waiting. Beyond that the request is refused with a message, and nothing is queued.
- **Per-user daily cap**: `RPODDER_ANALYSIS_USER_DAILY_MB` (no cap by default: `-1`; `0` also means no cap) limits what one user's requests download per UTC day. A job that is over the cap isn't refused: it stays queued and no worker claims it until the UTC day changes, and the episode row says when it resumes. The instance cap (`RPODDER_ANALYSIS_DAILY_MB`) is checked first and holds every job except the one being played. If someone plays an episode that a capped user requested, it runs at once and the bytes are still charged to the requester.
- The per-user count is kept in memory, so a restart resets it. The instance cap still holds, and it is the real defence.
- Unsubscribing from a podcast that nobody else follows removes its queued jobs, requested ones included.

### Up next

The first three episodes of a user's [Up next](../user-guide/web-ui.md#up-next) list are analysed ahead, so their cuts are ready when they start. Whenever the list is read or changed:

- An episode with no job is queued at priority 2 ("soon") with origin `queue`, the first item ranked highest. These jobs are charged to the user like requests: they count toward the 20 waiting jobs and the per-user daily cap. At 20, nothing new is queued and the list itself still works.
- An episode whose job is still queued (from any origin and any user) is moved up to priority 2; it keeps its origin, rank and requester. A job that is running, done or failed is left alone.
- The first time an episode of a podcast reaches the head, the podcast enters analysis as on a subscription (its backfill starts).
- Removing an episode from Up next, or clearing the list, doesn't cancel its job.

Fairness: one user can put up to 20 jobs ahead of new episodes, and several users can use up the instance cap before new-episode analysis gets a turn; that analysis then waits for the next UTC day. Both daily caps are off by default, which suits a household or a small group of friends. On a larger or shared instance, set `RPODDER_ANALYSIS_USER_DAILY_MB` and `RPODDER_ANALYSIS_DAILY_MB` (for example 512 and 2048).

### Priorities and origins

Each job records why it exists (its origin). Workers claim the lowest priority number first, and within a priority the higher rank, then the oldest.

| Priority | Name | Origin | Created when |
|----------|------|--------|--------------|
| 1 | playing | `playing` | A listener opens the episode in the web player |
| 2 | soon | `request`, `queue` | A user clicked **Analyse** or **Analyse this and the next 5** (the clicked episode); one of the first three episodes of a user's Up next |
| 3 | new | `new` | The feed updater finds a new episode |
| 4 | backfill | `backfill`, `request`, `requeue` | A podcast enters analysis or is topped up; the "next 5" of a request; an admin re-analysis |
| 5 | low | `requeue`, `playing` | Re-analysis after the analysis method changes; opening an episode beyond the hourly limit of 10 |

Only requested and Up next jobs count against the per-user cap. Before the start delay after a boot has passed, only priorities 1 and 2 run. When the instance cap is reached, only priority 1 runs.

## Fingerprints of old episodes

An analysed episode keeps its fingerprint, so back-catalogue episodes can be used for later comparisons. Per podcast:

- the newest `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` fingerprints (20 by default) are always kept;
- older ones are kept too, up to 200, and removed once nothing has used them for 20 days. A fingerprint counts as used when it is loaded as a comparison candidate, or when a [copy request](#copies-with-different-ads) needs it. Plays don't count;
- a cleanup runs every 30 minutes with the scheduler's full pass;
- an episode is compared with its `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` neighbours nearest by release date, not with the whole set, so an old episode is compared with its own era. Cost per analysis stays about what it was with 20 episodes.

At most 200 fingerprints is about 53 MB per podcast, reached only for podcasts whose back catalogue users dig into. Cleanup doesn't recompute segments of the neighbours: they stay as last derived until a neighbour is analysed again.

A single old episode requested on its own is compared with the fingerprints nearest in date that exist, which may be years newer, so a jingle that changed in between may not be found. Use **Analyse this and the next 5** on old episodes, so they get neighbours from their own period.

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
- **Network**: one download per episode (with the [episode cache](episode-cache.md) on, the downloaded file is kept and the first play reuses it), at most 2 MB/s per transfer and 2 GB per UTC day by default. Once the daily cap is reached, only the episode someone is playing is analysed until midnight UTC. The cap is checked when a worker claims a job, so with N workers it can be exceeded by up to N episodes (one episode with the default single worker).
- **Backfill**: when a podcast enters analysis, the newest 10 episodes are queued (more episodes give the comparison more to work with); later ones are queued as they are published. If some of them fail, up to 3 more are tried so the podcast does not stay in "learning" forever.
- **Startup**: background analysis waits 10 seconds plus a random delay of up to 60 minutes after boot. Analysis of an episode being played, and of an episode a user requested, starts at once.

On a small machine, leave `RPODDER_ANALYSIS_WORKERS` at 1. On a large PostgreSQL instance with many podcasts, the daily cap is the main brake: set `RPODDER_ANALYSIS_DAILY_MB` (off by default), or turn the feature off.

## Configuration

| Variable | Default | Meaning |
|----------|---------|---------|
| `RPODDER_AUDIO_ANALYSIS_ENABLED` | `true` | Instance switch |
| `RPODDER_ANALYSIS_WORKERS` | `1` | Concurrent downloads and decodes (1 to 8) |
| `RPODDER_ANALYSIS_BACKFILL_EPISODES` | `10` | Newest episodes queued when a podcast enters analysis. Podcasts already in analysis keep what they have |
| `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` | `20` | Newest fingerprints always kept per podcast, and neighbours each episode is compared with (minimum 3) |
| `RPODDER_ANALYSIS_DAILY_MB` | `-1` | Daily download cap, UTC day (`-1` or `0` = no cap) |
| `RPODDER_ANALYSIS_USER_DAILY_MB` | `-1` | Daily download cap per user for analyses that user requested (`-1` or `0` = no cap) |
| `RPODDER_ANALYSIS_MAX_RATE_KB` | `2048` | Rate per transfer in KB/s (`0` = no limit) |
| `RPODDER_ANALYSIS_MAX_EPISODE_MB` | `512` | Give up on larger episodes |
| `RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES` | `60` | Random start delay after boot |

The same options are available in the TOML file in lower case (`analysis_workers`, and so on).

**Editing in Server settings.** All of them except the on/off switch, the worker count and the start delay are also editable in **Server settings → Audio analysis**, the page behind the gear in the top bar (administrators only), and the change applies without a restart. Each field shows its unit, its allowed range and, when the value was set there, the configuration value; the ↺ button next to such a field goes back to the configuration value. Values saved there are stored in the database and override the environment. The cache limits have a form of their own, see [Episode cache](episode-cache.md). The same limits are available through the [Admin API](../api/admin.md#instance-settings). See [Configuration](../getting-started/configuration.md#audio-analysis).

## The Audio analysis card on Status

The **Audio analysis** row on the [Status](server-status.md) page shows its lamp (Attention when the daily cap is reached) and, when the feature is on, the queue:

- the number of jobs queued, running, done, failed and unsupported;
- the number of segments found, by kind (intro, outro, ad, other);
- "Downloaded today: X MB of Y MB" (or "no daily cap");
- the ten most recent failures with episode, podcast and reason;
- the ten most recently reported segments (see [Reports](#reports));
- a field for a podcast feed URL and buttons **Re-analyse podcast**, **Re-analyse all**, **Purge podcast** and **Purge all**. Purge asks for confirmation. An unknown URL is rejected, never treated as "all";
- a link to the limits in **Server settings**.

The same actions exist in the [Admin API](../api/admin.md#audio-analysis) and in the CLI.

## Reports

Detection makes mistakes, so listeners can report a segment as wrongly marked: from the web player's skip menu ("Don't skip this"), or from any client with `POST /api/2/me/segments/report` (see the [Episodes API](../api/episodes.md#reporting-a-segment)).

- A segment you reported is no longer skipped or mirrored into chapters for you. You can withdraw the report at any time.
- A segment reported by 2 users, or by any admin, is **suppressed**: it is skipped for nobody and left out of everyone's chapters. As an admin, one report is enough to switch off a wrong segment for the whole server.
- Reports stay with a segment when a re-analysis or a recompute finds it again with both edges within a second, even under another label (an intro now read as an ad keeps its reports). A segment that moves further counts as a new one and starts without reports. Purging a podcast deletes its segments and their reports.
- Deleting an account deletes its reports. Users only ever see whether a segment is suppressed, never who reported it; the admin card shows how many reports a segment has, not by whom.
- The metric `rpodder_segment_reports` counts all reports (one per user and segment).

## CLI

```bash
rpodder analysis status                          # stats as JSON
rpodder analysis reanalyse [--podcast URL]       # queue episodes again (all podcasts without --podcast)
rpodder analysis purge [--podcast URL]           # delete segments, fingerprints and jobs
rpodder analysis recompute [--podcast URL]       # re-derive segments from stored matches (no download)
```

`reanalyse` and `purge` talk to the database directly, so they work whether or not the server is running. A running server picks the queued work up within about a minute. A re-analysed episode drops the matches of its previous fingerprint, so the episodes those matches linked it to (the other feed of the same programme, say) are recomputed with it. Purging does not recompute the segments other podcasts derived from the purged evidence; those are refreshed as those podcasts are analysed again.

`recompute` re-derives the segments of one podcast, or of every podcast with stored fingerprints (subscribed or not), from the fingerprints and matches already stored, with the current rules. Nothing is downloaded, so it is the way to apply changed detection rules to existing segments without re-analysing. Each podcast is recomputed as one batch, so its episodes learn from each other (for example the pre-roll slot). It applies changed derivation rules only; changes to how episodes are matched (for example a spot that one episode carries twice) reach existing episodes after `rpodder analysis reanalyse`. Segment reports follow a segment whose edges stay the same, even when its label changes. It prints `{"podcasts": n, "fingerprints": m}`.

It can run while the server is running, but run it while analysis is idle, or run it again afterwards. The server serialises its own matching, but not with this separate process. An episode analysed meanwhile can leave a neighbour with segments derived from the older matches, until that neighbour is recomputed again.

## Metrics

With the metrics server on, these series describe analysis (see [Configuration](../getting-started/configuration.md#metrics)):

- `rpodder_analysis_episodes_total{result,origin}`: finished jobs. `result` is `done`, `failed` or `unsupported`; `origin` is `playing`, `request`, `queue`, `new`, `backfill` or `requeue`.
- `rpodder_analysis_bytes_total{origin}`: bytes downloaded. `origin` is one of the six above, or `copy` for copy requests.
- `rpodder_analysis_requests_total{result}`: calls to the request endpoint. `result` is `queued`, `deferred` (queued, but held by a cap), `already`, `unsupported` or `limited` (refused because 20 requested jobs were waiting). A `deferred` share above a few percent says a cap is too low.
- `rpodder_analysis_jobs{status}` and `rpodder_segments{kind}` are unchanged.

Series that used to have no labels now have them: `sum(rpodder_analysis_episodes_total)` and `sum(rpodder_analysis_bytes_total)` give the old values. No user is ever a label.

### Wasted analyses

To see how much requested analysis nobody listens to, count requested jobs that finished in a period and whose episode has had no play action since (substitute the dates; run it after the period plus a month has passed). Works on SQLite and PostgreSQL:

```sql
SELECT COUNT(*) AS analyses,
       SUM(CASE WHEN NOT EXISTS (
             SELECT 1 FROM episode_actions a
              WHERE a.episode_id = j.episode_id
                AND a.action = 'play'
                AND a.timestamp >= j.updated_at
           ) THEN 1 ELSE 0 END) AS never_played
  FROM analysis_jobs j
 WHERE j.status = 'done'
   AND j.origin = 'request'
   AND j.updated_at >= '2026-12-01'
   AND j.updated_at <  '2026-12-31';
```

## Publisher limits

rpodder has no per-host download limit. The default is one worker, so a publisher sees one download at a time from an instance. When a host answers `429` or a `5xx`, the job is retried after 10, 30 and then 90 minutes, then marked failed. A `403` (for example a publisher blocking the bot) is final: the episode is marked failed with no retry, and only an admin re-analysis queues it again. A user who requests an episode that failed earlier is told so and nothing is queued.

## Privacy

- **Private feeds** (URLs with access tokens) are analysed, for their subscribers only. Their segments are shown only to subscribed users, and their fingerprints are never used as evidence for any other podcast, so one person's paid subscription can't influence what others see.
- **No audio is stored**, cached or served. The player still plays the publisher's file directly.
- **Requests** are shared: everyone sees that an episode is analysed, never who asked. The user who requested a job is kept only while it waits, and is never returned by the API. **Logs** carry ids and reason codes, not feed or episode URLs. Request logs record the path of a request but no longer its query string.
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
