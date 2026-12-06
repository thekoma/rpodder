//! The provider sync (docs/specs/provider-plugins.md, "The sync"): `check`,
//! `podcasts`, then `episodes` per due podcast, stored in the normal tables.
//! Each provider podcast is an ordinary podcast whose URL is its rpodder feed
//! URL.
//!
//! Logs carry provider ids, external ids and counts; never URLs, settings or
//! the plugin's error text, which the admin card shows instead.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use tokio::sync::OwnedMutexGuard;
use tracing::{info, warn};

use rpodder_core::error::AppError;
use rpodder_core::own_feeds::FeedBase;
use rpodder_core::repo::{PodcastRepo, ProviderRepo};
use rpodder_core::types::{Podcast, ProviderPodcastRow};
use rpodder_db::Db;
use rpodder_feed::ParsedEpisode;
use rpodder_provider_sdk::{Config, ProviderEpisode, ProviderError, ProviderPodcast};

use super::Entry;
use super::config::{effective_config, missing_required, parse_stored};
use crate::feed_updater::{self, Foreign};
use crate::routes::helpers::is_xml_char;
use crate::state::AppState;

/// Podcasts of one provider used per cycle, in the plugin's order: each costs
/// a few writes per cycle.
pub const MAX_PODCASTS_PER_PROVIDER: usize = 2000;
const FIRST_CYCLE_DELAY: StdDuration = StdDuration::from_secs(30);
const CYCLE_INTERVAL: StdDuration = StdDuration::from_secs(1800);
/// A podcast with subscribers is read again after this long.
const SUBSCRIBED_EVERY: Duration = Duration::minutes(25);
/// Any podcast is read again after this long.
const IDLE_EVERY: Duration = Duration::hours(24);
/// An incremental read asks for episodes from this long before the last sync.
const SINCE_OVERLAP: Duration = Duration::hours(1);
/// Titles, authors and languages.
const SHORT_TEXT_MAX: usize = 1000;
const DESCRIPTION_MAX: usize = 100_000;
const URL_MAX: usize = 2048;
const PODCAST_ID_MAX: usize = 128;

/// What one sync stored, kept as JSON in `providers.last_sync_report` for the
/// admin card.
#[derive(Debug, Default, Serialize)]
pub struct SyncReport {
    pub podcasts: usize,
    pub podcasts_invalid: usize,
    pub episodes_new: usize,
    pub episodes_adopted: usize,
    pub episodes_skipped_no_media: usize,
    pub episodes_skipped_foreign: usize,
}

#[derive(Debug)]
pub enum SyncError {
    /// `state.feed_base` is None: checked first, before any call to the
    /// plugin or any write. Its callers already skip or answer 503 then, so
    /// only a direct call meets it.
    NoBaseUrl,
    /// Required settings without a value, by key.
    MissingConfig(Vec<String>),
    /// `check` or `podcasts` failed, or an `episodes` error ended the cycle
    /// (`ends_cycle`).
    Provider(ProviderError),
    Db(AppError),
}

/// Started by `cmd_serve` only when a feed base is set. Waits 30 s, then one
/// cycle every 1800 s.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_CYCLE_DELAY).await;
        loop {
            run_cycle(&state).await;
            tokio::time::sleep(CYCLE_INTERVAL).await;
        }
    });
}

/// One sync of every enabled provider, one after another. A provider whose
/// credentials were rejected (`health = 'auth'`) is skipped until its
/// settings are saved or Sync now is pressed, so the account is not locked.
pub async fn run_cycle(state: &AppState) {
    if state.feed_base.is_none() {
        return;
    }
    for entry in state.providers.entries().await {
        let id = entry.describe.id.clone();
        let row = match with_repo!(&*state.db, |repo| ProviderRepo::get_provider(&repo, &id)
            .await)
        {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(e) => {
                warn!(provider = %id, error = %e, "provider sync skipped: database error");
                continue;
            }
        };
        if !row.enabled || row.health.as_deref() == Some("auth") {
            continue;
        }
        // None: a sync is running, or an Update or Remove replaced the entry
        // since the snapshot; the next cycle syncs the new one.
        let Some(guard) = state.providers.lock_current(&entry).await else {
            continue;
        };
        log_result(&id, &sync_provider(state, entry, guard, false).await);
    }
}

