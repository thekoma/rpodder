# PRD: Analysis on request, by listening strategy, and an Up next queue

Status: approved, 2026-12-01. Depth: standard. Research: web, plus the self-hosted SearXNG, Firecrawl and Camofox for blocked pages. Reviewed by ponytail (smallest complete change).

Related: [Skip recurring jingles and ads PRD](skip-jingles-ads-chromaprint-2026-11-30.md), whose risk R1 this PRD amends; spec `docs/specs/skip-segments-dai-copies.md` (status LED). The [PWA PRD](rpodder-pwa-offline-episodes-2026-11-30.md) stays independent.

## Executive summary

Today rpodder analyses the newest 3 episodes of a podcast when it gains its first subscriber, then every new episode. An old episode is analysed only when someone plays it, so its markers arrive minutes into playback, if at all, and it is compared with the newest episodes, whose jingles may have changed years ago. This PRD adds three things, in this order: a way to request analysis of any episode from the podcast page, with its state on the episode row, plus fingerprints kept for old episodes so they match their own era; a per-user, per-podcast strategy that analyses ahead of where the listener is (serial shows forward from the last episode played, news shows only the newest); and a server-side Up next queue in the web player, whose first items are analysed before they play.

## Problem statement

Ad and jingle skipping is only useful if the markers are ready when the episode starts. Listening habits differ by show: on a news podcast people play the newest episode and almost nothing else, while on a narrative series such as "Non aprite quella podcast" they start at episode 1 and move forward. The current rule (newest 3 plus new ones) fits the first case and misses the second. Users have no way to say "I am going to listen to these", and nothing tells them which episodes are analysed.

## Target users

- The household on a Raspberry Pi (primary persona of the Chromaprint PRD), one to ten users.
- Job: "When I pick the next episodes to listen to, I want their ads and jingles marked before I press play."
- Triggers: catching up on a series, queueing a few episodes for a commute, opening an old episode someone recommended.

## Current state

- Analysis queue (`analysis_jobs`, one row per episode, `ON CONFLICT (episode_id) DO NOTHING`): priorities playing 1, new 2, backfill 3, low 4 (`rpodder-core/src/types.rs:441`). Only playing passes the daily cap and the start delay (`analysis/worker.rs:256`). Playing promotions are limited to 10 per user per hour, in memory (`analysis/limiter.rs`).
- Scheduler (`analysis/scheduler.rs`): newest 3 at first subscription, `queue_new` for new episodes, a full pass every 30 min and a wake on feed updates.
- Fingerprints: kept for the newest 20 episodes per podcast. An older episode is analysed "transient": segments only, compared with the newest 20, nothing stored (`worker.rs:435`). So "Analyse" on an old episode already works, but finds nothing when the show's jingles have changed since. A new episode is compared with every retained fingerprint of its podcast (`load_candidates`, `worker.rs:544`) plus cross-podcast postings. Measured cost: about 355 KB per hour of audio.
- Feeds: parsed with feed-rs 3.0.0; `itunes:type`, `episodeType`, season and episode are not stored; episodes are ordered by `released`. A feed answering 304 skips the episode update (`feed_updater.rs:196` returns before `EpisodeRepo::update` at :378). At most 5000 episodes per feed are kept (`cap_episodes`).
- Listening data: gpodder episode actions (play, download, delete, new) from every device; nothing feeds them into the scheduler.
- Web UI: the podcast page (`web/src/routes/discover/podcast/+page.svelte`, data from `/api/2/data/podcast/episodes.json`, which already sends `has_segments`) lists episodes with play and download; no per-episode menu, no analysis state. The player holds one episode, no queue, no auto-advance. The status LED on the skip button (breathing dot, hollow ring, square) shows the analysis state of the episode being played; the player polls every 15 s and stops after 15 min.
- `user_settings` supports a podcast scope, but `/api/2/settings` ignores `scope_id` (`routes/settings.rs:120`).

## Decisions taken

G items are the user's answers (the option text they picked, condensed). R items are refinements from the research and from the ponytail review; the design review can overturn them.

