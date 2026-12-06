//! Background feed updater — fetches and updates podcast metadata and episodes.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};
use tracing::{error, info, warn};
use uuid::Uuid;

use rpodder_core::own_feeds;
use rpodder_core::privacy::is_likely_private_url;
use rpodder_core::repo::{EpisodeRepo, PodcastRepo, ProviderRepo, SubscriptionRepo, TagRepo};
use rpodder_core::types::{Episode, Tag, TagSource};
use rpodder_core::url::normalize_url;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};
use rpodder_feed::{FeedFetcher, ParsedEpisode, parse_feed};

macro_rules! with_repo {
    ($db:expr, |$repo:ident| $body:expr) => {
        match $db {
            Db::Postgres(pool) => {
                let $repo = PgRepo::new(pool.clone());
                $body
            }
            Db::Sqlite(pool) => {
                let $repo = SqliteRepo::new(pool.clone());
                $body
            }
        }
    };
}

/// What a feed update did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedOutcome {
    /// Not fetched: unknown podcast, or a private feed in a background run.
    Skipped,
    /// The feed answered 304 Not Modified.
    NotModified,
    /// Read and stored; `new_episodes` were not known before.
    Updated { new_episodes: i64 },
    /// The URL turned out to be another address of a known podcast.
    Merged,
}

/// Episodes stored from one read of a feed, newest first. Long-running shows
/// list a few thousand; a feed with more is cut, so one URL can't fill the
/// database.
pub const MAX_EPISODES_PER_FEED: usize = 5000;

/// Keep the newest [`MAX_EPISODES_PER_FEED`] episodes (undated ones last).
/// `url` names the feed in the warning: a feed URL or a provider label.
pub(crate) fn cap_episodes(episodes: &mut Vec<ParsedEpisode>, url: &str) {
    if episodes.len() <= MAX_EPISODES_PER_FEED {
        return;
    }
    warn!(
        url,
        total = episodes.len(),
        kept = MAX_EPISODES_PER_FEED,
        "feed lists too many episodes, keeping the newest"
    );
    episodes.sort_by_key(|e| std::cmp::Reverse(e.released));
    episodes.truncate(MAX_EPISODES_PER_FEED);
}

/// Update a single podcast feed: fetch, parse, update metadata and episodes.
/// Errors are logged but do not stop processing — each step is best-effort.
/// If `force` is true, skips the private URL check (for authenticated user access).
pub async fn update_podcast_feed(
    db: &Db,
    fetcher: &FeedFetcher,
    podcast_url: &str,
) -> Result<FeedOutcome, Box<dyn std::error::Error + Send + Sync>> {
    update_podcast_feed_inner(db, fetcher, podcast_url, false).await
}

/// Same as update_podcast_feed but allows forcing private feed fetch.
pub async fn update_podcast_feed_forced(
    db: &Db,
    fetcher: &FeedFetcher,
    podcast_url: &str,
) -> Result<FeedOutcome, Box<dyn std::error::Error + Send + Sync>> {
    update_podcast_feed_inner(db, fetcher, podcast_url, true).await
}

/// Download the feed in full and store it, without ETag / Last-Modified: an
/// admin's "Refresh feed" re-reads it even if the server would answer 304.
pub async fn reread_podcast_feed(
    db: &Db,
    fetcher: &FeedFetcher,
    podcast_url: &str,
) -> Result<FeedOutcome, Box<dyn std::error::Error + Send + Sync>> {
    update_podcast_feed_with(db, fetcher, podcast_url, true, false).await
}

async fn update_podcast_feed_inner(
    db: &Db,
    fetcher: &FeedFetcher,
    podcast_url: &str,
    force: bool,
) -> Result<FeedOutcome, Box<dyn std::error::Error + Send + Sync>> {
    update_podcast_feed_with(db, fetcher, podcast_url, force, true).await
}

async fn update_podcast_feed_with(
    db: &Db,
    fetcher: &FeedFetcher,
    podcast_url: &str,
    force: bool,
    conditional: bool,
) -> Result<FeedOutcome, Box<dyn std::error::Error + Send + Sync>> {
    // rpodder's own feeds (provider podcasts) are kept up to date by their
    // sync: never fetched here, and never created by a forced read.
    if own_feeds::parse_own_feed(podcast_url).is_some() {
        return Ok(FeedOutcome::Skipped);
    }
    let known = with_repo!(db, |repo| {
        PodcastRepo::find_by_url(&repo, podcast_url).await
    })?
    .is_some();
    let result = update_podcast_feed_body(db, fetcher, podcast_url, force, conditional).await;
    if !known && result.is_err() {
        drop_failed_stub(db, podcast_url).await;
    }
    result
}

