# Brief: web player, cuts, Up next and listening stats

Status: confirmed by the user on 2026-12-02. This is the design brief (impeccable `shape`). Each phase gets its own design doc and `/eg-new-feature` cycle.

**Visual reference.** The "rpodder player mocks" Design canvas, approved on 2026-12-02 (private Artifact `GKNR6F6HRquLAD6aUwvdmn`). It has six artboards:
- **Main:** the Now playing panel and the seek bar;
- **UpNext:** the queue;
- **SeekBar:** the states of the bar;
- **Phone:** the same content on a phone;
- **Podcast:** the cuts on a podcast's page;
- **Listening:** the stats, with sample data.

Related: [PRD analysis on request + Up next](../prds/analysis-on-request-up-next-2026-12-01.md) (section D), [web player spec](web-player.md).

## 1. Job and audience

Most users of an instance (1 to 10 people) listen to long episodes (up to 4 hours) in the web player while working at a desktop, and sometimes on a phone. The player is a tool: it should read at a glance and not get in the way (Operate mode).

The user needs to:
- know where they are in an episode and what rpodder cut;
- seek precisely;
- line up what to play next;
- keep their place when the page reloads;
- see how much time rpodder saves them.

## 2. Outcome and proof

- **One seek bar:** a single full-width bar that also keeps a record. Skipped cuts stay visible as gaps in the red line and can be replayed.
- **Now playing panel:** a side panel on desktop and a sheet on a phone, with the episode description and the list of cuts and their states.
- **Reload:** after a page reload, the same episode is ready, paused, 5 s before where the user left off.
- **Podcast page:** how much advertising rpodder found on that podcast, and per-podcast skip or keep choices.
- **History page:** audio hours listened (all devices) and the time of ads and intros skipped (web player).
- **Real numbers:** all of them come from the actual analysis, not estimates. One example, for BSMT: 20 of 755 episodes analysed, 34 min 46 s of ads, 4.8% of the audio.

## 3. Direction

- **Visual authority:** the existing "Reading Room Catalog" world in DESIGN.md, with nothing added. That means:
  - the catalog card with its red top rule;
  - brass mono figures;
  - stamps that never vanish;
  - the True Scale Rule;
  - hatching only for ads.
- **Thesis:** the bar is the record, the panel is the ledger. The bar is the focal point.
- **Mocks vs tokens:** the mocks set composition and copy. Values come from the DESIGN.md tokens, not from the mocks.

## 4. Scope, by phase (order A → D → B → C)

### A. Player, plus skip collection

**Seek bar.**
- A single bar; the small range slider goes.
- 4 px at rest, 8 px on hover or focus.
- A knob at the playhead, and a label with the time and the content under the pointer.
- Click or drag to seek.