/// Logs how a sync ended: counts, or the kind of error.
pub fn log_result(id: &str, result: &Result<SyncReport, SyncError>) {
    match result {
        Ok(r) => info!(
            provider = %id,
            podcasts = r.podcasts,
            podcasts_invalid = r.podcasts_invalid,
            episodes_new = r.episodes_new,
            episodes_adopted = r.episodes_adopted,
            episodes_skipped_no_media = r.episodes_skipped_no_media,
            episodes_skipped_foreign = r.episodes_skipped_foreign,
            "provider synced"
        ),
        Err(SyncError::NoBaseUrl) => {
            warn!(provider = %id, "provider sync skipped: no RPODDER_BASE_URL")
        }
        Err(SyncError::MissingConfig(keys)) => {
            warn!(provider = %id, "provider sync skipped: missing configuration: {}", keys.join(", "))
        }
        Err(SyncError::Provider(e)) => {
            warn!(provider = %id, kind = e.kind(), "provider sync failed; the admin card has the details")
        }
        Err(SyncError::Db(e)) => {
            warn!(provider = %id, error = %e, "provider sync failed: database error")
        }
    }
}

/// True for Auth, Limited, Blocked, Timeout and Crashed: the service refuses
/// the account or the client, or the plugin hangs or dies, so every other
/// call would fail the same way.
fn ends_cycle(e: &ProviderError) -> bool {
    matches!(
        e,
        ProviderError::Auth(_)
            | ProviderError::Limited(_)
            | ProviderError::Blocked(_)
            | ProviderError::Timeout
            | ProviderError::Crashed(_)
    )
}

/// One sync of one provider. `guard` is the entry's sync lock, held until
/// the sync ends. `all_due` reads every listed podcast in full (Sync now,
/// enabling).
pub async fn sync_provider(
    state: &AppState,
    entry: Arc<Entry>,
    guard: OwnedMutexGuard<()>,
    all_due: bool,
) -> Result<SyncReport, SyncError> {
    let _guard = guard;
    let Some(feed_base) = state.feed_base.as_ref() else {
        return Err(SyncError::NoBaseUrl);
    };
    let book = Bookkeeping::new(state, &entry.describe.id);
    let started = Utc::now();

    // 1. Config, read once with the lock held.
    let (rev, config) = load_config(&state.db, &entry).await?;
    let book = book.with_rev(rev);
    let config = match config {
        Ok(config) => config,
        Err(missing) => {
            let text = format!("missing configuration: {}", missing.join(", "));
            book.result(Some(&text), None).await;
            return Err(SyncError::MissingConfig(missing));
        }
    };

    // 2. Check.
    if let Err(e) = entry.provider.check(&config).await {
        book.health_of(&e).await;
        book.result(Some(&error_text(&e)), None).await;
        return Err(SyncError::Provider(e));
    }
    book.health("ok", None).await;

    // 3. Podcasts.
    let listed = match entry.provider.podcasts(&config).await {
        Ok(listed) => listed,
        Err(e) => {
            book.result(Some(&error_text(&e)), None).await;
            if ends_cycle(&e) {
                book.health_of(&e).await;
            }
            return Err(SyncError::Provider(e));
        }
    };
    let mut run = Run::default();
    let podcasts = store_podcasts(
        state,
        feed_base,
        &entry.describe.id,
        listed,
        started,
        &mut run,
    )
    .await;

    // 4. Episodes of the listed podcasts that are due.
    let ended = sync_episodes(state, &entry, &config, podcasts, all_due, started, &mut run).await;
    if let Some(e) = &ended {
        book.health_of(e).await;
    }

    // 5. The result the admin card shows.
    let report = serde_json::to_string(&run.report).ok();
    book.result(run.first_error.as_deref(), report.as_deref())
        .await;
    match ended {
        Some(e) => Err(SyncError::Provider(e)),
        None => Ok(run.report),
    }
}