/// Remove the podcast created on demand for `podcast_url` when its first read
/// failed, unless someone subscribed meanwhile or a read succeeded. Otherwise
/// a URL that never worked stays in the database and the background updater
/// fetches it again every cycle.
async fn drop_failed_stub(db: &Db, podcast_url: &str) {
    let stub = with_repo!(db, |repo| {
        PodcastRepo::find_by_url(&repo, podcast_url).await
    });
    let Ok(Some(podcast)) = stub else { return };
    if podcast.last_update.is_some() || podcast.subscribers > 0 {
        return;
    }
    match with_repo!(db, |repo| PodcastRepo::delete(&repo, podcast.id).await) {
        Ok(()) => info!(url = podcast_url, "removed podcast whose first read failed"),
        Err(e) => warn!(url = podcast_url, error = %e, "failed to remove podcast stub"),
    }
}

async fn update_podcast_feed_body(
    db: &Db,
    fetcher: &FeedFetcher,
    podcast_url: &str,
    force: bool,
    conditional: bool,
) -> Result<FeedOutcome, Box<dyn std::error::Error + Send + Sync>> {
    let podcast = with_repo!(db, |repo| {
        PodcastRepo::find_by_url(&repo, podcast_url).await
    })?;

    let mut podcast = match podcast {
        Some(p) => p,
        None if force => {
            // On-demand: create a stub podcast entry so we can fetch the feed
            let (p, _) = with_repo!(db, |repo| {
                PodcastRepo::get_or_create_for_url(&repo, podcast_url).await
            })?;
            info!(url = podcast_url, "created podcast on-demand");
            p
        }
        None => {
            warn!(url = podcast_url, "podcast not found for URL");
            return Ok(FeedOutcome::Skipped);
        }
    };

    // Skip private/paid feeds in background updates — but allow forced fetch for authenticated users
    if !force && is_likely_private_url(podcast_url) {
        info!(
            url = podcast_url,
            "skipping private feed (token detected in URL)"
        );
        return Ok(FeedOutcome::Skipped);
    }

    // Fetch the feed with conditional GET (ETag / Last-Modified)
    let result = fetcher
        .fetch(
            podcast_url,
            podcast.etag.as_deref().filter(|_| conditional),
            podcast
                .http_last_modified
                .as_deref()
                .filter(|_| conditional),
        )
        .await?;

    let (body, new_etag, new_last_modified) = match result {
        rpodder_feed::FetchResult::Ok {
            body,
            etag,
            last_modified,
            ..
        } => (body, etag, last_modified),
        rpodder_feed::FetchResult::NotModified => {
            info!(url = podcast_url, "feed not modified (304)");
            // Still update last_update so we don't re-check too soon, and
            // re-plan the next check: time since the newest episode grows and
            // the subscriber count may have changed since the last download.
            podcast.last_update = Some(Utc::now());
            match with_repo!(db, |repo| {
                // More than the 11 dates used: future-dated items sort first
                // on PostgreSQL and are dropped by update_interval.
                EpisodeRepo::list_for_podcast(&repo, podcast.id, 50, 0).await
            }) {
                Ok(newest) => {
                    let released: Vec<DateTime<Utc>> =
                        newest.iter().filter_map(|e| e.released).collect();
                    podcast.update_interval_hours =
                        update_interval(podcast.subscribers, &released, Utc::now());
                }
                Err(e) => warn!(url = podcast_url, error = %e, "failed to list episodes after 304"),
            }
            if let Err(e) = with_repo!(db, |repo| PodcastRepo::update(&repo, &podcast).await) {
                warn!(url = podcast_url, error = %e, "failed to update last_update after 304");
            }
            return Ok(FeedOutcome::NotModified);
        }
    };

    // Parse the feed
    let mut parsed = parse_feed(&body)?;
    drop(body);
    cap_episodes(&mut parsed.episodes, podcast_url);

    // Dedup: if this is a fresh podcast (no episodes yet), check if the episodes
    // already belong to another podcast. This catches duplicate URLs pointing to
    // the same feed (e.g. /833 vs /833.rss).
    if podcast.episode_count == 0
        && let Some(first_ep) = parsed.episodes.first()
    {
        let ep_url = first_ep
            .media_url
            .as_deref()
            .or(first_ep.link.as_deref())
            .map(normalize_url);
        if let Some(ep_url) = ep_url {
            let existing_podcast_id = with_repo!(db, |repo| {
                EpisodeRepo::find_podcast_id_by_episode_url(&repo, &ep_url).await
            })?;
            let provider_owned = match existing_podcast_id {
                Some(canonical_id) if canonical_id != podcast.id => with_repo!(db, |repo| {
                    ProviderRepo::provider_for_podcast(&repo, canonical_id).await
                })?
                .is_some(),
                _ => false,
            };
            if provider_owned {
                // An alias would reach the provider podcast through this
                // feed's URL: store this podcast on its own instead. At debug,
                // since the line repeats at each read of this feed.
                tracing::debug!(
                    "podcast {} shares episodes with provider podcast {}; not merged",
                    podcast.id,
                    existing_podcast_id.unwrap_or_default()
                );
            } else if let Some(canonical_id) = existing_podcast_id
                && canonical_id != podcast.id
            {
                info!(
                    url = podcast_url,
                    canonical_id = %canonical_id,
                    duplicate_id = %podcast.id,
                    "detected duplicate podcast, adding URL as alias"
                );
                with_repo!(db, |repo| {
                    PodcastRepo::add_url(&repo, canonical_id, podcast_url).await
                })?;
                with_repo!(db, |repo| {
                    SubscriptionRepo::migrate_podcast(&repo, podcast.id, canonical_id).await
                })
                .unwrap_or_else(|e| {
                    warn!(error = %e, "failed to migrate subscriptions during dedup");
                });
                if let Err(e) = with_repo!(db, |repo| PodcastRepo::delete(&repo, podcast.id).await)
                {
                    warn!(error = %e, "failed to delete duplicate podcast");
                }
                return Ok(FeedOutcome::Merged);
            }
        }
    }

    // Update podcast metadata — only if content actually changed
    podcast.title = parsed.title;
    podcast.description = parsed.description;
    podcast.link = rpodder_feed::website(parsed.link.as_deref(), podcast_url);
    podcast.language = parsed.language;
    podcast.logo_url = match parsed.logo_url {
        Some(logo) => Some(logo),
        // No art in the feed: look on the website (at most daily), keeping
        // the cover we had if nothing turns up.
        None => match &podcast.link {
            // An admin re-read (`!conditional`) looks again right away.
            Some(site) => {
                site_icon(
                    podcast.id,
                    site,
                    podcast_url,
                    !conditional,
                    // A tiny favicon must not replace a real cover.
                    podcast.logo_url.is_none(),
                )
                .await
            }
            None => None,
        }
        .or(podcast.logo_url.take()),
    };
    podcast.author = parsed.author;
    podcast.last_update = Some(Utc::now());
    podcast.etag = new_etag;
    podcast.http_last_modified = new_last_modified;

    let new_hash = podcast.compute_content_hash();
    if new_hash != podcast.content_hash {
        podcast.content_hash = new_hash;
        podcast.updated_at = Utc::now();
    }

    // Update tags from feed categories (best-effort)
    if !parsed.categories.is_empty() {
        let tags: Vec<Tag> = parsed
            .categories
            .iter()
            .map(|cat| Tag {
                id: Uuid::now_v7(),
                tag: cat.clone(),
                source: TagSource::Feed,
                user_id: None,
                podcast_id: podcast.id,
            })
            .collect();

        if let Err(e) = with_repo!(db, |repo| {
            TagRepo::set_tags_for_podcast(&repo, podcast.id, &tags).await
        }) {
            warn!(url = podcast_url, error = %e, "failed to update tags");
        }
    }

    // Update episodes — only write when content_hash differs
    let label = format!("podcast {}", podcast.id);
    let stored = store_episodes(db, podcast.id, &parsed.episodes, &label, Foreign::Share).await;
    let (episode_count, episodes_updated, new_episodes) =
        (stored.count, stored.updated, stored.created);

    // 2026.10.1-2026.10.2 missed enclosures that followed iTunes tags and stored
    // those items under their <link> page: drop those copies now.
    let cleanup = if stored.incomplete {
        Ok(0)
    } else {
        with_repo!(db, |repo| {
            EpisodeRepo::delete_superseded(
                &repo,
                podcast.id,
                &stored.enclosure_guids,
                &stored.enclosure_links,
                &stored.stored,
            )
            .await
        })
    };
    match cleanup {
        Ok(0) => {}
        Ok(n) => info!(
            url = podcast_url,
            removed = n,
            "removed episodes stored under their web page"
        ),
        Err(e) => warn!(url = podcast_url, error = %e, "failed to remove superseded episodes"),
    }

    // Update episode count and the interval to the next check
    podcast.episode_count = episode_count;
    let released: Vec<DateTime<Utc>> = parsed.episodes.iter().filter_map(|e| e.released).collect();
    podcast.update_interval_hours = update_interval(podcast.subscribers, &released, Utc::now());
    // Write the podcast once (metadata + episode_count + etag + last_update)
    if let Err(e) = with_repo!(db, |repo| PodcastRepo::update(&repo, &podcast).await) {
        warn!(url = podcast_url, error = %e, "failed to update podcast");
    }
    if new_episodes > 0 {
        crate::analysis::notify_podcast_updated(podcast.id);
    }

    info!(
        url = podcast_url,
        title = podcast.title,
        episodes = episode_count,
        episodes_updated,
        new_episodes,
        "feed updated"
    );

    Ok(FeedOutcome::Updated { new_episodes })
}

