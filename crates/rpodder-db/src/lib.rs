#![allow(clippy::type_complexity)]
//! Database layer for rpodder.
//!
//! Provides implementations of the repository traits defined in rpodder-core
//! for both PostgreSQL and SQLite via sqlx.

pub mod postgres;
mod postgres_analysis;
mod postgres_cache;
mod postgres_copies;
mod postgres_images;
mod postgres_providers;
mod postgres_upnext;
pub mod sqlite;
mod sqlite_analysis;
mod sqlite_cache;
mod sqlite_copies;
mod sqlite_images;
mod sqlite_providers;
mod sqlite_upnext;

/// Rows per bulk insert and keys per postings lookup in the analysis repos.
pub(crate) const ANALYSIS_BATCH: usize = 500;

/// A running job whose lease expired on its 3rd attempt is marked `crashed`
/// instead of being claimed again.
pub(crate) const ANALYSIS_MAX_ATTEMPTS: i32 = 3;

pub(crate) fn parse_job_status(
    s: &str,
) -> rpodder_core::repo::Result<rpodder_core::types::JobStatus> {
    rpodder_core::types::JobStatus::parse(s).ok_or_else(|| {
        rpodder_core::error::AppError::Internal(format!("unknown analysis job status '{s}'"))
    })
}

/// A job's stored `origin`. Rows written before migration 009 (or by an old
/// binary) have none and count as `Requeue`, with a warning.
pub(crate) fn parse_job_origin(
    origin: Option<&str>,
    episode_id: uuid::Uuid,
) -> rpodder_core::types::JobOrigin {
    use rpodder_core::types::JobOrigin;
    match origin.and_then(JobOrigin::parse) {
        Some(o) => o,
        None => {
            tracing::warn!(%episode_id, origin = ?origin, "analysis job without a known origin; counted as requeue");
            JobOrigin::Requeue
        }
    }
}

/// A job's stored `requested_by`; an unparsable value counts as none (the
/// column has no foreign key and is only matched against the in-memory budget).
pub(crate) fn parse_requested_by(
    requested_by: Option<&str>,
    episode_id: uuid::Uuid,
) -> Option<uuid::Uuid> {
    let raw = requested_by?;
    match raw.parse() {
        Ok(id) => Some(id),
        Err(_) => {
            tracing::warn!(%episode_id, "analysis job with an unparsable requested_by; ignored");
            None
        }
    }
}

/// Whether a job outcome ends the job, so its requester is cleared.
pub(crate) fn outcome_is_terminal(status: rpodder_core::types::JobStatus) -> bool {
    use rpodder_core::types::JobStatus;
    matches!(
        status,
        JobStatus::Done | JobStatus::Failed | JobStatus::Unsupported
    )
}

/// `SegmentRepo::podcast_cuts` from its two queries (both backends): the
/// episode counts, then one `(kind, count, total ms)` row per segment kind.
/// Ads give the time, intros and outros the count; any other kind is ignored.
pub(crate) fn tally_cuts(
    (episodes, analysed, analysed_ms): (i64, i64, i64),
    kinds: Vec<(String, i64, i64)>,
) -> rpodder_core::types::PodcastCuts {
    use rpodder_core::types::{PodcastCuts, SegmentKind};
    kinds.into_iter().fold(
        PodcastCuts {
            episodes,
            analysed,
            analysed_ms,
            ..PodcastCuts::default()
        },
        |cuts, (kind, count, ms)| match SegmentKind::parse(&kind) {
            Some(SegmentKind::Ad) => PodcastCuts { ad_ms: ms, ..cuts },
            Some(SegmentKind::Intro) => PodcastCuts {
                intros: count,
                ..cuts
            },
            Some(SegmentKind::Outro) => PodcastCuts {
                outros: count,
                ..cuts
            },
            _ => cuts,
        },
    )
}

pub(crate) fn parse_segment_kind(
    s: &str,
) -> rpodder_core::repo::Result<rpodder_core::types::SegmentKind> {
    rpodder_core::types::SegmentKind::parse(s).ok_or_else(|| {
        rpodder_core::error::AppError::Internal(format!("unknown segment kind '{s}'"))
    })
}