| # | Decision | Source |
|---|---|---|
| G1 | Any user subscribed to the podcast can request analysis. | User |
| G2 | Results are shared by everyone; who asked is never shown. | User |
| G3 | Two actions per episode: "Analyse" and "Analyse this and the next 5" (podcast order). | User |
| G4 | Episode rows show the analysis state with the player's LED vocabulary. | User |
| G5 | Three strategies per podcast: "Newest episodes", "Ahead of where I am", "On request only". Default from `itunes:type`: serial → Ahead, episodic or missing → Newest. | User |
| G6 | Ahead analyses the next 2 episodes after the last one played, recomputed at every play from any synced device. | User |
| G7 | The strategy is per user. | User |
| G8 | Up next on the server per user: add to end / play next, remove, drag to reorder, auto-advance at the end of an episode. | User |
| G9 | The first 3 Up next items are analysed with a priority above new episodes. | User |
| G10 | gpodder `download` actions are a signal to analyse those episodes. | User |
| G11 | New episodes of serial podcasts the user follows go to Up next. | User |
| G12 | A per-user daily cap, configurable, inside the instance daily cap. | User |
| G13 | Fingerprints: the newest 20 always kept, up to 200 per podcast, unused ones removed after 20 days. | User |
| G14 | Success: at least 80% of episodes ready at start, at most 30% of extra analyses wasted. | User |
| G15 | Back catalogue only on a user action or signal, never a sweep. Amends R1 of the Chromaprint PRD. | User |
| G16 | Phases: 1 state + "Analyse" + fingerprints; 2 strategy + download signal; 3 Up next with the serial rule. PWA independent. | User |
| G17 | A request that cannot run shows a toast, and the row LED keeps the reason. | User |
| G18 | Prometheus metrics by origin; logs without URLs. | User |
| R1 | Podcast order is (season, episode) when every full episode is numbered, else publication date. Trailers and bonus episodes are never "next". | Research: Apple Podcasts Connect spec |
| R2 | The strategy setting names where its default came from ("default for serial feeds"), because feeds are often mislabelled. | Research: Apple Community threads |
| R3 | Bounded comparison set: newest 20 plus the 10 nearest retained episodes by publication date. With 200 retained, matching CPU does not grow tenfold, and an old episode is matched against its own era. | Code: `load_candidates` compares with every retained fingerprint |
| R4 | Play and download actions from synced devices count only when their timestamp is within 24 h of the upload, so a new device uploading its history does not trigger a sweep. | Research: AntennaPod sends `download` on finish; ponytail |
| R5 | "Now playing + Up next": the current episode is not in the list; starting an episode removes it from the list. Auto-advance stops at the end of the list and never walks the archive. | Research: Pocket Casts, AntennaPod |
| R6 | Two add actions, "Play next" and "Add to Up next", instead of a global enqueue-location setting. | Research: AntennaPod forum requests |
| R7 | Auto-add appends a new episode when its predecessor in podcast order was played by the user or is in their Up next. No count cap: only the first 3 items are analysed, so the rest cost nothing, and removing an item stops the chain. | Elephant; ponytail's narrower rule would skip an episode published while its predecessor is still queued |
| R8 | Besides drag (G8), every item has Move up, Move down and Remove; "Play next" doubles as move to top. Moves are announced in a live region. | WCAG 2.2 SC 2.5.7 |
| R9 | A request over a cap is deferred to the next UTC day, not refused, with the mechanism the instance cap already uses. | Elephant; ponytail (cheaper than refusing) |
| R10 | Five priority levels: playing 1, soon 2 (new), new 3, backfill 4 (also ahead, download hints and "the next 5"), low 5. Soon skips the start delay but not the caps. | Ponytail: a request just after a restart would otherwise wait up to 60 min |
| R11 | Per-user usage is counted in memory per (user, UTC day), next to the limiter. A restart resets the day's per-user count; the instance cap still holds. | Ponytail |
| R12 | Up next reorder is last write wins: `PUT` sends the ids in order, unknown ids are ignored, items missing from the `PUT` go to the end. | Ponytail: 1–10 users, K6 low |
| R13 | The phase 2 migration clears `etag` and `last_modified` on podcasts, so every feed is read in full once and the new fields fill. | Ponytail: 304 skips the episode update |

**Design changes (phase 1)**, from [the phase 1 design](../specs/analysis-requests-phase1.md): R3 uses the `keep` retained fingerprints nearest by release date (20 by default) instead of "newest 20 plus 10 nearest", because the jingle share is divided by the peer count; R9's deferral is a queued job that no worker claims until the UTC day changes, not a `not_before` date, and applies only to jobs charged to a user over their cap; FR-25's "ready at play" counter moves to phases 2 and 3. After implementation the user set both daily caps (instance and per user, G12) to `-1`, no cap, by default; an admin sets them on shared instances.

