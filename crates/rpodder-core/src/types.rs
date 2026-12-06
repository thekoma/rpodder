use std::hash::{Hash, Hasher};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Podcast
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Podcast {
    pub id: Uuid,
    pub title: String,
    pub description: String,
    pub link: Option<String>,
    pub language: Option<String>,
    pub logo_url: Option<String>,
    pub author: Option<String>,
    pub subscribers: i64,
    pub episode_count: i64,
    pub last_update: Option<DateTime<Utc>>,
    pub update_interval_hours: i32,
    pub content_hash: i64,
    pub etag: Option<String>,
    pub http_last_modified: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Podcast {
    /// Compute a content hash from metadata fields (title, description, link,
    /// language, logo_url, author). Cheap SipHash — compare with stored hash
    /// to skip UPDATE when nothing changed.
    pub fn compute_content_hash(&self) -> i64 {
        let mut h = std::hash::DefaultHasher::new();
        self.title.hash(&mut h);
        self.description.hash(&mut h);
        self.link.hash(&mut h);
        self.language.hash(&mut h);
        self.logo_url.hash(&mut h);
        self.author.hash(&mut h);
        h.finish() as i64
    }
}

impl Episode {
    /// Compute a content hash from episode fields. Compare with stored hash
    /// to skip UPDATE when nothing changed.
    pub fn compute_content_hash(&self) -> i64 {
        let mut h = std::hash::DefaultHasher::new();
        self.guid.hash(&mut h);
        self.title.hash(&mut h);
        self.description.hash(&mut h);
        self.link.hash(&mut h);
        self.released.map(|d| d.timestamp()).hash(&mut h);
        self.duration.hash(&mut h);
        self.filesize.hash(&mut h);
        self.mimetype.hash(&mut h);
        // Added after the other fields and only when present, so an episode
        // without an item image keeps its stored hash.
        if let Some(u) = &self.image_url {
            u.hash(&mut h);
        }
        h.finish() as i64
    }
}

/// A podcast can have multiple URLs (redirects, migrations).
/// The first (order=0) is canonical.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodcastUrl {
    pub id: Uuid,
    pub podcast_id: Uuid,
    pub url: String,
    pub order: i32,
}

