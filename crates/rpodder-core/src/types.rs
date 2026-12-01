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

/// Job priorities: a lower number is claimed first.
pub const PRIORITY_PLAYING: i16 = 1;
pub const PRIORITY_NEW: i16 = 2;
pub const PRIORITY_BACKFILL: i16 = 3;
pub const PRIORITY_LOW: i16 = 4;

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
    pub other_fp: i64,
    pub other_episode: Uuid,
    pub other_podcast: Uuid,
    pub other_private: bool,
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
/// path (query ignored, case-insensitive).
pub fn is_analysable(mimetype: Option<&str>, url: Option<&str>) -> bool {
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