/// How [`store_episodes`] treats an episode whose URL already belongs to
/// another podcast (`episode_urls.url` is unique in the whole database).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Foreign {
    /// A feed read: update it in place, unless a provider podcast owns it.
    Share,
    /// A provider sync: adopt it from a stub or a private podcast, otherwise
    /// leave it alone (docs/specs/provider-plugins.md, "Episodes that belong
    /// to another podcast").
    AdoptFromPrivate,
}

/// What [`store_episodes`] did. `updated` counts every created or changed
/// episode; an adopted one is never in `created`.
#[derive(Debug, Default)]
pub(crate) struct StoredEpisodes {
    pub count: i64,
    pub updated: i64,
    pub created: i64,
    pub adopted: i64,
    pub skipped_foreign: i64,
    /// Every episode this call stored, for `delete_superseded`.
    pub stored: Vec<Uuid>,
    /// guid and normalized `<link>` of the items stored under their enclosure.
    pub enclosure_guids: Vec<String>,
    pub enclosure_links: Vec<String>,
    /// An episode could not be created, updated or adopted.
    pub incomplete: bool,
}

/// A stub (an episode no feed ever filled in) is adopted only when it is
/// older than this: a feed read creates each new episode with the same shape
/// and fills it in right after.
pub(crate) const STUB_MIN_AGE: Duration = Duration::minutes(5);