// ---------------------------------------------------------------------------
// Episode
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Episode {
    pub id: Uuid,
    pub podcast_id: Uuid,
    pub guid: Option<String>,
    pub title: String,
    pub description: String,
    pub link: Option<String>,
    pub released: Option<DateTime<Utc>>,
    pub duration: Option<i64>,
    pub filesize: Option<i64>,
    pub mimetype: Option<String>,
    /// The item's own cover (`<itunes:image>`, `<media:thumbnail>`), if any.
    #[serde(default)]
    pub image_url: Option<String>,
    pub content_hash: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeUrl {
    pub id: Uuid,
    pub episode_id: Uuid,
    pub url: String,
    pub order: i32,
}

// ---------------------------------------------------------------------------
// User
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    /// argon2 hash — never serialized out
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub email: Option<String>,
    pub is_active: bool,
    pub is_admin: bool,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Device (called "Client" in mygpo, "Device" in the API)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeviceType {
    Desktop,
    Laptop,
    Mobile,
    Server,
    Tablet,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: Uuid,
    pub user_id: Uuid,
    /// User-assigned unique identifier (e.g. "my-phone")
    pub device_id: String,
    pub caption: String,
    pub device_type: DeviceType,
    pub sync_group_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncGroup {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Subscription
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subscription {
    pub id: Uuid,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub podcast_id: Uuid,
    /// The URL the client used when subscribing (may differ from canonical)
    pub ref_url: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SubscriptionAction {
    Subscribe,
    Unsubscribe,
}

/// History of subscription changes, used for delta sync.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionChange {
    pub id: Uuid,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub podcast_id: Uuid,
    pub action: SubscriptionAction,
    pub ref_url: String,
    pub timestamp: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Episode Action
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EpisodeActionType {
    Download,
    Play,
    Delete,
    New,
}

/// An action on an episode, reported by a client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeAction {
    pub id: Uuid,
    pub user_id: Uuid,
    pub device_id: Option<Uuid>,
    pub episode_id: Uuid,
    pub action: EpisodeActionType,
    /// URL the client used to reference the podcast
    pub podcast_ref_url: Option<String>,
    /// URL the client used to reference the episode
    pub episode_ref_url: Option<String>,
    /// Playback position fields (only for Play actions)
    pub started: Option<i32>,
    pub position: Option<i32>,
    pub total: Option<i32>,
    /// Timestamp provided by the client
    pub timestamp: DateTime<Utc>,
    /// Timestamp recorded by the server
    pub created_at: DateTime<Utc>,
}

/// Which "latest play per episode" rows to return.
#[derive(Debug, Clone, Default)]
pub struct LatestPlaysFilter {
    /// Only episodes of this podcast.
    pub podcast_id: Option<Uuid>,
    /// Only episodes still in progress: position > 0, more than 30 s left, and
    /// not marked unplayed (`new`) after the play.
    pub in_progress_only: bool,
    pub limit: Option<i64>,
}

/// A user's latest `play` action for one episode, with display metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestPlay {
    pub podcast_url: String,
    pub podcast_title: Option<String>,
    pub podcast_logo_url: Option<String>,
    pub episode_url: String,
    pub episode_title: Option<String>,
    /// The episode's own cover, if its item has one.
    #[serde(default)]
    pub episode_image_url: Option<String>,
    pub mimetype: Option<String>,
    pub position: i32,
    /// The action's total, else the episode's duration.
    pub total: Option<i32>,
    pub timestamp: DateTime<Utc>,
    pub device_uid: Option<String>,
}

// ---------------------------------------------------------------------------
// Settings (key-value per scope)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SettingsScope {
    Account,
    Device,
    Podcast,
    Episode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserSettings {
    pub id: Uuid,
    pub user_id: Uuid,
    pub scope: SettingsScope,
    /// The scoped object id (device_id, podcast_id, or episode_id). None for Account scope.
    pub scope_id: Option<Uuid>,
    /// JSON blob of settings key-value pairs
    pub settings: serde_json::Value,
    pub updated_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Tag
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TagSource {
    Feed,
    User,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: Uuid,
    pub tag: String,
    pub source: TagSource,
    pub user_id: Option<Uuid>,
    pub podcast_id: Uuid,
}

// ---------------------------------------------------------------------------
// Podcast List
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodcastList {
    pub id: Uuid,
    pub user_id: Uuid,
    pub title: String,
    pub slug: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodcastListEntry {
    pub id: Uuid,
    pub list_id: Uuid,
    pub podcast_id: Uuid,
    pub order: i32,
}

// ---------------------------------------------------------------------------
// Chapter (user-defined)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub id: Uuid,
    pub user_id: Uuid,
    pub episode_id: Uuid,
    pub start_sec: i32,
    pub end_sec: i32,
    pub label: String,
    pub advertisement: bool,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Favorite Episode
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FavoriteEpisode {
    pub id: Uuid,
    pub user_id: Uuid,
    pub episode_id: Uuid,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Category
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category {
    pub id: Uuid,
    pub tag: String,
    pub updated_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Session (for auth)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    pub token: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Audio analysis (recurring-segment detection, docs/specs/skip-segments-phase1.md)
// ---------------------------------------------------------------------------

/// Lifecycle of an episode's analysis job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
    Unsupported,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Queued => "queued",
            JobStatus::Running => "running",
            JobStatus::Done => "done",
            JobStatus::Failed => "failed",
            JobStatus::Unsupported => "unsupported",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(JobStatus::Queued),
            "running" => Some(JobStatus::Running),
            "done" => Some(JobStatus::Done),
            "failed" => Some(JobStatus::Failed),
            "unsupported" => Some(JobStatus::Unsupported),
            _ => None,
        }
    }
}

/// What a detected segment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SegmentKind {
    Intro,
    Outro,
    Ad,
    Unknown,
}

impl SegmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SegmentKind::Intro => "intro",
            SegmentKind::Outro => "outro",
            SegmentKind::Ad => "ad",
            SegmentKind::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "intro" => Some(SegmentKind::Intro),
            "outro" => Some(SegmentKind::Outro),
            "ad" => Some(SegmentKind::Ad),
            "unknown" => Some(SegmentKind::Unknown),
            _ => None,
        }
    }
}

/// Job priorities: a lower number is claimed first
/// (docs/specs/analysis-requests-phase1.md).
pub const PRIORITY_PLAYING: i16 = 1;
/// An explicit "Analyse" from the podcast page.
pub const PRIORITY_SOON: i16 = 2;
pub const PRIORITY_NEW: i16 = 3;
/// Automatic backfill, and the episodes after a requested one.
pub const PRIORITY_BACKFILL: i16 = 4;
pub const PRIORITY_LOW: i16 = 5;

/// `sort_rank` of requested jobs: above any subscriber count, so a request runs
/// before automatic backfill at the same priority; minus the index keeps "the
/// next 5" in podcast order.
pub const REQUEST_RANK: i64 = 1_000_000_000;

/// Why an analysis job exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobOrigin {
    /// The episode is being played (`/me/segments`).
    Playing,
    /// A user asked for it from the podcast page.
    Request,
    /// A new episode of a subscribed podcast.
    New,
    /// The newest episodes when a podcast enters analysis.
    Backfill,
    /// Queued again by an admin or an algorithm change.
    Requeue,
    /// One of the first items of a user's Up next (docs/specs/player-phase-c.md).
    Queue,
}