/// Step 1: the row's `settings_rev`, and the plugin's `Config` built from the
/// effective settings, or the required keys that have no value. Also used
/// by the media and resolve calls (providers/media.rs, providers/resolve.rs).
pub(crate) async fn load_config(
    db: &Db,
    entry: &Entry,
) -> Result<(i64, Result<Config, Vec<String>>), SyncError> {
    let id = entry.describe.id.as_str();
    let row = with_repo!(db, |repo| ProviderRepo::get_provider(&repo, id).await)
        .map_err(SyncError::Db)?
        .ok_or_else(|| SyncError::Db(AppError::NotFound(format!("provider {id}"))))?;
    let stored = parse_stored(&row.config).unwrap_or_default();
    let effective = effective_config(&stored, &entry.describe.config);
    let missing = missing_required(&entry.describe.config, &effective);
    let config = if missing.is_empty() {
        Ok(Config(effective))
    } else {
        Err(missing)
    };
    Ok((row.settings_rev, config))
}

/// What steps 3 and 4 gather (and a resolve's first read).
#[derive(Default)]
pub(crate) struct Run {
    pub(crate) report: SyncReport,
    /// The first error, shown on the admin card as `last_sync_error`.
    pub(crate) first_error: Option<String>,
}

impl Run {
    pub(crate) fn keep(&mut self, error: String) {
        self.first_error.get_or_insert(error);
    }
}

/// Step 3: creates or updates each listed podcast and maps it. Returns the
/// podcasts listed and stored, by external id.
async fn store_podcasts(
    state: &AppState,
    feed_base: &FeedBase,
    provider: &str,
    mut listed: Vec<ProviderPodcast>,
    now: DateTime<Utc>,
    run: &mut Run,
) -> HashMap<String, Podcast> {
    if listed.len() > MAX_PODCASTS_PER_PROVIDER {
        warn!(
            provider = %provider,
            dropped = listed.len() - MAX_PODCASTS_PER_PROVIDER,
            "provider lists more than {MAX_PODCASTS_PER_PROVIDER} podcasts; the rest are ignored"
        );
        listed.truncate(MAX_PODCASTS_PER_PROVIDER);
    }
    let mut stored = HashMap::new();
    for p in &listed {
        if !valid_plugin_id(&p.id) {
            warn!(provider = %provider, id_len = p.id.chars().count(), "provider podcast skipped: invalid id");
            run.report.podcasts_invalid += 1;
            continue;
        }
        match store_podcast(state, feed_base, provider, p, now).await {
            Ok(podcast) => {
                stored.insert(p.id.clone(), podcast);
            }
            Err(e) => {
                warn!(provider = %provider, external_id = %p.id, error = %e, "provider podcast not stored");
                run.keep(format!("{}: database error", p.id));
            }
        }
    }
    run.report.podcasts = stored.len();
    stored
}

/// Creates the provider podcast at its feed URL (or finds it), maps it, and
/// writes its metadata when it changed. Also stores a resolved podcast
/// (providers/resolve.rs), which then maps it again as resolved.
pub(crate) async fn store_podcast(
    state: &AppState,
    feed_base: &FeedBase,
    provider: &str,
    p: &ProviderPodcast,
    now: DateTime<Utc>,
) -> Result<Podcast, AppError> {
    let db = &*state.db;
    let url = feed_base.feed_url(provider, &p.id);
    let (mut podcast, _) = with_repo!(db, |repo| PodcastRepo::get_or_create_for_url(&repo, &url)
        .await)?;
    with_repo!(db, |repo| ProviderRepo::map_podcast(
        &repo, provider, &p.id, podcast.id, false
    )
    .await)?;
    podcast.title = clean_text(&p.title, SHORT_TEXT_MAX);
    podcast.description = clean_text(&p.description, DESCRIPTION_MAX);
    podcast.link = p.link.as_deref().and_then(clean_url);
    podcast.language = clean_optional(p.language.as_deref());
    podcast.logo_url = p.image.as_deref().and_then(clean_url);
    podcast.author = clean_optional(p.author.as_deref());
    let hash = podcast.compute_content_hash();
    if hash != podcast.content_hash {
        podcast.content_hash = hash;
        podcast.updated_at = now;
        with_repo!(db, |repo| PodcastRepo::update(&repo, &podcast).await)?;
    }
    Ok(podcast)
}

