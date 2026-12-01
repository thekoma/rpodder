# PRD: Skip recurring jingles and ads (Chromaprint segment detection)

Status: approved, 2026-11-30. Depth: comprehensive. Research: web, plus gated sources read through the self-hosted SearXNG, Firecrawl and Camofox.

Related: [PWA + offline episodes PRD](rpodder-pwa-offline-episodes-2026-11-30.md), which shares the media client, the User-Agent fix and the raw-enclosure-URL column. See [Interactions with the PWA PRD](#interactions-with-the-pwa-prd).

## Executive summary

rpodder will analyse episode audio on the server with Chromaprint acoustic fingerprints. It finds audio that repeats across the episodes of one podcast (intro and outro jingles, recurring baked-in sponsor reads) and across podcasts (the same ad spot), stores the resulting time segments per episode, and exposes them through an additive API. The web player skips them automatically. Each user has two global toggles, "Skip jingles" and "Skip ads", both on by default. The player draws the segments on the seek bar and offers an Undo after every skip.

The target is a household on a Raspberry Pi, so the analyser is pure Rust (no new native dependency), runs one episode at a time at low priority, and needs an estimated 25 to 40 s of CPU per hour of audio on a Pi 4.

## Problem statement

Listeners hear the same 10 to 60 s intro and outro in every episode, and the same sponsor reads across weeks of episodes and across shows. Podcast apps offer only "skip the first or last N seconds" per podcast (Pocket Casts, AntennaPod, Podcast Addict, Overcast). That cuts real content when intro length varies, and it does nothing for mid-roll ads. Doing it by hand means reaching for the seek bar several times per episode.

rpodder already knows every subscribed podcast and its episodes. It can compute skip points once per instance and share them with every user and, later, every client.

## Target users

- **Primary:** a self-hoster and their family, 1 to 10 users with tens of podcasts, on a Raspberry Pi 4 or 5 with SQLite, listening in the web player.
- **Secondary:** larger PostgreSQL instances. They need to be able to switch the analysis off or cap it.
- **Job to be done:** "When the same jingle or ad starts again, jump past it without me touching the seek bar, and let me put it back with one action when the guess is wrong."
- **Moment of need:** playback reaches a known segment.

## Current state

| Area | Today | Where |
|---|---|---|
| Audio on the server | None. The browser plays the enclosure straight from the publisher (web-player decision D1, `PRODUCT.md` line 30). No audio crate or binary anywhere; the runtime image is `debian:bookworm-slim` with `ca-certificates libssl3 curl`. | `web/src/lib/player.svelte.ts:505-512`, `Dockerfile:51-65` |
| Episodes | `Episode` has `duration`, `filesize`, `mimetype`. The enclosure URL is in `episode_urls` (order 0 is primary). Episodes are addressed in the API by podcast URL and episode URL, never by UUID. | `crates/rpodder-core/src/types.rs:79-101` |
| Segments | `chapters` has `advertisement BOOLEAN`, but it is per user and filled only by clients through the gpodder chapters API. | `types.rs:323-333`, `routes/chapters.rs:85-130` |
| Background work | One `tokio::spawn` feed-update loop every 30 min, one feed at a time. No job queue. Static semaphores for on-demand refreshes. New episodes are counted at `feed_updater.rs:371`. | `main.rs:147-153`, `feed_updater.rs:443-466` |
| Outbound HTTP | SSRF-hardened reqwest client (`PublicResolver`, per-hop redirect check), 30 s total timeout, which would kill a media download. User-Agent `rpodder/0.1 (+https://github.com/TODO/rpodder)`. | `crates/rpodder-feed/src/fetcher.rs:103-116` |
| Player | One hidden `<audio>`; `timeupdate` at `:148`, `seek()` at `:606` (starts a seek burst that closes the play segment), `skip()` at `:617`. MiniPlayer: 3 px progress div plus `<input type="range">` on desktop and in the phone sheet. No queue. | `player.svelte.ts`, `components/MiniPlayer.svelte:67-70,118,179` |
| Preferences | `user_settings` JSON per user and scope, `/api/2/settings/{u}/account.json`. Existing player key `rpodder_web_sync_positions` (default true, cached 60 s) with a toggle on the Settings page. | `webDevice.ts:19,124-158`, `routes/settings/+page.svelte:59-75` |
| Storage rules | Idempotent paired migrations for PG and SQLite, compiled in via `MIGRATIONS` (latest `005`). SQLite runs on one pooled connection, so every write is serialised. | `crates/rpodder-db/src/lib.rs:95-187` |
| Metrics | Hand-built Prometheus text on the metrics port. | `routes/health.rs:52-230` |
| Tests | `mock-rss.py` already serves `/media/tone.wav` with Range support; Docker E2E scripts `01`–`11`. | `tests/docker/` |

## Decisions taken

Answers from the user (G-numbers) and refinements the research forced (R-numbers). The R items are proposals the review can overturn.

| # | Decision | Source |
|---|---|---|
| G1 | Primary persona: self-hoster and family on a Pi. Large instances only need to switch it off or cap it. | User |
| G2 | Detect intro and outro jingles, repeated baked-in ads (also the same spot across podcasts), and dynamically inserted (DAI) ads best effort. Mid-episode stingers are out. | User |
| G3 | Auto-skip, then a toast with Undo. | User; timing refined by R3 |
| G4 | Analyse every podcast with at least one subscriber, whatever the users' preferences: the newest N episodes plus every new one. | User; N refined by R1 |
| G5 | Background queue fed by the feed updater. The episode being played jumps to the head of the queue, and the player picks up segments while it plays. | User |
| G6 | Segments carry a kind (`intro`, `outro`, `ad`, `unknown`). Two toggles: "Skip jingles" (intro and outro) and "Skip ads". | User |
| G7 | Global preference only in the MVP; no per-podcast override. | User |
| G8 | Shared corrections: a "Don't skip this" report affects every user of the instance. | User; mechanics in R5 |
| G9 | New global tables, plus a read-time mirror of segments in the gpodder chapters API. | User |
| G10 | A dedicated `/api/2/me/segments` endpoint and a `has_segments` flag in `episodes.json`. | User |
| G11 | Stream, decode and fingerprint on the fly. No audio is written to disk; only fingerprints and segments are kept. The client still plays from the publisher. | User |
| G12 | Private (tokenized) feeds are analysed too. Tokens never reach logs, and segments are visible only to subscribers. The token-sharing risk is documented. | User, reconfirmed after research |
| G13 | Conservative guardrails: segments 5 to 180 s; a recurrence in at least 2 other episodes (or at least 2 podcasts for cross-podcast ads); at most 30% of an episode skippable; fewer than 1% of skipped seconds may be real content. | User |
| G14 | Configurable budget, default 1 worker at low priority, at most 64 MB extra RAM, at most 2 min of CPU per hour of audio on a Pi 4, fingerprints kept for the newest 20 episodes per podcast. | User |
| G15 | WCAG 2.2 AA. | User |
| G16 | Pure Rust in-process: symphonia plus a vendored rusty-chromaprint, behind a Cargo feature, with a DB job table and leases so a separate `rpodder analyze-worker` is a subcommand away. | Research (user delegated) |
| G17 | On by default at instance level, with brakes (R1). | User, reconfirmed after research |
| G18 | Analysis fetches use a separate User-Agent containing "bot", so that IAB v2.3, Blubrry and OPAWG-based measurement filter them out. | Research (user delegated) |
| G19 | Licences: MPL-2.0 (symphonia), MIT (rusty-chromaprint), MIT/Apache-2.0 (rustfft, rubato) are all compatible with AGPL-3.0-or-later. Patent and case-law questions go to Open questions. | Research (user delegated) |
| G20 | No deadline; three phases, one release each. | User |
| G21 | A discreet status indicator next to the toggles. | User |
| G22 | DAI guard: skip only when the listener's copy has the analysed duration within ±2 s. | Research (user delegated) |
| G23 | `algo_version` on fingerprints and segments; lazy re-analysis; admin purge. | User |
| G24 | Server-side metrics and logs only; no client telemetry. | User |
| G25 | An admin card in `/admin` with basic actions. | User |
| G26 | Both toggles are on for users who never touched them. | User |
| R1 | Brakes: backfill only the newest 3 episodes per podcast (the minimum for a match), and let the window grow to 20 as new episodes arrive. Daily byte cap 2 GB, 2 MB/s per transfer, a random 0–60 min start delay. | Research: a 20-episode backfill is ~40 GB on a Pi; IAB v2.3 §7 and Blubrry advise against back-catalogue downloads |
| R2 | Never auto-skip after the user seeks into a segment; offer a "Skip" button instead. Each segment is skipped at most once per playback. | Research: SponsorBlock #124, Jellyfin, TrimPlayer |
| R3 | The toast stays 8 s and pauses on hover or focus, and the last skip stays undoable from the player until the next skip. A 5 s toast with an action fails WCAG 2.2.1 unless the action is reachable some other way (Material 3: "Snackbars with actions shouldn't auto-dismiss"). | Research |
| R4 | An outro that runs to the end goes through the normal end-of-episode path (marked played). | Research: Pocket Casts bugs |
| R5 | A report takes effect at once for the reporter. For everyone else, a segment stops auto-skipping after reports from 2 distinct users or 1 admin. SponsorBlock's −2 vote threshold is too slow for 1 to 10 users. | Research |
| R6 | A skip lands 1 s before the segment ends, so the listener hears the hand-off. | Research: Plex, Overcast |

## Proposed solution

Four parts:

1. **Analyser (server).** A persistent job queue in the database. A worker streams each enclosure through a dedicated SSRF-hardened media client, decodes it with symphonia, downmixes and resamples to 11,025 Hz mono, and computes a Chromaprint fingerprint plus an energy track. The compressed fingerprint (about 70–80 KB per hour) and a sampled inverted index are stored. The audio is thrown away as it is consumed.
2. **Matcher and segment store.** After each new fingerprint, the matcher compares it with the other retained episodes of the same podcast and with the instance-wide index. It finds every region that recurs often enough, classifies it, applies the guardrails, and rewrites that podcast's segments.
3. **API.** `GET /api/2/me/segments` returns the analysis status and segments for one episode. `POST`/`DELETE` on `/api/2/me/segments/report` handle reports. `episodes.json` gains `has_segments`, and the gpodder chapters API mirrors segments at read time.
4. **Web player.** Segments are drawn on the seek bar. Skips happen on natural playback entry, with a toast, a persistent Undo and a segment list. Two toggles and a status indicator sit in a player popover, mirrored in Settings.

## Scope

**In**

- Phase 1, "see the segments": analyser, queue, brakes, matcher, storage, `/api/2/me/segments`, `has_segments`, chapters mirror, segments drawn on the seek bar (no skipping yet), status indicator, admin card, metrics, docs, bot User-Agent page.
- Phase 2, "skip": the two toggles (player popover and Settings), auto-skip rules, DAI guard, toast and persistent Undo, manual "Skip" button after a seek, outro-as-end handling, accessible segment list.
- Phase 3, "correct": shared reports (API, UI, admin list).

**Out**

- Native or third-party client UI. The API and the chapters mirror are the integration surface.
- Per-podcast overrides, boundary editing, "mark a segment we missed".
- Mid-episode stingers (short musical bumpers between sections).
- Re-aligning segments onto the listener's own DAI copy (server-side alignment, client-side WASM fingerprinting, or a proxy).
- HE-AAC with declared SBR, Opus and WavPack decoding.
- Storing, caching, transcoding or serving audio from the server.
- Sharing segments between instances.
- Client telemetry of skips.

## User stories

1. As a listener, I want jingles and ads to be skipped automatically so I hear only the content.
2. As a listener, I want to see on the seek bar what will be or was skipped, so I trust the feature and can jump back.
3. As a listener, I want to undo a skip with one action, from the toast or later from the player, without the segment being skipped again in that playback.
4. As a listener who seeks into an ad on purpose, I want the player to leave me there and offer a "Skip" button.
5. As a listener, I want separate switches for jingles and ads, in the player and in Settings.
6. As a listener, I want to report "this wasn't an ad", so that it stops being skipped for me at once and for my family after a second report.
7. As a listener whose copy of the episode carries different dynamic ads, I want skipping paused rather than jumping over the wrong audio.
8. As the admin of a Pi, I want the analysis to stay within a CPU, RAM and daily bandwidth budget, and to see queue, failures and bandwidth in `/admin`.
9. As the admin, I want to re-analyse or purge one podcast or everything when the algorithm changes or misbehaves.
10. As a subscriber to a private feed, I want its episodes analysed without its token ever appearing in logs, and without other users seeing its segments.

## Functional requirements

Phase in brackets.

### A. Analysis pipeline

- **FR-1 Instance switch [P1].** `RPODDER_AUDIO_ANALYSIS_ENABLED` defaults to `true`. When it is `false`: no audio request is made, the queue does not run, `/api/2/me/segments` answers `status: "disabled"`, and the web UI hides the toggles and markers.
- **FR-2 Queue [P1].** A persistent job table holds one row per episode with status `queued | running | done | failed | unsupported`, priority, attempts, lease expiry and last error code. A worker claims jobs with a lease. On startup, expired leases go back to `queued`.
- **FR-3 What gets queued [P1].**
  - Every new episode that the feed updater stores for a podcast with at least one subscriber.
  - A backfill of the newest `RPODDER_ANALYSIS_BACKFILL_EPISODES` (default 3) episodes per such podcast.
  - Fingerprints are kept for the newest `RPODDER_ANALYSIS_EPISODES_PER_PODCAST` (default 20) episodes. Older fingerprints and their index rows are deleted; their segments stay.
  - When a podcast loses its last subscriber, its queued jobs are dropped. Fingerprints and segments age out with the episodes.
- **FR-4 Priority [P1].**
  1. An episode requested through `/api/2/me/segments` that has not been analysed. At most 10 such promotions per user per hour.
  2. The newest episode of each podcast, round-robin.
  3. Backfill, podcasts with more subscribers and recent plays first.
  4. Re-analysis for a new `algo_version`, lowest.
- **FR-5 Brakes [P1].** All configurable:
  - `RPODDER_ANALYSIS_WORKERS` (default 1).
  - `RPODDER_ANALYSIS_DAILY_BYTES` (default 2 GB, UTC day). When it is reached, only priority-1 jobs run.
  - `RPODDER_ANALYSIS_MAX_RATE` (default 2 MB/s per transfer).
  - The first backfill starts after the first feed cycle following startup, plus a random 0–60 min delay.
- **FR-6 Fetch [P1].**
  - Use a dedicated media client built on the hardened resolver: per-hop redirect validation, `connect_timeout` plus `read_timeout` instead of a total timeout, `Accept-Encoding: identity`.
  - User-Agent `rpodder-skipbot/<version> (+https://github.com/thekoma/rpodder/blob/main/docs/bot.md)`.
  - Exactly one plain GET per episode per analysis. No probe requests; a Range request is allowed only to reach a trailing `moov` atom.
  - Forward no client headers, cookies, IP or Referer.
  - Count bytes as they arrive; abort beyond `RPODDER_ANALYSIS_MAX_EPISODE_BYTES` (default 512 MB), beyond 6 h of decoded audio, or after 30 min wall-clock.
  - Remember the analysed `Content-Length` and `ETag`.
- **FR-7 Decode and fingerprint [P1].**
  - The pipeline is a streaming HTTP body feeding a bounded channel (≤512 KB in flight), then symphonia, then downmix and resample to 11,025 Hz mono, then Chromaprint plus an RMS energy track on the same 1365-sample hop.
  - Packet timestamps drive the timeline; gaps are filled with silence.
  - A mid-stream change of sample rate or channels rebuilds the decoder and resampler without resetting the timeline.
  - Nothing is written to disk except the compressed fingerprint, the energy track and the metadata: analysed duration in ms, Content-Length, ETag, `algo_version`.
- **FR-8 Codecs [P1].**
  - Supported: MP3, AAC-LC (MP4/M4A/ADTS), ALAC, FLAC, Vorbis.
  - Anything else ends `unsupported` with a reason code: `he_aac`, `opus`, `unknown_format`, `moov_unreachable`.
- **FR-9 Robustness [P1].**
  - Decoding runs on a dedicated OS thread at the lowest scheduling priority (`SCHED_IDLE` or nice 19 on Linux).
  - It is wrapped in `catch_unwind` and checks a cancellation token on every packet.
  - Failures retry with backoff, up to 3 attempts, then end `failed` with a reason code.
  - A worker crash never takes the HTTP server down.
- **FR-10 Private feeds [P1].**
  - Episodes of private-looking feeds are analysed like any other.
  - Logs carry episode and podcast UUIDs only. Errors are logged with `reqwest::Error::without_url()`.
  - The user guide states that some paid hosts (Patreon, Supercast) watch for token use from several places.

### B. Matching and segments

- **FR-11 Matching within a podcast [P1].**
  - Each new fingerprint is compared with every other retained fingerprint of the same podcast. An inverted index finds candidate offsets; then a linear scan counts a position as matching when at most 6 of 32 bits differ.
  - Runs are bridged across gaps of up to 3.5 s. Every run of 5 s or more is kept, not only the longest.
  - Runs of identical values and near-silent stretches carry no evidence and are ignored.
  - Edges snap to the nearest silence in the energy track, then move 0.5 s inward.
  - A region becomes a candidate when it recurs in at least 2 other episodes of the podcast.
- **FR-12 Ads across podcasts [P1].**
  - A sampled inverted index (about 1 in 8 masked values, with a stop-list of very common values) covers every retained fingerprint on the instance.
  - A region becomes an `ad` candidate when it recurs in at least 2 distinct podcasts, lasts at least 10 s, and passes a distinctiveness filter (it is not a tone, silence or a repetitive music bed).
- **FR-13 Classification, `algo_version` 1 [P1].** Tunable under the version, validated on the corpus (FR-35):
  - `intro`: within the first 15% of the episode (at most 5 min) and present in at least 60% of the podcast's analysed episodes.
  - `outro`: same rule within the last 15%.
  - `ad`: matched across podcasts; or recurring within the podcast in fewer than 60% of episodes (campaign-like) and at least 15 s long; or recurring mid-episode and at least 15 s long.
  - `unknown`: anything else that passes the guardrails, including stingers. It is drawn on the seek bar but never auto-skipped.
- **FR-14 Guardrails [P1].**
  - No segment is emitted for a podcast until it has at least 3 analysed episodes; until then its status is `learning`.
  - Segments last 5 to 180 s.
  - If the segments of an episode exceed 30% of its duration, drop the lowest-confidence ones until they don't.
  - Overlapping or adjacent segments (less than 1 s apart) are merged; the merged segment takes the kind with the highest confidence.
- **FR-15 Re-evaluation [P1].** After each new fingerprint, recompute segments for every retained episode of that podcast. Older episodes gain the intro once the third episode arrives.
- **FR-16 Versioning and purge [P1].**
  - Fingerprints and segments carry `algo_version`.
  - After an upgrade, segments of an older version are still served until re-analysis replaces them.
  - The CLI (`rpodder analysis purge [--podcast <url>]`, `rpodder analysis reanalyse [--podcast <url>]`) and the admin API can purge or re-queue everything or one podcast.

### C. API

- **FR-17 `GET /api/2/me/segments?podcast=<url>&episode=<url>` [P1].**
  - Authenticated.
  - Answers with the status, the analysed duration and the segments, for example:

    ```json
    {
      "status": "done",
      "reason": null,
      "analysed_duration_ms": 2723000,
      "algo_version": 1,
      "segments": [
        {"id": "…", "start_ms": 0, "end_ms": 31500, "kind": "intro",
         "confidence": 0.93, "reported_by_me": false, "suppressed": false}
      ]
    }
    ```

  - `status` is one of `disabled`, `learning`, `queued`, `running`, `done`, `failed`, `unsupported`.
  - For an episode of a private-looking feed, the caller must be subscribed on some device; otherwise 404. An unknown episode is also 404.
  - A `none` state enqueues the episode at priority 1 (FR-4) and answers `queued`.
- **FR-18 `has_segments` [P1].** `GET /api/2/data/podcast/episodes.json` gains `has_segments: bool` per episode. The change is additive.
- **FR-19 Chapters mirror [P1].**
  - `GET /api/2/chapters/{username}.json` adds the detected segments of that episode, computed at read time and never stored per user. An `ad` becomes `advertisement: true, label: "Ad"`; `intro` and `outro` become `advertisement: false` with labels `"Intro"` and `"Outro"`; `unknown` is not mirrored.
  - The user's own chapters are unchanged. Segments the user reported, or that are suppressed (FR-23), are left out.
  - Same visibility rule as FR-17.
- **FR-20 Preferences [P2].** Account-scope settings `rpodder_skip_jingles` and `rpodder_skip_ads` are booleans; a missing key means `true`.
- **FR-21 Reports [P3].** `POST /api/2/me/segments/report {"segment_id": "…"}` and `DELETE` with the same body to withdraw. Both are idempotent, and the caller must pass the same visibility check as FR-17.

### D. Reports

- **FR-22 Effect for the reporter [P3].** A reported segment is never auto-skipped for the reporter. It stays drawn, marked "not skipped".
- **FR-23 Effect for everyone [P3].**
  - A segment is `suppressed` for all users once 2 distinct users, or 1 admin, have reported it.
  - Suppressed segments are drawn as "not skipped" and left out of the chapters mirror.
  - Reports are deleted with the user's account.
  - Other users see only the `suppressed` flag, never who reported.

### E. Web player

- **FR-24 When to skip [P2].** With the matching toggle on, the player skips:
  - when normal playback crosses a segment start;
  - when segments arrive, or the episode loads or resumes, with the playhead already inside a segment (including a position synced from another device).

  It never auto-skips after a user seek or scrub into a segment; it shows a "Skip ad" or "Skip intro" button for the rest of that segment instead. A skip lands at `end_ms − 1000`. Each segment is skipped at most once per playback; Undo, or seeking back into a skipped segment, disarms it for that playback. Skips only go forward. `unknown` segments are never skipped.
- **FR-25 Outro at the end [P2].** If an `outro` (or an `ad` with nothing after it) ends within 2 s of the episode end, the skip goes through the same path as the `ended` event: the position is set to the duration, the play action is uploaded and the episode counts as finished. The toast reads "Skipped outro · Episode finished · Undo".
- **FR-26 DAI guard [P2].**
  - Nothing is skipped until the `<audio>` element reports its own finite duration. The feed's duration is never used.
  - Skipping is allowed only when `|audio.duration − analysed_duration| ≤ 2 s`.
  - Otherwise markers are hidden, nothing is skipped, and the indicator reads "Skipping paused: this copy differs from the analysed one".
- **FR-27 Toast [P2].**
  - A `role="status"` live region exists from page load and does not move focus. Text: "Skipped ad · 0:32 · Undo".
  - It stays 8 s; the timer pauses while it is hovered or focused.
  - Undo is reachable with Tab, is at least 24×24 CSS px, and seeks back to the segment start without re-arming it.
  - The toast never covers the focused control (WCAG 2.4.11).
  - Until the next skip, the player popover keeps "Last skip: Ad 0:32 · Undo".
- **FR-28 Seek bar [P1 for drawing, P2 for skip states].**
  - Segments are drawn on the 3 px progress bar and on both range sliders.
  - Ads have a hatch pattern and jingles solid notches, so kind does not depend on colour alone. Each has 3:1 contrast against both the track and the played fill, in both themes.
  - When the thumb is inside a segment, `aria-valuetext` gets a suffix, for example "12 minutes 4 seconds, in ad, skipped automatically".
  - An `aria-describedby` summary reads, for example, "2 ads and 1 intro marked".
- **FR-29 Skip popover [P2, report in P3].**
  - A player button opens a popover with the two toggles, the status indicator (FR-31), the last skip (FR-27), and a list of the episode's segments: time range, kind, "Play anyway", and in P3 "Don't skip this".
  - Everything is keyboard reachable.
  - The Settings page shows the same two toggles, bound to the same keys.
- **FR-30 Segments arriving live [P1].** While the playing episode's status is `queued`, `running` or `learning`, the player polls `/api/2/me/segments` every 15 s. It stops on any final status, on pause, or after 15 min. New markers appear without interrupting playback, and FR-24 applies to them.
- **FR-31 Status indicator [P1].** Next to the toggles:
  - "Analysing…" for `queued` or `running`;
  - "Learning this podcast" for `learning`;
  - "No segments" for `done` with none;
  - "Analysis unavailable" with the reason in a tooltip for `failed` or `unsupported`;
  - "Skipping paused…" (FR-26).

  Nothing appears on the seek bar itself.
- **FR-32 Integration [P2].**
  - A skip uses the existing `seek()` path, so the seek burst closes the play segment and position sync stays correct.
  - After every skip, `navigator.mediaSession.setPositionState` is called.
  - Durations are shown in media time whatever the playback rate.

### F. Admin, operations and docs

- **FR-33 Admin card [P1, reports list in P3].** In `/admin`:
  - jobs by status;
  - episodes analysed and failed, with the last 10 errors (episode title and reason code, never a URL);
  - bytes used today against the cap;
  - in P3, the most recent reports.

  Buttons: "Re-analyse podcast", "Purge segments" for a podcast or for everything. Backed by `/api/admin/analysis/*`, admin only.
- **FR-34 Metrics and logs [P1].** On the metrics port:
  - `rpodder_analysis_jobs{status}`
  - `rpodder_analysis_episodes_total{result}`
  - `rpodder_analysis_bytes_total`
  - `rpodder_analysis_cpu_seconds_total`
  - `rpodder_analysis_duration_seconds` (sum and count)
  - `rpodder_segments{kind}`
  - `rpodder_segment_reports_total`

  Structured `tracing` fields carry UUIDs and reason codes, never URLs.
- **FR-35 Validation corpus [P1].** A labelled corpus of real episodes (local only, not committed) and a `cargo test --ignored` harness that reports precision (seconds of real content skipped) and recall per kind. Both are run before every `algo_version` bump.
- **FR-36 Docs [P1].**
  - `PRODUCT.md`: "the server downloads episode audio only to analyse it; it never stores or serves audio".
  - A note in `docs/specs/web-player.md` next to D1.
  - `docs/bot.md`: what the bot fetches, how often, and how to contact the maintainer or opt out.
  - Configuration docs, `config/rpodder.example.toml`, Helm `values.yaml` comments.
  - A user-guide page in neutral wording: "skip markers for recurring segments; playback jumps ahead; the publisher's file is unchanged and nothing is re-served". Avoid "ad blocker", "remove ads" and "ad-free".
- **FR-37 Feed User-Agent [P1, shared].** Replace the `TODO` URL in `fetcher.rs:115` with the real repository URL and the real version. This is the PWA PRD's FR-58; whichever lands first does it.

## Non-functional requirements

- **Performance, Pi 4 with SQLite:**
  - At most 2 min of CPU per hour of audio; the research estimates 25–40 s.
  - At most 64 MB of extra RSS with 1 worker (estimated under 10 MB for decoding plus 10–15 MB for one podcast's index).
  - Matching under 1 s per new episode with 20 retained episodes.
  - HTTP p95 latency does not regress by more than 10% while a job runs.
  - Write transactions from the worker stay under 50 ms (postings inserted in one short transaction per episode); no transaction is held across download or decode.
- **Bandwidth:**
  - About 40 MB per median episode.
  - On a 50-podcast household: backfill of about 6 GB over about 3 days under the 2 GB/day cap, then about 0.6 GB/day.
- **Storage:** about 130 KB per hour of audio (compressed fingerprint, energy track, postings). About 130 MB for 50 podcasts × 20 episodes.
- **Accessibility:** WCAG 2.2 AA, specifically 1.4.1, 1.4.11, 2.2.1, 2.4.11, 2.5.8 and 4.1.3 as applied in FR-27 to FR-29, plus `prefers-reduced-motion` for marker and toast animation.
- **Security:**
  - SSRF checks on every hop (FR-6).
  - Byte, duration and time caps, `catch_unwind`, a cancellation token (FR-6, FR-9).
  - Admin-only analysis endpoints.
  - Report endpoints authenticated and scoped by FR-17's visibility rule.
  - A security review before P1 ships.
- **Privacy:**
  - Tokens are never logged.
  - Segments of private feeds go only to subscribers.
  - Reports are personal data on multi-user instances: never shown per user, deleted with the account.
  - No audio is retained.
- **Multi-user scoping:** segments and fingerprints belong to episodes and are shared across users. Reports and preferences are per user.
- **Build:**
  - Cargo feature `audio-analysis`, on by default. `--no-default-features` builds without it (FR-1 then answers `disabled`).
  - No new native dependency; amd64 and arm64 images keep building with the existing Dockerfile.
  - rusty-chromaprint is vendored and hardened (no `todo!` or `expect` on input paths).
- **Degraded modes:**
  - Analysis off, capped or failing: the player behaves exactly as today, plus the indicator.
  - DAI mismatch: no skipping (FR-26).
  - API unreachable: no markers, no skips.

## Success metrics

| # | Metric | Target | How measured |
|---|---|---|---|
| M1 | Precision | Fewer than 1% of auto-skippable seconds are real content | Corpus harness (FR-35); in production, reports per 100 segments served below 2 |
| M2 | Recall | Intro and outro at least 90%; repeated baked-in ads at least 70%; DAI best effort (reported, no target) | Corpus harness |
| M3 | Coverage | At least 98% of queued episodes end `done` (not `failed` or `unsupported`) | `rpodder_analysis_episodes_total{result}` |
| M4 | CPU budget | p95 at or under 2 min of CPU per hour of audio on a Pi 4 | `rpodder_analysis_cpu_seconds_total` against analysed duration; a benchmark before P1 ships |
| M5 | Freshness | p50 at or under 2 min from play to segments, for an unanalysed episode on a Pi 4; new episodes analysed within one feed cycle when the queue is idle | Timestamps on job rows |
| M6 | Footprint | Extra RSS at or under 64 MB; analysis bytes within the daily cap | `/proc` on a Pi; `rpodder_analysis_bytes_total` |
| M7 | No regressions | Position sync and play-action tests stay green; HTTP p95 within +10% during jobs | Existing tests; a load check on the Pi |

## Risks and mitigations

| # | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| R1 | DAI makes the listener's copy differ from the analysed copy, so skips land on content. Measured: +64 s and +73 s against the feed on Megaphone and Art19; one ad adds at least 15 s. | High away from home | High | FR-26 duration guard (±2 s); never trust the feed duration; follow-ups for re-alignment |
| R2 | False positives: recurring music beds, cold opens, the show's own promos, or a voice over a jingle | Medium | High | FR-11 to FR-14 guardrails; distinctiveness filter; land 1 s early; `unknown` never skipped; Undo; reports; corpus gate |
| R3 | Publisher and industry backlash. Ad skipping on by default goes against Plex (manual), Overcast ("never skips ads automatically"), AntennaPod's stance and Podnews commentary. | Medium | Medium | Bot UA filtered by IAB/Blubrry/OPAWG; one fetch per instance; no stored or re-served audio; neutral docs; instance and user switches |
| R4 | Legal exposure. Fox v. Dish (C.D. Cal. 2015) found Dish's server-side "QA copies" made to mark ad boundaries infringing. Spotify's User Guidelines forbid ad-blocking tools for its services. Gracenote US11922967 covers podcast repetitive-content detection. Via LA licenses AAC decoders with no open-source exemption. | Low for a household, higher for a public instance | High | Transient decoding with no stored audio; client-side skipping; legal review before P2 (Open questions); AAC-LC only |
| R5 | Paid-feed accounts suspended for token use from the server | Low on a home Pi, higher on a hosted instance | High | Documented (FR-10); the user confirmed private feeds are analysed |
| R6 | Bandwidth storm on upgrade, because the feature is on by default | High | Medium | Backfill of 3, daily cap, rate limit, start delay (FR-5) |
| R7 | SQLite write contention on a single connection | Medium | Medium | Short write transactions; no transaction across I/O; batch postings |
| R8 | Decoder panics, malformed or hostile media, huge or endless streams | Medium | Medium | `catch_unwind`; caps; a dedicated thread; fuzz the demuxer path in CI later |
| R9 | rusty-chromaprint is lightly maintained (last release Oct 2024) and has panics on some paths | Medium | Low | Vendor and harden; fingerprints never mixed with fpcalc (`algo_version`) |
| R10 | symphonia gaps: HE-AAC with declared SBR, Opus, M4A with a trailing `moov`, mid-stream format changes in stitched files | Low (MP3 is 95.6% of feeds) | Low | Reason codes; a Range-backed source for a trailing `moov`; decoder rebuild |
| R11 | Storage on large instances (about 15 GB of fingerprints for 10k podcasts) | Low for the persona | Medium | Retention window, caps, instance switch; follow-up "analyse on first play" mode |
| R12 | Cross-podcast matching produces false ads (MinusPod narrowed its global matching for this reason) | Medium | Medium | At least 2 podcasts, at least 10 s, distinctiveness filter, corpus gate |

## Implementation hints

Loose; `/eg-new-feature` refines them.

- **Crates:**
  - A new `crates/rpodder-audio` (feature `audio-analysis`) holds decode, resample, fingerprint, energy, compression and the matcher. It is pure and has no database, so it is unit-testable with synthetic audio.
  - The worker, scheduler and enqueue hooks go in `rpodder-server/src/analysis/`.
  - The media client lives in `rpodder-feed`, shared with the PWA relay.
- **Migration `006_audio_analysis`, PG and SQLite, idempotent, added to `MIGRATIONS`:**
  - `analysis_jobs (episode_id PK, status, priority, attempts, lease_until, last_error, enqueued_at, updated_at)`
  - `episode_fingerprints (episode_id PK, algo_version, duration_ms, content_length, etag, fingerprint BLOB, energy BLOB, analysed_at)`
  - `fingerprint_postings (key, podcast_id, episode_id, offset)`, primary key `(key, episode_id, offset)`, `WITHOUT ROWID` on SQLite, deleted with the fingerprint
  - `episode_segments (id uuid v7, episode_id, start_ms, end_ms, kind, confidence, source, algo_version, created_at)`
  - `segment_reports (segment_id, user_id, created_at)`, primary key `(segment_id, user_id)`, cascading on user and segment delete
  - Plus a daily byte counter, either a table or in memory, flushed to the DB.
- **Repo traits:** `AnalysisRepo` (jobs, fingerprints, postings) and `SegmentRepo` (segments, reports), each with PG and SQLite implementations and wired through `with_repo!`. Mirror the router changes in `crates/rpodder-server/tests/*_integration.rs`.
- **Enqueue points:**
  - `feed_updater.rs` near `:371` for new episodes;
  - a scheduler task for backfill and re-analysis;
  - the `/api/2/me/segments` handler for priority 1.
- **Worker:**
  - A tokio task downloads into `std::sync::mpsc::sync_channel(8)` of 64 KB chunks.
  - A named OS thread decodes and fingerprints, then calls `setpriority`.
  - A semaphore sized by `RPODDER_ANALYSIS_WORKERS`.
  - The lease design lets a future `rpodder analyze-worker` share the same queue.
- **Matcher:**
  - Reimplement from the published descriptions; do not copy Jellyfin Intro Skipper's GPL-3.0-only code or TrimPlayer's GPL code.
  - Keep every constant in one `AlgoV1` struct.
  - A per-podcast in-memory index is built from postings for the matching pass and dropped afterwards.
- **Web:**
  - `player.svelte.ts`: segment state, a pure `skipScheduler.ts` (decides skip, button or nothing from position, previous position, seek flag, armed set and guard), polling and Undo.
  - `MiniPlayer.svelte`: overlay and slider decoration.
  - New `SkipPopover.svelte` and `SkipToast.svelte`.
  - `webDevice.ts`: the two keys, following `rpodder_web_sync_positions`.
  - `node --test` covers `skipScheduler.ts`.
- **Tests:**
  - `rpodder-audio`: unit tests on synthetic WAV (noise plus a shared jingle at known offsets).
  - `mock-rss.py`: `/feed/jingle` with 4 WAV episodes generated with stdlib `wave`, sharing an intro, an outro and one mid-roll spot at known offsets, plus a second feed sharing the spot.
  - Docker E2E `12_segments.sh`, using `wait_until` until `status == done`, then asserting segment kinds and boundaries within ±1 s.
  - Server tests for visibility, reports and the chapters mirror.
- **Gates before P1 ships:** a Pi 4 benchmark (1 h MP3 and 1 h AAC-LC: CPU, RSS) and a first corpus run.

## Interactions with the PWA PRD

- **Shared media client.** The PWA relay (its FR-43 to FR-51) and this analyser both need a media client without the feed fetcher's 30 s total timeout. Build it once in `rpodder-feed`.
- **Shared raw enclosure URL.** The PWA PRD adds a column for the raw enclosure URL. The analyser must fetch that same raw URL. Whichever lands first adds the column.
- **User-Agents.** Listener-driven fetches (relay, feeds) use `rpodder/<version> (+repo)`; analysis uses `rpodder-skipbot/<version> (+docs/bot.md)`. Both are submitted to OPAWG together.
- **Offline episodes.** When the PWA saves an episode offline, it also caches that episode's segments response, so skipping works offline. FR-26 then compares the saved file's duration, which also catches a download that came from a different DAI rendition.

## Open questions

- **OQ1 Legal review (before P2):** does the Fox v. Dish QA-copies holding reach transient in-memory decoding that keeps only fingerprints, for a household instance and for a public one? Is Spotify's User Guidelines ban on ad-blocking tools relevant to RSS enclosures fetched without an account? Do Gracenote US11922967's claims ("two or more" signals) read on fingerprint-only detection? What is the AAC-LC patent position (Via LA, no FOSS exemption; unverified US expiry 2028, extensions 2031; no EU data)? Germany's Axel Springer v. Eyeo remand is still open.
- **OQ2 The show's own promos:** should repeated self-promotion (memberships, merchandise, "subscribe to our other show") count as `ad`? Overcast deliberately leaves them alone. Detection cannot tell them apart from sponsor reads.
- **OQ3 Report threshold:** 2 distinct users or 1 admin. Is that right for a household?
- **OQ4 Corpus:** which podcasts to label (Italian shows such as Il Post via the tokenized proxy, plus English DAI-heavy shows on Megaphone, Acast and Art19), and who labels them.
- **OQ5 Toast timing:** R3 replaces the 5 s toast with 8 s, pause on hover or focus, and a persistent "Last skip". Is that acceptable?
- **OQ6 Megaphone ground truth:** use the undocumented `x-megaphone-payload-2` header (a byte cut list of inserted ads) to label DAI ads in the server's own copy? It is not documented and not exposed to browsers through CORS.
- **OQ7 HE-AAC share:** how many episodes in real subscriptions declare SBR? That decides whether an ffmpeg sidecar follow-up matters.
- **OQ8 Data still unverified:** the share of episodes (not revenue) that use DAI; Megaphone session and caching rules; Plex's auto-skip behaviour on seek and resume; how long Netflix shows "Skip intro".

## Sources and references

**Prior art**
- Jellyfin Intro Skipper: https://github.com/intro-skipper/intro-skipper (`ChromaprintAnalyzer.cs`, `PluginConfiguration.cs`, wiki); issues #804, #167, #234
- Jellyfin media segments: https://jellyfin.org/docs/general/server/metadata/media-segments
- Emby intro detection: https://emby.media/learn/articles/libraries-collections/scanning/analysis-previews/Library-Intro-Detection.html
- Plex: https://support.plex.tv/articles/skip-content/, https://support.plex.tv/articles/htpc-settings/; PlexAutoSkip: https://github.com/mdhiggins/PlexAutoSkip
- TrimPlayer: https://play.google.com/store/apps/details?id=com.trimplayer, source https://github.com/yonatanholdings/TrimPlayer (`TrimCopyCheck.java` with `TOLERANCE_MS = 10_000`, `TrimSkipGeometry`)
- MinusPod: https://github.com/ttlequals0/MinusPod (issues #541, #994, #252; fingerprint design spec 2026-11-11; release notes v2.102)
- Podly: https://github.com/jdrbc/podly_pure_podcasts
- SponsorBlock: https://github.com/ajayyy/SponsorBlock, https://wiki.sponsor.ajay.app/w/FAQ, https://web.sponsor.ajay.app/about, issues #124 and #1931
- AntennaPod: issue #4159; forum https://forum.antennapod.org/t/ability-to-skip-ads-in-the-podcast/212/15
- Podcast Addict skip and DAI Playback Adjustment: https://podcastaddict.com/faq/450, https://podcastaddict.com/changelog/2024_12
- Overcast Smart Skip: https://podnews.net/article/overcast-smart-skip-ad-skipping
- Podnews on ad skipping and open RSS: https://podnews.net/article/ad-skipping-to-kill-open-rss
- Podnews on PodcastAdBlock and Podtastic: https://podnews.net/article/podcastadblock-strips-ads-and-sells-shows, https://podnews.net/update/skipping-ad-player
- Skipper (iOS): https://apps.apple.com/us/app/skipper-auto-skip-podcast-ads/id6757127240
- Podcasting 2.0 namespace, issue #254: https://github.com/Podcastindex-org/podcast-namespace/issues/254

**Algorithm and stack**
- How Chromaprint works: https://oxygene.sk/2011/01/how-does-chromaprint-work/
- Chromaprint fingerprint compression: https://oxygene.sk/2010/11/binary-fingerprint-compression/
- Chromaprint: https://github.com/acoustid/chromaprint
- rusty-chromaprint: https://github.com/darksv/rusty-chromaprint
- acoustid-index: https://github.com/acoustid/acoustid-index
- pg_acoustid matcher: https://github.com/acoustid/pg_acoustid/blob/master/acoustid_compare.c
- audfprint: https://github.com/dpwe/audfprint
- Symphonia and its benchmarks: https://github.com/pdeljanov/Symphonia, https://github.com/pdeljanov/Symphonia/blob/master/BENCHMARKS.md
- Podcast audio formats (51k feeds): https://www.rssboard.org/news/219/downloading-50000-podcast-feeds-analyze
- Gracenote patent US11922967: https://patents.google.com/patent/US11922967

**Measurement, publishers, legal**
- IAB Tech Lab PTM Guidelines v2.3: https://github.com/IABTechLab/Podcast-Technical-Measurement/blob/main/PTM-Guidelines_v2.3.md
- OPAWG bots list: https://github.com/opawg/user-agents-v2/blob/master/src/bots.json
- IAB/ABC spiders and bots list: https://iabtechlab.com/software/iababc-international-spiders-and-bots-list/
- Blubrry statistics requirements: https://blubrry.com/support/statistics-documentation/blubrry-statistics-requirements/
- Patreon RSS security: https://support.patreon.com/hc/en-gb/articles/360001830391-RSS-feed-security-and-protection
- Fox v. Dish, 160 F. Supp. 3d 1139 (C.D. Cal. 2015): CourtListener opinion 7318247; summary https://www.copyright.gov/fair-use/summaries/fox-dish-cdcal2015.pdf
- BGH I ZR 131/23: https://heise.de/-10505898
- Via LA AAC: https://www.via-la.com/licensing-2/aac/, patent list https://www.via-la.com/wp-content/uploads/2026/09/26Q3-AAC-Patent-List-website.pdf
- GNU licence list: https://www.gnu.org/licenses/license-list.html
- Chromaprint licence: https://github.com/acoustid/chromaprint/blob/master/LICENSE.md
- OWASP SSRF cheat sheet: https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html

**Performance and DAI**
- IAB 2023 podcast ad revenue study: https://www.iab.com/wp-content/uploads/2023/10/IAB_US_Podcast_Advertising_Revenue_Study_2023_Part_2.pdf
- Sounds Profitable: https://soundsprofitable.com/article/the-many-flavors-of-dynamic-ad-insertion/
- Pacific Content, episode lengths: https://pacific-content.com/podcast-episode-lengths/
- Apple audio requirements: https://podcasters.apple.com/support/audio-requirements
- Live probes of Megaphone, Art19 and Acast on 2026-11-30 (byte-identical copies across User-Agents; +64 s and +73 s against the feed)

**UX and accessibility**
- WCAG 2.2 Understanding 2.2.1: https://www.w3.org/WAI/WCAG22/Understanding/timing-adjustable.html
- WCAG 2.2 Understanding 1.4.11: https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html
- WCAG 2.2 Understanding 2.5.8: https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html
- APG media seek slider: https://www.w3.org/WAI/ARIA/apg/patterns/slider/examples/slider-seek/
- Material 3 snackbar accessibility: https://m3.material.io/components/snackbar/accessibility
- Primer toasts: https://primer.style/accessibility/toasts/
- Flutter snackbar change: https://docs.flutter.dev/release/breaking-changes/snackbar-with-action-behavior-update
- Pocket Casts auto-skipping: https://support.pocketcasts.com/knowledge-base/auto-skipping-webplayer, https://support.pocketcasts.com/knowledge-base/auto-skipping-ios/
- Netflix on the origin of Skip Intro: https://about.netflix.com/news/looking-back-on-the-origin-of-skip-intro-five-years-later

## Out-of-scope follow-ups

- Per-podcast override of the two toggles. Every podcast app sets skipping per show, so users will ask.
- "Mark a segment we missed" and boundary editing (TrimPlayer, Intro Skipper's most requested feature).
- Re-aligning segments onto the listener's own copy: server-side alignment (TrimPlayer `copy_mapped`, 40–150 s), client-side WASM Chromaprint (needs CORS sample access), Megaphone payload ground truth (OQ6). Keeping segments that end before the first DAI insertion point when durations differ.
- Analyse-on-first-play mode for large instances.
- A separate `rpodder analyze-worker` process or container.
- An optional ffmpeg sidecar for HE-AAC and Opus, off by default.
- A sound cue on skip, off by default, and a "time saved" counter.
- Mid-episode stinger detection.
- Submitting the User-Agents to the OPAWG list (pull request) and the IAB spiders list (email). This is maintainer outreach, outside the code.
- Client support beyond the web player (AntennaPod or Kasts plugins reading `/api/2/me/segments` or the chapters mirror).