impl JobOrigin {
    pub const ALL: [JobOrigin; 6] = [
        JobOrigin::Playing,
        JobOrigin::Request,
        JobOrigin::New,
        JobOrigin::Backfill,
        JobOrigin::Requeue,
        JobOrigin::Queue,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            JobOrigin::Playing => "playing",
            JobOrigin::Request => "request",
            JobOrigin::New => "new",
            JobOrigin::Backfill => "backfill",
            JobOrigin::Requeue => "requeue",
            JobOrigin::Queue => "queue",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "playing" => Some(JobOrigin::Playing),
            "request" => Some(JobOrigin::Request),
            "new" => Some(JobOrigin::New),
            "backfill" => Some(JobOrigin::Backfill),
            "requeue" => Some(JobOrigin::Requeue),
            "queue" => Some(JobOrigin::Queue),
            _ => None,
        }
    }

    /// Whether the downloaded bytes count against the requester's daily cap.
    pub fn charged(self) -> bool {
        matches!(self, JobOrigin::Request | JobOrigin::Queue)
    }

    /// Position in [`JobOrigin::ALL`], for per-origin counters.
    pub fn index(self) -> usize {
        match self {
            JobOrigin::Playing => 0,
            JobOrigin::Request => 1,
            JobOrigin::New => 2,
            JobOrigin::Backfill => 3,
            JobOrigin::Requeue => 4,
            JobOrigin::Queue => 5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AnalysisJob {
    pub episode_id: Uuid,
    pub podcast_id: Uuid,
    pub status: JobStatus,
    pub priority: i16,
    pub sort_rank: i64,
    pub attempts: i32,
    pub not_before: DateTime<Utc>,
    pub lease_until: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub analysed_duration_ms: Option<i64>,
    pub enqueued_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub origin: JobOrigin,
    /// The user charged for the download; cleared when the job ends. Never
    /// returned to any client.
    pub requested_by: Option<Uuid>,
}

/// How a claimed job ends. `Queued` means "retry at `not_before`".
#[derive(Debug, Clone)]
pub struct JobOutcome {
    pub status: JobStatus,
    pub reason: Option<String>,
    pub not_before: Option<DateTime<Utc>>,
    pub analysed_duration_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NewFingerprint {
    pub episode_id: Uuid,
    pub podcast_id: Uuid,
    /// The podcast's feed URL looks private: never cross evidence for others.
    pub private: bool,
    pub algo_version: i16,
    pub duration_ms: i64,
    pub content_length: Option<i64>,
    pub etag: Option<String>,
    /// Little-endian u32 Chromaprint items.
    pub fingerprint: Vec<u8>,
    /// One RMS byte per 1365-sample hop.
    pub energy: Vec<u8>,
}

/// What `AnalysisRepo::store_fingerprint` stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFingerprint {
    pub id: i64,
    /// Fingerprints that were matched with the episode's previous
    /// fingerprint. Those matches went with it, so the segments of these
    /// fingerprints must be recomputed.
    pub old_partners: Vec<i64>,
}

#[derive(Debug, Clone)]
pub struct FingerprintMeta {
    pub id: i64,
    pub episode_id: Uuid,
    pub podcast_id: Uuid,
    pub private: bool,
    pub algo_version: i16,
    pub duration_ms: i64,
}

#[derive(Debug, Clone)]
pub struct FingerprintData {
    pub meta: FingerprintMeta,
    pub fingerprint: Vec<u8>,
    pub energy: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct Posting {
    pub key: i64,
    pub fp_id: i64,
    pub item: i32,
    pub podcast_id: Uuid,
}

/// A shared region between two fingerprints, in half-open item ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FingerprintMatch {
    pub fp_a: i64,
    pub fp_b: i64,
    pub a_start: i32,
    pub a_end: i32,
    pub b_start: i32,
    pub b_end: i32,
}

/// One match seen from one fingerprint's side.
#[derive(Debug, Clone, Copy)]
pub struct MatchView {
    pub start: i32,
    pub end: i32,
    /// The run's first item on the other fingerprint's side.
    pub other_start: i32,
    pub other_fp: i64,
    pub other_episode: Uuid,
    pub other_podcast: Uuid,
    pub other_private: bool,
    /// Analysed duration of the other fingerprint, ms.
    pub other_duration_ms: i64,
}

#[derive(Debug, Clone)]
pub struct EpisodeCandidate {
    pub id: Uuid,
    pub mimetype: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EpisodeSegment {
    pub id: Uuid,
    pub episode_id: Uuid,
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: SegmentKind,
    pub confidence: f32,
    pub algo_version: i16,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalysisError {
    pub episode_title: String,
    pub podcast_title: String,
    pub status: JobStatus,
    pub reason: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AnalysisStats {
    pub queued: i64,
    pub running: i64,
    pub done: i64,
    pub failed: i64,
    pub unsupported: i64,
    pub intro: i64,
    pub outro: i64,
    pub ad: i64,
    pub unknown: i64,
    pub bytes_today: i64,
    pub recent_errors: Vec<AnalysisError>,
}

/// One podcast's cut totals for one user (`SegmentRepo::podcast_cuts`,
/// docs/specs/player-phase-b.md).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PodcastCuts {
    /// Episodes of the podcast that came from a feed read: the "episodes in
    /// the feed", items that can never be analysed included.
    pub episodes: i64,
    /// Of those, the episodes whose analysis job is `done`.
    pub analysed: i64,
    /// Sum of `analysed_duration_ms` over those jobs (NULL counts 0).
    pub analysed_ms: i64,
    /// Total length of their ad segments, leaving out the ones the user
    /// reported and suppressed ones.
    pub ad_ms: i64,
    /// Intro and outro segments counted the same way.
    pub intros: i64,
    pub outros: i64,
}

/// One stored segment of a listed episode, for its cut map
/// (`SegmentRepo::cut_rows`).
#[derive(Debug, Clone, PartialEq)]
pub struct CutRow {
    pub episode_id: Uuid,
    /// The episode job's `analysed_duration_ms` (None without a job or a duration).
    pub analysed_duration_ms: Option<i64>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub kind: SegmentKind,
    pub reported_by_me: bool,
    pub suppressed: bool,
}

/// A segment users reported as wrongly marked, for the admin view. Titles
/// only, never URLs (a title equal to one of the item's URLs is blanked).
#[derive(Debug, Clone, Serialize)]
pub struct ReportedSegment {
    pub episode_title: String,
    pub podcast_title: String,
    pub kind: SegmentKind,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Distinct users who reported it.
    pub reports: i64,
    /// Reported by at least 2 users or by an admin: skipped for nobody.
    pub suppressed: bool,
    pub last_report_at: DateTime<Utc>,
}

const AUDIO_EXTENSIONS: &[&str] = &[
    ".mp3", ".m4a", ".mp4a", ".aac", ".ogg", ".oga", ".opus", ".flac", ".wav",
];

/// Whether an enclosure can be analysed: an `audio/*` mimetype, or no
/// mimetype / a generic binary one with an audio file extension in the URL
/// path (query ignored, case-insensitive). Never an own media URL: rpodder
/// fetches those through the plugin, and their analysis is a follow-up
/// (docs/specs/provider-media.md).
pub fn is_analysable(mimetype: Option<&str>, url: Option<&str>) -> bool {
    is_analysable_with(crate::own_feeds::feed_base(), mimetype, url)
}

/// [`is_analysable`] against an explicit feed base.
pub fn is_analysable_with(
    base: Option<&crate::own_feeds::FeedBase>,
    mimetype: Option<&str>,
    url: Option<&str>,
) -> bool {
    if let (Some(base), Some(url)) = (base, url)
        && base.parse_media(url).is_some()
    {
        return false;
    }
    let mime = mimetype.map(|m| m.trim().to_ascii_lowercase());
    if let Some(m) = mime.as_deref()
        && m.starts_with("audio/")
    {
        return true;
    }
    let generic = matches!(
        mime.as_deref(),
        None | Some("") | Some("application/octet-stream") | Some("binary/octet-stream")
    );
    if !generic {
        return false;
    }
    let Some(url) = url else { return false };
    let path = url::Url::parse(url)
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_else(|_| {
            url.split(['?', '#'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        });
    AUDIO_EXTENSIONS.iter().any(|ext| path.ends_with(ext))
}

#[cfg(test)]
mod analysis_tests {
    use super::*;

    #[test]
    fn job_origin_round_trip() {
        for (i, o) in JobOrigin::ALL.into_iter().enumerate() {
            assert_eq!(JobOrigin::parse(o.as_str()), Some(o));
            assert_eq!(o.index(), i);
        }
        assert_eq!(JobOrigin::parse("ahead"), None);
    }

    #[test]
    fn request_and_queue_are_charged() {
        let charged: Vec<_> = JobOrigin::ALL.into_iter().filter(|o| o.charged()).collect();
        assert_eq!(charged, vec![JobOrigin::Request, JobOrigin::Queue]);
    }

    #[test]
    fn is_analysable_cases() {
        assert!(is_analysable(Some("audio/mpeg"), None));
        assert!(is_analysable(Some("Audio/MP4"), Some("https://x/a")));
        assert!(!is_analysable(Some("video/mp4"), Some("https://x/a.mp4")));
        assert!(!is_analysable(Some("text/html"), Some("https://x/a.mp3")));
        assert!(is_analysable(None, Some("https://x/ep.MP3?token=1")));
        assert!(is_analysable(
            Some("application/octet-stream"),
            Some("https://x/ep.m4a")
        ));
        assert!(!is_analysable(None, Some("https://x/episode-page")));
        assert!(!is_analysable(None, None));
        assert!(is_analysable(Some(""), Some("https://x/a.opus#t=1")));
        let base = crate::own_feeds::FeedBase::new("http://rpodder.test").unwrap();
        let media = base.media_url("ytdlp", "UC1", "v1");
        assert!(!is_analysable_with(
            Some(&base),
            Some("audio/mpeg"),
            Some(&media)
        ));
        assert!(is_analysable_with(
            Some(&base),
            Some("audio/mpeg"),
            Some("https://x/a")
        ));
    }

    #[test]
    fn status_and_kind_roundtrip() {
        for s in [
            JobStatus::Queued,
            JobStatus::Running,
            JobStatus::Done,
            JobStatus::Failed,
            JobStatus::Unsupported,
        ] {
            assert_eq!(JobStatus::parse(s.as_str()), Some(s));
        }
        for k in [
            SegmentKind::Intro,
            SegmentKind::Outro,
            SegmentKind::Ad,
            SegmentKind::Unknown,
        ] {
            assert_eq!(SegmentKind::parse(k.as_str()), Some(k));
        }
    }
}

// ---------------------------------------------------------------------------
// Copies of an episode on hosts with dynamic ad insertion
// (docs/specs/skip-segments-dai-copies.md)
// ---------------------------------------------------------------------------

/// Two lengths within this are the same copy length (PRD FR-26).
pub const COPY_TOLERANCE_MS: i64 = 2_000;
/// Shortest translated segment; equals `AlgoParams::V1.min_segment_ms`.
pub const COPY_MIN_SEGMENT_MS: i64 = 5_000;
/// Longest accepted `duration_ms` (6 h, the decoder's limit).
pub const MAX_COPY_DURATION_MS: i64 = 21_600_000;
/// Copies kept per episode; older ones are evicted.
pub const MAX_COPIES_PER_EPISODE: usize = 4;
/// Copy requests queued or running; beyond it, `busy`.
pub const COPY_QUEUE_MAX: usize = 20;
/// How long an unsuccessful outcome of a server-chosen URL is remembered per
/// (episode, length).
pub const COPY_NEGATIVE_TTL_MINUTES: i64 = 60;
/// Longer `copy_url` values are ignored.
pub const MAX_COPY_URL_LEN: usize = 2_048;
/// Confidence of a copy slot in the API; equals `rpodder_audio::segments::SLOT_CONFIDENCE`.
pub const COPY_SLOT_CONFIDENCE: f32 = 0.95;

/// A stretch both copies share: analysed `[start_ms, end_ms)` plays at copy
/// time `t + offset_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyPiece {
    pub start_ms: i64,
    pub end_ms: i64,
    pub offset_ms: i64,
}

/// A region of the copy the analysed copy does not share (an inserted ad).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopySlot {
    pub id: Uuid,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// Another copy of an episode, aligned to the analysed copy.
#[derive(Clone, Debug, PartialEq)]
pub struct EpisodeCopy {
    pub id: Uuid,
    pub episode_id: Uuid,
    pub fingerprint_id: i64,
    pub duration_ms: i64,
    pub pieces: Vec<CopyPiece>,
    /// Analysed-copy time; empty unless the copy was fetched from the own URL.
    pub primary_slots: Vec<(i64, i64)>,
    pub copy_slots: Vec<CopySlot>,
    pub created_at: DateTime<Utc>,
}

/// The copy id is assigned by `store_copy` (UUID v7); slot ids by the caller.
#[derive(Clone, Debug, PartialEq)]
pub struct NewCopy {
    pub episode_id: Uuid,
    pub fingerprint_id: i64,
    pub duration_ms: i64,
    pub pieces: Vec<CopyPiece>,
    pub primary_slots: Vec<(i64, i64)>,
    pub copy_slots: Vec<CopySlot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredCopy {
    pub id: Uuid,
    /// A deleted copy had non-empty `primary_slots`.
    pub removed_slots: bool,
}

impl EpisodeCopy {
    /// [`translate_pieces`] over this copy's pieces and duration.
    pub fn translate(&self, start_ms: i64, end_ms: i64, min_ms: i64) -> Option<(i64, i64)> {
        translate_pieces(&self.pieces, self.duration_ms, start_ms, end_ms, min_ms)
    }
}

/// `[start_ms, end_ms)` of the analysed copy on a copy's timeline: the longest
/// overlap with a single piece (ties: the earlier piece), moved by its offset
/// and clamped to `[0, duration_ms]`. `None` when nothing overlaps or the
/// result is shorter than `min_ms`.
pub fn translate_pieces(
    pieces: &[CopyPiece],
    duration_ms: i64,
    start_ms: i64,
    end_ms: i64,
    min_ms: i64,
) -> Option<(i64, i64)> {
    let mut best: Option<(i64, i64, i64)> = None; // (overlap, from, to) in analysed time
    let mut best_offset = 0;
    for p in pieces {
        let from = start_ms.max(p.start_ms);
        let to = end_ms.min(p.end_ms);
        let overlap = to - from;
        if overlap > 0 && best.is_none_or(|(o, _, _)| overlap > o) {
            best = Some((overlap, from, to));
            best_offset = p.offset_ms;
        }
    }
    let (_, from, to) = best?;
    let start = (from + best_offset).clamp(0, duration_ms);
    let end = (to + best_offset).clamp(0, duration_ms);
    (end - start >= min_ms && end > start).then_some((start, end))
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    fn copy(duration_ms: i64, pieces: &[(i64, i64, i64)]) -> EpisodeCopy {
        EpisodeCopy {
            id: Uuid::nil(),
            episode_id: Uuid::nil(),
            fingerprint_id: 1,
            duration_ms,
            pieces: pieces
                .iter()
                .map(|&(start_ms, end_ms, offset_ms)| CopyPiece {
                    start_ms,
                    end_ms,
                    offset_ms,
                })
                .collect(),
            primary_slots: Vec::new(),
            copy_slots: Vec::new(),
            created_at: DateTime::<Utc>::default(),
        }
    }

    #[test]
    fn translate_inside_piece() {
        let c = copy(175_000, &[(0, 60_000, 0), (60_000, 150_000, 25_000)]);
        assert_eq!(c.translate(10_000, 20_000, 5_000), Some((10_000, 20_000)));
        assert_eq!(
            c.translate(100_000, 110_000, 5_000),
            Some((125_000, 135_000))
        );
    }

    #[test]
    fn translate_longest_overlap() {
        // 50 s..70 s: 10 s in the first piece, 10 s in the second (tie: earlier piece).
        let c = copy(175_000, &[(0, 60_000, 0), (60_000, 150_000, 25_000)]);
        assert_eq!(c.translate(50_000, 70_000, 5_000), Some((50_000, 60_000)));
        // 40 s..70 s: 20 s in the first piece beats 10 s in the second.
        assert_eq!(c.translate(40_000, 70_000, 5_000), Some((40_000, 60_000)));
        // 55 s..90 s: 5 s versus 30 s.
        assert_eq!(c.translate(55_000, 90_000, 5_000), Some((85_000, 115_000)));
    }

    #[test]
    fn translate_too_short() {
        let c = copy(150_000, &[(0, 60_000, 0)]);
        // Only 4 s of the segment lies in the piece.
        assert_eq!(c.translate(56_000, 70_000, 5_000), None);
        assert_eq!(c.translate(56_000, 70_000, 4_000), Some((56_000, 60_000)));
    }

    #[test]
    fn translate_clamps_to_duration() {
        let c = copy(100_000, &[(0, 150_000, -10_000)]);
        // Start would be negative.
        assert_eq!(c.translate(5_000, 30_000, 5_000), Some((0, 20_000)));
        // End passes the copy's duration.
        assert_eq!(c.translate(95_000, 120_000, 5_000), Some((85_000, 100_000)));
    }

    #[test]
    fn translate_no_overlap_is_none() {
        let c = copy(175_000, &[(0, 60_000, 0), (90_000, 150_000, 25_000)]);
        assert_eq!(c.translate(60_000, 90_000, 5_000), None);
        assert_eq!(c.translate(70_000, 80_000, 0), None);
        assert_eq!(copy(10_000, &[]).translate(0, 5_000, 1_000), None);
    }
}

// ---------------------------------------------------------------------------
// Shared episode cache (docs/specs/episode-cache.md)
// ---------------------------------------------------------------------------

/// Lifecycle of a cache entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheState {
    Preparing,
    Ready,
    Failed,
}

impl CacheState {
    pub fn as_str(self) -> &'static str {
        match self {
            CacheState::Preparing => "preparing",
            CacheState::Ready => "ready",
            CacheState::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "preparing" => Some(CacheState::Preparing),
            "ready" => Some(CacheState::Ready),
            "failed" => Some(CacheState::Failed),
            _ => None,
        }
    }
}

/// How a cache entry's file relates to the analysed copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheMatch {
    Pending,
    /// The file is the analysed copy (or the same audio).
    Identical,
    /// Aligned through [`CacheAlignment`].
    Aligned,
    Unmatched,
}

impl CacheMatch {
    pub fn as_str(self) -> &'static str {
        match self {
            CacheMatch::Pending => "pending",
            CacheMatch::Identical => "identical",
            CacheMatch::Aligned => "aligned",
            CacheMatch::Unmatched => "unmatched",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(CacheMatch::Pending),
            "identical" => Some(CacheMatch::Identical),
            "aligned" => Some(CacheMatch::Aligned),
            "unmatched" => Some(CacheMatch::Unmatched),
            _ => None,
        }
    }
}

/// A cache entry's alignment to the analysed copy, stored as JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheAlignment {
    pub pieces: Vec<CopyPiece>,
    pub copy_slots: Vec<CopySlot>,
}

/// One cached file of an episode, shared by everyone who may play it.
/// `requested_by` is never returned to any client.
#[derive(Clone, Debug, PartialEq)]
pub struct CacheEntry {
    pub id: Uuid,
    /// `None` once the episode is deleted; the next eviction pass removes it.
    pub episode_id: Option<Uuid>,
    /// The user whose request started the current download.
    pub requested_by: Option<Uuid>,
    pub state: CacheState,
    pub match_kind: CacheMatch,
    /// Set when `match_kind` is `Aligned`.
    pub alignment: Option<CacheAlignment>,
    /// `episodes/<uuid>.<ext>`, fresh for every download.
    pub storage_key: String,
    pub mime: Option<String>,
    pub bytes: i64,
    pub duration_ms: Option<i64>,
    pub etag: Option<String>,
    pub content_length: Option<i64>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

/// What a finished download stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyFile {
    pub bytes: i64,
    pub mime: Option<String>,
    pub etag: Option<String>,
    pub content_length: Option<i64>,
}

/// Cache totals for the admin card: `entries`, `bytes` and `oldest_used` over
/// ready rows, `preparing` over downloads in progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheUsage {
    pub entries: i64,
    pub bytes: i64,
    pub preparing: i64,
    pub oldest_used: Option<DateTime<Utc>>,
}