/// What to do with an episode another podcast owns.
enum ForeignVerdict {
    /// Store it where it is (a feed read meeting another feed's episode).
    Update,
    /// Move it to this podcast, then store it.
    Adopt,
    /// Leave it untouched. `public` when its owner is an ordinary public
    /// podcast (logged), false when it is a provider podcast.
    Skip { public: bool },
}

/// Whether the episode is a stub old enough to adopt: no guid, media type or
/// release date, and still titled with the URL it was created for.
fn is_adoptable_stub(episode: &Episode, url: &str, now: DateTime<Utc>) -> bool {
    episode.guid.is_none()
        && episode.mimetype.is_none()
        && episode.released.is_none()
        && episode.title == url
        && episode.created_at < now - STUB_MIN_AGE
}

async fn foreign_verdict(
    db: &Db,
    episode: &Episode,
    url: &str,
    foreign: Foreign,
) -> Result<ForeignVerdict, rpodder_core::error::AppError> {
    let owner = episode.podcast_id;
    let provider = with_repo!(db, |repo| ProviderRepo::provider_for_podcast(&repo, owner)
        .await)?;
    if provider.is_some() {
        return Ok(ForeignVerdict::Skip { public: false });
    }
    if foreign == Foreign::Share {
        return Ok(ForeignVerdict::Update);
    }
    if is_adoptable_stub(episode, url, Utc::now())
        || crate::analysis::primary_url_is_private(db, owner).await?
    {
        return Ok(ForeignVerdict::Adopt);
    }
    Ok(ForeignVerdict::Skip { public: true })
}

