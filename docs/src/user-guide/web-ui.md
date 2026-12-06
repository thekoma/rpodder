# Web Interface

rpodder includes a built-in web interface built with Svelte 5 and Tailwind CSS v4. It's embedded directly in the binary via `rust-embed`, so there's nothing extra to deploy. Fonts and icons are bundled too: the interface makes no requests to outside services except for podcast artwork and episode audio, which come straight from the publishers.

![rpodder sign-in page](../assets/screenshots/login.png)

## Navigation

The green bar at the top holds:

- **Library**: your subscriptions and what you were listening to (home page once signed in)
- **Providers**: podcasts from services your administrator connected through a [provider plugin](../admin-guide/providers.md). It appears once you can use at least one plugin that has podcasts; see [Providers](#providers)
- **Discover**: search, popular, trending and categories
- **History**: every play, download and delete your apps reported, and how long you listened
- **Devices**: your sync devices and sync groups
- **Status**: the server's features and their state (administrators only)
- **Gear** (administrators only): Server settings
- **Your username**: a menu with **Account**, the documentation, the light/dark theme switch, and **Log out**

On a phone the sections move to a tab bar at the bottom of the screen, and **Status** moves into the account menu.

## Pages

### Library

![Library with Continue listening and per-device holdings](../assets/screenshots/library.png)

Your subscriptions in alphabetical order, filed under their first letter (leading "The", "A" and "An" are ignored). Above them, **Continue listening** shows episodes you started and didn't finish, on any device, with how much is left. The bars are drawn to scale, so a longer episode has a longer bar.

Next to each podcast, one small square per device shows where it is subscribed. A filled square means the device holds the podcast; devices in the same sync group share a colour. The legend above the list names the devices and their groups. A filter box appears once your library has more than eight podcasts.

From the Library you can:

- **Add feed**: subscribe to a podcast by its RSS or Atom address, including private feeds with a token in the URL. rpodder then opens the podcast and reads its episodes. When a [provider plugin](../admin-guide/providers.md) you can use handles the address's site (a YouTube channel page, say), the plugin adds the page as one of its podcasts, shared with everyone who can use the plugin, and you subscribe to that.
- **Export OPML**: download all your subscriptions as an OPML file any podcast app can import. Each entry carries the podcast title.
- **Unsubscribe**: the bookmark button on each row. rpodder asks for confirmation and names the devices it will remove the podcast from.

If any subscription uses HTTP and an HTTPS address exists, a notice offers to switch it (or all of them) to HTTPS.

### Podcast page

![Podcast page](../assets/screenshots/podcast-detail.png)

The header is the podcast's catalog card:

- **Feed**: the feed address, with a copy button.
- **On devices**: which of your devices hold the podcast.
- **Listeners**: how many people on this server subscribe, and the language.

**Subscribe** / **Subscribed** toggles your subscription. **Refresh feed** downloads the feed again right away and tells you how many new episodes it found; it is shown to administrators only. Opening a podcast whose feed hasn't been checked for an hour also re-reads it. **Website** opens the publisher's site.

Each episode shows its date, its length (drawn to scale against the other episodes on the page), a **download** button for the audio file, and a stamp when you have played it or how many minutes are left. On a podcast you subscribe to, the length bar is also the episode's cut map: intros and outros are solid marks, ads hatched ones, and cuts that won't be skipped (kept, reported or suppressed) are outlines.

**Cuts on this podcast**, under the podcast's description when you subscribe and audio analysis is on, sums up what the analysis found: how many episodes are analysed, the ad time found, the ads per episode and their share of the audio, and the intros and outros. Its two choices, **Ads** and **Intros, outros**, each with **Skip** and **Keep**, override your account setting for this podcast only, in the web player. Choosing the same value as your account setting makes the podcast follow the account again.

### Discover

Three tabs:

- **Browse**: a search box that looks in this server's directory and, when configured, in [Podcast Index](https://podcastindex.org). Paste a feed address instead of a search term to subscribe to it directly. Below the search: popular podcasts, a few categories, and all category tags.
- **Top podcasts**: the podcasts with the most subscribers on this server.
- **Trending**: what is trending on Podcast Index, filtered by language (All, English, Italiano, Deutsch, Español, Français).

### Providers

Your administrator can connect services that publish podcasts only to subscribers, such as Il Post, through a [provider plugin](../admin-guide/providers.md), and choose who can use each one. When you can use one, the **Providers** page shows a card for each service, headed by its icon (or its first letter) and how many podcasts it has:

- **Following** lists the podcasts of that service you subscribe to.
- **All N podcasts** opens the whole catalogue, 20 podcasts at a time and filed A to Z: click a letter to jump to it, or **Show 20 more** to go on.
- **Filter by title or author**, above the cards, looks through every service at once and marks the matching words.
- **Add from YouTube** (or another service whose plugin takes page addresses) adds a page of that service, shared with everyone who can use the plugin, and subscribes you to it.

Click a podcast to open its page and look at the episodes before you subscribe. Its page then reads "From Il Post", with the service's icon, and in your library the icon follows the title. Search in **Discover** finds these podcasts too, by title or author, in a group named after the service ("From Il Post"), above the podcasts on this server. For each podcast:

- **Subscribe** adds it to your library, like a subscription from Discover. Once you are subscribed, the button reads **Subscribed** and opens the podcast's page.
- **Copy feed link** copies your personal link for podcast apps. Paste it in AntennaPod, Kasts or any other app. It contains your personal key, so don't share it.

A subscribed provider podcast works like any other: it is in your library, its page lists the episodes, and the player and the analysis work as usual. Apps that sync with rpodder (AntennaPod, Kasts) receive your personal link on their own, also for podcasts you subscribed to here.

Copy links from this page rather than typing them: a link with another address for the server (its LAN address, say) doesn't work.

**Reset my feed link**, at the end of the page, gives you a new key, for example after you shared a link by mistake. After you confirm, every old link stops working. Syncing doesn't update your apps, so in each app add every feed again with its new link, then remove the old one. To stop following a feed, unsubscribe here: removing only the old link in an app keeps you subscribed.

If your administrator removes your access, the podcasts' pages say they can't be found and their feeds refuse your apps. Your subscriptions stay listed in your apps.

### Listening in the browser

![The player bar](../assets/screenshots/player.png)

On a podcast's page (signed in), each episode with an audio file has a **play** button. Playback continues in the player bar at the bottom while you browse other pages. The bar has skip back 15 s / forward 30 s, playback speed, a mute button, a **Now playing** button and close. From a wide window it also has the volume slider and download. The volume is remembered in this browser (on iPhone and iPad only muting is available: iOS doesn't let web pages set the volume).