/// Step 4: reads the episodes of every listed podcast that is due, and of
/// every resolved podcast someone follows, and stores them. Returns the
/// error that ended the provider's cycle, if one did.
async fn sync_episodes(
    state: &AppState,
    entry: &Entry,
    config: &Config,
    mut podcasts: HashMap<String, Podcast>,
    all_due: bool,
    now: DateTime<Utc>,
    run: &mut Run,
) -> Option<ProviderError> {
    let id = entry.describe.id.as_str();
    let rows = match with_repo!(&*state.db, |repo| ProviderRepo::provider_podcasts(
        &repo, id
    )
    .await)
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(provider = %id, error = %e, "provider podcasts not read");
            run.keep("database error".to_string());
            return None;
        }
    };
    // Episodes without a public audio link are fetched through the plugin,
    // which needs the cache, switched on.
    let media = entry.describe.media && state.cache_on().is_some();
    let mut followed_stored = false;
    // Rows the provider no longer lists are left alone, unless a user
    // resolved them and someone follows them.
    for row in rows {
        if !is_due(&row, now, all_due) {
            continue;
        }
        let podcast = match podcasts.remove(&row.external_id) {
            Some(podcast) => podcast,
            None if row.resolved && row.subscribers > 0 => {
                match with_repo!(&*state.db, |repo| PodcastRepo::find_by_id(
                    &repo,
                    row.podcast_id
                )
                .await)
                {
                    Ok(Some(podcast)) => podcast,
                    Ok(None) => {
                        warn!(provider = %id, external_id = %row.external_id, "resolved podcast skipped: the podcast is gone");
                        continue;
                    }
                    Err(e) => {
                        warn!(provider = %id, external_id = %row.external_id, error = %e, "resolved podcast skipped: database error");
                        run.keep(format!("{}: database error", row.external_id));
                        continue;
                    }
                }
            }
            None => continue,
        };
        let since = if full_read(row.last_synced_at, now, all_due) {
            None
        } else {
            row.last_synced_at.map(|t| t - SINCE_OVERLAP)
        };
        match entry
            .provider
            .episodes(config, &row.external_id, since)
            .await
        {
            Ok(episodes) => {
                followed_stored |= row.subscribers > 0;
                store_podcast_episodes(state, id, &row, podcast, episodes, media, now, run).await;
            }
            Err(e) => {
                run.keep(format!("{}: {}", row.external_id, error_text(&e)));
                // A hung plugin costs one timeout, and refused credentials or
                // a refused client are not sent more requests.
                if ends_cycle(&e) {
                    wake_prefetch(state, media && followed_stored);
                    return Some(e);
                }
            }
        }
    }
    wake_prefetch(state, media && followed_stored);
    None
}

/// Wakes the cache's prefetch when `wake`: episodes of a followed media
/// podcast were stored.
pub(crate) fn wake_prefetch(state: &AppState, wake: bool) {
    if let (true, Some(cache)) = (wake, &state.cache) {
        cache.wake_prefetch();
    }
}

/// What `map_episodes` needs to give an episode without a public audio link
/// rpodder's own media URL, which the cache fetches through the plugin.
#[derive(Clone, Copy)]
pub(crate) struct OwnMedia<'a> {
    pub base: &'a FeedBase,
    pub provider: &'a str,
    pub podcast: &'a str,
}