/// One cached cover source (docs/specs/image-cache.md, "Data"): both
/// variants of the image share this row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageSource {
    pub id: Uuid,
    /// sha256 hex of the source URL; the URL itself is never stored.
    pub source_hash: String,
    /// `ready` or `failed`.
    pub state: String,
    /// `jpg` or `png`; set when ready, kept when a ready row turns failed.
    pub ext: Option<String>,
    /// Both variants together.
    pub bytes: i64,
    /// An error code, never a URL.
    pub error: Option<String>,
    pub attempts: i32,
    pub next_attempt_at: Option<DateTime<Utc>>,
    pub fetched_at: Option<DateTime<Utc>>,
    pub last_used_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// Image cache totals: `images` counts ready rows, `bytes` sums every row
/// that still has files (`ext` set), in either state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageUsage {
    pub images: i64,
    pub bytes: i64,
}

/// Result of `EpisodeCacheRepo::claim_entry`.
// Returned once per request; the entry stays unboxed for plain matching.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum ClaimOutcome {
    /// `started`: this claim started a download the caller must enqueue.
    Claimed { entry: CacheEntry, started: bool },
    /// The user already has `max_preparing` downloads in progress.
    LimitReached,
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn cache_state_and_match_round_trip() {
        for s in [CacheState::Preparing, CacheState::Ready, CacheState::Failed] {
            assert_eq!(CacheState::parse(s.as_str()), Some(s));
        }
        for m in [
            CacheMatch::Pending,
            CacheMatch::Identical,
            CacheMatch::Aligned,
            CacheMatch::Unmatched,
        ] {
            assert_eq!(CacheMatch::parse(m.as_str()), Some(m));
        }
        assert_eq!(CacheState::parse("done"), None);
        assert_eq!(CacheMatch::parse("matched"), None);
    }

    #[test]
    fn cache_alignment_json_round_trip() {
        let a = CacheAlignment {
            pieces: vec![CopyPiece {
                start_ms: 0,
                end_ms: 60_000,
                offset_ms: 25_000,
            }],
            copy_slots: vec![CopySlot {
                id: Uuid::now_v7(),
                start_ms: 0,
                end_ms: 25_000,
            }],
        };
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(serde_json::from_str::<CacheAlignment>(&json).unwrap(), a);
    }
}

