use std::collections::HashMap;

use axum::http::{HeaderMap, StatusCode};
use chrono::Utc;
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::own_feeds;
use rpodder_core::repo::{DeviceRepo, PodcastRepo, ProviderRepo, SubscriptionRepo, SyncGroupRepo};
use rpodder_core::types::{Device, DeviceType};
use rpodder_core::url::podcast_key;

use crate::state::AppState;
use rpodder_db::{Db, postgres::PgRepo, sqlite::SqliteRepo};

macro_rules! with_repo {
    ($state:expr, |$repo:ident| $body:expr) => {
        match &*$state.db {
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

/// How far the `timestamp` returned to clients (their next `since`) lags behind
/// the clock. `created_at` is taken before the INSERT commits, and on SQLite a
/// write can wait for the single connection; without slack a row committed
/// after a concurrent read but stamped before it would never be delivered.
/// Re-delivering the last minute of actions or subscription changes is
/// harmless: clients apply them idempotently.
pub(crate) const SYNC_CURSOR_SLACK_SECS: i64 = 60;

pub(crate) fn sync_cursor() -> i64 {
    Utc::now().timestamp() - SYNC_CURSOR_SLACK_SECS
}

/// Find a device by user_id + device_id string, or auto-create it.
/// This matches gpodder.net behavior where devices are created on first use.
pub async fn find_or_create_device(
    state: &AppState,
    user_id: Uuid,
    device_uid: &str,
) -> Result<Device, StatusCode> {
    let existing = with_repo!(state, |repo| {
        DeviceRepo::find_by_uid(&repo, user_id, device_uid).await
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if let Some(device) = existing {
        return Ok(device);
    }

    // Auto-create device
    let now = Utc::now();
    let device = Device {
        id: Uuid::now_v7(),
        user_id,
        device_id: device_uid.to_string(),
        caption: device_uid.to_string(),
        device_type: DeviceType::Other,
        sync_group_id: None,
        created_at: now,
        updated_at: now,
    };

    let created = with_repo!(state, |repo| DeviceRepo::upsert(&repo, &device).await)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(created)
}

/// Propagate a subscription change to all devices in the same sync group.
/// If the device is not in a sync group, this is a no-op.
pub async fn propagate_to_sync_group(
    state: &AppState,
    user_id: Uuid,
    source_device: &Device,
    podcast_id: Uuid,
    ref_url: &str,
    subscribe: bool,
) {
    let Some(sync_group_id) = source_device.sync_group_id else {
        return;
    };

    // Get all devices in the same sync group
    let groups = with_repo!(state, |repo| {
        SyncGroupRepo::get_groups_for_user(&repo, user_id).await
    });

    let Ok(groups) = groups else {
        return;
    };

    for (group, devices) in &groups {
        if group.id != sync_group_id {
            continue;
        }
        for device in devices {
            if device.id == source_device.id {
                continue; // Skip the source device
            }
            let result = if subscribe {
                with_repo!(state, |repo| {
                    SubscriptionRepo::subscribe(&repo, user_id, device.id, podcast_id, ref_url)
                        .await
                })
            } else {
                with_repo!(state, |repo| {
                    SubscriptionRepo::unsubscribe(&repo, user_id, device.id, podcast_id).await
                })
            };
            if let Err(e) = result {
                tracing::warn!(
                    device_id = %device.device_id,
                    error = %e,
                    "failed to propagate subscription to synced device"
                );
            }
        }
    }
}

/// The characters XML 1.0 allows: tab, LF, CR, U+0020–U+D7FF, U+E000–U+FFFD,
/// U+10000 and up. `xml_escape` and the provider sync's `clean_text` both
/// call it.
pub(crate) fn is_xml_char(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
    )
}

/// Escapes `& < > " '` and drops the characters XML 1.0 forbids, so no
/// stored string can break a feed or an OPML export.
pub(crate) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// Sent by the web UI: sync outputs then keep own feed URLs canonical,
/// without the caller's token. It can only remove a token, never grant
/// anything, so it needs no check.
pub(crate) const CANONICAL_FEEDS_HEADER: &str = "x-rpodder-canonical-feeds";

fn db_error(e: AppError) -> StatusCode {
    tracing::error!(error = %e, "providers: database error");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// The provider that serves `podcast_id`, if any.
pub(crate) async fn podcast_provider(
    state: &AppState,
    podcast_id: Uuid,
) -> Result<Option<String>, StatusCode> {
    with_repo!(state, |repo| ProviderRepo::provider_for_podcast(
        &repo, podcast_id
    )
    .await)
    .map_err(db_error)
}

async fn can_access(state: &AppState, provider: &str, user_id: Uuid) -> Result<bool, StatusCode> {
    with_repo!(state, |repo| ProviderRepo::user_can_access(
        &repo, provider, user_id
    )
    .await)
    .map_err(db_error)
}

/// Decides, for one upload request, which podcast URLs to store
/// (docs/specs/provider-plugins.md, "Route helpers"). Built once per request;
/// it remembers each verdict, so an upload of hundreds of episode actions for
/// the same podcast costs one lookup.
pub(crate) struct UploadGate {
    user_id: Uuid,
    seen: HashMap<String, Option<String>>,
    owners: HashMap<Uuid, bool>,
}

impl UploadGate {
    pub(crate) fn new(user_id: Uuid) -> Self {
        Self {
            user_id,
            seen: HashMap::new(),
            owners: HashMap::new(),
        }
    }

    /// The key to store `raw` under, or None when the item is dropped
    /// silently. The podcast the key resolves to decides, not the URL's
    /// shape: a provider podcast is accepted only under its own feed URL and
    /// for a user with access (an alias never is); any other podcast is
    /// accepted; an unknown URL is accepted unless it is an own feed URL
    /// (only the sync creates provider podcasts).
    pub(crate) async fn accept(
        &mut self,
        state: &AppState,
        raw: &str,
    ) -> Result<Option<String>, StatusCode> {
        let key = podcast_key(raw);
        if let Some(verdict) = self.seen.get(&key) {
            return Ok(verdict.clone());
        }
        let own = own_feeds::parse_own_feed(&key);
        let podcast = with_repo!(state, |repo| PodcastRepo::find_by_url(&repo, &key).await)
            .map_err(db_error)?;
        let verdict = match podcast {
            None if own.is_some() => None,
            None => Some(key.clone()),
            Some(podcast) => match podcast_provider(state, podcast.id).await? {
                None => Some(key.clone()),
                Some(provider) => {
                    let own_url = own.is_some_and(|(p, _)| p == provider);
                    let access = self.provider_access(state, &provider).await?;
                    self.owners.insert(podcast.id, access);
                    (own_url && access).then(|| key.clone())
                }
            },
        };
        self.seen.insert(key, verdict.clone());
        Ok(verdict)
    }

    /// For the episode an upload resolved to: true when its podcast is not a
    /// provider podcast, or when the user may access that provider. An
    /// episode URL is unique in the database, so the episode can belong to a
    /// provider podcast even when the podcast URL the client named is an
    /// ordinary one.
    pub(crate) async fn accept_episode(
        &mut self,
        state: &AppState,
        podcast_id: Uuid,
    ) -> Result<bool, StatusCode> {
        if let Some(&allowed) = self.owners.get(&podcast_id) {
            return Ok(allowed);
        }
        let allowed = match podcast_provider(state, podcast_id).await? {
            None => true,
            Some(provider) => self.provider_access(state, &provider).await?,
        };
        self.owners.insert(podcast_id, allowed);
        Ok(allowed)
    }

    async fn provider_access(&self, state: &AppState, provider: &str) -> Result<bool, StatusCode> {
        can_access(state, provider, self.user_id).await
    }
}

/// Authenticated routes: Ok when `podcast_id` is not a provider podcast;
/// otherwise 404 unless the user may access its provider.
pub(crate) async fn require_podcast_access(
    state: &AppState,
    user_id: Uuid,
    podcast_id: Uuid,
) -> Result<(), StatusCode> {
    match podcast_provider(state, podcast_id).await? {
        None => Ok(()),
        Some(provider) if can_access(state, &provider, user_id).await? => Ok(()),
        Some(_) => Err(StatusCode::NOT_FOUND),
    }
}

/// Public routes: the same check, but the caller is identified only for a
/// provider podcast (session cookie, then Basic). No user, an inactive one,
/// or one without access gives 404. A read of any other podcast makes no
/// auth query and costs no password hash. Answers the provider that serves
/// the podcast (None for a podcast no plugin serves), for podcast.json.
pub(crate) async fn require_podcast_read(
    state: &AppState,
    headers: &HeaderMap,
    podcast_id: Uuid,
) -> Result<Option<String>, StatusCode> {
    let Some(provider) = podcast_provider(state, podcast_id).await? else {
        return Ok(None);
    };
    let Some(user) = crate::middleware::auth::authenticate(state, headers).await else {
        return Err(StatusCode::NOT_FOUND);
    };
    if can_access(state, &provider, user.id).await? {
        Ok(Some(provider))
    } else {
        Err(StatusCode::NOT_FOUND)
    }
}

/// Puts the caller's feed token on own feed URLs in sync outputs
/// (docs/specs/provider-plugins.md, "Route helpers").
pub(crate) struct FeedLinks {
    token: Option<String>,
}

impl FeedLinks {
    /// With `X-Rpodder-Canonical-Feeds: 1`, links without a token and no
    /// query. Otherwise the user's token, read (and created on first use)
    /// only when one of `urls` (every podcast and episode URL the response
    /// will hold) is an own feed or media URL: a user with no provider
    /// podcast causes no token query and no token row.
    pub(crate) async fn for_urls<'a>(
        state: &AppState,
        headers: &HeaderMap,
        user_id: Uuid,
        urls: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, StatusCode> {
        let canonical_only = headers
            .get(CANONICAL_FEEDS_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "1");
        if canonical_only
            || !urls.into_iter().any(|url| {
                own_feeds::parse_own_feed(url).is_some()
                    || own_feeds::parse_own_media(url).is_some()
            })
        {
            return Ok(Self { token: None });
        }
        let candidate = crate::routes::auth::generate_token();
        let token = with_repo!(state, |repo| {
            ProviderRepo::feed_token(&repo, user_id, &candidate, Utc::now()).await
        })
        .map_err(|e| {
            tracing::error!(error = %e, "feed token not read");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        Ok(Self { token: Some(token) })
    }

    /// An own feed or media URL becomes its canonical form, plus
    /// `?token=<token>` when there is a token; any other URL is returned
    /// unchanged.
    pub(crate) fn link(&self, url: &str) -> String {
        let Some(canonical) = own_canonical(url) else {
            return url.to_string();
        };
        match &self.token {
            Some(token) => format!("{canonical}?token={token}"),
            None => canonical,
        }
    }
}

/// The canonical form (no token, no query) of an own feed or own media URL;
/// None for any other URL.
fn own_canonical(url: &str) -> Option<String> {
    own_feeds::feed_base()
        .and_then(|base| base.canonical(url).or_else(|| base.canonical_media(url)))
}

/// An own feed or own media URL in its canonical form (no token, no query),
/// any other URL unchanged; and whether `url` is an own URL, whose canonical
/// form carries no token whatever ids its path holds.
pub(crate) fn canonical_link_own(url: &str) -> (String, bool) {
    match own_canonical(url) {
        Some(canonical) => (canonical, true),
        None => (url.to_string(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_escapes_and_drops_forbidden_characters() {
        assert_eq!(
            xml_escape("a'b&c<d>e\"f"),
            "a&apos;b&amp;c&lt;d&gt;e&quot;f"
        );
        assert_eq!(xml_escape("tab\tlf\ncr\r"), "tab\tlf\ncr\r");
        assert_eq!(xml_escape("x\u{1}y\u{FFFE}z\u{FFFF}"), "xyz");
    }

    #[test]
    fn is_xml_char_follows_xml_1_0() {
        for ok in [
            '\t',
            '\n',
            '\r',
            'é',
            '\u{10000}',
            ' ',
            '\u{D7FF}',
            '\u{FFFD}',
        ] {
            assert!(is_xml_char(ok), "{ok:?}");
        }
        for bad in ['\u{1}', '\u{1F}', '\u{FFFE}', '\u{FFFF}'] {
            assert!(!is_xml_char(bad), "{bad:?}");
        }
    }
}