/// Store the episodes of one read of `podcast_id`, writing only those whose
/// content changed. `log_url` names the podcast in log lines; it must not be a
/// feed or enclosure URL (they can hold tokens). Errors are logged, and the
/// episode is skipped with `incomplete` set.
pub(crate) async fn store_episodes(
    db: &Db,
    podcast_id: Uuid,
    episodes: &[ParsedEpisode],
    log_url: &str,
    foreign: Foreign,
) -> StoredEpisodes {
    let mut out = StoredEpisodes::default();
    let mut public_skips = 0i64;
    for parsed_ep in episodes {
        let Some(ep_url) = parsed_ep.media_url.as_deref().or(parsed_ep.link.as_deref()) else {
            continue;
        };
        let normalized = normalize_url(ep_url);

        let episode_result = with_repo!(db, |repo| {
            EpisodeRepo::get_or_create_for_url(&repo, podcast_id, &normalized).await
        });
        let (mut episode, created) = match episode_result {
            Ok(ep) => ep,
            Err(e) => {
                warn!(url = log_url, error = %e, "failed to create episode");
                out.incomplete = true;
                continue;
            }
        };

        if episode.podcast_id != podcast_id {
            match foreign_verdict(db, &episode, &normalized, foreign).await {
                Ok(ForeignVerdict::Update) => {}
                Ok(ForeignVerdict::Adopt) => {
                    let adopted = with_repo!(db, |repo| {
                        ProviderRepo::adopt_episode(&repo, episode.id, podcast_id).await
                    });
                    if let Err(e) = adopted {
                        warn!(url = log_url, episode = %episode.id, error = %e, "failed to adopt episode");
                        out.incomplete = true;
                        continue;
                    }
                    episode.podcast_id = podcast_id;
                    out.adopted += 1;
                }
                Ok(ForeignVerdict::Skip { public }) => {
                    out.skipped_foreign += 1;
                    public_skips += i64::from(public);
                    continue;
                }
                Err(e) => {
                    warn!(url = log_url, episode = %episode.id, error = %e, "failed to check the episode's podcast");
                    out.incomplete = true;
                    continue;
                }
            }
        }
        out.stored.push(episode.id);

        episode.title = parsed_ep.title.clone();
        episode.description = parsed_ep.description.clone();
        episode.link = parsed_ep.link.clone();
        episode.guid = parsed_ep.guid.clone();
        episode.released = parsed_ep.released;
        episode.duration = parsed_ep.duration;
        episode.filesize = parsed_ep.filesize;
        episode.mimetype = parsed_ep.mimetype.clone();
        episode.image_url = parsed_ep.image_url.clone();

        if created {
            out.created += 1;
        }
        let new_hash = episode.compute_content_hash();
        if created || new_hash != episode.content_hash {
            episode.content_hash = new_hash;
            episode.updated_at = Utc::now();

            if let Err(e) = with_repo!(db, |repo| EpisodeRepo::update(&repo, &episode).await) {
                warn!(url = log_url, episode = %episode.id, error = %e, "failed to update episode");
                out.incomplete = true;
                continue;
            }
            out.updated += 1;
        }

        if parsed_ep.media_url.is_some()
            && let (Some(guid), Some(link)) = (&parsed_ep.guid, &parsed_ep.link)
        {
            out.enclosure_guids.push(guid.clone());
            out.enclosure_links.push(normalize_url(link));
        }
        out.count += 1;
    }
    if public_skips > 0 {
        info!("provider {log_url}: {public_skips} episodes belong to another podcast");
    }
    out
}