## Proposed solution

Every analysis job records why it exists (its origin): playing, request, queue, ahead, download, new, backfill. Origins map to five priority levels, and the user-driven ones count against the per-user daily cap. Three user surfaces feed the queue:

1. A per-episode menu on the podcast page with the two Analyse actions, and an analysis indicator on every row. Old episodes keep their fingerprints and are matched against neighbours of their own era.
2. A strategy per podcast, defaulting from the feed type. "Ahead" reacts to play actions from any device and queues the next 2 episodes in podcast order.
3. An Up next list in the web player. Its first 3 items are analysed early, it auto-advances, and new episodes of serials the user is following along join it.

## Scope

**In**
- Phase 1a: episode menu with "Analyse" and "Analyse this and the next 5"; row indicator; toasts; per-user daily cap; job origins and the "soon" level; metrics.
- Phase 1b (same phase, measured on its own): fingerprints kept up to 200 per podcast with cleanup; bounded comparison set.
- Phase 2: parse and store `itunes:type`, `itunes:episodeType`, season and episode; per-user per-podcast strategy; Ahead on play actions; download hints.
- Phase 3: server-side Up next (API, panel in the player, Play next / Add to Up next / Remove / Move / drag), auto-advance, analysis of the first 3 items, auto-add for serials (needs phase 2).

**Out**
- Syncing Up next to gpodder clients: the gpodder API has no queue endpoint, and AntennaPod's own request is still open (#6036). Up next works only in the web player, and advances only while it is open.
- Several queues, playlists, smart filters, an Inbox (Castro style).
- Automatic analysis of a whole back catalogue, or a "whole series" button.
- Queueing episodes at subscription before any play (G6 is "after the last one played").
- Downloading audio for offline use (PWA PRD).
- Fixing `scope_id` in the gpodder `/api/2/settings` route (separate bug).
- Showing who requested an analysis, to anyone, admin included.

## User stories

- As a listener of a serial show, I want the next episodes marked before I get to them, so I never hear the same intro twice.
- As a news listener, I want only the newest episode analysed, so nothing is downloaded for episodes I will never open.
- As a listener who found an old episode, I want to ask for its analysis and see when it is ready.
- As a commuter, I want to line up a few episodes, have them play one after the other, and have their markers ready.
- As a listener whose phone (AntennaPod) downloads episodes, I want those episodes analysed too.
- As the admin, I want user-driven downloads bounded per user and visible in metrics by origin.

## Functional requirements

### A. Request and indicator (phase 1a)

- FR-1 Each row on the podcast page has an episode menu with "Analyse" and "Analyse this and the next 5". The actions show only to users subscribed to the podcast, when analysis is on and the episode is analysable.
- FR-2 "Analyse" queues the episode with origin `request` at level soon (FR-22). An episode already done, queued or running fetches nothing; the row shows its state.
- FR-3 "Analyse this and the next 5" queues the episode (soon) and the next 5 full episodes in podcast order (backfill level), skipping those already done or queued. Podcast order is publication date until phase 2 brings R1.
- FR-4 Each row shows one of: not analysed, working (queued or running), waiting (deferred by a cap, with the resume time), segments found (with a count), no segments, failed. States derive from the job status and the segments; the shapes reuse the player LED (`statusLed`). Every state has an accessible name and a tooltip; colour is never the only cue.
- FR-5 While a visible row is working, the page refreshes all row states with one request, on the player's poll interval (15 s) and with its 15-minute stop.
- FR-6 A request that cannot run now shows a toast (`role="status"`) with the reason, and the row keeps it in its tooltip. Reasons: per-user daily cap (deferred, resume time shown in local time), instance daily cap (deferred), not analysable (format or duration), analysis off. Deferred jobs run by themselves after the reset.
- FR-7 Per-user daily cap `RPODDER_ANALYSIS_USER_DAILY_MB` (default 512, `0` = none), inside `RPODDER_ANALYSIS_DAILY_MB`, on the UTC day, counted in memory (R11). Bytes of jobs with origin request, queue, ahead or download are charged to the user who caused the job first. Playing (limiter and cap bypass unchanged), new, backfill and recompute are not charged.
- FR-8 API (rpodder-only): `POST /api/2/me/analysis/requests` with `{episode_id, following: 0..5}` returns the state of each episode it touched; 403 when the user is not subscribed, 404 for an unknown episode; when analysis is off it answers like the segments route. `episodes.json` gains an additive per-episode `analysis` object (state, segment count, reason, resume time) through one `LEFT JOIN analysis_jobs`, only for subscribers.