// ---------------------------------------------------------------------------
// Up next (docs/specs/player-phase-c.md)
// ---------------------------------------------------------------------------

/// The most items a user's Up next stores.
pub const UP_NEXT_MAX: usize = 500;
/// How many items at the head of Up next are queued for analysis.
pub const UP_NEXT_ANALYSED: usize = 3;

/// Where an added episode goes (`"next"` or `"end"` in the API).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpNextAt {
    /// Before the first item.
    Next,
    /// After the last item.
    End,
}

/// What an add did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpNextAdd {
    Added,
    /// It was in the list and moved to the top.
    Moved,
    Unchanged,
    /// The list holds `max` items already.
    Full,
}

/// One stored item of a user's Up next whose podcast the user follows, in list order.
#[derive(Debug, Clone)]
pub struct UpNextEntry {
    /// Every field but `description`, which the list never shows and is not read (empty string).
    pub episode: Episode,
    /// The URL the user subscribed with (their earliest subscription row for the podcast).
    pub podcast_url: String,
    /// The episode's primary URL (`episode_urls` with the lowest "order").
    pub episode_url: String,
}

/// R12: the ids of `wanted` that are in `current`, in `wanted` order and without repeats, then the
/// rest of `current` in its order. Unknown ids are dropped.
pub fn up_next_order(current: &[Uuid], wanted: &[Uuid]) -> Vec<Uuid> {
    let known: std::collections::HashSet<Uuid> = current.iter().copied().collect();
    let mut seen = std::collections::HashSet::with_capacity(current.len());
    let first = wanted
        .iter()
        .copied()
        .filter(|id| known.contains(id) && seen.insert(*id));
    let ordered: Vec<Uuid> = first.collect();
    let rest = current.iter().copied().filter(|id| !seen.contains(id));
    ordered.into_iter().chain(rest).collect()
}