/// Stores one read of a podcast's episodes and updates the podcast. An
/// incomplete store leaves `last_synced_at`, so the podcast is read again,
/// with the same `since`, when it is next due. With `media` (the plugin
/// fetches audio and the cache is on), episodes without a public audio link
/// get rpodder's own media URL instead of being dropped.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn store_podcast_episodes(
    state: &AppState,
    provider: &str,
    row: &ProviderPodcastRow,
    mut podcast: Podcast,
    episodes: Vec<ProviderEpisode>,
    media: bool,
    now: DateTime<Utc>,
    run: &mut Run,
) {
    let db = &*state.db;
    let label = format!("{provider}/{}", row.external_id);
    let own_media = match (media, state.feed_base.as_ref()) {
        (true, Some(base)) => Some(OwnMedia {
            base,
            provider,
            podcast: &row.external_id,
        }),
        _ => None,
    };
    let (mut parsed, no_media) = map_episodes(episodes, own_media);
    run.report.episodes_skipped_no_media += no_media;
    feed_updater::cap_episodes(&mut parsed, &label);
    let stored =
        feed_updater::store_episodes(db, podcast.id, &parsed, &label, Foreign::AdoptFromPrivate)
            .await;
    run.report.episodes_new += count(stored.created);
    run.report.episodes_adopted += count(stored.adopted);
    run.report.episodes_skipped_foreign += count(stored.skipped_foreign);

    // Provider podcasts only gain episodes: removal is out of scope.
    podcast.episode_count += stored.created + stored.adopted;
    if stored.updated + stored.adopted > 0 {
        // The feed's ETag follows it.
        podcast.updated_at = now;
    }
    podcast.last_update = Some(now);
    if let Err(e) = with_repo!(db, |repo| PodcastRepo::update(&repo, &podcast).await) {
        warn!(provider = %provider, external_id = %row.external_id, error = %e, "provider podcast not updated");
        run.keep(format!("{}: database error", row.external_id));
        return;
    }
    if stored.created + stored.adopted > 0 {
        crate::analysis::notify_podcast_updated(podcast.id);
    }
    if stored.incomplete {
        run.keep(format!(
            "{}: some episodes could not be stored",
            row.external_id
        ));
        return;
    }
    if let Err(e) = with_repo!(db, |repo| ProviderRepo::set_podcast_synced(
        &repo, podcast.id, now
    )
    .await)
    {
        warn!(provider = %provider, external_id = %row.external_id, error = %e, "provider podcast sync time not stored");
        run.keep(format!("{}: database error", row.external_id));
    }
}

fn count(n: i64) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// The plugin's episodes as a feed read gives them. One without a usable
/// media URL gets rpodder's own media URL with `own_media` (and a valid id),
/// and is otherwise dropped and counted.
fn map_episodes(
    episodes: Vec<ProviderEpisode>,
    own_media: Option<OwnMedia<'_>>,
) -> (Vec<ParsedEpisode>, usize) {
    let mut no_media = 0;
    let parsed = episodes
        .into_iter()
        .filter_map(|mut e| {
            let media = match (e.media.as_deref().and_then(clean_url), own_media) {
                (Some(media), _) => media,
                (None, Some(own)) if valid_plugin_id(&e.id) => {
                    // The cache only keeps audio: another type would mislabel
                    // the enclosure.
                    e.mimetype = e.mimetype.filter(|m| m.starts_with("audio/"));
                    own.base.media_url(own.provider, own.podcast, &e.id)
                }
                _ => {
                    no_media += 1;
                    return None;
                }
            };
            Some(ParsedEpisode {
                guid: e.guid.or(Some(e.id)),
                title: clean_text(&e.title, SHORT_TEXT_MAX),
                description: clean_text(&e.description, DESCRIPTION_MAX),
                link: e.link.as_deref().and_then(clean_url),
                media_url: Some(media),
                released: e.released,
                duration: e.duration,
                filesize: e.filesize,
                mimetype: e.mimetype,
                // The provider SDK has no episode image.
                image_url: None,
            })
        })
        .collect();
    (parsed, no_media)
}