/// Run a single feed update cycle. Only updates feeds that are due.
pub async fn run_one_cycle(db: &Db, fetcher: &FeedFetcher) {
    info!("starting feed update cycle");

    let urls = get_due_podcast_urls(db).await;

    for url in &urls {
        if let Err(e) = update_podcast_feed(db, fetcher, url).await {
            error!(url, error = %e, "failed to update feed");
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    info!(count = urls.len(), "feed update cycle complete");
}

/// Background task: periodically update all podcast feeds.
pub async fn run_feed_update_loop(db: Arc<Db>, interval_secs: u64) {
    let fetcher = FeedFetcher::new();

    loop {
        run_one_cycle(&db, &fetcher).await;
        tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
    }
}

/// Site icon lookups: one short try, and at most one per podcast a day (a
/// site without an icon would otherwise be asked again on every read).
static SITE_FETCHER: LazyLock<FeedFetcher> =
    LazyLock::new(|| FeedFetcher::with_limits(StdDuration::from_secs(5), 1));
const SITE_ICON_RETRY: StdDuration = StdDuration::from_secs(24 * 60 * 60);
static SITE_ICON_TRIED: LazyLock<Mutex<HashMap<Uuid, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cover art from the podcast's website, unless it was looked up in the last
/// day (`force` looks anyway).
async fn site_icon(
    podcast_id: Uuid,
    website: &str,
    feed_url: &str,
    force: bool,
    favicon_fallback: bool,
) -> Option<String> {
    {
        let mut tried = SITE_ICON_TRIED.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        tried.retain(|_, at| now.duration_since(*at) < SITE_ICON_RETRY);
        if tried.contains_key(&podcast_id) && !force {
            return None;
        }
        tried.insert(podcast_id, now);
    }
    rpodder_feed::discover_site_icon(&SITE_FETCHER, website, feed_url, favicon_fallback).await
}

/// Hours until a feed is checked again.
///
/// Feeds nobody on this server subscribes to are checked weekly. Subscribed
/// feeds follow their own publishing rhythm: a quarter of the typical gap
/// between recent episodes, so a news show with three editions a day is
/// checked hourly and a weekly show daily (between 1 and 24 hours). The gap is
/// never taken shorter than the time since the newest episode, so a show that
/// stopped publishing drifts back to daily checks. Popular feeds keep the
/// subscriber-based ceiling (hourly from 100 subscribers, 6 hours from 10).
fn update_interval(subscribers: i64, released: &[DateTime<Utc>], now: DateTime<Utc>) -> i32 {
    if subscribers <= 0 {
        return 168;
    }
    let ceiling: i64 = if subscribers >= 100 {
        1
    } else if subscribers >= 10 {
        6
    } else {
        24
    };

    // Newest first, ignoring dates in the future (scheduled or mis-dated items).
    let mut dates: Vec<DateTime<Utc>> = released
        .iter()
        .copied()
        .filter(|d| *d <= now + Duration::hours(1))
        .collect();
    dates.sort_unstable_by(|a, b| b.cmp(a));
    // Repeated timestamps (feeds that stamp every item with the build time,
    // back catalogues published at once) are not a publishing rhythm.
    dates.dedup();
    dates.truncate(11);
    if dates.len() < 2 {
        return ceiling as i32;
    }

    let mut gaps: Vec<i64> = dates
        .windows(2)
        .map(|w| (w[0] - w[1]).num_minutes())
        .collect();
    gaps.sort_unstable();
    let median = gaps[gaps.len() / 2];
    let since_newest = (now - dates[0]).num_minutes();
    let rhythm_hours = median.max(since_newest) / 4 / 60;

    rhythm_hours.clamp(1, ceiling) as i32
}

/// How long a feed may go unchecked before opening its page re-reads it.
pub const STALE_AFTER: Duration = Duration::hours(1);

/// Page opens don't retry a feed more often than this, even when the last
/// attempt failed (and so left `last_update` unchanged).
const RETRY_AFTER: StdDuration = StdDuration::from_secs(10 * 60);

/// How long a page request waits for the refresh before answering with what
/// it has.
const PAGE_WAIT: StdDuration = StdDuration::from_secs(4);

/// Page-open refreshes running at once, server-wide. Beyond this a request
/// answers with what it has: a crawler walking the directory can't pile up
/// outbound fetches.
const PAGE_REFRESH_SLOTS: usize = 4;

static PAGE_REFRESH_PERMITS: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(PAGE_REFRESH_SLOTS)));

/// First reads a request waits on (a logged-in user opening a podcast the
/// server doesn't know yet) running at once, server-wide. Each holds a whole
/// feed in memory while it is parsed. A user who keeps them busy with slow
/// feeds delays other users' first opens; the bound is worth that.
pub(crate) const FIRST_READ_SLOTS: usize = 2;

/// How long a first read waits for a free slot before the request gives up,
/// as if the feed couldn't be read.
const FIRST_READ_WAIT: StdDuration = StdDuration::from_secs(10);

static FIRST_READ_PERMITS: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(FIRST_READ_SLOTS)));

/// One try with a short timeout: a dead host must not hold a slot for the
/// background fetcher's 3 × 30 s. A missed refresh is retried after
/// `RETRY_AFTER`.
/// Also used for a feed read while a request waits (first open of a podcast).
static PAGE_FETCHER: LazyLock<FeedFetcher> =
    LazyLock::new(|| FeedFetcher::with_limits(StdDuration::from_secs(10), 1));

/// A page-open refresh of one podcast: when it started, and whether it ended.
struct PageAttempt {
    at: Instant,
    done: Arc<std::sync::atomic::AtomicBool>,
}

/// Podcasts whose feed a page open re-read recently, by podcast id.
static RECENT_PAGE_REFRESH: LazyLock<Mutex<HashMap<Uuid, PageAttempt>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Record a re-read started elsewhere (an admin's "Refresh feed"), so page
/// opens meanwhile report it as running instead of starting another fetch.
/// Set the returned flag when it ends.
pub fn track_refresh(podcast_id: Uuid) -> Arc<std::sync::atomic::AtomicBool> {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    RECENT_PAGE_REFRESH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            podcast_id,
            PageAttempt {
                at: Instant::now(),
                done: done.clone(),
            },
        );
    done
}

