//! Repository traits — the boundary between domain logic and storage.
//!
//! Each trait is a small, focused interface. Implementations live in rpodder-db.
//! This design allows swapping PostgreSQL ↔ SQLite without touching business logic.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::error::AppError;
use crate::types::*;

pub type Result<T> = std::result::Result<T, AppError>;

// ---------------------------------------------------------------------------
// Users
// ---------------------------------------------------------------------------

pub trait UserRepo: Send + Sync {
    fn create(
        &self,
        username: &str,
        password_hash: &str,
        email: Option<&str>,
    ) -> impl std::future::Future<Output = Result<User>> + Send;
    fn find_by_username(
        &self,
        username: &str,
    ) -> impl std::future::Future<Output = Result<Option<User>>> + Send;
    fn find_by_id(
        &self,
        id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<User>>> + Send;
    fn list_all(&self) -> impl std::future::Future<Output = Result<Vec<User>>> + Send;
    fn set_admin(
        &self,
        user_id: Uuid,
        is_admin: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn set_active(
        &self,
        user_id: Uuid,
        is_active: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn delete(&self, user_id: Uuid) -> impl std::future::Future<Output = Result<()>> + Send;
    fn count_active(&self) -> impl std::future::Future<Output = Result<i64>> + Send;
    fn update_password(
        &self,
        user_id: Uuid,
        password_hash: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn find_by_email(
        &self,
        email: &str,
    ) -> impl std::future::Future<Output = Result<Option<User>>> + Send;
    /// The account linked to this OIDC `sub`, if any.
    fn find_by_sso_subject(
        &self,
        subject: &str,
    ) -> impl std::future::Future<Output = Result<Option<User>>> + Send;
    /// Whether the account's SSO grace (`users.sso_grace_until`, set by
    /// migration 017 from its SSO sessions of before identities were linked)
    /// has not passed.
    fn sso_grace_open(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Links the account to this OIDC `sub` unless it is linked already.
    /// False when it was (to this or another `sub`).
    fn link_sso_subject(
        &self,
        user_id: Uuid,
        subject: &str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

pub trait DeviceRepo: Send + Sync {
    fn upsert(&self, device: &Device) -> impl std::future::Future<Output = Result<Device>> + Send;
    fn list_for_user(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<Device>>> + Send;
    fn find_by_uid(
        &self,
        user_id: Uuid,
        device_id: &str,
    ) -> impl std::future::Future<Output = Result<Option<Device>>> + Send;
}

// ---------------------------------------------------------------------------
// Subscriptions
// ---------------------------------------------------------------------------

pub trait SubscriptionRepo: Send + Sync {
    fn subscribe(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        podcast_id: Uuid,
        ref_url: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn unsubscribe(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<()>> + Send;

    /// Get current subscriptions for a device.
    fn list_for_device(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<Subscription>>> + Send;

    /// Get all subscriptions for a user (across all devices).
    fn list_for_user(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<Subscription>>> + Send;

    /// Get subscription changes since a timestamp (for delta sync).
    fn changes_since(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        since: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<Vec<SubscriptionChange>>> + Send;

    /// Whether the user is subscribed to the podcast on any device.
    fn is_subscribed(
        &self,
        user_id: Uuid,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;

    /// Move all subscriptions from one podcast to another (for dedup merging).
    fn migrate_podcast(
        &self,
        from_podcast_id: Uuid,
        to_podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Episode Actions
// ---------------------------------------------------------------------------

pub trait EpisodeActionRepo: Send + Sync {
    fn create(
        &self,
        action: &EpisodeAction,
    ) -> impl std::future::Future<Output = Result<()>> + Send;

    /// List actions in the order the server received them. `since` filters on
    /// `created_at` (server receive time), not the client-supplied `timestamp`,
    /// so actions uploaded late by one device still reach the others.
    fn list(
        &self,
        user_id: Uuid,
        device_id: Option<Uuid>,
        podcast_id: Option<Uuid>,
        since: Option<DateTime<Utc>>,
        limit: Option<i64>,
    ) -> impl std::future::Future<Output = Result<Vec<EpisodeAction>>> + Send;

    /// The user's latest `play` action per episode, newest first.
    fn latest_plays(
        &self,
        user_id: Uuid,
        filter: &LatestPlaysFilter,
    ) -> impl std::future::Future<Output = Result<Vec<LatestPlay>>> + Send;
}

// ---------------------------------------------------------------------------
// Podcasts
// ---------------------------------------------------------------------------

pub trait PodcastRepo: Send + Sync {
    /// Titles of the given podcasts, in one query; unknown ids are absent.
    fn titles_by_ids(
        &self,
        ids: &[Uuid],
    ) -> impl std::future::Future<Output = Result<HashMap<Uuid, String>>> + Send;
    /// The given podcasts that exist, in no order, in one query; an empty list
    /// makes no query.
    fn find_by_ids(
        &self,
        ids: &[Uuid],
    ) -> impl std::future::Future<Output = Result<Vec<Podcast>>> + Send;
    fn get_or_create_for_url(
        &self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<(Podcast, bool)>> + Send;
    fn add_url(
        &self,
        podcast_id: Uuid,
        url: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn find_by_url(
        &self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<Option<Podcast>>> + Send;
    fn find_by_id(
        &self,
        id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<Podcast>>> + Send;
    /// Write the podcast's feed metadata and update bookkeeping. `subscribers`
    /// is not written: the subscription writes recount it, and a feed update
    /// holding an older copy must not overwrite their count.
    fn update(&self, podcast: &Podcast) -> impl std::future::Future<Output = Result<()>> + Send;
    fn delete(&self, id: Uuid) -> impl std::future::Future<Output = Result<()>> + Send;
    /// The most subscribed podcasts. Provider podcasts are left out in SQL,
    /// so they never take a slot under the limit.
    fn toplist(
        &self,
        count: i64,
        language: Option<&str>,
    ) -> impl std::future::Future<Output = Result<Vec<Podcast>>> + Send;
    /// Full-text search with a substring fallback. Provider podcasts are left
    /// out in SQL, as in `toplist`.
    fn search(
        &self,
        query: &str,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<Podcast>>> + Send;
}

// ---------------------------------------------------------------------------
// Episodes
// ---------------------------------------------------------------------------

pub trait EpisodeRepo: Send + Sync {
    fn get_or_create_for_url(
        &self,
        podcast_id: Uuid,
        url: &str,
    ) -> impl std::future::Future<Output = Result<(Episode, bool)>> + Send;
    /// Delete copies of items stored under their web page while their
    /// enclosure went unrecognised (2026.10.1–2026.10.2): episodes of the
    /// podcast with no media type, one of `guids`, stored under one of `links`
    /// (the items' normalized `<link>`), and not in `keep` (every episode the
    /// current read stored). Returns the rows removed.
    fn delete_superseded(
        &self,
        podcast_id: Uuid,
        guids: &[String],
        links: &[String],
        keep: &[Uuid],
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
    /// Find which podcast owns an episode with the given media URL.
    fn find_podcast_id_by_episode_url(
        &self,
        url: &str,
    ) -> impl std::future::Future<Output = Result<Option<Uuid>>> + Send;
    fn find_by_id(
        &self,
        id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<Episode>>> + Send;
    fn list_for_podcast(
        &self,
        podcast_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> impl std::future::Future<Output = Result<Vec<Episode>>> + Send;
    fn update(&self, episode: &Episode) -> impl std::future::Future<Output = Result<()>> + Send;
    /// The episode of `podcast_id` with this (already normalized) URL in
    /// `episode_urls`, any order. Never creates one.
    fn find_by_url(
        &self,
        podcast_id: Uuid,
        url: &str,
    ) -> impl std::future::Future<Output = Result<Option<Episode>>> + Send;
    /// Primary (lowest "order") URL for each given episode; episodes without a
    /// URL are absent from the map.
    fn primary_urls(
        &self,
        episode_ids: &[Uuid],
    ) -> impl std::future::Future<Output = Result<HashMap<Uuid, String>>> + Send;
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

pub trait SessionRepo: Send + Sync {
    fn create(&self, session: &Session) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Insert a login session only while its user is still active and, when
    /// `password_hash` is given, still has the hash the login was verified
    /// against. Returns `false` (nothing inserted) otherwise, so a login racing
    /// a password change or deactivation can't outlive the revocation.
    fn create_login(
        &self,
        session: &Session,
        password_hash: Option<&str>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn find_by_token(
        &self,
        token: &str,
    ) -> impl std::future::Future<Output = Result<Option<Session>>> + Send;
    fn delete(&self, token: &str) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Delete every row of the user (login sessions and pending one-time
    /// tokens) except the `keep` token and tokens starting with
    /// `keep_prefix`, if given. Returns the number of rows removed.
    fn delete_for_user(
        &self,
        user_id: Uuid,
        keep: Option<&str>,
        keep_prefix: Option<&str>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
    fn delete_expired(&self) -> impl std::future::Future<Output = Result<u64>> + Send;
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

pub trait SettingsRepo: Send + Sync {
    fn get(
        &self,
        user_id: Uuid,
        scope: SettingsScope,
        scope_id: Option<Uuid>,
    ) -> impl std::future::Future<Output = Result<Option<UserSettings>>> + Send;
    fn save(&self, settings: &UserSettings)
    -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Sync Groups
// ---------------------------------------------------------------------------

pub trait SyncGroupRepo: Send + Sync {
    fn create_group(
        &self,
        user_id: Uuid,
        device_ids: &[Uuid],
        name: &str,
    ) -> impl std::future::Future<Output = Result<SyncGroup>> + Send;
    fn rename_group(
        &self,
        group_id: Uuid,
        user_id: Uuid,
        name: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn get_groups_for_user(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<(SyncGroup, Vec<Device>)>>> + Send;
    fn remove_device_from_group(
        &self,
        device_id: Uuid,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------

pub trait TagRepo: Send + Sync {
    fn top_tags(
        &self,
        count: i64,
    ) -> impl std::future::Future<Output = Result<Vec<(String, i64)>>> + Send;
    fn podcasts_for_tag(
        &self,
        tag: &str,
        count: i64,
    ) -> impl std::future::Future<Output = Result<Vec<Podcast>>> + Send;
    fn set_tags_for_podcast(
        &self,
        podcast_id: Uuid,
        tags: &[Tag],
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Podcast Lists
// ---------------------------------------------------------------------------

pub trait PodcastListRepo: Send + Sync {
    fn create(&self, list: &PodcastList) -> impl std::future::Future<Output = Result<()>> + Send;
    fn find_by_slug(
        &self,
        user_id: Uuid,
        slug: &str,
    ) -> impl std::future::Future<Output = Result<Option<PodcastList>>> + Send;
    fn list_for_user(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<PodcastList>>> + Send;
    fn set_entries(
        &self,
        list_id: Uuid,
        podcast_ids: &[Uuid],
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn get_entries(
        &self,
        list_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<Podcast>>> + Send;
    fn delete(&self, list_id: Uuid) -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Chapters
// ---------------------------------------------------------------------------

pub trait ChapterRepo: Send + Sync {
    fn upsert(&self, chapter: &Chapter) -> impl std::future::Future<Output = Result<()>> + Send;
    fn list_for_episode(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        since: Option<DateTime<Utc>>,
    ) -> impl std::future::Future<Output = Result<Vec<Chapter>>> + Send;
    fn delete(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        start_sec: i32,
        end_sec: i32,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Favorites
// ---------------------------------------------------------------------------

pub trait FavoriteRepo: Send + Sync {
    fn add(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn remove(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn list_for_user(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<Episode>>> + Send;
}

// ---------------------------------------------------------------------------
// Audio analysis (docs/specs/skip-segments-phase1.md)
// ---------------------------------------------------------------------------

pub trait AnalysisRepo: Send + Sync {
    // --- queue ---
    /// Insert a queued job unless the episode already has one. True if inserted.
    #[allow(clippy::too_many_arguments)]
    fn enqueue(
        &self,
        episode_id: Uuid,
        podcast_id: Uuid,
        priority: i16,
        sort_rank: i64,
        origin: JobOrigin,
        requested_by: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Lower a queued job's priority number to `priority` if it is higher.
    fn promote(
        &self,
        episode_id: Uuid,
        priority: i16,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// In one transaction: running jobs with an expired lease and attempts >= 3
    /// become failed/`crashed`; then claim the best queued (not_before <= now)
    /// or expired running job with priority <= `max_priority` (order priority,
    /// sort_rank DESC, enqueued_at), setting running, the lease, attempts + 1.
    /// Jobs charged to a user in `excluded_users` are skipped unless they are
    /// at `PRIORITY_PLAYING`.
    fn claim_next(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
        max_priority: i16,
        excluded_users: &[Uuid],
    ) -> impl std::future::Future<Output = Result<Option<AnalysisJob>>> + Send;
    /// Extend the lease while still running with this attempts token.
    fn renew_lease(
        &self,
        episode_id: Uuid,
        claimed_attempts: i32,
        lease_until: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Whether the job is still running with this attempts token.
    fn job_is_current(
        &self,
        episode_id: Uuid,
        claimed_attempts: i32,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Apply `outcome` only if still running with this token (false = stale,
    /// ignored). `analysed_duration_ms: None` keeps the stored value.
    fn finish_job(
        &self,
        episode_id: Uuid,
        claimed_attempts: i32,
        outcome: &JobOutcome,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn delete_job(&self, episode_id: Uuid) -> impl std::future::Future<Output = Result<()>> + Send;
    fn job_for_episode(
        &self,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<AnalysisJob>>> + Send;
    /// Startup: running jobs with attempts >= 3 become failed/`crashed`, the
    /// other running jobs go back to queued. Returns rows changed.
    fn reset_running(
        &self,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
    /// Done jobs whose fingerprint or segments have algo_version < `version`
    /// go back to queued at priority 4.
    fn requeue_outdated(
        &self,
        version: i16,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
    /// The given episodes' jobs (absent ones are missing).
    fn jobs_for_episodes(
        &self,
        episode_ids: &[Uuid],
    ) -> impl std::future::Future<Output = Result<Vec<AnalysisJob>>> + Send;
    /// Queued jobs charged to `user_id`.
    fn queued_requests_for(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<i64>> + Send;
    fn queued_or_running_for_podcast(
        &self,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<i64>> + Send;
    // --- daily byte ledger ---
    fn add_usage(
        &self,
        day: chrono::NaiveDate,
        bytes: i64,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn usage_for(
        &self,
        day: chrono::NaiveDate,
    ) -> impl std::future::Future<Output = Result<i64>> + Send;
    // --- scheduling ---
    /// (podcast_id, subscribers) of every podcast with subscribers > 0.
    fn subscribed_podcasts(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<(Uuid, i64)>>> + Send;
    /// Every podcast with at least one stored fingerprint, subscribed or not.
    fn fingerprinted_podcasts(&self)
    -> impl std::future::Future<Output = Result<Vec<Uuid>>> + Send;
    fn analysis_started_at(
        &self,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<DateTime<Utc>>>> + Send;
    /// Insert the marker if absent.
    fn mark_analysis_started(
        &self,
        podcast_id: Uuid,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Newest episodes first ((released IS NULL), released DESC, created_at
    /// DESC) with their primary URL. `created_after`: only episodes created
    /// after it. `without_job`: only episodes that have no job.
    /// Dated feed episodes newer than `episode_id` in the newest order, nearest
    /// first, with their primary URL; empty when `episode_id` is undated.
    fn episodes_after(
        &self,
        podcast_id: Uuid,
        episode_id: Uuid,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<EpisodeCandidate>>> + Send;
    fn episode_candidates(
        &self,
        podcast_id: Uuid,
        created_after: Option<DateTime<Utc>>,
        without_job: bool,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<EpisodeCandidate>>> + Send;
    /// Delete queued jobs and analysis markers of podcasts with no subscribers.
    fn drop_queued_for_unsubscribed(&self)
    -> impl std::future::Future<Output = Result<u64>> + Send;
    // --- fingerprints ---
    /// The `limit` retained fingerprints of the podcast nearest by release date
    /// to `episode_id` (excluding its own); newest first when it is undated.
    fn peer_fingerprints(
        &self,
        podcast_id: Uuid,
        episode_id: Uuid,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<FingerprintMeta>>> + Send;
    /// Set `last_used_at = now` on these fingerprints.
    fn touch_fingerprints(
        &self,
        ids: &[i64],
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// One transaction: `Ok(None)` unless the job is still running with
    /// `claimed_attempts`; else replace the episode's fingerprint (cascading
    /// its postings and matches), insert this one and its postings. Returns
    /// the new id and the partners of the replaced fingerprint.
    fn store_fingerprint(
        &self,
        fp: &NewFingerprint,
        postings: &[(i64, i32)],
        claimed_attempts: i32,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<Option<StoredFingerprint>>> + Send;
    fn fingerprints_for_podcast(
        &self,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<FingerprintMeta>>> + Send;
    fn load_fingerprint(
        &self,
        fp_id: i64,
    ) -> impl std::future::Future<Output = Result<Option<FingerprintData>>> + Send;
    /// Postings with a key in `keys`, of non-private fingerprints of other
    /// podcasts, for keys with at most `cutoff` such postings.
    fn lookup_postings(
        &self,
        keys: &[i64],
        exclude_podcast: Uuid,
        cutoff: i64,
    ) -> impl std::future::Future<Output = Result<Vec<Posting>>> + Send;
    /// One transaction: delete matches involving `fp_id`, insert `matches`.
    fn replace_matches(
        &self,
        fp_id: i64,
        matches: &[FingerprintMatch],
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Matches involving `fp_id`, seen from its side (both orientations).
    fn matches_for(
        &self,
        fp_id: i64,
    ) -> impl std::future::Future<Output = Result<Vec<MatchView>>> + Send;
    /// One transaction, within each podcast (`podcast_id`, or every podcast
    /// when `None`): keep the newest `keep` fingerprints by release order, and
    /// of the others the `max - keep` most recently used; delete the rest, and
    /// any outside the newest `keep` last used before `unused_before`.
    /// Returns (deleted ids, surviving fingerprints that were matched with them).
    fn prune_fingerprints(
        &self,
        podcast_id: Option<Uuid>,
        keep: i64,
        max: i64,
        unused_before: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<(Vec<i64>, Vec<i64>)>> + Send;
    // --- admin ---
    fn stats(
        &self,
        day: chrono::NaiveDate,
        recent_errors: i64,
    ) -> impl std::future::Future<Output = Result<AnalysisStats>> + Send;
    /// Done jobs with a retained fingerprint plus failed/unsupported jobs of
    /// the podcast (or all) go back to queued at priority 3.
    fn requeue(
        &self,
        podcast_id: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
    /// Delete segments, fingerprints, jobs and markers of the podcast (or
    /// all). Returns the number of distinct episodes affected.
    fn purge(
        &self,
        podcast_id: Option<Uuid>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
}

pub trait SegmentRepo: Send + Sync {
    /// One transaction: delete the episode's segments whose id is not in
    /// `segments`, update the ones whose id is reused (every field, `created_at`
    /// included, from `segments`), and insert the rest. A kept id keeps its
    /// reports (X10).
    fn replace_for_episode(
        &self,
        episode_id: Uuid,
        segments: &[EpisodeSegment],
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn list_for_episode(
        &self,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<EpisodeSegment>>> + Send;
    /// Segment counts of the given episodes (episodes without any are absent).
    fn segment_counts(
        &self,
        episode_ids: &[Uuid],
    ) -> impl std::future::Future<Output = Result<HashMap<Uuid, i64>>> + Send;
    /// The podcast's cut totals for `user_id` (see `PodcastCuts`): episodes
    /// from a feed read, the ones analysed (job `done`), and the ads, intros
    /// and outros found in those, leaving out the user's reports and
    /// suppressed segments.
    fn podcast_cuts(
        &self,
        podcast_id: Uuid,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<PodcastCuts>> + Send;
    /// Every stored segment of the given episodes, whatever their job status,
    /// with the job's analysed duration and the user's report flags; ordered
    /// by episode id, start, end, segment id. Empty input: no query.
    fn cut_rows(
        &self,
        episode_ids: &[Uuid],
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<CutRow>>> + Send;
    /// Retained fingerprints of the podcast (the learning gate).
    fn analysed_count(
        &self,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<i64>> + Send;
    // --- reports (phase 3) ---
    /// Record the user's report of a segment. True if it was new.
    fn add_report(
        &self,
        segment_id: Uuid,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Withdraw the user's report. True if there was one.
    fn remove_report(
        &self,
        segment_id: Uuid,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn find_segment(
        &self,
        segment_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<EpisodeSegment>>> + Send;
    /// For every segment of the episode: (segment_id, reported_by_me,
    /// suppressed). Suppressed: reported by at least 2 distinct users, or by
    /// any admin.
    fn report_states(
        &self,
        episode_id: Uuid,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<(Uuid, bool, bool)>>> + Send;
    /// Reported segments, the most recently reported first.
    fn recent_reports(
        &self,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<ReportedSegment>>> + Send;
    /// All reports (one per user and segment).
    fn report_count(&self) -> impl std::future::Future<Output = Result<i64>> + Send;
}

/// Copies of an episode aligned to its analysed copy
/// (docs/specs/skip-segments-dai-copies.md).
pub trait CopyRepo: Send + Sync {
    /// One transaction. `None` if no `episode_fingerprints` row has
    /// `copy.fingerprint_id`. Otherwise: delete the episode's copies whose
    /// `duration_ms` is within `COPY_TOLERANCE_MS` of the new one, insert, then
    /// delete the episode's copies beyond the newest `MAX_COPIES_PER_EPISODE`
    /// (by `created_at`, then `id`). `removed_slots` is true when a deleted
    /// copy had non-empty `primary_slots`.
    fn store_copy(
        &self,
        copy: &NewCopy,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<Option<StoredCopy>>> + Send;
    /// Newest first.
    fn copies_for_episode(
        &self,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<EpisodeCopy>>> + Send;
    /// The `primary_slots` of the episode's copies, concatenated.
    fn primary_slots(
        &self,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<(i64, i64)>>> + Send;
    /// `content_length` of the episode's fingerprint (can be NULL).
    fn analysed_content_length(
        &self,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<i64>>> + Send;
}

// ---------------------------------------------------------------------------
// Listening (docs/specs/player-phase-a.md; phase D adds the reads)
// ---------------------------------------------------------------------------

pub trait ListeningRepo: Send + Sync {
    /// Adds each (kind, seconds) to the user's counter for the podcast and UTC day; each entry
    /// adds 1 to that counter's `skips`. All entries in one transaction. The handler passes
    /// distinct kinds; a repeated kind would simply be applied twice.
    fn add_skips(
        &self,
        user_id: Uuid,
        podcast_id: Uuid,
        day: chrono::NaiveDate,
        skips: &[(SegmentKind, i64)],
    ) -> impl std::future::Future<Output = Result<()>> + Send;

    /// The user's play actions from `from` (UTC day; `None` = from
    /// `listening::earliest_day()`) grouped into stretches, and all of the
    /// user's ad, intro and outro skip counters. Read-only, two queries.
    fn listening_data(
        &self,
        user_id: Uuid,
        from: Option<chrono::NaiveDate>,
    ) -> impl std::future::Future<Output = Result<crate::listening::ListeningData>> + Send;
}

// ---------------------------------------------------------------------------
// Instance settings and the shared episode cache (docs/specs/episode-cache.md)
// ---------------------------------------------------------------------------

/// Admin overrides of configuration values, keyed `<group>.<name>`.
pub trait InstanceSettingsRepo: Send + Sync {
    /// Every stored row as (key, JSON text), ordered by key.
    fn all_settings(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>>> + Send;
    /// One transaction: upsert every (key, JSON) in `sets`, delete every key in
    /// `removes`. The deletes run first, so a key in both ends up set. `by` is
    /// `None` for the cache's own writes.
    fn apply_settings(
        &self,
        sets: &[(String, String)],
        removes: &[String],
        by: Option<Uuid>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Inserts the row only when the key is absent; never overwrites. Used
    /// for server state such as `state.image_key`, shared by every replica.
    fn insert_setting_if_absent(
        &self,
        key: &str,
        value: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}

/// At most one cached file per episode. Every write after a download is
/// guarded by the `storage_key` it was started with, so a reset or a
/// re-download never receives a stale result.
pub trait EpisodeCacheRepo: Send + Sync {
    fn entry_for_episode(
        &self,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<CacheEntry>>> + Send;
    fn entry_by_id(
        &self,
        id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<CacheEntry>>> + Send;
    /// One transaction (a plain `pool.begin()`; the SQLite pool has one
    /// connection, so it is serialised):
    /// 1. SELECT the episode's row.
    /// 2. No row: if the caller's `preparing` rows (requested_by = user, or
    ///    requested_by IS NULL when `requested_by` is None: a prefetch) number
    ///    `max_preparing` or more, `LimitReached`. Otherwise INSERT … ON
    ///    CONFLICT (episode_id) DO NOTHING with state 'preparing', then SELECT
    ///    the row again.
    /// 3. A `failed` row, or a `ready` row with `reset_ready`: the same limit
    ///    check, then UPDATE … SET state='preparing', requested_by=$requested_by,
    ///    error=NULL, match_kind='pending', alignment=NULL, duration_ms=NULL,
    ///    bytes=0, storage_key=$new_key, last_used_at=$now WHERE id=$id AND
    ///    state=$seen_state AND storage_key=$seen_key.
    ///
    /// started = the INSERT inserted, or the UPDATE changed 1 row. A `ready`
    /// row without `reset_ready`, and a `preparing` row (whoever started it),
    /// give started = false with no limit check. On PostgreSQL two concurrent
    /// claims by one user for different episodes may both pass the count (at
    /// most 3 preparing): accepted.
    #[allow(clippy::too_many_arguments)]
    fn claim_entry(
        &self,
        requested_by: Option<Uuid>,
        episode_id: Uuid,
        new_id: Uuid,
        new_key: &str,
        reset_ready: bool,
        max_preparing: i64,
        now: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<ClaimOutcome>> + Send;
    /// The analysis adds its file. One transaction: no row → INSERT a row with
    /// state 'ready', match_kind 'identical', requested_by NULL, last_used_at =
    /// now (ON CONFLICT (episode_id) DO NOTHING); a `failed` row → UPDATE it to
    /// the same values WHERE id AND state='failed'. A `preparing` or `ready`
    /// row is left alone. Returns whether the file was adopted; on false the
    /// caller deletes the object it stored under `key`.
    fn adopt_entry(
        &self,
        new_id: Uuid,
        episode_id: Uuid,
        key: &str,
        ready: &ReadyFile,
        duration_ms: i64,
        now: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Oldest first.
    fn preparing_entries(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Ready entries whose match_kind is 'pending', the most recently used first.
    fn pending_matches(&self) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Sets ready (bytes, mime, etag, content_length) only WHERE id=$id AND
    /// state='preparing' AND storage_key=$key. Returns false otherwise; the
    /// caller then deletes the object it stored under `key`.
    fn entry_ready(
        &self,
        id: Uuid,
        key: &str,
        ready: &ReadyFile,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Sets failed with `error` and `last_used_at = now` (the failure time),
    /// with the guard of `entry_ready`.
    fn entry_failed(
        &self,
        id: Uuid,
        key: &str,
        error: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Writes the match (match_kind, duration_ms, alignment, as given) only
    /// WHERE id=$id AND state='ready' AND storage_key=$key. Returns whether a
    /// row changed.
    fn entry_matched(
        &self,
        id: Uuid,
        key: &str,
        m: CacheMatch,
        duration_ms: Option<i64>,
        alignment: Option<&CacheAlignment>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn touch_entry(
        &self,
        id: Uuid,
        now: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Deletes the row WHERE id AND storage_key.
    fn delete_entry(
        &self,
        id: Uuid,
        key: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Ready entries used before `used_before`, least recently used first, at
    /// most `limit`.
    fn evictable_entries(
        &self,
        used_before: chrono::DateTime<chrono::Utc>,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Ready entries with last_used_at before `before`, plus every row whose
    /// episode_id is NULL; least recently used first.
    fn entries_to_expire(
        &self,
        before: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<Vec<CacheEntry>>> + Send;
    /// Deletes failed rows whose last_used_at is before `before` (claim_entry
    /// sets last_used_at when it restarts a row); returns how many.
    fn delete_failed_entries(
        &self,
        before: chrono::DateTime<chrono::Utc>,
    ) -> impl std::future::Future<Output = Result<u64>> + Send;
    fn cache_usage(&self) -> impl std::future::Future<Output = Result<CacheUsage>> + Send;
}

// ---------------------------------------------------------------------------
// Up next (docs/specs/player-phase-c.md)
// ---------------------------------------------------------------------------

/// One ordered list per user. "List order" is always `position, added_at, episode_id`.
pub trait UpNextRepo: Send + Sync {
    /// The stored items whose podcast the user follows on some device and that have an episode URL,
    /// in list order.
    fn up_next(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<UpNextEntry>>> + Send;
    /// Add or move one episode, on all stored rows of the user:
    /// present and `End` → `Unchanged`; present and `Next` → `Unchanged` when it is the first row,
    /// else moved below the minimum position (`Moved`); absent → at `max` rows or more, first
    /// delete the rows of podcasts the user no longer follows, then insert while fewer than `max`
    /// rows remain (`Added`), ignoring a concurrent insert of the same row; nothing inserted and
    /// still absent → `Full`.
    fn up_next_add(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        at: UpNextAt,
        max: usize,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<UpNextAdd>> + Send;
    /// Delete one item; false when it was not in the list.
    fn up_next_remove(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// Delete every item of the user.
    fn up_next_clear(&self, user_id: Uuid) -> impl std::future::Future<Output = Result<()>> + Send;
    /// R12, in one transaction: read every stored id of the user in list order, apply
    /// `up_next_order(current, wanted)`, write positions 0..n-1.
    fn up_next_reorder(
        &self,
        user_id: Uuid,
        wanted: &[Uuid],
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}

// ---------------------------------------------------------------------------
// Provider plugins (docs/specs/provider-plugins.md)
// ---------------------------------------------------------------------------

pub trait ProviderRepo: Send + Sync {
    fn list_providers(&self) -> impl std::future::Future<Output = Result<Vec<ProviderRow>>> + Send;
    fn get_provider(
        &self,
        id: &str,
    ) -> impl std::future::Future<Output = Result<Option<ProviderRow>>> + Send;
    /// Inserts a default row when there is none, then returns the row.
    fn ensure_provider(
        &self,
        id: &str,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<ProviderRow>> + Send;
    /// One transaction: the row, then the `provider_users` list replaced.
    /// Clears `disabled_reason` and `disabled_detail` (the admin has seen the
    /// update notice); with `enabled = true` and `clear_auth`, also `health`
    /// when it is `auth`. Always adds 1 to `settings_rev`.
    fn update_provider_settings(
        &self,
        id: &str,
        s: &ProviderSettings,
        clear_auth: bool,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Stores the reconciled config and the registered versions.
    /// `Some(detail)` also disables the row with `disabled_reason =
    /// 'config_changed'`.
    fn reconcile_provider(
        &self,
        id: &str,
        config: &str,
        plugin_version: &str,
        config_version: i64,
        disable_detail: Option<&str>,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// `None, None` also clears `latest_tag` and `latest_checked_at`.
    fn set_install(
        &self,
        id: &str,
        repo: Option<&str>,
        tag: Option<&str>,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn set_latest(
        &self,
        id: &str,
        tag: &str,
        checked_at: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// `Some(rev)` writes only while the row's `settings_rev` is still `rev`,
    /// so a sync started before a settings change writes nothing after it.
    fn set_health(
        &self,
        id: &str,
        health: &str,
        message: Option<&str>,
        at: DateTime<Utc>,
        if_rev: Option<i64>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// `report`: the SyncReport as JSON text; None writes NULL.
    fn set_sync_result(
        &self,
        id: &str,
        at: DateTime<Utc>,
        error: Option<&str>,
        report: Option<&str>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn provider_users(
        &self,
        id: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Uuid>>> + Send;
    /// True when the provider is enabled, the user is active, and the access is
    /// `all` or lists the user. Admins get no exception.
    fn user_can_access(
        &self,
        provider_id: &str,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<bool>> + Send;
    /// The providers `user_can_access` allows that have at least one podcast.
    fn accessible_providers(
        &self,
        user_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Vec<String>>> + Send;
    /// Upsert on `(provider_id, external_id)`. `resolved` is kept with OR on
    /// conflict, so a later listing never clears it.
    fn map_podcast(
        &self,
        provider_id: &str,
        external_id: &str,
        podcast_id: Uuid,
        resolved: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Sorted by `external_id` in byte order, the same on both databases.
    fn provider_podcasts(
        &self,
        provider_id: &str,
    ) -> impl std::future::Future<Output = Result<Vec<ProviderPodcastRow>>> + Send;
    fn provider_for_podcast(
        &self,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send;
    fn set_podcast_synced(
        &self,
        podcast_id: Uuid,
        at: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// `(podcast_id, provider_id, external_id, url)` for every mapping, with the
    /// podcast's primary URL (lowest `order`), ordered by `podcast_id`.
    fn provider_podcast_urls(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<(Uuid, String, String, String)>>> + Send;
    /// One transaction, one set-based UPDATE per column: `podcast_urls.url`,
    /// `subscriptions.ref_url`, `subscription_changes.ref_url` and
    /// `episode_actions.podcast_ref_url`, each `old` becoming `new`. Returns
    /// the rows each UPDATE changed; `apply = false` rolls back (a dry run).
    /// In the same transaction, each `MediaMove` rewrites the prefix of the
    /// `episode_urls.url` and `episode_actions.episode_ref_url` rows of its
    /// podcast's episodes.
    fn rebase_feed_urls(
        &self,
        pairs: &[(String, String)],
        media: &[MediaMove],
        apply: bool,
    ) -> impl std::future::Future<Output = Result<RebaseCounts>> + Send;
    /// One transaction: the episode, its `episode_fingerprints` rows and its
    /// `analysis_jobs` rows move to `podcast_id`. `listening_skips` keep theirs.
    fn adopt_episode(
        &self,
        episode_id: Uuid,
        podcast_id: Uuid,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// The user's feed token, stored as `candidate` when the user has none.
    /// A collision with another user's token is an error.
    fn feed_token(
        &self,
        user_id: Uuid,
        candidate: &str,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<String>> + Send;
    /// Upsert: the user's token becomes `token`.
    fn rotate_feed_token(
        &self,
        user_id: Uuid,
        token: &str,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn user_by_feed_token(
        &self,
        token: &str,
    ) -> impl std::future::Future<Output = Result<Option<User>>> + Send;
}

// ---------------------------------------------------------------------------
// Image cache (docs/specs/image-cache.md)
// ---------------------------------------------------------------------------

/// One row per cached cover source, keyed by the sha256 of its URL.
pub trait ImageRepo: Send + Sync {
    fn image(
        &self,
        source_hash: &str,
    ) -> impl std::future::Future<Output = Result<Option<ImageSource>>> + Send;
    /// Upsert ON CONFLICT (source_hash): state ready, ext, bytes, attempts 0,
    /// error null, next_attempt_at null, fetched_at = last_used_at = now (id v7
    /// on insert).
    fn image_ready(
        &self,
        source_hash: &str,
        ext: &str,
        bytes: i64,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Upsert ON CONFLICT (source_hash): state failed, attempts = attempts + 1,
    /// error = code, next_attempt_at; ext and bytes are kept (null and 0 on
    /// insert), so eviction can still delete the files a formerly ready row
    /// left; last_used_at = now. Returns the new attempts.
    fn image_failed(
        &self,
        source_hash: &str,
        code: &str,
        next_attempt_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<i32>> + Send;
    fn touch_image(
        &self,
        source_hash: &str,
        now: DateTime<Utc>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    /// Rows of either state with last_used_at < before, oldest first.
    fn images_to_expire(
        &self,
        before: DateTime<Utc>,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<ImageSource>>> + Send;
    /// Rows with ext set (either state), least recently used first.
    fn evictable_images(
        &self,
        limit: i64,
    ) -> impl std::future::Future<Output = Result<Vec<ImageSource>>> + Send;
    /// DELETE WHERE source_hash; deleting a missing row is not an error.
    fn delete_image(
        &self,
        source_hash: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn image_usage(&self) -> impl std::future::Future<Output = Result<ImageUsage>> + Send;
}