**Persistent cuts.**
- An executed skip becomes a gap with ink edges. On hover the label reads "skipped · click to replay".
- A click replays the cut, which is not skipped again during this play (today's disarmed segments).
- The skip toast with Undo stays as it is.

**Now playing panel.**
- The description as plain text (`plainText`, as on the podcast page).
- The cuts list. Each row has the time, the kind, the duration, a stamp (Skipped, "will skip" or "kept") and Replay.
- A summary line: "N skipped · M:SS saved".

**Restore after a reload.**
- It reuses the per-user local entry the player already writes (`#saveLocal` / `localSet`), plus one "last episode" key.
- On load, the player comes back paused at position − 5 s, and Play resumes. It never autoplays.
- The Space key also resumes, but only when all of these hold:
  - nothing has focus (`e.target` is `document.body` or `document.documentElement`);
  - no modifier key is pressed;
  - the event is not a repeat (`!e.repeat`) and not part of a composition (`!e.isComposing`);
  - an episode is loaded.
- When it acts, it calls `preventDefault` so the page does not scroll. That single check leaves Space to the seek bar, the Up next drag, menus and any future widget.

**Skipped cuts after a restore.** They are derived, not stored: the segments that end before the restored position and whose kind the preferences skip. Known limit: a cut the listener jumped over by seeking shows as skipped. A one-line comment in the code says so.

**Skip collection.** When the 8 s Undo window closes, the client sends `POST /api/2/me/skips` with `{episode_id, kind, seconds}`.
- `kind` is `ad`, `intro` or `outro`.
- `seconds` is the jump target minus the position at the moment of the skip, from 1 to the episode duration.
- The server derives the podcast from the episode and stamps the UTC day when the report arrives, never the client's day.
- The server adds the seconds and the count to a counter per (user, podcast, day, kind), with an upsert.
- A report is lost if the tab closes inside the Undo window. This is an accepted shortcut, marked `shortcut:` in the code: no sendBeacon, no retry queue.

### D. Listening stats

A "Listening" tab on the History page, with totals, monthly bars, a per-podcast table and a period selector.

**Audio hours.**
- Group the play actions by listening stretch: the same user, episode, device and `started`. A stretch counts the highest position minus `started`, never below 0. A play action without `started` counts 0.
- Grouping matters because the web player uploads several play actions per stretch with growing positions, so summing them all would inflate the total.
- Every seek and every auto-skip closes the stretch (`#autoSkipTo` → `#beginSeekBurst` → `#endSegment`), so skipped ads never count as listened.
- Computed on read with one GROUP BY. It needs an index on (user_id, action, timestamp), and no new table.

**Labels.** The hours are labelled "audio hours", because at 1.25× an hour of audio takes 48 minutes. Skip figures read "since <date>", where the date is the first counter row.

### B. Podcast page

**"Cuts on this podcast".** A section below the catalog card, computed on read. It shows:
- "N of M analysed": M is the number of episodes in the feed, N the number with a finished analysis;
- the total ad time;
- the average per analysed episode;
- the share of the audio;
- the intro and outro counts.

**Per-podcast Skip / Keep.** Two choices, for ads and for intros/outros.
- They are stored in the account settings the player already reads, under the keys `rpodder_skip_ads:<podcast_id>` and `rpodder_skip_jingles:<podcast_id>`.
- A missing key means the account setting applies.
- No backend change is needed: the settings POST already merges one key at a time.

**True-scale cut map on each episode row.** One batched segments read for the episodes of a page, with the same filters as `/me/segments` (reported and suppressed segments), one page at a time.

**The mock's "Analyse the next 10" button is deferred, not dropped.** Its place goes to the PRD phase 2 strategy selector (Ahead / Newest only / On request). Until then, the per-row "Analyse" and "Analyse this and the next 5" cover the need.

### C. Up next

PRD phase 3, FR-16 to FR-19 and FR-21:
- a list stored on the server;
- Play next and Add to Up next;
- drag with a keyboard alternative;
- auto-advance;
- the first 3 items analysed early.

Auto-add for serials (FR-20) waits for PRD phase 2.

### Out of scope

- Syncing Up next or skips to gpodder clients.
- Shared or public stats.
- New dependencies.
- A new visual world.
- Changing the auto-skip rules.

The settings handler ignores `?podcast=`, `?device=` and `?episode=`: `scope_id` is always `None` in `routes/settings.rs`. That is a separate `/eg-fix-bug`.

## 5. States and ranges

**Durations.** Episodes run from 2 minutes to 4 hours. A 15 s cut in a 4 h episode is about 1 px wide at 1440 px, so cut marks and hatching are at least 6 px wide.

**Cuts.** An episode has from 0 to about 20 cuts; the panel list scrolls.

**Analysis.**
- Not analysed: a plain bar, and the panel shows "Not analysed yet" with the existing Analyse action.
- Queued or analysing: the existing LED vocabulary.
- Done with no cuts: "No cuts found".
- Failed.

**Keep preference.** Cuts show the "kept" outline, without hatching.

**Finished.** An episode is finished when position ≥ duration − 30 s, the rule the web UI already uses in three places. These episodes are never restored:
- a finished one;
- one no longer in the feed;
- one that belongs to another user.

**Restore and Up next.** After a reload the restored episode wins, and Up next stays as it was.

**Up next.** The list can be empty or full (500 items). Items of podcasts the user no longer follows are hidden (FR-16).

**Stats.**
- No data yet.
- Hours but no skips yet ("since <date>").
- A network error.

**Analysis off, or a build without `audio-analysis`.**
- No cuts, and no cuts section on podcast pages.
- The skips route exists but is never called.
- Up next and audio hours still work.

## 6. Interaction and layout

**Panel.**
- From 1024 px, the 400 px panel pushes the content instead of covering it, so the user can keep browsing.
- It opens from a button in the player bar, which remembers its state. It is not modal.
- Below 1024 px, today's full-screen sheet stays, with the same content.

**Seek bar.**
- `role=slider`, with `aria-valuetext` such as "1:04:12 of 2:29:12".
- Keys: ←/→ move 5 s, PageUp/PageDown 60 s, and Home/End go to the start and the end.
- On a phone the knob is always visible, and the touch target is 44 px tall.
- Seeking into a cut that would be skipped does not skip it: the user's intent wins (`userSeeked`, as today).
- The label shows what is under the pointer. Snapping to the nearest cut is deferred until real use shows it is needed.

**Motion.** With reduced motion, the bar thickens instantly.

**Up next.** Every move is announced in a polite live region ("Moved to position 2 of 5"), as FR-17 requires.

**Copy.** All UI copy is in English, like the rest of the app.

## 7. Constraints

- Svelte 5, Tailwind v4 and the DESIGN.md tokens. No new library: drag uses pointer events.
- The backend pieces are the skips, the stats, the podcast aggregate, the batched segments read and Up next. Each one must have:
  - idempotent migrations on PostgreSQL and SQLite;
  - routes behind `require_auth_layer`, with data visible only to its user;
  - indexed, bounded queries that run well on a Raspberry Pi;
  - no URLs in logs.