/// A foreign-key violation means a row this write references (a fingerprint
/// or an episode) was deleted concurrently, e.g. by a CLI purge. It becomes
/// `Conflict` so the worker retries the job; anything else is `Internal`.
pub(crate) fn analysis_db_err(e: sqlx::Error, fk_code: &str) -> rpodder_core::error::AppError {
    if let sqlx::Error::Database(dbe) = &e
        && (dbe.is_foreign_key_violation() || dbe.code().as_deref() == Some(fk_code))
    {
        return rpodder_core::error::AppError::Conflict(
            "a referenced row was deleted concurrently".to_string(),
        );
    }
    rpodder_core::error::AppError::Internal(e.to_string())
}

/// The three JSON columns of `episode_copies`: pieces `[[start, end, offset]]`,
/// primary slots `[[start, end]]`, copy slots `[["<uuid>", start, end]]`.
pub(crate) fn copy_to_json(
    c: &rpodder_core::types::NewCopy,
) -> rpodder_core::repo::Result<(String, String, String)> {
    let internal = |e: serde_json::Error| rpodder_core::error::AppError::Internal(e.to_string());
    let pieces: Vec<(i64, i64, i64)> = c
        .pieces
        .iter()
        .map(|p| (p.start_ms, p.end_ms, p.offset_ms))
        .collect();
    let slots: Vec<(String, i64, i64)> = c
        .copy_slots
        .iter()
        .map(|s| (s.id.to_string(), s.start_ms, s.end_ms))
        .collect();
    Ok((
        serde_json::to_string(&pieces).map_err(internal)?,
        serde_json::to_string(&c.primary_slots).map_err(internal)?,
        serde_json::to_string(&slots).map_err(internal)?,
    ))
}

/// Primary slots of a stored row; an unparsable column counts as none.
pub(crate) fn copy_primary_slots(json: &str) -> Vec<(i64, i64)> {
    serde_json::from_str(json).unwrap_or_default()
}