#[cfg(test)]
mod up_next_tests {
    use super::*;

    fn ids(n: usize) -> Vec<Uuid> {
        (0..n).map(|_| Uuid::now_v7()).collect()
    }

    #[test]
    fn reorder_applies_the_wanted_order() {
        let c = ids(3);
        assert_eq!(
            up_next_order(&c, &[c[2], c[0], c[1]]),
            vec![c[2], c[0], c[1]]
        );
    }

    #[test]
    fn unknown_and_repeated_ids_are_dropped() {
        let c = ids(3);
        let stranger = Uuid::now_v7();
        assert_eq!(
            up_next_order(&c, &[c[1], stranger, c[1], c[0]]),
            vec![c[1], c[0], c[2]]
        );
    }

    #[test]
    fn missing_ids_keep_their_order_at_the_end() {
        let c = ids(4);
        assert_eq!(up_next_order(&c, &[c[3]]), vec![c[3], c[0], c[1], c[2]]);
    }

    #[test]
    fn empty_inputs() {
        let c = ids(2);
        assert_eq!(up_next_order(&c, &[]), c);
        assert!(up_next_order(&[], &c).is_empty());
    }
}

// ---------------------------------------------------------------------------
// Provider plugins (docs/specs/provider-plugins.md)
// ---------------------------------------------------------------------------