On a phone the bar is compact: tap it to open the full **Now playing** screen with large controls.

#### The seek bar

There is one seek bar: the red line along the top edge of the player bar. On a computer it is a thin line that thickens when you hover it, with a round knob. A label above it shows the time under the pointer, and, when the pointer is over a marked segment, what it is and whether it will be skipped ("1:21:59 · Ad, 17 s · will skip"). Click to jump, or drag to scrub. With the bar focused, the arrow keys move 5 seconds, **Page Up** and **Page Down** 60 seconds, and **Home** and **End** go to the start and the end. On a phone the line in the bar is only a progress display; seek in the full Now playing screen, whose bar is larger and always shows its knob.

**Space** plays or pauses when nothing else has the keyboard focus.

#### Cuts stay visible

When the player skips a segment (see [Skipping](#skipping)), its place on the seek bar becomes a gap in the red line, and it stays one for the rest of the listen. After you reload the page, the segments before your position that would have been skipped show as gaps again. Segments that are still to come show their marks: hatched for ads, a solid colour for jingles, outlined when they won't be skipped. Click a gap, or choose **Replay** in the cuts list, to hear what was cut; that segment then counts as kept.

The **Cuts** list shows every segment of the episode with its start time, kind and length, whether it is skipped, will be skipped or kept, a **Replay** or **Play** button, and a flag button, **Don't skip this**. The header shows how many cuts were skipped and how much time that saved. The list is in the Now playing panel and screen; the skip menu keeps only the toggles and **Last skip · Undo**.

#### The Now playing panel

From 1024 px wide, the **Now playing** button in the player bar opens a panel on the right with the episode's cover, title, podcast, date and length, the Cuts list, and the description. The page content moves aside. The panel stays open (or closed) as you left it in this browser, and it doesn't take the keyboard focus or close with Esc: use its close button. On narrower windows the same button, or a tap on the bar on a phone, opens the full screen sheet with the controls, the cuts and the description.

#### Episode page

Click an episode's title to open its page without playing it. You can do this on its podcast page, in History, in Continue listening, in the Up next list, in the player bar, in the phone player or in the Now playing panel. The page shows the cover, the podcast, the date, the length, where you stopped, and the episode's full notes, with their paragraphs and links; the links open in a new tab. From there you can play or resume the episode, add it to Up next, download it (or open its web page when it has no audio file), or go back to the podcast.

#### Up next

**Up next** is your listening queue, kept on the server, so it is the same in every browser you sign in to. Add an episode with the list button next to its **⋯**, on its podcast page or on its own page: it goes at the end of the list, and pressing the button again takes it out. **Play next**, in the **⋯** menu, puts it first, or moves it to the front if it is already listed. The button is greyed out for the episode in the player, and for podcasts you don't follow, since only their episodes can be queued. The list holds up to 500 episodes.

- When an episode ends (an outro skipped to the end counts too), the first episode of the list starts and leaves the list. At the end of the list the player stops.
- Starting any episode takes it out of the list, whichever page you start it from.
- With nothing else in the player, the first episode of the list waits in the bar, paused, labelled **in the player** in the list. It leaves the list when you press **Play**. After a reload the episode you were listening to comes back instead, and Up next stays as it was. Closing the player keeps the bar closed until you reload the page.
- Episodes of podcasts you unsubscribed from are left out of the list and its count; they come back if you subscribe again.

The **Up next** tab of the Now playing panel (or screen) lists the episodes with their length, where you stopped ("resume 41:12"), and what the analysis found ("2 cuts", "analysing"). The **Up next** button in the player bar shows the count and opens the tab. Reorder by dragging the handle on the left, or with the keyboard: focus the handle, press **Space** to lift, the arrow keys to move, **Space** to drop, **Esc** to cancel. Each episode's **⋯** menu also has **Play now**, **Play next**, **Move up**, **Move down** and **Remove**; **Clear** empties the list after asking.

When audio analysis is on, the first three episodes of the list are analysed ahead, so their cuts are ready when they start (see [Audio analysis](../admin-guide/audio-analysis.md#up-next)).

#### After a reload

If you reload the page or close and reopen the tab while an episode is open, the player bar comes back paused with the same episode, 5 seconds before where you were, so you can pick up the thread. Press **Play**, or **Space**, to continue; it never starts by itself. The bar is disabled for a moment while the episode loads. Closing the player, or signing out, forgets the episode. The position is kept in this browser; with position sync on it also comes from your other devices as before.

<div class="screenshot-pair" markdown>
![Library on a phone](../assets/screenshots/mobile-library.png)
![Now playing on a phone](../assets/screenshots/mobile-player.png)
</div>

If an episode can't play (the file is missing, or it is only available over plain HTTP while rpodder runs on HTTPS), the player shows an **Open file** button to play it in a new tab instead.

Only one browser tab plays at a time: starting playback in another tab pauses the first.

#### When the episode cache is on

If your administrator turned on the [episode cache](../admin-guide/episode-cache.md), the player plays a copy of the episode that rpodder holds, instead of the publisher's file. Most of the time you won't notice: new episodes are usually ready already. When an episode has to be fetched first, the play button turns into a ring ("Preparing the episode · 35%") and playback starts by itself when it is ready, usually in a few seconds and up to a minute for a very long episode. **Play from the publisher** under it starts the episode at once from the publisher, as before. If preparing fails, the player says "Couldn't prepare the episode" and offers **Try again** and **Play from the publisher**. The seek bar is disabled while preparing.

The markers of a cached episode fit the file exactly, so "Markers hidden" is rare. They may appear a little after playback starts, seconds later, or minutes on a Raspberry Pi for a long episode. After a reload the player is restored paused at the cached copy, as described above. Episodes that can't be analysed play from the publisher as usual.

### Analysing episodes from the podcast page

On a podcast you subscribe to, each episode that has an audio file has a **⋯** button. It opens a small menu:

- **Analyse** looks for recurring segments in this episode now, instead of waiting until you play it.
- **Analyse this and the next 5** does the same for this episode and the five dated episodes that follow it in the feed, which usually are the five rows above it. Episodes without a date, or that your apps know about but the feed doesn't list, are skipped.

**Analyse** is greyed out, with the reason as its label, when the episode is already analysed or in the queue, or can't be analysed. **Analyse this and the next 5** stays available in those cases, because the later episodes may still need it. Analysis needs a few episodes to compare, so on a podcast you have just subscribed to the first results take a while.

Every episode with an analysis state shows a small mark after its date. Hover it for the full text.

| Mark | Meaning |
|------|---------|
| Breathing brass dot | Queued for analysis, or being analysed. The page refreshes by itself every 15 seconds for up to 15 minutes |
| Hollow ring | Waiting: your daily analysis budget, or the server's daily download budget, is used up. The text says when it resumes (midnight UTC) |
| Scissors with a number | Analysed; that many recurring segments were found. Scissors with 0 means none were found |
| Scissors with a dash | Analysed, but the podcast needs 3 analysed episodes before it shows segments |
| Small red square | Analysis failed or the episode can't be analysed (for example an unsupported format) |

After you choose an entry, a message tells you what happened: "Analysis requested for 6 episodes", "Already in the analysis queue", "Already analysed", "Queued for after 02:00: your daily analysis budget is used up", "This episode can't be analysed", or an error such as "You already have 20 episodes waiting for analysis". You can have 20 episodes waiting at a time. Results are shared: everyone on the server who follows the podcast gets the markers, and nobody sees who asked.

Tip: for an old episode, use **Analyse this and the next 5**. An episode is compared with its neighbours in time, so a show whose jingle changed over the years finds the old jingle only when episodes from the same period are analysed too.

### Segment markers

When audio analysis is on, the player can show **skip markers for recurring segments**: audio that comes back in episode after episode of the same podcast, such as an intro or outro jingle or a repeated sponsor read. Markers are drawn on the seek bar:

- **Solid colour**: an intro or outro jingle.
- **Hatched pattern**: a repeated sponsor read or similar insert.
- **Outline only**: a segment that will **not** be skipped: a recurring segment of another kind, a kind you switched off, or one that was reported as wrong (see below).

Markers need a few episodes to learn from, so a podcast shows none until three of its episodes have been analysed. A small light on the skip button (the scissors next to the speed button; on a phone, on the cover in the player bar) tells you where the analysis stands:

- **Breathing amber dot**: the server is working on this episode (analysing it, or matching your copy). It holds still if your system asks for reduced motion.
- **Hollow ring**: the markers can't be used on the file you are playing.
- **Red square**: the episode can't be analysed.
- **No light**: the markers are ready, or there are none.

Hover the skip button, or open its menu, for the status in words (screen readers announce it):

| Text | Meaning |
|------|---------|
| Analysing… | This episode is being analysed. The player checks again every 15 seconds for up to 15 minutes |
| Learning this podcast | Markers appear once 3 episodes are analysed |
| *1 intro, 1 outro and 2 ads marked* | What was found in this episode |
| No segments | Nothing recurring was found |
| Matching markers… | The file you are playing has other ads than the analysed one. The server is matching the two; markers appear when it is done (the player checks every 15 seconds for up to 15 minutes) |
| Markers hidden | The file you are playing is not the one that was analysed and it couldn't be matched, so the positions can't be trusted. Hover for the reason (see below) |
| Analysis unavailable | The episode couldn't be analysed. Hover for the reason, for example an unsupported format |

When the publisher inserts different ads per download, the player asks the server to match your copy with the analysed one. The markers are then moved onto your copy, and ads that exist only in your copy are marked too. If matching fails, the status reads **Markers hidden** with the reason:

| Reason | Meaning |
|--------|---------|
| This player measures this file's length differently | It is the analysed file; the browser estimated its length differently |
| The server got a different copy than this player | The publisher served the server other ads than yours |
| The server couldn't use this player's copy | The address of your copy couldn't be used, and the server's own copy didn't match |
| This copy doesn't match the analysed one | The two share too little audio |
| Today's analysis limit is reached | The server's daily download cap is used up |
| Too many requests; trying again | You or the server hit the request limit; the player tries again |
| Matching this copy is taking long; reopen the episode to try again | Matching didn't finish within 15 minutes |

#### Skipping

Playback jumps over intros, outros and repeated sponsor reads on its own. Two toggles, **Skip jingles** (intros and outros) and **Skip ads** (sponsor reads), are on by default. You find them in the player's skip menu (the scissors button next to the speed button) and in **Settings** under playback; they are saved with your account, so they apply in every browser. A podcast can override them on its page (see [Podcast page](#podcast-page)); the skip menu then says so. Until your settings have loaded, nothing is skipped.

- When playback reaches a marked segment, the player jumps to its end and shows a toast such as **Skipped ad · 0:32 · Undo**. It stays for 8 seconds; hovering it or tabbing to it keeps it open, and Esc dismisses it. **Undo** goes back to where the segment started, and that segment is not skipped again in this listen.
- After the toast has gone, **Last skip · Undo** stays in the skip menu until the next skip. The skipped segment stays visible as a gap in the seek bar.
- If you **seek or scrub into a segment** yourself, nothing is skipped. A **Skip ad**, **Skip intro** or **Skip outro** button appears instead, and the Cuts list has **Play** on each segment.
- An outro that runs to the end of the episode finishes the episode: the toast says **Skipped outro · Episode finished**, and the listen is recorded as finished. Undo returns to the start of the outro.
- Nothing is skipped when the file you are playing differs from the one that was analysed (the indicator shows **Markers hidden**), and segments of unknown kind are never skipped.

#### Counting skips

When a skip toast closes without **Undo**, the player tells the server how many seconds of ads, intros or outros it skipped. The server adds them up per day and podcast, for your own listening statistics, which are coming. Nobody else sees them, and they are deleted with your account.

#### Reporting a wrong segment

If a segment is marked wrongly, open the Cuts list in the Now playing panel or screen and choose the flag button, **Don't skip this**, on its row. Ads found only in your copy (see above) have no **Don't skip this**: they exist for your copy only, so there is nothing to report. **Undo** after a skip, and **Play** in the Cuts list, work as for any segment. It stops being skipped for you straight away, and you can choose **Undo report** to bring it back. When 2 users, or 1 administrator, report the same segment, it is no longer skipped for anyone on this server and the row reads **kept (reported)**. Others never see who reported it.

Your podcast apps are unaffected. Analysed segments of the podcasts you subscribe to are also offered to chapter-aware clients through the [chapters API](../api/episodes.md#segments-and-chapters). The publisher's file is never changed or re-served.

Administrators can turn the analysis off for the whole instance; see [Audio analysis](../admin-guide/audio-analysis.md).

### Syncing with your other devices

The web player is a sync device called **Web player** (`rpodder-web`). In **Account → Web player**:

- **Sync listening positions**: when on, the player resumes where your phone stopped and your phone can resume where the browser stopped. When off, positions stay in this browser only.
- **Sync group**: add the web player to one of your sync groups so it shares subscriptions with those devices. Joining merges subscriptions both ways and can't be undone.

**Subscribe** from the web UI goes to the web player and its sync group when it has one; otherwise it goes to all your devices. **Unsubscribe** removes the podcast from every device that has it, after asking you to confirm.

!!! note
    Older versions of the web UI used a device called `web` when you had no devices yet. It is now an ordinary device; delete it on the Devices page if you don't use it.

### History

![History](../assets/screenshots/history.png)

Your episode actions grouped by day, newest first: the time, a stamp for the action (Played, Downloaded, Deleted, Marked new), the episode and podcast, and the position reached. Click an entry to open the podcast.

The Listening view adds up the audio hours your apps synced, by day for 30 days, by month for this year, or for all time. It also shows how much ad, intro and outro time the browser player skipped for you, and a table per podcast. Only the browser skips cuts, so ads per hour heard compares skipped ads with the time you played in the browser.

### Devices

![Devices and sync groups](../assets/screenshots/devices.png)

Every device that synced with rpodder, with its id, type and number of subscriptions. For each device you can:

- **Export OPML** of that device's subscriptions only
- **Rename** it (the name shown in the UI; the id the app uses doesn't change)
- **Remove** it, together with its subscription list on the server (the app registers again the next time it syncs)

**Sync groups** keep the subscriptions of several devices identical. Create a group from two or more devices that aren't in a group yet, rename it, add or remove devices, or dissolve it. Dissolving keeps each device's current subscriptions.

### Account

![Account](../assets/screenshots/account.png)

- **Account**: username, email and role.
- **Appearance**: System (follows your operating system), Light or Dark. Saved in this browser only.
- **Web player**: position sync and sync group, see above.
- **Your data**: download all your subscriptions as OPML, a plain list of URLs, or JSON.
- **Password**: change your password. Changing it signs out every other browser and app that uses a session. Leave "Current password" empty only if you signed in with single sign-on and never set one.

### Status and Server settings

![Status](../assets/screenshots/status.png)

For administrators only. **Status** shows which optional features are on, what each needs and how to turn it on; see [Server status](../admin-guide/server-status.md). **Server settings**, behind the gear in the top bar, holds the limits for the whole instance: **Audio analysis** (see [Audio analysis](../admin-guide/audio-analysis.md)), **Episode cache** (see [Episode cache](../admin-guide/episode-cache.md)) and the Users list (see [User Management](../admin-guide/user-management.md)).

In Server settings, the **Providers** section, above the Users list, lists the [provider plugins](../admin-guide/providers.md), one card each. On a card you can:

- fill in the plugin's settings, in a form the plugin defines. Passwords and other secrets are never shown again once saved: leave the field empty to keep the saved value;
- enable or disable the plugin;
- choose who can use it: all users, or only the users you choose. Administrators need to be on the list too, or choose all users, to see its podcasts;
- save. Enabling the plugin, or saving changed settings while it is enabled, starts a sync. The card shows that it is syncing, then the result: the health of the login, how many podcasts the plugin has, when it last synced, the last error, and how many episodes or podcasts the last sync skipped;
- press **Sync now** to read every episode again.

A card also shows when an update disabled the plugin because it needs a new setting, and when the plugin's file is missing. For a plugin installed from GitHub it offers **Update** when a new release is out, and every plugin that isn't built in can be removed with **Remove**: its podcasts and feeds stay, but stop updating. The section also has **Check for updates**, which looks for new releases of the plugins installed from GitHub now and says when it last did; **Install from GitHub**, which installs a plugin from a repository you name once you confirm that you do so at your own risk; and an optional GitHub token, which raises the GitHub API's rate limit. The token field says whether the token in use is saved here or comes from `RPODDER_GITHUB_TOKEN`. When `RPODDER_BASE_URL` is not set, the section says that provider feeds are off.

## Themes

![Dark theme](../assets/screenshots/library-dark.png)

The interface has a light and a dark theme. By default it follows your operating system; pick one in the account menu or in **Account → Appearance**.

## Mobile

The interface works on phones: navigation moves to a bottom tab bar, lists stack, and the player opens full screen. For background playback and downloads, a dedicated app like AntennaPod with rpodder as the sync backend is still the better choice.