/// One stored copy, or `None` (logged with its id) when a JSON column fails
/// to parse.
pub(crate) fn copy_from_json(row: &CopyColumns<'_>) -> Option<rpodder_core::types::EpisodeCopy> {
    use rpodder_core::types::{CopyPiece, CopySlot, EpisodeCopy};
    let parsed = (|| -> Result<_, String> {
        let pieces: Vec<(i64, i64, i64)> =
            serde_json::from_str(row.pieces).map_err(|e| e.to_string())?;
        let primary_slots: Vec<(i64, i64)> =
            serde_json::from_str(row.primary_slots).map_err(|e| e.to_string())?;
        let slots: Vec<(String, i64, i64)> =
            serde_json::from_str(row.copy_slots).map_err(|e| e.to_string())?;
        let copy_slots = slots
            .into_iter()
            .map(|(id, start_ms, end_ms)| {
                id.parse()
                    .map(|id| CopySlot {
                        id,
                        start_ms,
                        end_ms,
                    })
                    .map_err(|_| format!("invalid slot id '{id}'"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((pieces, primary_slots, copy_slots))
    })();
    match parsed {
        Ok((pieces, primary_slots, copy_slots)) => Some(EpisodeCopy {
            id: row.id,
            episode_id: row.episode_id,
            fingerprint_id: row.fingerprint_id,
            duration_ms: row.duration_ms,
            pieces: pieces
                .into_iter()
                .map(|(start_ms, end_ms, offset_ms)| CopyPiece {
                    start_ms,
                    end_ms,
                    offset_ms,
                })
                .collect(),
            primary_slots,
            copy_slots,
            created_at: row.created_at,
        }),
        Err(e) => {
            tracing::warn!(copy_id = %row.id, error = %e, "skipping an episode copy that does not parse");
            None
        }
    }
}

/// The columns of an `episode_copies` row, already decoded by the backend.
pub(crate) struct CopyColumns<'a> {
    pub id: uuid::Uuid,
    pub episode_id: uuid::Uuid,
    pub fingerprint_id: i64,
    pub duration_ms: i64,
    pub pieces: &'a str,
    pub primary_slots: &'a str,
    pub copy_slots: &'a str,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// The columns of a `cache_entries` row, in the order both backends select them.
macro_rules! cache_entry_cols {
    () => {
        "id, episode_id, requested_by, state, match_kind, alignment, storage_key, mime, bytes,
         duration_ms, etag, content_length, error, created_at, last_used_at"
    };
}
pub(crate) use cache_entry_cols;

/// The columns of an `image_sources` row, in the order both backends select them.
macro_rules! image_source_cols {
    () => {
        "id, source_hash, state, ext, bytes, error, attempts, next_attempt_at, fetched_at,
         last_used_at, created_at"
    };
}
pub(crate) use image_source_cols;

/// The columns of a `providers` row, in the order both backends select them.
macro_rules! provider_cols {
    () => {
        "id, enabled, access, config, settings_rev, plugin_version, config_version,
         disabled_reason, disabled_detail, install_repo, install_tag, latest_tag,
         latest_checked_at, health, health_message, health_checked_at, last_sync_at,
         last_sync_error, last_sync_report, created_at, updated_at"
    };
}
pub(crate) use provider_cols;

/// The `access` column of a `providers` row.
pub(crate) fn parse_provider_access(
    id: &str,
    s: &str,
) -> rpodder_core::repo::Result<rpodder_core::types::ProviderAccess> {
    rpodder_core::types::ProviderAccess::parse(s).ok_or_else(|| {
        rpodder_core::error::AppError::Internal(format!("provider {id}: unknown access '{s}'"))
    })
}

/// The `alignment` column of a cache entry.
pub(crate) fn alignment_to_json(
    a: &rpodder_core::types::CacheAlignment,
) -> rpodder_core::repo::Result<String> {
    serde_json::to_string(a).map_err(|e| rpodder_core::error::AppError::Internal(e.to_string()))
}

/// State, match and alignment of a stored cache entry. An alignment that does
/// not parse is logged and the entry counts as unmatched: it still plays,
/// without markers, until the next match rewrites it.
pub(crate) fn cache_entry_kinds(
    id: uuid::Uuid,
    state: &str,
    match_kind: &str,
    alignment: Option<&str>,
) -> rpodder_core::repo::Result<(
    rpodder_core::types::CacheState,
    rpodder_core::types::CacheMatch,
    Option<rpodder_core::types::CacheAlignment>,
)> {
    use rpodder_core::error::AppError;
    use rpodder_core::types::{CacheMatch, CacheState};
    let state = CacheState::parse(state)
        .ok_or_else(|| AppError::Internal(format!("unknown cache entry state '{state}'")))?;
    let mut kind = CacheMatch::parse(match_kind)
        .ok_or_else(|| AppError::Internal(format!("unknown cache match '{match_kind}'")))?;
    let alignment = match alignment.map(serde_json::from_str) {
        None => None,
        Some(Ok(a)) => Some(a),
        Some(Err(e)) => {
            tracing::warn!(entry_id = %id, error = %e, "cache entry alignment does not parse; counted as unmatched");
            kind = CacheMatch::Unmatched;
            None
        }
    };
    Ok((state, kind, alignment))
}

/// SQL condition (both backends, episodes aliased `e`) for episodes that came
/// from a read of their feed: the feed updater sets the media type, guid or
/// release date, while episodes created by episode-action uploads carry only
/// a client-supplied URL. Audio analysis must never download those.
///
/// This is the episode half of `analysis::from_feed` in rpodder-server
/// (`crates/rpodder-server/src/analysis/mod.rs`); keep the two in step. The
/// podcast half (its feed was read at least once) is not checked here:
/// `ensure_jobs_for_podcast` returns early for a podcast never read, and the
/// worker re-checks the whole rule with `from_feed`.
pub(crate) const FROM_FEED_SQL: &str =
    "(e.mimetype IS NOT NULL OR e.guid IS NOT NULL OR e.released IS NOT NULL)";

/// SQL (both backends, segments aliased `s`): the segment is suppressed, that
/// is reported by at least 2 distinct users (one row per user) or by an admin.
macro_rules! suppressed_sql {
    () => {
        "((SELECT COUNT(*) FROM segment_reports r WHERE r.segment_id = s.id) >= 2
          OR EXISTS (SELECT 1 FROM segment_reports r JOIN users u ON u.id = r.user_id
                     WHERE r.segment_id = s.id AND u.is_admin))"
    };
}
pub(crate) use suppressed_sql;

/// SQL (both backends) of `SegmentRepo::recent_reports`, without its `LIMIT`:
/// one row per reported segment, the most recently reported first. Titles
/// only, never URLs: a title that is one of the item's URLs is blanked, as in
/// `AnalysisRepo::stats`.
macro_rules! recent_reports_sql {
    () => {
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM episode_urls eu
                                  WHERE eu.episode_id = e.id AND eu.url = e.title)
                     THEN '' ELSE e.title END,
                CASE WHEN EXISTS (SELECT 1 FROM podcast_urls pu
                                  WHERE pu.podcast_id = p.id AND pu.url = p.title)
                     THEN '' ELSE p.title END,
                s.kind, s.start_ms, s.end_ms, r.reports,
                (r.reports >= 2 OR r.admin_reports > 0), r.last_report_at
         FROM (SELECT sr.segment_id, COUNT(*) AS reports,
                      SUM(CASE WHEN u.is_admin THEN 1 ELSE 0 END) AS admin_reports,
                      MAX(sr.created_at) AS last_report_at
               FROM segment_reports sr JOIN users u ON u.id = sr.user_id
               GROUP BY sr.segment_id) r
         JOIN episode_segments s ON s.id = r.segment_id
         JOIN episodes e ON e.id = s.episode_id
         JOIN podcasts p ON p.id = e.podcast_id
         ORDER BY r.last_report_at DESC, s.id DESC"
    };
}
pub(crate) use recent_reports_sql;

/// SQL shared by both backends for `EpisodeActionRepo::latest_plays`. `{user}`,
/// `{podcast}` and `{limit}` are placeholders the caller substitutes with its
/// bind syntax; the bracketed filters are added or removed by the caller.
pub(crate) fn latest_plays_sql(
    user: &str,
    podcast: Option<&str>,
    in_progress_only: bool,
    limit: Option<&str>,
    eff_total_cast: &str,
) -> String {
    // The window only ranks the user's play rows; metadata joins and the
    // podcast URL fallback run afterwards, once per episode.
    // Placeholders appear in bind order (user, podcast, limit): SQLite `?` is positional.
    let podcast_filter = podcast
        .map(|p| format!(" AND r.episode_id IN (SELECT id FROM episodes WHERE podcast_id = {p})"))
        .unwrap_or_default();
    let progress_filter = if in_progress_only {
        " AND pos > 0 AND (eff_total IS NULL OR pos < eff_total - 30)
          AND NOT EXISTS (SELECT 1 FROM episode_actions n
                           WHERE n.user_id = t.user_id AND n.episode_id = t.episode_id
                             AND n.action = 'new' AND n.timestamp > t.ts)"
    } else {
        ""
    };
    let limit = limit.map(|l| format!(" LIMIT {l}")).unwrap_or_default();
    format!(
        "SELECT podcast_url, podcast_title, podcast_logo_url, episode_url, episode_title,
                episode_image_url, mimetype, pos, eff_total, ts, device_uid
         FROM (
           SELECT ea.user_id, ea.episode_id,
                  COALESCE(ea.podcast_ref_url,
                           (SELECT pu.url FROM podcast_urls pu
                             WHERE pu.podcast_id = e.podcast_id AND pu.\"order\" = 0)) AS podcast_url,
                  p.title AS podcast_title, p.logo_url AS podcast_logo_url,
                  ea.episode_ref_url AS episode_url, e.title AS episode_title,
                  e.image_url AS episode_image_url,
                  e.mimetype AS mimetype, ea.position AS pos,
                  COALESCE(NULLIF(ea.total, 0), NULLIF(e.duration, 0)){eff_total_cast} AS eff_total,
                  ea.timestamp AS ts, d.device_id AS device_uid
           FROM (
             SELECT r.id,
                    ROW_NUMBER() OVER (PARTITION BY r.episode_id
                                       ORDER BY r.timestamp DESC, r.created_at DESC, r.id DESC) AS rn
             FROM episode_actions r
             WHERE r.user_id = {user} AND r.action = 'play'
                   AND r.episode_ref_url IS NOT NULL AND r.position IS NOT NULL{podcast_filter}
           ) latest
           JOIN episode_actions ea ON ea.id = latest.id
           JOIN episodes e ON e.id = ea.episode_id
           LEFT JOIN podcasts p ON p.id = e.podcast_id
           LEFT JOIN devices d ON d.id = ea.device_id
           WHERE latest.rn = 1
         ) t
         WHERE podcast_url IS NOT NULL{progress_filter}
         ORDER BY ts DESC{limit}"
    )
}

/// `None` for an empty title or one that is just the URL (episodes created from
/// an action upload get their URL as title).
pub(crate) fn meaningful_title(title: Option<String>, url: &str) -> Option<String> {
    title.filter(|t| !t.trim().is_empty() && t != url)
}

/// A skip counter kind the listening stats count: ad, intro or outro.
pub(crate) fn counted_skip_kind(s: &str) -> Option<rpodder_core::types::SegmentKind> {
    use rpodder_core::types::SegmentKind;
    SegmentKind::parse(s)
        .filter(|k| matches!(k, SegmentKind::Ad | SegmentKind::Intro | SegmentKind::Outro))
}

/// Logs, once per request, how many listening rows were dropped because a
/// value did not parse. Counts only: no URL, no title.
pub(crate) fn warn_unreadable_listening_rows(
    read: usize,
    data: &rpodder_core::listening::ListeningData,
) {
    let dropped = read.saturating_sub(data.stretches.len() + data.skips.len());
    if dropped > 0 {
        tracing::warn!(dropped, "listening rows skipped: unreadable values");
    }
}

use tracing::info;

/// A schema migration: `migrations/{postgresql,sqlite}/<name>.up.sql`, compiled
/// into the binary so it runs without the repo's `migrations/` directory (#36).
struct Migration {
    name: &'static str,
    postgres: &'static str,
    sqlite: &'static str,
}

/// Includes both backends' file for each name, so a missing one fails the build.
macro_rules! migrations {
    ($($name:literal),+ $(,)?) => {
        &[$(Migration {
            name: $name,
            postgres: include_str!(concat!("../../../migrations/postgresql/", $name, ".up.sql")),
            sqlite: include_str!(concat!("../../../migrations/sqlite/", $name, ".up.sql")),
        }),+]
    };
}

/// Every migration, in the order it runs. Add a new one here too.
const MIGRATIONS: &[Migration] = migrations![
    "001_initial",
    "002_add_user_roles",
    "003_sync_group_name",
    "004_content_hash",
    "005_episode_actions_created_at_index",
    "006_audio_analysis",
    "007_segment_reports",
    "008_segment_copies",
    "009_analysis_jobs_origin",
    "010_analysis_jobs_requested_by",
    "011_fingerprints_last_used",
    "012_analysis_requests_backfill",
    "013_listening_skips",
    "014_instance_settings",
    "015_cache_entries",
    "016_up_next",
    "017_sso_subject",
    "018_providers",
    "019_provider_resolved",
    "020_images",
    "021_episode_image",
];

/// Database backend, determined from the connection URL.
#[derive(Debug, Clone)]
pub enum Db {
    Postgres(sqlx::PgPool),
    Sqlite(sqlx::SqlitePool),
}

impl Db {
    /// Connect to the database based on the URL scheme.
    /// - `postgres://...` → PostgreSQL
    /// - `sqlite://...`   → SQLite
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        if url.starts_with("postgres://") || url.starts_with("postgresql://") {
            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(20)
                .connect(url)
                .await?;
            info!("Connected to PostgreSQL");
            Ok(Db::Postgres(pool))
        } else if url.starts_with("sqlite://") || url.starts_with("sqlite:") {
            // Apply pragmas at connect time so they hold for the connection.
            // WAL + synchronous=NORMAL keep write transactions short on slow
            // disks; busy_timeout makes a contending writer wait instead of
            // failing immediately. See issue #19.
            let connect_opts = url
                .parse::<sqlx::sqlite::SqliteConnectOptions>()?
                .create_if_missing(true)
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
                .synchronous(sqlx::sqlite::SqliteSynchronous::Normal)
                .busy_timeout(std::time::Duration::from_secs(30))
                .foreign_keys(true);
            // SQLite permits only one writer. A single pooled connection makes
            // all access serialize in the async pool, so contenders queue
            // instead of colliding on the file lock and erroring with
            // "(code: 5) database is locked". A repo method holding a
            // transaction must not query `self.pool` until the transaction
            // ends: the second acquire would wait for the only connection,
            // which it holds itself (deadlock until the acquire timeout).
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(connect_opts)
                .await?;
            info!("Connected to SQLite");
            Ok(Db::Sqlite(pool))
        } else {
            anyhow::bail!("Unsupported database URL scheme: {url}")
        }
    }

    /// Run every migration compiled into the binary, in order.
    /// Migrations must be idempotent (e.g. `IF NOT EXISTS`, `DO $$ ... EXCEPTION`).
    pub async fn migrate(&self) -> anyhow::Result<()> {
        let pool_kind = match self {
            Db::Postgres(_) => "PostgreSQL",
            Db::Sqlite(_) => "SQLite",
        };

        for migration in MIGRATIONS {
            let name = migration.name;
            match self {
                Db::Postgres(pool) => {
                    sqlx::raw_sql(migration.postgres).execute(pool).await?;
                }
                Db::Sqlite(pool) => {
                    // SQLite ALTER TABLE ADD COLUMN is not idempotent — ignore
                    // "duplicate column" errors so migrations can be re-run safely.
                    match sqlx::raw_sql(migration.sqlite).execute(pool).await {
                        Ok(_) => {}
                        Err(e) if e.to_string().contains("duplicate column") => {
                            info!("{pool_kind} migration skipped (already applied): {name}");
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
            }
            info!("{pool_kind} migration applied: {name}");
        }

        info!(
            "{pool_kind}: {count} migrations applied",
            count = MIGRATIONS.len()
        );
        Ok(())
    }

    /// Repair SQLite FTS5 index if corrupted.
    pub async fn repair(&self) -> anyhow::Result<()> {
        match self {
            Db::Sqlite(pool) => {
                info!("Rebuilding FTS5 index...");
                let repair_sql = r#"
                    DROP TRIGGER IF EXISTS trg_podcasts_fts_insert;
                    DROP TRIGGER IF EXISTS trg_podcasts_fts_update;
                    DROP TRIGGER IF EXISTS trg_podcasts_fts_delete;
                    DROP TABLE IF EXISTS podcasts_fts;
                    CREATE VIRTUAL TABLE IF NOT EXISTS podcasts_fts USING fts5(title, description, author, content=podcasts, content_rowid=rowid);
                    CREATE TRIGGER IF NOT EXISTS trg_podcasts_fts_insert AFTER INSERT ON podcasts BEGIN
                        INSERT INTO podcasts_fts(rowid, title, description, author) VALUES (NEW.rowid, NEW.title, NEW.description, NEW.author);
                    END;
                    CREATE TRIGGER IF NOT EXISTS trg_podcasts_fts_update AFTER UPDATE ON podcasts BEGIN
                        INSERT INTO podcasts_fts(podcasts_fts, rowid, title, description, author) VALUES('delete', OLD.rowid, OLD.title, OLD.description, OLD.author);
                        INSERT INTO podcasts_fts(rowid, title, description, author) VALUES (NEW.rowid, NEW.title, NEW.description, NEW.author);
                    END;
                    CREATE TRIGGER IF NOT EXISTS trg_podcasts_fts_delete AFTER DELETE ON podcasts BEGIN
                        INSERT INTO podcasts_fts(podcasts_fts, rowid, title, description, author) VALUES('delete', OLD.rowid, OLD.title, OLD.description, OLD.author);
                    END;
                    INSERT INTO podcasts_fts(podcasts_fts) VALUES('rebuild');
                "#;
                sqlx::raw_sql(repair_sql).execute(pool).await?;
                info!("FTS5 index rebuilt successfully");

                // Update subscriber counts for all podcasts
                sqlx::query(
                    "UPDATE podcasts SET subscribers = COALESCE((
                        SELECT COUNT(DISTINCT s.user_id) FROM subscriptions s WHERE s.podcast_id = podcasts.id
                     ), 0)",
                )
                .execute(pool)
                .await?;
                info!("Subscriber counts updated");
            }
            Db::Postgres(_) => {
                info!("No repair needed for PostgreSQL");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A migration file left out of `MIGRATIONS` would never run.
    #[test]
    fn compiled_migrations_match_the_migration_files() {
        let compiled: Vec<&str> = MIGRATIONS.iter().map(|m| m.name).collect();
        let mut sorted = compiled.clone();
        sorted.sort_unstable();
        assert_eq!(compiled, sorted, "MIGRATIONS must be in filename order");

        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
        for backend in ["postgresql", "sqlite"] {
            let mut on_disk: Vec<String> = std::fs::read_dir(format!("{root}/{backend}"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter_map(|file| file.strip_suffix(".up.sql").map(str::to_owned))
                .collect();
            on_disk.sort_unstable();
            assert_eq!(compiled, on_disk, "migrations/{backend} vs MIGRATIONS");
        }
    }

    #[tokio::test]
    async fn sqlite_migrate_is_idempotent() {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        // Run migrations twice — should not error
        db.migrate().await.unwrap();
        db.migrate().await.unwrap();

        // Verify is_admin column exists and works
        if let Db::Sqlite(pool) = &db {
            let has_admin: bool = sqlx::query_scalar(
                "SELECT COUNT(*) > 0 FROM pragma_table_info('users') WHERE name = 'is_admin'",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            assert!(has_admin, "is_admin column should exist after migration");
        }
    }

    /// A database with every migration before 009 and the rows of an older
    /// release: one podcast, four episodes with jobs at the old priorities
    /// 1 to 4, and one fingerprint. Returns the pool and the episode ids in
    /// priority order.
    async fn sqlite_before_009() -> (sqlx::SqlitePool, Vec<String>) {
        use crate::sqlite::uuid_str;
        use crate::sqlite_analysis::ts;

        let db = Db::connect("sqlite::memory:").await.unwrap();
        let Db::Sqlite(pool) = db else {
            unreachable!("sqlite URL")
        };
        for m in MIGRATIONS.iter().filter(|m| m.name < "009") {
            sqlx::raw_sql(m.sqlite).execute(&pool).await.unwrap();
        }
        let now = ts(chrono::Utc::now());
        let podcast = uuid_str(&uuid::Uuid::now_v7());
        sqlx::query("INSERT INTO podcasts (id) VALUES (?)")
            .bind(&podcast)
            .execute(&pool)
            .await
            .unwrap();
        let mut episodes = Vec::new();
        for priority in 1..=4 {
            let episode = uuid_str(&uuid::Uuid::now_v7());
            sqlx::query("INSERT INTO episodes (id, podcast_id) VALUES (?, ?)")
                .bind(&episode)
                .bind(&podcast)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO analysis_jobs
                     (episode_id, podcast_id, status, priority, not_before, enqueued_at, updated_at)
                 VALUES (?, ?, 'queued', ?, ?, ?, ?)",
            )
            .bind(&episode)
            .bind(&podcast)
            .bind(priority)
            .bind(&now)
            .bind(&now)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
            episodes.push(episode);
        }
        sqlx::query(
            "INSERT INTO episode_fingerprints
                 (episode_id, podcast_id, algo_version, duration_ms, fingerprint, energy, analysed_at)
             VALUES (?, ?, 1, 1000, x'00', x'00', ?)",
        )
        .bind(&episodes[0])
        .bind(&podcast)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();
        (pool, episodes)
    }

    /// (priority, origin) of the given episodes' jobs, in order.
    async fn sqlite_jobs(pool: &sqlx::SqlitePool, episodes: &[String]) -> Vec<(i64, String)> {
        let mut out = Vec::new();
        for episode in episodes {
            let row: (i64, Option<String>) =
                sqlx::query_as("SELECT priority, origin FROM analysis_jobs WHERE episode_id = ?")
                    .bind(episode)
                    .fetch_one(pool)
                    .await
                    .unwrap();
            out.push((row.0, row.1.unwrap_or_default()));
        }
        out
    }

    async fn sqlite_has_column(pool: &sqlx::SqlitePool, table: &str, column: &str) -> bool {
        sqlx::query_scalar("SELECT COUNT(*) > 0 FROM pragma_table_info(?) WHERE name = ?")
            .bind(table)
            .bind(column)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    fn shifted() -> Vec<(i64, String)> {
        [(1, "playing"), (3, "new"), (4, "backfill"), (5, "requeue")]
            .into_iter()
            .map(|(p, o)| (p, o.to_string()))
            .collect()
    }

    #[tokio::test]
    async fn migrations_shift_priorities_once() {
        let (pool, episodes) = sqlite_before_009().await;
        let db = Db::Sqlite(pool.clone());
        db.migrate().await.unwrap();
        db.migrate().await.unwrap();

        assert_eq!(sqlite_jobs(&pool, &episodes).await, shifted());
        let (analysed_at, last_used_at): (String, Option<String>) = sqlx::query_as(
            "SELECT analysed_at, last_used_at FROM episode_fingerprints WHERE episode_id = ?",
        )
        .bind(&episodes[0])
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(last_used_at, Some(analysed_at));
        let requested: Option<String> =
            sqlx::query_scalar("SELECT requested_by FROM analysis_jobs WHERE episode_id = ?")
                .bind(&episodes[1])
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(requested, None);
    }

    #[tokio::test]
    async fn migrations_down_then_up() {
        let (pool, episodes) = sqlite_before_009().await;
        let db = Db::Sqlite(pool.clone());
        db.migrate().await.unwrap();
        assert_eq!(sqlite_jobs(&pool, &episodes).await, shifted());

        for down in [
            include_str!("../../../migrations/sqlite/021_episode_image.down.sql"),
            include_str!("../../../migrations/sqlite/020_images.down.sql"),
            include_str!("../../../migrations/sqlite/019_provider_resolved.down.sql"),
            include_str!("../../../migrations/sqlite/018_providers.down.sql"),
            include_str!("../../../migrations/sqlite/017_sso_subject.down.sql"),
            include_str!("../../../migrations/sqlite/016_up_next.down.sql"),
            include_str!("../../../migrations/sqlite/015_cache_entries.down.sql"),
            include_str!("../../../migrations/sqlite/014_instance_settings.down.sql"),
            include_str!("../../../migrations/sqlite/013_listening_skips.down.sql"),
            include_str!("../../../migrations/sqlite/012_analysis_requests_backfill.down.sql"),
            include_str!("../../../migrations/sqlite/011_fingerprints_last_used.down.sql"),
            include_str!("../../../migrations/sqlite/010_analysis_jobs_requested_by.down.sql"),
            include_str!("../../../migrations/sqlite/009_analysis_jobs_origin.down.sql"),
        ] {
            sqlx::raw_sql(down).execute(&pool).await.unwrap();
        }
        for (table, column) in [
            ("analysis_jobs", "origin"),
            ("analysis_jobs", "requested_by"),
            ("episode_fingerprints", "last_used_at"),
        ] {
            assert!(
                !sqlite_has_column(&pool, table, column).await,
                "{column} dropped"
            );
        }
        let priorities: Vec<i64> =
            sqlx::query_scalar("SELECT priority FROM analysis_jobs ORDER BY priority")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(priorities, vec![1, 2, 3, 4], "back to the old scale");

        db.migrate().await.unwrap();
        for (table, column) in [
            ("analysis_jobs", "origin"),
            ("analysis_jobs", "requested_by"),
            ("episode_fingerprints", "last_used_at"),
        ] {
            assert!(
                sqlite_has_column(&pool, table, column).await,
                "{column} added again"
            );
        }
        assert_eq!(
            sqlite_jobs(&pool, &episodes).await,
            shifted(),
            "shifted once"
        );
    }

    #[tokio::test]
    async fn sqlite_is_configured_to_avoid_database_is_locked() {
        use std::time::Duration;

        let path = std::env::temp_dir().join(format!("rpodder-test-{}.db", uuid::Uuid::now_v7()));
        let url = format!("sqlite://{}", path.display());
        let db = Db::connect(&url).await.unwrap();

        let Db::Sqlite(pool) = &db else {
            panic!("expected sqlite pool");
        };

        // Pragmas that keep write transactions short and prevent immediate
        // SQLITE_BUSY on slow disks (issue #19).
        let mut c = pool.acquire().await.unwrap();
        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut *c)
            .await
            .unwrap();
        assert_eq!(journal_mode, "wal", "WAL lets readers run during a write");
        let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&mut *c)
            .await
            .unwrap();
        assert_eq!(
            synchronous, 1,
            "NORMAL (1) avoids fsync-per-write stalls under WAL"
        );
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&mut *c)
            .await
            .unwrap();
        assert_eq!(foreign_keys, 1, "foreign keys must be enforced");
        let busy_timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&mut *c)
            .await
            .unwrap();
        assert!(
            busy_timeout > 0,
            "a busy_timeout must be set, got {busy_timeout}"
        );

        // SQLite has a single writer; the pool must serialize access through one
        // connection so contenders queue instead of erroring with "database is
        // locked". A second acquire while the first is held must not succeed.
        let second = tokio::time::timeout(Duration::from_millis(300), pool.acquire()).await;
        assert!(
            second.is_err(),
            "SQLite pool must allow only one connection so writes serialize"
        );

        drop(c);
        pool.close().await;
        let _ = std::fs::remove_file(&path);
    }
}