/// Who may read a provider's podcasts: every active user, or the listed ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderAccess {
    All,
    Users,
}

impl ProviderAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderAccess::All => "all",
            ProviderAccess::Users => "users",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "all" => Some(ProviderAccess::All),
            "users" => Some(ProviderAccess::Users),
            _ => None,
        }
    }
}

/// A `providers` row. `config` holds secrets in plaintext: the type has no
/// Serialize, so it reaches an API response only through a handler that
/// masks them, and its Debug output leaves `config` out.
#[derive(Clone, PartialEq)]
pub struct ProviderRow {
    pub id: String,
    pub enabled: bool,
    pub access: ProviderAccess,
    /// JSON object text.
    pub config: String,
    pub settings_rev: i64,
    pub plugin_version: Option<String>,
    pub config_version: Option<i64>,
    pub disabled_reason: Option<String>,
    pub disabled_detail: Option<String>,
    pub install_repo: Option<String>,
    pub install_tag: Option<String>,
    pub latest_tag: Option<String>,
    pub latest_checked_at: Option<DateTime<Utc>>,
    pub health: Option<String>,
    pub health_message: Option<String>,
    pub health_checked_at: Option<DateTime<Utc>>,
    pub last_sync_at: Option<DateTime<Utc>>,
    pub last_sync_error: Option<String>,
    pub last_sync_report: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl std::fmt::Debug for ProviderRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderRow")
            .field("id", &self.id)
            .field("enabled", &self.enabled)
            .field("access", &self.access)
            .field("config", &format_args!("<{} bytes>", self.config.len()))
            .field("settings_rev", &self.settings_rev)
            .field("plugin_version", &self.plugin_version)
            .field("config_version", &self.config_version)
            .field("disabled_reason", &self.disabled_reason)
            .field("disabled_detail", &self.disabled_detail)
            .field("install_repo", &self.install_repo)
            .field("install_tag", &self.install_tag)
            .field("latest_tag", &self.latest_tag)
            .field("latest_checked_at", &self.latest_checked_at)
            .field("health", &self.health)
            .field("health_message", &self.health_message)
            .field("health_checked_at", &self.health_checked_at)
            .field("last_sync_at", &self.last_sync_at)
            .field("last_sync_error", &self.last_sync_error)
            .field("last_sync_report", &self.last_sync_report)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// What an admin PUT writes through `ProviderRepo::update_provider_settings`.
/// `config` holds secrets: no Debug.
#[derive(Clone, PartialEq)]
pub struct ProviderSettings {
    pub enabled: bool,
    pub access: ProviderAccess,
    /// JSON object text.
    pub config: String,
    pub users: Vec<Uuid>,
}

/// Rows each UPDATE of `ProviderRepo::rebase_feed_urls` changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RebaseCounts {
    pub podcasts: i64,
    pub subscriptions: i64,
    pub subscription_changes: i64,
    pub episode_actions: i64,
    /// `episode_urls.url` rows moved (own media URLs).
    pub episode_urls: i64,
    /// `episode_actions.episode_ref_url` rows moved (own media URLs).
    pub episode_refs: i64,
}