/// A podcast is due when it was never synced, when `all_due`, when it has
/// subscribers and was synced over 25 min ago, or when it was synced over
/// 24 h ago.
fn is_due(row: &ProviderPodcastRow, now: DateTime<Utc>, all_due: bool) -> bool {
    match row.last_synced_at {
        None => true,
        Some(last) => {
            all_due
                || (row.subscribers > 0 && last < now - SUBSCRIBED_EVERY)
                || last < now - IDLE_EVERY
        }
    }
}

/// Whether a read asks for every episode (`since = None`): with `all_due`,
/// for a podcast never synced, and for the first read of each UTC day, which
/// picks up edits to old episodes.
pub fn full_read(last_synced: Option<DateTime<Utc>>, now: DateTime<Utc>, all_due: bool) -> bool {
    all_due || last_synced.is_none_or(|last| last.date_naive() < now.date_naive())
}

/// A podcast or episode id the sync (and resolve) accepts: 1 to 128
/// characters, no control characters, not `.` or `..` (which
/// `Url::path_segments_mut` would resolve).
pub(crate) fn valid_plugin_id(id: &str) -> bool {
    let len = id.chars().count();
    (1..=PODCAST_ID_MAX).contains(&len)
        && id != "."
        && id != ".."
        && !id.chars().any(char::is_control)
}

/// Removes every control character except `\n` and `\t`, and every character
/// XML 1.0 forbids (U+FFFE and U+FFFF among them), then cuts at `max` chars.
pub fn clean_text(s: &str, max: usize) -> String {
    s.chars()
        .filter(|&c| (!c.is_control() || c == '\n' || c == '\t') && is_xml_char(c))
        .take(max)
        .collect()
}

/// `clean_text` of an optional short string; an empty result is None.
fn clean_optional(s: Option<&str>) -> Option<String> {
    s.map(|s| clean_text(s, SHORT_TEXT_MAX))
        .filter(|s| !s.is_empty())
}

/// Some for a URL that parses, has scheme http or https and a host, and at
/// most 2048 chars; in its parsed form. Anything else (`javascript:`, a URL
/// without an authority such as `http:///x`) is None.
pub fn clean_url(s: &str) -> Option<String> {
    let s = s.trim();
    if s.chars().count() > URL_MAX {
        return None;
    }
    // The URL parser would read `http:///nohost` as `http://nohost/`: the
    // authority must be written out.
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &s[8..]
    } else if lower.starts_with("http://") {
        &s[7..]
    } else {
        return None;
    };
    if rest.is_empty() || rest.starts_with(['/', '\\', '?', '#']) {
        return None;
    }
    let url = reqwest::Url::parse(s).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return None;
    }
    Some(url.to_string())
}

/// `<kind>: <detail>`, or the kind alone when the detail is empty.
fn error_text(e: &ProviderError) -> String {
    match e.detail() {
        "" => e.kind().to_string(),
        detail => format!("{}: {detail}", e.kind()),
    }
}

/// The sync's writes to the provider row. Failures are logged and do not
/// change the sync's result.
struct Bookkeeping<'a> {
    state: &'a AppState,
    id: &'a str,
    /// The `settings_rev` the sync read: a health write is a no-op once a
    /// settings change moved it.
    rev: Option<i64>,
}

impl<'a> Bookkeeping<'a> {
    fn new(state: &'a AppState, id: &'a str) -> Self {
        Self {
            state,
            id,
            rev: None,
        }
    }

    fn with_rev(self, rev: i64) -> Self {
        Self {
            rev: Some(rev),
            ..self
        }
    }

    async fn health_of(&self, e: &ProviderError) {
        record_health(&self.state.db, self.id, self.rev, e).await;
    }

    async fn health(&self, health: &str, message: Option<&str>) {
        let (id, rev) = (self.id, self.rev);
        let written = with_repo!(&*self.state.db, |repo| {
            ProviderRepo::set_health(&repo, id, health, message, Utc::now(), rev).await
        });
        if let Err(e) = written {
            warn!(provider = %id, error = %e, "provider health not stored");
        }
    }