/// Outcome of [`refresh_if_stale`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageRefresh {
    /// Checked recently enough (or already being re-read): nothing to do.
    Fresh,
    /// Re-read within the wait; the stored data is current.
    Done,
    /// Still running in the background; the stored data may be behind.
    Pending,
}

/// Re-read the feed of a podcast whose page is being opened, when it hasn't
/// been checked for [`STALE_AFTER`]. Waits up to a few seconds, then lets the
/// update finish in the background.
pub async fn refresh_if_stale(
    db: Arc<Db>,
    podcast_id: Uuid,
    url: &str,
    last_update: Option<DateTime<Utc>>,
) -> PageRefresh {
    use std::sync::atomic::Ordering;

    // A provider podcast is kept up to date by its sync alone.
    if own_feeds::parse_own_feed(url).is_some() {
        return PageRefresh::Fresh;
    }
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let permit = {
        let mut recent = RECENT_PAGE_REFRESH
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        recent.retain(|_, a| now.duration_since(a.at) < RETRY_AFTER);
        if let Some(attempt) = recent.get(&podcast_id) {
            // A re-read is still running (another viewer's, or an admin's
            // even on a fresh feed): check back too. A finished one isn't
            // retried for a while.
            return if attempt.done.load(Ordering::SeqCst) {
                PageRefresh::Fresh
            } else {
                PageRefresh::Pending
            };
        }
        if last_update.is_some_and(|t| Utc::now() - t < STALE_AFTER) {
            return PageRefresh::Fresh;
        }
        let Ok(permit) = PAGE_REFRESH_PERMITS.clone().try_acquire_owned() else {
            return PageRefresh::Fresh;
        };
        recent.insert(
            podcast_id,
            PageAttempt {
                at: now,
                done: done.clone(),
            },
        );
        permit
    };

    let url = url.to_string();
    let mut task = tokio::spawn(async move {
        if let Err(e) = update_podcast_feed_forced(&db, &PAGE_FETCHER, &url).await {
            warn!(url, error = %e, "page refresh of feed failed");
        }
        done.store(true, Ordering::SeqCst);
        drop(permit);
    });
    match tokio::time::timeout(PAGE_WAIT, &mut task).await {
        Ok(_) => PageRefresh::Done,
        Err(_) => PageRefresh::Pending,
    }
}

/// Read the feed of a podcast that was never read (creating the podcast if
/// it is new) while a request waits. Gives up, as if the read had failed,
/// when no slot frees up within [`FIRST_READ_WAIT`]. The read runs in a task
/// of its own, so a client hanging up can't stop it halfway and leave a
/// podcast that was never read behind.
pub async fn first_read(db: Arc<Db>, url: &str) {
    let permit =
        tokio::time::timeout(FIRST_READ_WAIT, FIRST_READ_PERMITS.clone().acquire_owned()).await;
    let Ok(Ok(permit)) = permit else {
        warn!(url, "no free slot for a first feed read");
        return;
    };
    let feed_url = url.to_string();
    let task = tokio::spawn(async move {
        if let Err(e) = update_podcast_feed_forced(&db, &PAGE_FETCHER, &feed_url).await {
            warn!(url = feed_url, error = %e, "first read of feed failed");
        }
        drop(permit);
    });
    if let Err(e) = task.await {
        error!(url, error = %e, "first read of feed panicked");
    }
}