/// One podcast's own media URLs to move in a rebase: every `episode_urls.url`
/// and `episode_actions.episode_ref_url` of its episodes that starts with
/// `old_prefix` gets `new_prefix` instead (`FeedBase::media_prefix`).
#[derive(Debug, Clone, PartialEq)]
pub struct MediaMove {
    pub podcast_id: Uuid,
    pub old_prefix: String,
    pub new_prefix: String,
}

/// A `provider_podcasts` row with the podcast's subscriber count.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderPodcastRow {
    pub provider_id: String,
    pub external_id: String,
    pub podcast_id: Uuid,
    pub last_synced_at: Option<DateTime<Utc>>,
    /// `podcasts.subscribers`, a BIGINT.
    pub subscribers: i64,
    /// Added by a user through `resolve` (migration 019): the sync reads it
    /// even when the plugin does not list it.
    pub resolved: bool,
}

#[cfg(test)]
mod provider_tests {
    use super::*;

    #[test]
    fn provider_access_round_trip() {
        for a in [ProviderAccess::All, ProviderAccess::Users] {
            assert_eq!(ProviderAccess::parse(a.as_str()), Some(a));
        }
        assert_eq!(ProviderAccess::parse("some"), None);
    }

    #[test]
    fn provider_row_debug_leaves_the_config_out() {
        let t = DateTime::<Utc>::default();
        let row = ProviderRow {
            id: "fake".to_string(),
            enabled: true,
            access: ProviderAccess::All,
            config: r#"{"token":"secret-123"}"#.to_string(),
            settings_rev: 0,
            plugin_version: None,
            config_version: None,
            disabled_reason: None,
            disabled_detail: None,
            install_repo: None,
            install_tag: None,
            latest_tag: None,
            latest_checked_at: None,
            health: None,
            health_message: None,
            health_checked_at: None,
            last_sync_at: None,
            last_sync_error: None,
            last_sync_report: None,
            created_at: t,
            updated_at: t,
        };
        let shown = format!("{row:?}");
        assert!(shown.contains("fake"), "{shown}");
        assert!(!shown.contains("secret-123"), "{shown}");
    }
}
