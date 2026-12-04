<div style="text-align: center; margin-bottom: 2rem;">
  <img src="assets/logo.svg" alt="rpodder logo" width="200" style="margin-bottom: 1rem;" />
</div>

# rpodder

**A modern, self-hostable [gpodder.net](https://gpodder.net) replacement written in Rust.**

rpodder syncs your podcast subscriptions and episode progress across devices. It implements the [gpodder.net API](https://gpoddernet.readthedocs.io/) so you can use it with apps like [AntennaPod](https://antennapod.org), [gPodder](https://gpodder.github.io), and [Kasts](https://apps.kde.org/kasts/) — without depending on a third-party service.

## Why rpodder?

[gpodder.net](https://gpodder.net) has been the de facto standard for open podcast sync for years, but the original service is aging and the hosted instance is often unreliable. Several alternatives exist, but none quite hit the sweet spot we were looking for:

| Feature | gpodder.net | micro-gpodder | gpodder2go | opodsync | **rpodder** |
|---------|:-----------:|:-------------:|:----------:|:--------:|:-----------:|
| Full gpodder API | Yes | Partial | Partial | Partial | **Yes** |
| Web UI | Yes | No | No | No | **Yes** |
| Self-hostable | No | Yes | Yes | Yes | **Yes** |
| SSO / OAuth2 | No | No | No | No | **Yes** |
| External search (Podcast Index) | No | No | No | No | **Yes** |
| Dual database (PG + SQLite) | No | SQLite | SQLite | SQLite | **Yes** |
| Single binary | No | Yes | Yes | Yes | **Yes** |
| Written in | Python | Python | Go | Rust | **Rust** |

rpodder aims to be the gpodder.net you'd build today: fast, secure, self-hostable on a Raspberry Pi, yet scalable to thousands of users with PostgreSQL.

## Features at a glance

- **Full gpodder.net API** — subscriptions, episode actions, devices, sync groups, settings, favorites, chapters, podcast lists
- **Built-in web UI** — embedded in the binary, light and dark themes, works on phones. Library with what you were listening to and which device holds each podcast, Discover, History, Devices and Account, plus the Status page and Server settings for administrators
- **Web player** — listen in the browser; optionally it syncs listening positions as a gpodder device, so you resume where your phone stopped (and vice versa)
- **Your data, your way** — add any feed by URL (private feeds included), download episodes, export OPML for the account or a single device
- **Fresh episodes** — every feed is checked at its own publishing rhythm (hourly for a news show, daily for a weekly one), and opening a podcast re-reads a feed that hasn't been checked for an hour
- **Podcast Index integration** — search millions of podcasts, trending charts with language filters
- **SSO / OAuth2** — OIDC single sign-on with any provider (Authentik, Keycloak, Google, etc.)
- **User roles** — admin/user system, first-user auto-admin, group-based admin mapping
- **Password management** — self-service change/reset, admin override, SSO-friendly
- **HTTPS upgrade suggestions** — detects insecure subscriptions and proposes upgrade
- **Privacy** — private/paid feeds with tokens in URL are hidden from the public directory
- **Dual database** — PostgreSQL for production, SQLite for personal use
- **Single binary** — one `rpodder` binary with everything included
- **Docker ready** — multi-stage Dockerfile, compose profiles for every scenario

## Screenshots

<div class="screenshot-grid">
  <figure>
    <img src="assets/screenshots/library.png" alt="Library" />
    <figcaption>Library</figcaption>
  </figure>
  <figure>
    <img src="assets/screenshots/podcast-detail.png" alt="Podcast page" />
    <figcaption>Podcast page</figcaption>
  </figure>
  <figure>
    <img src="assets/screenshots/discover-browse.png" alt="Discover" />
    <figcaption>Discover</figcaption>
  </figure>
  <figure>
    <img src="assets/screenshots/library-dark.png" alt="Library in the dark theme" />
    <figcaption>Dark theme</figcaption>
  </figure>
  <figure>
    <img src="assets/screenshots/player.png" alt="Web player" />
    <figcaption>Web player</figcaption>
  </figure>
  <figure>
    <img src="assets/screenshots/status.png" alt="Status page" />
    <figcaption>Status</figcaption>
  </figure>
</div>

## Quick taste

```bash
# SQLite mode — up and running in 30 seconds
docker compose --profile sqlite up -d
docker compose exec rpodder-sqlite rpodder user create myuser mypass --admin
# Open http://localhost:3005
```

## About this project

!!! info "100% Vibe Coded"
    Let's be upfront: **rpodder is 100% vibe coded.** Every line of Rust, every Svelte component, every SQL migration, and even this documentation was written through collaborative sessions between a human ([@thekoma](https://github.com/thekoma)) and Claude (Anthropic's AI). We believe in radical transparency about how software is made.

    Does this mean the code is bad? No — it has 90+ tests, passes clippy with zero warnings, and has been tested with real podcast clients. It means we used AI as a force multiplier to build something that would have taken months in days.

    We think this is the future of software development, and we're not going to pretend otherwise.

## License

rpodder is licensed under [AGPL-3.0-or-later](https://www.gnu.org/licenses/agpl-3.0.en.html). This means you can use, modify, and distribute it freely, but if you run a modified version as a service, you must share the source code.