    async fn result(&self, error: Option<&str>, report: Option<&str>) {
        let id = self.id;
        let written = with_repo!(&*self.state.db, |repo| {
            ProviderRepo::set_sync_result(&repo, id, Utc::now(), error, report).await
        });
        if let Err(e) = written {
            warn!(provider = %id, error = %e, "provider sync result not stored");
        }
    }
}

/// Writes `e` as the provider's health, as the admin card shows it. A no-op
/// once a settings change moved `settings_rev` past `rev`. Failures are
/// logged. The sync calls it, and so do media and resolve calls that fail
/// with `auth`, `blocked` or `limited`.
pub(crate) async fn record_health(db: &Db, id: &str, rev: Option<i64>, e: &ProviderError) {
    let detail = Some(e.detail()).filter(|d| !d.is_empty());
    let written = with_repo!(db, |repo| {
        ProviderRepo::set_health(&repo, id, e.kind(), detail, Utc::now(), rev).await
    });
    if let Err(e) = written {
        warn!(provider = %id, error = %e, "provider health not stored");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    #[test]
    fn clean_url_keeps_http_urls_with_a_host() {
        assert_eq!(
            clean_url("https://h/a.mp3").as_deref(),
            Some("https://h/a.mp3")
        );
        assert_eq!(
            clean_url("http://example.com/x?y=1").as_deref(),
            Some("http://example.com/x?y=1")
        );
        for refused in [
            "javascript:alert(1)",
            "ftp://h/x",
            "http:///nohost",
            "",
            "h/a.mp3",
        ] {
            assert_eq!(clean_url(refused), None, "{refused}");
        }
        let long = format!("https://h/{}", "a".repeat(2049 - "https://h/".len()));
        assert_eq!(long.chars().count(), 2049);
        assert_eq!(clean_url(&long), None);
        let limit = format!("https://h/{}", "a".repeat(2048 - "https://h/".len()));
        assert!(clean_url(&limit).is_some());
    }

    #[test]
    fn clean_text_drops_forbidden_characters_and_cuts() {
        assert_eq!(
            clean_text("a\u{1}b\u{7f}c\u{FFFE}d\u{FFFF}e\rf", 100),
            "abcdef"
        );
        assert_eq!(clean_text("line\nnext\ttab", 100), "line\nnext\ttab");
        assert_eq!(clean_text("éèàòù", 3), "éèà");
        assert_eq!(clean_text("\u{10000}x", 100), "\u{10000}x");
    }

    #[test]
    fn podcast_ids_are_checked() {
        for refused in [".", "..", ""] {
            assert!(!valid_plugin_id(refused), "{refused:?}");
        }
        assert!(!valid_plugin_id(&"x".repeat(129)));
        assert!(!valid_plugin_id("a\u{0}b"));
        assert!(valid_plugin_id(&"x".repeat(128)));
        assert!(valid_plugin_id("a b"));
        assert!(valid_plugin_id("..."));
    }

    #[test]
    fn full_read_once_per_utc_day() {
        assert!(full_read(
            Some(at(2026, 1, 1, 23, 50)),
            at(2026, 1, 2, 0, 5),
            false
        ));
        assert!(!full_read(
            Some(at(2026, 1, 1, 10, 0)),
            at(2026, 1, 1, 10, 25),
            false
        ));
        assert!(full_read(None, at(2026, 1, 1, 10, 25), false));
        assert!(full_read(
            Some(at(2026, 1, 1, 10, 0)),
            at(2026, 1, 1, 10, 25),
            true
        ));
    }

    #[test]
    fn due_rule() {
        let now = at(2026, 1, 2, 12, 0);
        let row = |last: Option<DateTime<Utc>>, subscribers| ProviderPodcastRow {
            provider_id: "fake".into(),
            external_id: "p1".into(),
            podcast_id: uuid::Uuid::now_v7(),
            last_synced_at: last,
            subscribers,
            resolved: false,
        };
        assert!(is_due(&row(None, 0), now, false));
        let recent = Some(now - Duration::minutes(10));
        assert!(!is_due(&row(recent, 5), now, false));
        assert!(is_due(&row(recent, 5), now, true));
        let half_hour = Some(now - Duration::minutes(30));
        assert!(is_due(&row(half_hour, 1), now, false));
        assert!(!is_due(&row(half_hour, 0), now, false));
        assert!(is_due(&row(Some(now - Duration::hours(25)), 0), now, false));
    }

    #[test]
    fn ends_cycle_kinds() {
        for e in [
            ProviderError::Auth("x".into()),
            ProviderError::Limited("x".into()),
            ProviderError::Blocked("x".into()),
            ProviderError::Timeout,
            ProviderError::Crashed("x".into()),
        ] {
            assert!(ends_cycle(&e), "{e:?}");
        }
        for e in [
            ProviderError::Unsupported,
            ProviderError::BadRequest("x".into()),
            ProviderError::Internal("x".into()),
            ProviderError::Incompatible("x".into()),
        ] {
            assert!(!ends_cycle(&e), "{e:?}");
        }
    }

    #[test]
    fn episodes_without_usable_media_are_counted() {
        let episode = |id: &str, media: Option<&str>| ProviderEpisode {
            id: id.into(),
            title: format!("T{id}\u{1}"),
            description: String::new(),
            guid: None,
            link: Some("javascript:x".into()),
            released: None,
            duration: Some(600),
            filesize: None,
            mimetype: None,
            media: media.map(Into::into),
        };
        let (parsed, no_media) = map_episodes(
            vec![
                episode("e1", Some("https://m.test/e1.mp3")),
                episode("e2", None),
                episode("e3", Some("javascript:x/e3.mp3")),
            ],
            None,
        );
        assert_eq!(no_media, 2);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].guid.as_deref(), Some("e1"), "the id is the guid");
        assert_eq!(parsed[0].title, "Te1");
        assert_eq!(parsed[0].link, None);
        assert_eq!(
            parsed[0].media_url.as_deref(),
            Some("https://m.test/e1.mp3")
        );
    }

    #[test]
    fn episodes_without_media_get_own_media_urls() {
        let base = FeedBase::new("https://pod.example/r").unwrap();
        let own = OwnMedia {
            base: &base,
            provider: "fake",
            podcast: "p1",
        };
        let episode = |id: &str, media: Option<&str>, mimetype: Option<&str>| ProviderEpisode {
            id: id.into(),
            title: id.into(),
            description: String::new(),
            guid: None,
            link: None,
            released: None,
            duration: None,
            filesize: Some(42),
            mimetype: mimetype.map(Into::into),
            media: media.map(Into::into),
        };
        let (parsed, no_media) = map_episodes(
            vec![
                episode("pub", Some("https://m.test/a.mp3"), Some("video/mp4")),
                episode("e 1", None, Some("audio/webm")),
                episode("vid", None, Some("video/mp4")),
                episode("..", None, None),
            ],
            Some(own),
        );
        assert_eq!(no_media, 1, "an invalid id is still dropped");
        let urls: Vec<_> = parsed
            .iter()
            .map(|p| p.media_url.clone().unwrap())
            .collect();
        assert_eq!(urls[0], "https://m.test/a.mp3", "a public link wins");
        assert_eq!(urls[1], base.media_url("fake", "p1", "e 1"));
        assert_eq!(urls[2], base.media_url("fake", "p1", "vid"));
        assert_eq!(
            parsed[0].mimetype.as_deref(),
            Some("video/mp4"),
            "unchanged"
        );
        assert_eq!(parsed[1].mimetype.as_deref(), Some("audio/webm"));
        assert_eq!(parsed[2].mimetype, None, "only audio types are kept");
        assert_eq!(parsed[1].filesize, Some(42));
    }
}
