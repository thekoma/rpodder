# Web Interface

rpodder includes a built-in web interface built with Svelte 5 and Tailwind CSS v4. It's embedded directly in the binary via `rust-embed`, so there's nothing extra to deploy. Fonts and icons are bundled too: the interface makes no requests to outside services except for podcast artwork and episode audio, which come straight from the publishers.

![rpodder sign-in page](../assets/screenshots/login.png)

## Navigation

The green bar at the top holds:

- **Library**: your subscriptions and what you were listening to (home page once signed in)
- **Discover**: search, popular, trending and categories
- **History**: every play, download and delete your apps reported
- **Devices**: your sync devices and sync groups
- **Admin**: the admin panel (administrators only)
- **Your username**: a menu with **Settings**, the documentation, the light/dark theme switch, and **Log out**

On a phone the sections move to a tab bar at the bottom of the screen, and **Admin** moves into the account menu.

## Pages

### Library

![Library with Continue listening and per-device holdings](../assets/screenshots/library.png)

Your subscriptions in alphabetical order, filed under their first letter (leading "The", "A" and "An" are ignored). Above them, **Continue listening** shows episodes you started and didn't finish, on any device, with how much is left. The bars are drawn to scale, so a longer episode has a longer bar.

Next to each podcast, one small square per device shows where it is subscribed. A filled square means the device holds the podcast; devices in the same sync group share a colour. The legend above the list names the devices and their groups. A filter box appears once your library has more than eight podcasts.

From the Library you can:

- **Add feed**: subscribe to a podcast by its RSS or Atom address, including private feeds with a token in the URL. rpodder then opens the podcast and reads its episodes.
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

Each episode shows its date, its length (drawn to scale against the other episodes on the page), a **download** button for the audio file, and a stamp when you have played it or how many minutes are left.

### Discover

Three tabs:

- **Browse**: a search box that looks in this server's directory and, when configured, in [Podcast Index](https://podcastindex.org). Paste a feed address instead of a search term to subscribe to it directly. Below the search: popular podcasts, a few categories, and all category tags.
- **Top podcasts**: the podcasts with the most subscribers on this server.
- **Trending**: what is trending on Podcast Index, filtered by language (All, English, Italiano, Deutsch, Español, Français).

### Listening in the browser

![The player bar](../assets/screenshots/player.png)

On a podcast's page (signed in), each episode with an audio file has a **play** button. Playback continues in the player bar at the bottom while you browse other pages. The bar shows progress as a red line along its top edge, and has skip back 15 s / forward 30 s, a seek bar, playback speed, volume with a mute button, download and close. The volume is remembered in this browser (on iPhone and iPad only muting is available: iOS doesn't let web pages set the volume).

On a phone the bar is compact: tap it to open the full **Now playing** screen with large controls.

<div class="screenshot-pair" markdown>
![Library on a phone](../assets/screenshots/mobile-library.png)
![Now playing on a phone](../assets/screenshots/mobile-player.png)
</div>

If an episode can't play (the file is missing, or it is only available over plain HTTP while rpodder runs on HTTPS), the player shows an **Open file** button to play it in a new tab instead.

Only one browser tab plays at a time: starting playback in another tab pauses the first.

### Segment markers

When audio analysis is on, the player can show **skip markers for recurring segments**: audio that comes back in episode after episode of the same podcast, such as an intro or outro jingle or a repeated sponsor read. Markers are drawn on the seek bar and along the thin progress line of the compact bar:

- **Solid colour**: an intro or outro jingle.
- **Hatched pattern** (on the seek bar; a solid colour on the thin line): a repeated sponsor read or similar insert.
- **Outline only**: a recurring segment that doesn't fit the other kinds.

Markers need a few episodes to learn from, so a podcast shows none until three of its episodes have been analysed. Next to the speed button (and under the time on the phone's Now playing screen) a short text tells you where the analysis stands:

| Text | Meaning |
|------|---------|
| Analysing… | This episode is being analysed. The player checks again every 15 seconds for up to 15 minutes |
| Learning this podcast | Markers appear once 3 episodes are analysed |
| *1 intro, 1 outro and 2 ads marked* | What was found in this episode |
| No segments | Nothing recurring was found |
| Markers hidden | The file you are playing is not the one that was analysed (for example, the publisher inserts different material per download), so the positions can't be trusted |
| Analysis unavailable | The episode couldn't be analysed. Hover for the reason, for example an unsupported format |

Nothing is skipped yet: markers only show where the segments are. Your podcast apps are unaffected. Analysed segments of the podcasts you subscribe to are also offered to chapter-aware clients through the [chapters API](../api/episodes.md#segments-and-chapters). The publisher's file is never changed or re-served.

Administrators can turn the analysis off for the whole instance; see [Audio analysis](../admin-guide/audio-analysis.md).

### Syncing with your other devices

The web player is a sync device called **Web player** (`rpodder-web`). In **Settings → Web player**:

- **Sync listening positions**: when on, the player resumes where your phone stopped and your phone can resume where the browser stopped. When off, positions stay in this browser only.
- **Sync group**: add the web player to one of your sync groups so it shares subscriptions with those devices. Joining merges subscriptions both ways and can't be undone.

**Subscribe** from the web UI goes to the web player and its sync group when it has one; otherwise it goes to all your devices. **Unsubscribe** removes the podcast from every device that has it, after asking you to confirm.

!!! note
    Older versions of the web UI used a device called `web` when you had no devices yet. It is now an ordinary device; delete it on the Devices page if you don't use it.

### History

![History](../assets/screenshots/history.png)

Your episode actions grouped by day, newest first: the time, a stamp for the action (Played, Downloaded, Deleted, Marked new), the episode and podcast, and the position reached. Click an entry to open the podcast.

### Devices

![Devices and sync groups](../assets/screenshots/devices.png)

Every device that synced with rpodder, with its id, type and number of subscriptions. For each device you can:

- **Export OPML** of that device's subscriptions only
- **Rename** it (the name shown in the UI; the id the app uses doesn't change)
- **Remove** it, together with its subscription list on the server (the app registers again the next time it syncs)

**Sync groups** keep the subscriptions of several devices identical. Create a group from two or more devices that aren't in a group yet, rename it, add or remove devices, or dissolve it. Dissolving keeps each device's current subscriptions.

### Settings

![Settings](../assets/screenshots/settings.png)

- **Account**: username, email and role.
- **Appearance**: System (follows your operating system), Light or Dark. Saved in this browser only.
- **Web player**: position sync and sync group, see above.
- **Your data**: download all your subscriptions as OPML, a plain list of URLs, or JSON.
- **Password**: change your password. Changing it signs out every other browser and app that uses a session. Leave "Current password" empty only if you signed in with single sign-on and never set one.

### Admin Panel

See the [Admin Guide](../admin-guide/user-management.md) for details. The panel also has an **Audio analysis** card, described in [Audio analysis](../admin-guide/audio-analysis.md).

## Themes

![Dark theme](../assets/screenshots/library-dark.png)

The interface has a light and a dark theme. By default it follows your operating system; pick one in the account menu or in **Settings → Appearance**.

## Mobile

The interface works on phones: navigation moves to a bottom tab bar, lists stack, and the player opens full screen. For background playback and downloads, a dedicated app like AntennaPod with rpodder as the sync backend is still the better choice.