/// Get podcast URLs that are due for update based on their update_interval_hours.
/// Podcasts with more subscribers get shorter intervals (min 1h, max 168h/7d).
pub(crate) async fn get_due_podcast_urls(db: &Db) -> Vec<String> {
    // Select podcasts where last_update is NULL (never updated) or
    // last_update + update_interval_hours has passed
    let result: Result<Vec<(String,)>, _> = match db {
        Db::Postgres(pool) => {
            sqlx::query_as(
                "SELECT pu.url FROM podcast_urls pu
                 JOIN podcasts p ON p.id = pu.podcast_id
                 WHERE pu.\"order\" = 0
                   AND (p.last_update IS NULL
                        OR p.last_update + make_interval(hours => p.update_interval_hours) < NOW())
                 ORDER BY p.subscribers DESC, p.last_update ASC NULLS FIRST",
            )
            .fetch_all(pool)
            .await
        }
        Db::Sqlite(pool) => {
            sqlx::query_as(
                "SELECT pu.url FROM podcast_urls pu
                 JOIN podcasts p ON p.id = pu.podcast_id
                 WHERE pu.\"order\" = 0
                   AND (p.last_update IS NULL
                        OR datetime(p.last_update, '+' || p.update_interval_hours || ' hours') < datetime('now'))
                 ORDER BY p.subscribers DESC, p.last_update ASC",
            )
            .fetch_all(pool)
            .await
        }
    };

    match result {
        Ok(rows) => rows
            .into_iter()
            .map(|(url,)| url)
            .filter(|url| !is_likely_private_url(url))
            .collect(),
        Err(e) => {
            error!(error = %e, "failed to get podcast URLs");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hours_ago: f64, now: DateTime<Utc>) -> DateTime<Utc> {
        now - Duration::minutes((hours_ago * 60.0) as i64)
    }

    #[test]
    fn unsubscribed_feeds_are_checked_weekly() {
        let now = Utc::now();
        let daily: Vec<_> = (0..10).map(|d| at(d as f64 * 24.0, now)).collect();
        assert_eq!(update_interval(0, &daily, now), 168);
    }

    #[test]
    fn a_news_show_with_three_editions_a_day_is_checked_hourly() {
        // TG La7: 7:30, 13:30 and 20:00, newest edition 4 hours ago.
        let now = Utc::now();
        let mut editions = Vec::new();
        for day in 0..4 {
            for h in [4.0, 10.5, 17.0] {
                editions.push(at(h + day as f64 * 24.0, now));
            }
        }
        assert_eq!(update_interval(1, &editions, now), 1);
    }

    #[test]
    fn a_daily_show_is_checked_every_six_hours() {
        let now = Utc::now();
        let daily: Vec<_> = (0..10).map(|d| at(2.0 + d as f64 * 24.0, now)).collect();
        assert_eq!(update_interval(1, &daily, now), 6);
    }

    #[test]
    fn weekly_and_finished_shows_are_checked_daily() {
        let now = Utc::now();
        let weekly: Vec<_> = (0..10).map(|w| at(30.0 + w as f64 * 168.0, now)).collect();
        assert_eq!(update_interval(1, &weekly, now), 24);
        // Published daily, but the newest episode is a month old.
        let ended: Vec<_> = (0..10).map(|d| at(720.0 + d as f64 * 24.0, now)).collect();
        assert_eq!(update_interval(1, &ended, now), 24);
    }

    #[test]
    fn popular_feeds_keep_the_subscriber_ceiling() {
        let now = Utc::now();
        let weekly: Vec<_> = (0..10).map(|w| at(30.0 + w as f64 * 168.0, now)).collect();
        assert_eq!(update_interval(10, &weekly, now), 6);
        assert_eq!(update_interval(100, &weekly, now), 1);
    }

    #[test]
    fn identical_dates_are_not_a_rhythm() {
        let now = Utc::now();
        // Every item stamped with the time the feed was generated.
        assert_eq!(update_interval(1, &[now; 10], now), 24);
        // A back catalogue published at once, then a daily show.
        let mut dates = vec![at(500.0, now); 30];
        dates.extend((0..10).map(|d| at(2.0 + d as f64 * 24.0, now)));
        assert_eq!(update_interval(1, &dates, now), 6);
    }

    #[test]
    fn feeds_without_dates_fall_back_to_the_ceiling() {
        let now = Utc::now();
        assert_eq!(update_interval(1, &[], now), 24);
        assert_eq!(update_interval(1, &[at(3.0, now)], now), 24);
        // Future-dated items are ignored rather than read as a tiny gap.
        let future = [now + Duration::days(30), now + Duration::days(29)];
        assert_eq!(update_interval(1, &future, now), 24);
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    fn ep(n: i64) -> rpodder_feed::ParsedEpisode {
        rpodder_feed::ParsedEpisode {
            guid: Some(n.to_string()),
            title: format!("ep {n}"),
            description: String::new(),
            link: None,
            media_url: Some(format!("http://media.example/{n}.mp3")),
            released: DateTime::from_timestamp(n * 3600, 0),
            duration: None,
            filesize: None,
            mimetype: None,
            image_url: None,
        }
    }

    #[test]
    fn a_huge_feed_keeps_the_newest_episodes() {
        let total = MAX_EPISODES_PER_FEED as i64 + 10;
        let mut episodes: Vec<_> = (0..total).map(ep).collect();
        cap_episodes(&mut episodes, "http://feed.example");
        assert_eq!(episodes.len(), MAX_EPISODES_PER_FEED);
        assert_eq!(episodes[0].title, format!("ep {}", total - 1));
        assert!(episodes.iter().all(|e| e.title != "ep 9"));
    }
}