### B. Fingerprints of old episodes (phase 1b)

- FR-9 The newest 20 fingerprints per podcast are always kept. Older analysed episodes keep theirs too, up to 200 per podcast. Each fingerprint has a `last_used_at`, touched when it is loaded as a match candidate. The 30-minute full pass removes fingerprints outside the newest 20 unused for 20 days; above 200 the least recently used go first. Segments of an episode whose fingerprint is removed stay.
- FR-10 A newly analysed episode is compared with at most the newest 20 retained fingerprints of its podcast plus the 10 retained episodes nearest by publication date, and with cross-podcast postings as today.

### C. Strategy (phase 2)

- FR-11 The feed parser stores the channel `itunes:type` and, per episode, `itunes:episodeType`, season and episode (itunes or podcast namespace). Missing values stay empty. The phase 2 migration clears every podcast's `etag` and `last_modified` (R13).
- FR-12 Each user has a strategy per subscribed podcast: "Newest episodes" (nothing beyond today's behaviour), "Ahead of where I am", "On request only" (no ahead and no download hints for this user). New-episode analysis and the initial backfill stay instance-wide. The default follows G5; the podcast page shows the strategy and its source and lets the user change it, through an rpodder-only route storing a podcast-scoped user setting.
- FR-13 Ahead: when a play action for an episode of the podcast arrives from any device (R4 applies), the next 2 full episodes after it in podcast order that are not analysed are queued with origin `ahead`. Repeated actions queue nothing new.
- FR-14 Podcast order follows R1 and drives FR-3, FR-13 and FR-20.
- FR-15 Download hints: a `download` action uploaded by a client (R4 applies) queues that episode with origin `download`, unless the user's strategy for the podcast is "On request only".

### D. Up next (phase 3)

- FR-16 Each user has one Up next list on the server, at most 500 items: the episodes to play after the current one. Starting any episode removes it from the list. Items of podcasts the user is no longer subscribed to are left out when the list is read.
- FR-17 The episode menu on the podcast page and in the player offers "Play next" and "Add to Up next". List items can be dragged (pointer and keyboard) and have Move up, Move down and Remove. Every move is announced in a polite live region ("Moved to position 2 of 5").
- FR-18 The player has an Up next button with the item count; it opens the list as a panel on desktop and a sheet on phone.
- FR-19 When an episode ends (including an outro skipped to the end), the player starts the head of Up next, which leaves the list. At the end of the list the player stops.
- FR-20 Auto-add (needs phase 2): when the feed updater adds a new full episode to a podcast for which a user's strategy is Ahead, it is appended to that user's Up next if its predecessor in podcast order was played by the user or is in their Up next (R7).
- FR-21 The first 3 items are queued for analysis with origin `queue` at level soon whenever the list changes. Items that move down are not dequeued.
- FR-22 API (rpodder-only): `GET /api/2/me/up-next`; `POST` adds `{episode_id, at: "next" | "end"}`; `DELETE /api/2/me/up-next/{episode_id}`; `PUT` with the ids in order (R12).

### E. Priority, operations, docs

- FR-23 Levels per R10. Within a level, today's ordering.
- FR-24 Each job records its origin. The user charged for it is cleared in the same update that marks the job done or failed.
- FR-25 Prometheus, no user labels: `rpodder_analysis_jobs_total{origin,outcome}` (outcome includes `deferred`), `rpodder_analysis_bytes_total{origin}`, `rpodder_segments_ready_at_play_total{ready,source}`.
- FR-26 Logs carry job id, origin and podcast id; never feed, enclosure or copy URLs.
- FR-27 Docs: web-ui.md (menu, row states, strategy, Up next), audio-analysis.md (origins, per-user cap, retention, comparison set, the SQL query for wasted analyses), the configuration table, API_REFERENCE.md.

## Non-functional requirements

- **Performance:** request and Up next endpoints under 100 ms p95 on a Pi 4 with SQLite (inserts only; the work runs in the scheduler). The episode-actions upload adds at most one indexed query per podcast in the upload. After phase 1b, at most 30 same-podcast comparisons per analysis (today up to 19).
- **Footprint:** no new dependency (quick-xml 0.42 is already in the tree through feed-rs). Disk worst case 200 fingerprints × ~0.27 MB (45-min episode) ≈ 53 MB per podcast, reached only for podcasts users dig into.
- **Accessibility:** WCAG 2.2 AA. Reorder without dragging (2.5.7); states by shape and text, not colour alone (1.4.1), indicators at 3:1 (1.4.11); confirmations in `role="status"`, errors in `role="alert"` (4.1.3); toasts may auto-dismiss because the row keeps the reason (2.2.1).
- **Security and privacy:** every new route behind `require_auth_layer`; Up next and strategy scoped to the authenticated user; requests need a subscription; private-feed episodes stay subscriber-only; the charged user is cleared from the job when it ends, and per-user usage lives only in memory. The use of play history to choose episodes is documented. Shared results reveal that an old episode was analysed, never by whom (G2).
- **gpodder compatibility:** no change to `/api/2` shapes. The episode-actions handler only gains side effects.
- **Build variants:** with `--no-default-features` or with analysis off, the Analyse actions and row indicators are hidden; Up next still works.

## Success metrics

| Metric | Target | Method |
|---|---|---|
| Ready at start | ≥ 80% | `rpodder_segments_ready_at_play_total{ready="true"}` over all, for episodes started from Up next or on a podcast with Ahead, over 30 days |
| Wasted analyses | ≤ 30% | SQL query in audio-analysis.md: jobs with origin request, queue, ahead or download whose episode has no play action from any user within 30 days |
| Matching CPU (phase 1b) | ≤ +20% per analysis | Analysis duration before and after phase 1b |
| Deferrals | < 5% of requests | `rpodder_analysis_jobs_total{outcome="deferred"}`; tells whether 512 MB is right |

## Risks and mitigations

| # | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| K1 | IAB §7 item 2 asks not to preload "unless the intent was clearly to play". Ahead, Up next and download hints infer intent. | Medium | Low | The bot User-Agent already keeps these fetches out of counts; per-user and instance caps; only the first 3 Up next items are analysed; "On request only" one click away |
| K2 | 200 retained fingerprints multiply matching CPU on a Pi. | High without R3 | High | FR-10; phase 1b measured on its own |
| K3 | A new device uploads its whole history and triggers a sweep. | Medium | Medium | R4 24 h window; per-user cap |
| K4 | `itunes:type` is missing or wrong. | High | Low | Override per podcast, source shown (R2) |
| K5 | Serial order wrong: missing numbers, trailers, decimals like 100.5. | Medium | Low | R1 fallback to publication date; trailers and bonus excluded |
| K6 | Two tabs reorder Up next at once. | Low | Low | Accepted: last write wins, nothing is lost (R12) |
| K7 | "This and the next 5" sends 6 requests to one CDN. | Medium | Medium | One worker by default; honour 429 and Retry-After, one transfer per host with several workers (OQ3, before phase 1) |
| K8 | With open registration the household GDPR exemption likely no longer applies. | Low for the persona | Medium | Documented purpose, per-user data only, no requester shown |
| K9 | Old enclosure URLs are gone (404, expired CDN). | Medium | Low | Failed state with reason on the row; no retry storm |
| K10 | Many feeds list only their latest episodes, so episode 1 of a series may be unknown. | Medium | Low | Ahead and "the next 5" work on the episodes the feed lists; documented |

## Implementation hints

- One migration pair per phase, in PostgreSQL and SQLite, each reversible on its own: phase 1a `analysis_jobs.origin`, nullable `requested_by`, and `UPDATE … SET priority = priority + 1 WHERE priority >= 2`; phase 1b `last_used_at`; phase 2 podcast `itunes_type`, episode `episode_type`, `season`, `episode_number`, and the `etag`/`last_modified` reset; phase 3 `up_next(user_id, episode_id, position, origin, added_at)`.
- feed-rs 3 exposes season and episode on `entry.media[].season/.episode`; `itunes:type` and `episodeType` need a small quick-xml pass over the same bytes, matched by namespace URI, joined by guid. Verify on the pinned 3.0.0.
- The episode-actions upload handler sends play and download events to the scheduler over a channel; the scheduler resolves strategy, order and caps.
- Per-user usage map next to `limiter.rs`; deferral sets the job's next attempt to the next UTC midnight, as the instance cap does.
- Web: reuse `statusLed` from `web/src/lib/segments.ts` for rows; one episode menu component for the podcast page and the player; Up next state next to `player.svelte.ts`. Design the row states and the Up next panel with Impeccable in `/eg-new-feature`.
- Tests: repo tests on SQLite, integration tests for the new routes, Docker E2E with the mock RSS server on both databases (`COMPOSE_PROJECT_NAME=rpodder-e2e`).

## Open questions

- OQ1 Is 512 MB the right per-user default? About 9 hours of 128 kbps audio.
- OQ2 The 20-day window has no public data behind it (no published figures on ad flight length). Measure how long cross-podcast spots keep matching once `last_used_at` exists.
- OQ3 Does the media fetcher honour 429 and Retry-After, and limit one transfer per host with several workers? Answer before phase 1.
- OQ4 Share of serial feeds: no public figure; count from the index after phase 2.
- OQ5 Needs human verification: R1 of the Chromaprint PRD cites Blubrry's advice against back-catalogue downloads; this round could not find that text.

## Sources and references

UX and prior art
- AntennaPod queue: https://antennapod.org/documentation/queue/how-to-use , https://antennapod.org/documentation/queue/lock , https://forum.antennapod.org/t/optional-to-select-enqueue-location-at-the-time-of-adding-episode-to-queue/5442 , https://forum.antennapod.org/t/episodic-versus-sequential/3256 , https://forum.antennapod.org/t/automated-download-from-oldest-episode-to-newest/6697
- Pocket Casts Up Next: https://support.pocketcasts.com/article/up-next-continuous-playback/ , https://forums.pocketcasts.com/forums/topic/feature-request-auto-download-and-auto-add-to-up-next-from-oldest-to-newest
- Castro triage: https://sixcolors.com/post/2016/08/castro-2-inbox-triage-for-podcast-episodes/
- Overcast Smart Skip: https://podnews.net/article/overcast-smart-skip-ad-skipping
- Open-source skippers: https://github.com/jdrbc/podly_pure_podcasts , https://github.com/ttlequals0/MinusPod

Standards and code
- Apple serial/episodic and tags: https://podcasters.apple.com/support/5468-series-apple-podcasts , https://help.apple.com/itc/podcasts_connect/#/itcb54353390 ; automatic downloads: https://podcasters.apple.com/support/1662-automatic-downloads-on-apple-podcasts
- Podcasting 2.0 season and episode: https://github.com/Podcastindex-org/podcast-namespace/blob/main/docs/tags/season.md , https://github.com/Podcastindex-org/podcast-namespace/blob/main/docs/tags/episode.md
- feed-rs: https://github.com/feed-rs/feed-rs
- AntennaPod `download` action: https://github.com/AntennaPod/AntennaPod/blob/master/net/download/service/src/main/java/de/danoeh/antennapod/net/download/service/episode/MediaDownloadedHandler.java ; queue sync request: https://github.com/AntennaPod/AntennaPod/issues/6036
- gpodder events: https://github.com/gpodder/mygpo/blob/master/doc/api/reference/events.rst ; Kasts sync: https://github.com/KDE/kasts/blob/master/src/sync/sync.cpp ; Nextcloud gpoddersync: https://github.com/thrillfall/nextcloud-gpodder

Compliance and accessibility
- IAB Tech Lab Podcast Measurement Guidelines v2.2 §5.3, §7: https://podnews.net/uploads/iab-v2.2-pc-and-final.pdf ; v2.3: https://github.com/IABTechLab/Podcast-Technical-Measurement/blob/main/PTM-Guidelines_v2.3.md
- Host bot filtering: https://blubrry.com/support/statistics-documentation/blubrry-statistics-compared-to-other-statistics/ , https://support.transistor.fm/en/article/what-is-bot-traffic-how-does-it-affect-podcasts-q165f4/ , https://openrss.org/work/170
- GDPR household exemption: https://dataprotection.ie/en/faqs/general/what-household-exemption
- WCAG 2.2: https://www.w3.org/WAI/WCAG22/Understanding/dragging-movements , https://www.w3.org/WAI/WCAG22/Understanding/use-of-color.html , https://www.w3.org/WAI/WCAG22/Understanding/status-messages.html , https://www.w3.org/WAI/WCAG22/Understanding/timing-adjustable.html

## Out-of-scope follow-ups

- Feed a serial into Up next one episode at a time as the previous one finishes (an unmet request in Pocket Casts and AntennaPod).
- The episode menu in the history view.
- An auto-advance switch; a per-user enqueue default.
- An instance-wide default strategy for open-registration instances (K8), if asked.
- A `/api/2/queue` extension if a gpodder client ever wants queue sync.
- An inactivity pause for Ahead (Apple pauses after 15 days without plays), if wasted analyses exceed the target.
