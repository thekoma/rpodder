//! `AnalysisRepo` and `SegmentRepo` for PostgreSQL
//! (docs/specs/skip-segments-phase1.md, "Repo traits" and "SQL rules").

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{self, Result};
use rpodder_core::types::*;

use crate::postgres::PgRepo;
use crate::{
    ANALYSIS_BATCH, ANALYSIS_MAX_ATTEMPTS, analysis_db_err, outcome_is_terminal, parse_job_origin,
    parse_job_status, parse_segment_kind, recent_reports_sql, suppressed_sql,
};

/// "Newest first" over episodes aliased `e`. The time-sorted id breaks ties,
/// so the candidate, peer and prune queries agree on one order.
macro_rules! newest_order {
    () => {
        "(e.released IS NULL), e.released DESC, e.created_at DESC, e.id DESC"
    };
}

macro_rules! job_cols {
    () => {
        "episode_id, podcast_id, status, priority, sort_rank, attempts, not_before, lease_until,
         reason, analysed_duration_ms, enqueued_at, updated_at, origin, requested_by"
    };
}

/// PostgreSQL `foreign_key_violation`.
fn pg_err(e: sqlx::Error) -> AppError {
    analysis_db_err(e, "23503")
}

#[derive(sqlx::FromRow)]
struct JobRow {
    episode_id: Uuid,
    podcast_id: Uuid,
    status: String,
    priority: i16,
    sort_rank: i64,
    attempts: i32,
    not_before: DateTime<Utc>,
    lease_until: Option<DateTime<Utc>>,
    reason: Option<String>,
    analysed_duration_ms: Option<i64>,
    enqueued_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    origin: Option<String>,
    requested_by: Option<Uuid>,
}

impl TryFrom<JobRow> for AnalysisJob {
    type Error = AppError;

    fn try_from(r: JobRow) -> Result<Self> {
        Ok(AnalysisJob {
            episode_id: r.episode_id,
            podcast_id: r.podcast_id,
            status: parse_job_status(&r.status)?,
            priority: r.priority,
            sort_rank: r.sort_rank,
            attempts: r.attempts,
            not_before: r.not_before,
            lease_until: r.lease_until,
            reason: r.reason,
            analysed_duration_ms: r.analysed_duration_ms,
            enqueued_at: r.enqueued_at,
            updated_at: r.updated_at,
            origin: parse_job_origin(r.origin.as_deref(), r.episode_id),
            requested_by: r.requested_by,
        })
    }
}

#[derive(sqlx::FromRow)]
struct FingerprintRow {
    id: i64,
    episode_id: Uuid,
    podcast_id: Uuid,
    private: bool,
    algo_version: i16,
    duration_ms: i64,
}

impl From<FingerprintRow> for FingerprintMeta {
    fn from(r: FingerprintRow) -> Self {
        FingerprintMeta {
            id: r.id,
            episode_id: r.episode_id,
            podcast_id: r.podcast_id,
            private: r.private,
            algo_version: r.algo_version,
            duration_ms: r.duration_ms,
        }
    }
}

#[derive(sqlx::FromRow)]
struct SegmentRow {
    id: Uuid,
    episode_id: Uuid,
    start_ms: i64,
    end_ms: i64,
    kind: String,
    confidence: f32,
    algo_version: i16,
    created_at: DateTime<Utc>,
}

impl TryFrom<SegmentRow> for EpisodeSegment {
    type Error = AppError;

    fn try_from(r: SegmentRow) -> Result<Self> {
        Ok(EpisodeSegment {
            id: r.id,
            episode_id: r.episode_id,
            start_ms: r.start_ms,
            end_ms: r.end_ms,
            kind: parse_segment_kind(&r.kind)?,
            confidence: r.confidence,
            algo_version: r.algo_version,
            created_at: r.created_at,
        })
    }
}

impl repo::AnalysisRepo for PgRepo {
    // --- queue ---

    async fn enqueue(
        &self,
        episode_id: Uuid,
        podcast_id: Uuid,
        priority: i16,
        sort_rank: i64,
        origin: JobOrigin,
        requested_by: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let result = sqlx::query(
            "INSERT INTO analysis_jobs
                 (episode_id, podcast_id, status, priority, sort_rank, attempts, not_before,
                  enqueued_at, updated_at, origin, requested_by)
             VALUES ($1, $2, 'queued', $3, $4, 0, $5, $5, $5, $6, $7)
             ON CONFLICT (episode_id) DO NOTHING",
        )
        .bind(episode_id)
        .bind(podcast_id)
        .bind(priority)
        .bind(sort_rank)
        .bind(now)
        .bind(origin.as_str())
        .bind(requested_by)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn promote(&self, episode_id: Uuid, priority: i16) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE analysis_jobs SET priority = $2
             WHERE episode_id = $1 AND status = 'queued' AND priority > $2",
        )
        .bind(episode_id)
        .bind(priority)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn claim_next(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
        max_priority: i16,
        excluded_users: &[Uuid],
    ) -> Result<Option<AnalysisJob>> {
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        sqlx::query(
            "UPDATE analysis_jobs
             SET status = 'failed', reason = 'crashed', lease_until = NULL, updated_at = $1
             WHERE status = 'running' AND lease_until < $1 AND attempts >= $2",
        )
        .bind(now)
        .bind(ANALYSIS_MAX_ATTEMPTS)
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?;
        // Jobs charged to an excluded (capped) user wait, unless promoted to
        // playing. `<> ALL` of an empty array holds for every row.
        let row: Option<JobRow> = sqlx::query_as(concat!(
            "UPDATE analysis_jobs
             SET status = 'running', lease_until = $2, attempts = attempts + 1, updated_at = $1
             WHERE episode_id = (
                 SELECT episode_id FROM analysis_jobs
                 WHERE priority <= $3
                   AND ((status = 'queued' AND not_before <= $1)
                        OR (status = 'running' AND lease_until < $1))
                   AND (priority = $4 OR requested_by IS NULL
                        OR requested_by <> ALL($5::uuid[]))
                 ORDER BY priority, sort_rank DESC, enqueued_at, episode_id
                 LIMIT 1
                 FOR UPDATE SKIP LOCKED)
             RETURNING ",
            job_cols!()
        ))
        .bind(now)
        .bind(lease_until)
        .bind(max_priority)
        .bind(PRIORITY_PLAYING)
        .bind(excluded_users)
        .fetch_optional(&mut *tx)
        .await
        .map_err(pg_err)?;
        tx.commit().await.map_err(pg_err)?;
        row.map(TryInto::try_into).transpose()
    }

    async fn renew_lease(
        &self,
        episode_id: Uuid,
        claimed_attempts: i32,
        lease_until: DateTime<Utc>,
    ) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE analysis_jobs SET lease_until = $3
             WHERE episode_id = $1 AND status = 'running' AND attempts = $2",
        )
        .bind(episode_id)
        .bind(claimed_attempts)
        .bind(lease_until)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn job_is_current(&self, episode_id: Uuid, claimed_attempts: i32) -> Result<bool> {
        let (current,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM analysis_jobs
                            WHERE episode_id = $1 AND status = 'running' AND attempts = $2)",
        )
        .bind(episode_id)
        .bind(claimed_attempts)
        .fetch_one(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(current)
    }

    async fn finish_job(
        &self,
        episode_id: Uuid,
        claimed_attempts: i32,
        outcome: &JobOutcome,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE analysis_jobs
             SET status = $3, reason = $4, not_before = COALESCE($5, not_before),
                 lease_until = NULL,
                 analysed_duration_ms = COALESCE($6, analysed_duration_ms), updated_at = $7,
                 requested_by = CASE WHEN $8 THEN NULL ELSE requested_by END
             WHERE episode_id = $1 AND status = 'running' AND attempts = $2",
        )
        .bind(episode_id)
        .bind(claimed_attempts)
        .bind(outcome.status.as_str())
        .bind(&outcome.reason)
        .bind(outcome.not_before)
        .bind(outcome.analysed_duration_ms)
        .bind(now)
        .bind(outcome_is_terminal(outcome.status))
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn delete_job(&self, episode_id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM analysis_jobs WHERE episode_id = $1")
            .bind(episode_id)
            .execute(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(())
    }

    async fn job_for_episode(&self, episode_id: Uuid) -> Result<Option<AnalysisJob>> {
        let row: Option<JobRow> = sqlx::query_as(concat!(
            "SELECT ",
            job_cols!(),
            " FROM analysis_jobs WHERE episode_id = $1"
        ))
        .bind(episode_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        row.map(TryInto::try_into).transpose()
    }

    async fn reset_running(&self, now: DateTime<Utc>) -> Result<u64> {
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        let crashed = sqlx::query(
            "UPDATE analysis_jobs
             SET status = 'failed', reason = 'crashed', lease_until = NULL, updated_at = $1
             WHERE status = 'running' AND attempts >= $2",
        )
        .bind(now)
        .bind(ANALYSIS_MAX_ATTEMPTS)
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?
        .rows_affected();
        let requeued = sqlx::query(
            "UPDATE analysis_jobs SET status = 'queued', lease_until = NULL, updated_at = $1
             WHERE status = 'running'",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?
        .rows_affected();
        tx.commit().await.map_err(pg_err)?;
        Ok(crashed + requeued)
    }

    async fn requeue_outdated(&self, version: i16, now: DateTime<Utc>) -> Result<u64> {
        let result = sqlx::query(
            "UPDATE analysis_jobs
             SET status = 'queued', priority = $2, sort_rank = 0, attempts = 0, reason = NULL,
                 not_before = $3, lease_until = NULL, updated_at = $3,
                 origin = 'requeue', requested_by = NULL
             WHERE status = 'done'
               AND (EXISTS (SELECT 1 FROM episode_fingerprints f
                            WHERE f.episode_id = analysis_jobs.episode_id AND f.algo_version < $1)
                    OR EXISTS (SELECT 1 FROM episode_segments s
                               WHERE s.episode_id = analysis_jobs.episode_id
                                 AND s.algo_version < $1))",
        )
        .bind(version)
        .bind(PRIORITY_LOW)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(result.rows_affected())
    }

    async fn jobs_for_episodes(&self, episode_ids: &[Uuid]) -> Result<Vec<AnalysisJob>> {
        if episode_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<JobRow> = sqlx::query_as(concat!(
            "SELECT ",
            job_cols!(),
            " FROM analysis_jobs WHERE episode_id = ANY($1)"
        ))
        .bind(episode_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    async fn queued_requests_for(&self, user_id: Uuid) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM analysis_jobs WHERE status = 'queued' AND requested_by = $1",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(n)
    }

    async fn queued_or_running_for_podcast(&self, podcast_id: Uuid) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM analysis_jobs
             WHERE podcast_id = $1 AND status IN ('queued', 'running')",
        )
        .bind(podcast_id)
        .fetch_one(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(n)
    }

    // --- daily byte ledger ---

    async fn add_usage(&self, day: NaiveDate, bytes: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO analysis_usage (day, bytes) VALUES ($1, $2)
             ON CONFLICT (day) DO UPDATE SET bytes = analysis_usage.bytes + EXCLUDED.bytes",
        )
        .bind(day)
        .bind(bytes)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn usage_for(&self, day: NaiveDate) -> Result<i64> {
        let row: Option<(i64,)> = sqlx::query_as("SELECT bytes FROM analysis_usage WHERE day = $1")
            .bind(day)
            .fetch_optional(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(row.map_or(0, |(b,)| b))
    }

    // --- scheduling ---

    async fn subscribed_podcasts(&self) -> Result<Vec<(Uuid, i64)>> {
        sqlx::query_as(
            "SELECT id, subscribers FROM podcasts WHERE subscribers > 0
             ORDER BY subscribers DESC, id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)
    }

    async fn fingerprinted_podcasts(&self) -> Result<Vec<Uuid>> {
        let rows: Vec<(Uuid,)> = sqlx::query_as(
            "SELECT DISTINCT podcast_id FROM episode_fingerprints ORDER BY podcast_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    async fn analysis_started_at(&self, podcast_id: Uuid) -> Result<Option<DateTime<Utc>>> {
        let row: Option<(DateTime<Utc>,)> =
            sqlx::query_as("SELECT started_at FROM analysis_podcasts WHERE podcast_id = $1")
                .bind(podcast_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(pg_err)?;
        Ok(row.map(|(t,)| t))
    }

    async fn mark_analysis_started(&self, podcast_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        sqlx::query(
            "INSERT INTO analysis_podcasts (podcast_id, started_at) VALUES ($1, $2)
             ON CONFLICT (podcast_id) DO NOTHING",
        )
        .bind(podcast_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn episodes_after(
        &self,
        podcast_id: Uuid,
        episode_id: Uuid,
        limit: i64,
    ) -> Result<Vec<EpisodeCandidate>> {
        // The reverse of `newest_order!()` among dated episodes, starting just
        // above the given one; an undated one matches nothing (`t.released`).
        let sql = format!(
            "SELECT e.id, e.mimetype,
                    (SELECT eu.url FROM episode_urls eu WHERE eu.episode_id = e.id
                     ORDER BY eu.\"order\" LIMIT 1) AS url
             FROM episodes e JOIN episodes t ON t.id = $1
             WHERE e.podcast_id = $2 AND e.released IS NOT NULL AND t.released IS NOT NULL
               AND {from_feed}
               AND (e.released, e.created_at, e.id) > (t.released, t.created_at, t.id)
             ORDER BY e.released, e.created_at, e.id
             LIMIT $3",
            from_feed = crate::FROM_FEED_SQL
        );
        let rows =
            sqlx::query_as::<_, (Uuid, Option<String>, Option<String>)>(sqlx::AssertSqlSafe(sql))
                .bind(episode_id)
                .bind(podcast_id)
                .bind(limit.max(0))
                .fetch_all(&self.pool)
                .await
                .map_err(pg_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, mimetype, url)| EpisodeCandidate { id, mimetype, url })
            .collect())
    }

    async fn episode_candidates(
        &self,
        podcast_id: Uuid,
        created_after: Option<DateTime<Utc>>,
        without_job: bool,
        limit: i64,
    ) -> Result<Vec<EpisodeCandidate>> {
        let mut sql = String::from(
            "SELECT e.id, e.mimetype,
                    (SELECT eu.url FROM episode_urls eu WHERE eu.episode_id = e.id
                     ORDER BY eu.\"order\" LIMIT 1) AS url
             FROM episodes e
             WHERE e.podcast_id = $1",
        );
        // Only episodes from a feed read (same rule as `analysis::from_feed`).
        sql.push_str(" AND ");
        sql.push_str(crate::FROM_FEED_SQL);
        if created_after.is_some() {
            sql.push_str(" AND e.created_at > $3");
        }
        if without_job {
            sql.push_str(
                " AND NOT EXISTS (SELECT 1 FROM analysis_jobs j WHERE j.episode_id = e.id)",
            );
        }
        sql.push_str(concat!(" ORDER BY ", newest_order!(), " LIMIT $2"));
        let mut q =
            sqlx::query_as::<_, (Uuid, Option<String>, Option<String>)>(sqlx::AssertSqlSafe(sql))
                .bind(podcast_id)
                .bind(limit.max(0));
        if let Some(after) = created_after {
            q = q.bind(after);
        }
        let rows = q.fetch_all(&self.pool).await.map_err(pg_err)?;
        Ok(rows
            .into_iter()
            .map(|(id, mimetype, url)| EpisodeCandidate { id, mimetype, url })
            .collect())
    }

    async fn drop_queued_for_unsubscribed(&self) -> Result<u64> {
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        let jobs = sqlx::query(
            "DELETE FROM analysis_jobs
             WHERE status = 'queued'
               AND podcast_id IN (SELECT id FROM podcasts WHERE subscribers = 0)",
        )
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?
        .rows_affected();
        sqlx::query(
            "DELETE FROM analysis_podcasts
             WHERE podcast_id IN (SELECT id FROM podcasts WHERE subscribers = 0)",
        )
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?;
        tx.commit().await.map_err(pg_err)?;
        Ok(jobs)
    }

    // --- fingerprints ---

    async fn peer_fingerprints(
        &self,
        podcast_id: Uuid,
        episode_id: Uuid,
        limit: i64,
    ) -> Result<Vec<FingerprintMeta>> {
        // Nearest by release date to the episode `t`; with `t` undated (or
        // unknown) the distance is 0 for all, which leaves the newest order.
        let rows: Vec<FingerprintRow> = sqlx::query_as(concat!(
            "SELECT f.id, f.episode_id, f.podcast_id, f.private, f.algo_version, f.duration_ms
             FROM episode_fingerprints f
             JOIN episodes e ON e.id = f.episode_id
             LEFT JOIN episodes t ON t.id = $2
             WHERE f.podcast_id = $1 AND f.episode_id <> $2
             ORDER BY (e.released IS NULL),
                      CASE WHEN t.released IS NULL THEN 0
                           ELSE abs(extract(epoch FROM e.released - t.released)) END,
                      ",
            newest_order!(),
            "
             LIMIT $3"
        ))
        .bind(podcast_id)
        .bind(episode_id)
        .bind(limit.max(0))
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn touch_fingerprints(&self, ids: &[i64], now: DateTime<Utc>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        sqlx::query("UPDATE episode_fingerprints SET last_used_at = $2 WHERE id = ANY($1)")
            .bind(ids)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(())
    }

    async fn store_fingerprint(
        &self,
        fp: &NewFingerprint,
        postings: &[(i64, i32)],
        claimed_attempts: i32,
        now: DateTime<Utc>,
    ) -> Result<Option<StoredFingerprint>> {
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        // Lock the job row: a concurrent purge or reclaim waits for this
        // transaction instead of interleaving with it.
        let current: Option<(i32,)> = sqlx::query_as(
            "SELECT attempts FROM analysis_jobs
             WHERE episode_id = $1 AND status = 'running' AND attempts = $2
             FOR UPDATE",
        )
        .bind(fp.episode_id)
        .bind(claimed_attempts)
        .fetch_optional(&mut *tx)
        .await
        .map_err(pg_err)?;
        if current.is_none() {
            tx.rollback().await.map_err(pg_err)?;
            return Ok(None);
        }
        // The replaced fingerprint takes its matches with it.
        let old_partners: Vec<(i64,)> = sqlx::query_as(
            "SELECT m.fp_b FROM fingerprint_matches m
             JOIN episode_fingerprints f ON f.id = m.fp_a WHERE f.episode_id = $1
             UNION
             SELECT m.fp_a FROM fingerprint_matches m
             JOIN episode_fingerprints f ON f.id = m.fp_b WHERE f.episode_id = $1",
        )
        .bind(fp.episode_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(pg_err)?;
        sqlx::query("DELETE FROM episode_fingerprints WHERE episode_id = $1")
            .bind(fp.episode_id)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        let (fp_id,): (i64,) = sqlx::query_as(
            "INSERT INTO episode_fingerprints
                 (episode_id, podcast_id, private, algo_version, duration_ms, content_length,
                  etag, fingerprint, energy, analysed_at, last_used_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10)
             RETURNING id",
        )
        .bind(fp.episode_id)
        .bind(fp.podcast_id)
        .bind(fp.private)
        .bind(fp.algo_version)
        .bind(fp.duration_ms)
        .bind(fp.content_length)
        .bind(&fp.etag)
        .bind(&fp.fingerprint)
        .bind(&fp.energy)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(pg_err)?;
        for chunk in postings.chunks(ANALYSIS_BATCH) {
            let keys: Vec<i64> = chunk.iter().map(|&(k, _)| k).collect();
            let items: Vec<i32> = chunk.iter().map(|&(_, i)| i).collect();
            sqlx::query(
                "INSERT INTO fingerprint_postings (key, fp_id, item)
                 SELECT k, $1, i FROM UNNEST($2::BIGINT[], $3::INTEGER[]) AS t(k, i)
                 ON CONFLICT DO NOTHING",
            )
            .bind(fp_id)
            .bind(keys)
            .bind(items)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        }
        tx.commit().await.map_err(pg_err)?;
        Ok(Some(StoredFingerprint {
            id: fp_id,
            old_partners: old_partners.into_iter().map(|(id,)| id).collect(),
        }))
    }

    async fn fingerprints_for_podcast(&self, podcast_id: Uuid) -> Result<Vec<FingerprintMeta>> {
        let rows: Vec<FingerprintRow> = sqlx::query_as(concat!(
            "SELECT f.id, f.episode_id, f.podcast_id, f.private, f.algo_version, f.duration_ms
             FROM episode_fingerprints f JOIN episodes e ON e.id = f.episode_id
             WHERE f.podcast_id = $1
             ORDER BY ",
            newest_order!()
        ))
        .bind(podcast_id)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn load_fingerprint(&self, fp_id: i64) -> Result<Option<FingerprintData>> {
        let row: Option<(i64, Uuid, Uuid, bool, i16, i64, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT id, episode_id, podcast_id, private, algo_version, duration_ms,
                    fingerprint, energy
             FROM episode_fingerprints WHERE id = $1",
        )
        .bind(fp_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(row.map(
            |(
                id,
                episode_id,
                podcast_id,
                private,
                algo_version,
                duration_ms,
                fingerprint,
                energy,
            )| {
                FingerprintData {
                    meta: FingerprintMeta {
                        id,
                        episode_id,
                        podcast_id,
                        private,
                        algo_version,
                        duration_ms,
                    },
                    fingerprint,
                    energy,
                }
            },
        ))
    }

    async fn lookup_postings(
        &self,
        keys: &[i64],
        exclude_podcast: Uuid,
        cutoff: i64,
    ) -> Result<Vec<Posting>> {
        // Each key sits in exactly one batch, so the per-key cutoff holds.
        let mut keys = keys.to_vec();
        keys.sort_unstable();
        keys.dedup();
        let mut out = Vec::new();
        for chunk in keys.chunks(ANALYSIS_BATCH) {
            let rows: Vec<(i64, i64, i32, Uuid)> = sqlx::query_as(
                "WITH eligible AS (
                     SELECT p.key, p.fp_id, p.item, f.podcast_id
                     FROM fingerprint_postings p
                     JOIN episode_fingerprints f ON f.id = p.fp_id
                     WHERE p.key = ANY($1) AND f.podcast_id <> $2 AND NOT f.private
                 ), rare AS (
                     SELECT key FROM eligible GROUP BY key HAVING COUNT(*) <= $3
                 )
                 SELECT el.key, el.fp_id, el.item, el.podcast_id
                 FROM eligible el JOIN rare r ON r.key = el.key
                 ORDER BY el.key, el.fp_id, el.item",
            )
            .bind(chunk)
            .bind(exclude_podcast)
            .bind(cutoff)
            .fetch_all(&self.pool)
            .await
            .map_err(pg_err)?;
            out.extend(
                rows.into_iter()
                    .map(|(key, fp_id, item, podcast_id)| Posting {
                        key,
                        fp_id,
                        item,
                        podcast_id,
                    }),
            );
        }
        Ok(out)
    }

    async fn replace_matches(&self, fp_id: i64, matches: &[FingerprintMatch]) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        sqlx::query("DELETE FROM fingerprint_matches WHERE fp_a = $1 OR fp_b = $1")
            .bind(fp_id)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        for m in matches {
            sqlx::query(
                "INSERT INTO fingerprint_matches (fp_a, fp_b, a_start, a_end, b_start, b_end)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(m.fp_a)
            .bind(m.fp_b)
            .bind(m.a_start)
            .bind(m.a_end)
            .bind(m.b_start)
            .bind(m.b_end)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        }
        tx.commit().await.map_err(pg_err)?;
        Ok(())
    }

    async fn matches_for(&self, fp_id: i64) -> Result<Vec<MatchView>> {
        // Each side's run start, end and other fingerprint, plus where the run
        // starts on the other side and that side's duration (last, so
        // `ORDER BY 1, 2, 3` is unchanged).
        let rows: Vec<(i32, i32, i64, Uuid, Uuid, bool, i32, i64)> = sqlx::query_as(
            "SELECT m.a_start, m.a_end, m.fp_b, f.episode_id, f.podcast_id, f.private, m.b_start, f.duration_ms
             FROM fingerprint_matches m JOIN episode_fingerprints f ON f.id = m.fp_b
             WHERE m.fp_a = $1
             UNION ALL
             SELECT m.b_start, m.b_end, m.fp_a, f.episode_id, f.podcast_id, f.private, m.a_start, f.duration_ms
             FROM fingerprint_matches m JOIN episode_fingerprints f ON f.id = m.fp_a
             WHERE m.fp_b = $1
             ORDER BY 1, 2, 3",
        )
        .bind(fp_id)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    start,
                    end,
                    other_fp,
                    other_episode,
                    other_podcast,
                    other_private,
                    other_start,
                    other_duration_ms,
                )| {
                    MatchView {
                        start,
                        end,
                        other_start,
                        other_fp,
                        other_episode,
                        other_podcast,
                        other_private,
                        other_duration_ms,
                    }
                },
            )
            .collect())
    }

    async fn prune_fingerprints(
        &self,
        podcast_id: Option<Uuid>,
        keep: i64,
        max: i64,
        unused_before: DateTime<Utc>,
    ) -> Result<(Vec<i64>, Vec<i64>)> {
        let keep = keep.max(0);
        // Within each podcast: the newest `keep` by release order (`rn`) stay;
        // of the older ones, the `max - keep` most recently used (`lru`) stay
        // unless unused since `unused_before`.
        let podcast_filter = if podcast_id.is_some() {
            "WHERE f.podcast_id = $4"
        } else {
            ""
        };
        let sql = format!(
            "WITH ranked AS (
                 SELECT f.id, f.podcast_id, f.last_used_at,
                        ROW_NUMBER() OVER (PARTITION BY f.podcast_id ORDER BY {newest}) AS rn
                 FROM episode_fingerprints f JOIN episodes e ON e.id = f.episode_id
                 {podcast_filter}
             ), older AS (
                 SELECT id, last_used_at,
                        ROW_NUMBER() OVER (PARTITION BY podcast_id
                                           ORDER BY last_used_at DESC NULLS LAST, id DESC) AS lru
                 FROM ranked WHERE rn > $1
             )
             SELECT id FROM older WHERE lru > $2 OR last_used_at < $3
             ORDER BY id",
            newest = newest_order!()
        );
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        let mut q = sqlx::query_as::<_, (i64,)>(sqlx::AssertSqlSafe(sql))
            .bind(keep)
            .bind((max - keep).max(0))
            .bind(unused_before);
        if let Some(p) = podcast_id {
            q = q.bind(p);
        }
        let doomed = q.fetch_all(&mut *tx).await.map_err(pg_err)?;
        let doomed: Vec<i64> = doomed.into_iter().map(|(id,)| id).collect();
        if doomed.is_empty() {
            tx.rollback().await.map_err(pg_err)?;
            return Ok((Vec::new(), Vec::new()));
        }
        let partners: Vec<(i64,)> = sqlx::query_as(
            "SELECT DISTINCT other FROM (
                 SELECT fp_b AS other FROM fingerprint_matches WHERE fp_a = ANY($1)
                 UNION
                 SELECT fp_a FROM fingerprint_matches WHERE fp_b = ANY($1)
             ) t
             WHERE NOT (other = ANY($1))
             ORDER BY other",
        )
        .bind(&doomed)
        .fetch_all(&mut *tx)
        .await
        .map_err(pg_err)?;
        sqlx::query("DELETE FROM episode_fingerprints WHERE id = ANY($1)")
            .bind(&doomed)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        tx.commit().await.map_err(pg_err)?;
        Ok((doomed, partners.into_iter().map(|(id,)| id).collect()))
    }

    // --- admin ---

    async fn stats(&self, day: NaiveDate, recent_errors: i64) -> Result<AnalysisStats> {
        let mut stats = AnalysisStats::default();
        let jobs: Vec<(String, i64)> =
            sqlx::query_as("SELECT status, COUNT(*) FROM analysis_jobs GROUP BY status")
                .fetch_all(&self.pool)
                .await
                .map_err(pg_err)?;
        for (status, n) in jobs {
            match JobStatus::parse(&status) {
                Some(JobStatus::Queued) => stats.queued = n,
                Some(JobStatus::Running) => stats.running = n,
                Some(JobStatus::Done) => stats.done = n,
                Some(JobStatus::Failed) => stats.failed = n,
                Some(JobStatus::Unsupported) => stats.unsupported = n,
                None => {}
            }
        }
        let kinds: Vec<(String, i64)> =
            sqlx::query_as("SELECT kind, COUNT(*) FROM episode_segments GROUP BY kind")
                .fetch_all(&self.pool)
                .await
                .map_err(pg_err)?;
        for (kind, n) in kinds {
            match SegmentKind::parse(&kind) {
                Some(SegmentKind::Intro) => stats.intro = n,
                Some(SegmentKind::Outro) => stats.outro = n,
                Some(SegmentKind::Ad) => stats.ad = n,
                Some(SegmentKind::Unknown) => stats.unknown = n,
                None => {}
            }
        }
        stats.bytes_today = repo::AnalysisRepo::usage_for(self, day).await?;
        // Titles only, never URLs: a title that is one of the item's URLs
        // (episodes created from an action upload) is blanked.
        let errors: Vec<(String, String, String, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT CASE WHEN EXISTS (SELECT 1 FROM episode_urls eu
                                      WHERE eu.episode_id = e.id AND eu.url = e.title)
                         THEN '' ELSE e.title END,
                    CASE WHEN EXISTS (SELECT 1 FROM podcast_urls pu
                                      WHERE pu.podcast_id = p.id AND pu.url = p.title)
                         THEN '' ELSE p.title END,
                    j.status, COALESCE(j.reason, ''), j.updated_at
             FROM analysis_jobs j
             JOIN episodes e ON e.id = j.episode_id
             JOIN podcasts p ON p.id = j.podcast_id
             WHERE j.status IN ('failed', 'unsupported')
             ORDER BY j.updated_at DESC, j.episode_id DESC
             LIMIT $1",
        )
        .bind(recent_errors.max(0))
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        stats.recent_errors = errors
            .into_iter()
            .map(
                |(episode_title, podcast_title, status, reason, updated_at)| {
                    Ok(AnalysisError {
                        episode_title,
                        podcast_title,
                        status: parse_job_status(&status)?,
                        reason,
                        updated_at,
                    })
                },
            )
            .collect::<Result<_>>()?;
        Ok(stats)
    }

    async fn requeue(&self, podcast_id: Option<Uuid>, now: DateTime<Utc>) -> Result<u64> {
        let mut sql = String::from(
            "UPDATE analysis_jobs
             SET status = 'queued', priority = $2,
                 sort_rank = COALESCE((SELECT p.subscribers FROM podcasts p
                                       WHERE p.id = analysis_jobs.podcast_id), 0),
                 attempts = 0, reason = NULL, not_before = $1, lease_until = NULL, updated_at = $1,
                 origin = 'requeue', requested_by = NULL
             WHERE ((status = 'done'
                     AND EXISTS (SELECT 1 FROM episode_fingerprints f
                                 WHERE f.episode_id = analysis_jobs.episode_id))
                    OR status IN ('failed', 'unsupported'))",
        );
        if podcast_id.is_some() {
            sql.push_str(" AND podcast_id = $3");
        }
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(now)
            .bind(PRIORITY_BACKFILL);
        if let Some(p) = podcast_id {
            q = q.bind(p);
        }
        let result = q.execute(&self.pool).await.map_err(pg_err)?;
        Ok(result.rows_affected())
    }

    async fn purge(&self, podcast_id: Option<Uuid>) -> Result<u64> {
        // Jobs go first: deleting a job row waits for a `store_fingerprint`
        // holding its lock, so the fingerprint delete below sees that commit.
        let (count_sql, deletes): (&str, [&str; 4]) = match podcast_id {
            Some(_) => (
                "SELECT COUNT(*) FROM (
                     SELECT episode_id FROM analysis_jobs WHERE podcast_id = $1
                     UNION SELECT episode_id FROM episode_fingerprints WHERE podcast_id = $1
                     UNION SELECT s.episode_id FROM episode_segments s
                           JOIN episodes e ON e.id = s.episode_id WHERE e.podcast_id = $1
                 ) t",
                [
                    "DELETE FROM analysis_jobs WHERE podcast_id = $1",
                    "DELETE FROM episode_segments
                     WHERE episode_id IN (SELECT id FROM episodes WHERE podcast_id = $1)",
                    "DELETE FROM episode_fingerprints WHERE podcast_id = $1",
                    "DELETE FROM analysis_podcasts WHERE podcast_id = $1",
                ],
            ),
            None => (
                "SELECT COUNT(*) FROM (
                     SELECT episode_id FROM analysis_jobs
                     UNION SELECT episode_id FROM episode_fingerprints
                     UNION SELECT episode_id FROM episode_segments
                 ) t",
                [
                    "DELETE FROM analysis_jobs",
                    "DELETE FROM episode_segments",
                    "DELETE FROM episode_fingerprints",
                    "DELETE FROM analysis_podcasts",
                ],
            ),
        };
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        let mut q = sqlx::query_as::<_, (i64,)>(count_sql);
        if let Some(p) = podcast_id {
            q = q.bind(p);
        }
        let (affected,) = q.fetch_one(&mut *tx).await.map_err(pg_err)?;
        for sql in deletes {
            let mut q = sqlx::query(sql);
            if let Some(p) = podcast_id {
                q = q.bind(p);
            }
            q.execute(&mut *tx).await.map_err(pg_err)?;
        }
        tx.commit().await.map_err(pg_err)?;
        Ok(u64::try_from(affected).unwrap_or(0))
    }
}

impl repo::SegmentRepo for PgRepo {
    async fn replace_for_episode(
        &self,
        episode_id: Uuid,
        segments: &[EpisodeSegment],
    ) -> Result<()> {
        let ids: Vec<Uuid> = segments.iter().map(|s| s.id).collect();
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        // Segments that are gone take their reports with them (cascade).
        sqlx::query("DELETE FROM episode_segments WHERE episode_id = $1 AND id <> ALL($2)")
            .bind(episode_id)
            .bind(&ids)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        for s in segments {
            // A reused id keeps its row and reports; `created_at` is the
            // caller's (moved to now on a relabel, for `since` syncs).
            let updated = sqlx::query(
                "UPDATE episode_segments
                 SET start_ms = $1, end_ms = $2, kind = $3, confidence = $4, algo_version = $5,
                     created_at = $8
                 WHERE id = $6 AND episode_id = $7",
            )
            .bind(s.start_ms)
            .bind(s.end_ms)
            .bind(s.kind.as_str())
            .bind(s.confidence)
            .bind(s.algo_version)
            .bind(s.id)
            .bind(episode_id)
            .bind(s.created_at)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?
            .rows_affected();
            if updated > 0 {
                continue;
            }
            sqlx::query(
                "INSERT INTO episode_segments
                     (id, episode_id, start_ms, end_ms, kind, confidence, algo_version, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(s.id)
            .bind(episode_id)
            .bind(s.start_ms)
            .bind(s.end_ms)
            .bind(s.kind.as_str())
            .bind(s.confidence)
            .bind(s.algo_version)
            .bind(s.created_at)
            .execute(&mut *tx)
            .await
            .map_err(pg_err)?;
        }
        tx.commit().await.map_err(pg_err)?;
        Ok(())
    }

    async fn list_for_episode(&self, episode_id: Uuid) -> Result<Vec<EpisodeSegment>> {
        let rows: Vec<SegmentRow> = sqlx::query_as(
            "SELECT id, episode_id, start_ms, end_ms, kind, confidence, algo_version, created_at
             FROM episode_segments WHERE episode_id = $1
             ORDER BY start_ms, end_ms, id",
        )
        .bind(episode_id)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    async fn segment_counts(&self, episode_ids: &[Uuid]) -> Result<HashMap<Uuid, i64>> {
        if episode_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT episode_id, COUNT(*) FROM episode_segments
             WHERE episode_id = ANY($1)
             GROUP BY episode_id",
        )
        .bind(episode_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows.into_iter().collect())
    }

    async fn podcast_cuts(&self, podcast_id: Uuid, user_id: Uuid) -> Result<PodcastCuts> {
        let from_feed = crate::FROM_FEED_SQL;
        let counts_sql = format!(
            "SELECT
               (SELECT COUNT(*) FROM episodes e WHERE e.podcast_id = $1 AND {from_feed}),
               (SELECT COUNT(*) FROM analysis_jobs j JOIN episodes e ON e.id = j.episode_id
                 WHERE j.podcast_id = $1 AND j.status = 'done' AND {from_feed}),
               (SELECT CAST(COALESCE(SUM(j.analysed_duration_ms), 0) AS BIGINT)
                  FROM analysis_jobs j JOIN episodes e ON e.id = j.episode_id
                 WHERE j.podcast_id = $1 AND j.status = 'done' AND {from_feed})"
        );
        let counts: (i64, i64, i64) = sqlx::query_as(sqlx::AssertSqlSafe(counts_sql))
            .bind(podcast_id)
            .fetch_one(&self.pool)
            .await
            .map_err(pg_err)?;
        let kinds_sql = format!(
            "SELECT s.kind, COUNT(*), CAST(COALESCE(SUM(s.end_ms - s.start_ms), 0) AS BIGINT)
               FROM episode_segments s
               JOIN analysis_jobs j ON j.episode_id = s.episode_id
               JOIN episodes e ON e.id = s.episode_id
              WHERE j.podcast_id = $1 AND j.status = 'done' AND {from_feed}
                AND NOT EXISTS (SELECT 1 FROM segment_reports r
                                WHERE r.segment_id = s.id AND r.user_id = $2)
                AND NOT {suppressed}
              GROUP BY s.kind",
            suppressed = suppressed_sql!()
        );
        let kinds: Vec<(String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(kinds_sql))
            .bind(podcast_id)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(crate::tally_cuts(counts, kinds))
    }

    async fn cut_rows(&self, episode_ids: &[Uuid], user_id: Uuid) -> Result<Vec<CutRow>> {
        if episode_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<(Uuid, Option<i64>, i64, i64, String, bool, bool)> = sqlx::query_as(concat!(
            "SELECT s.episode_id, j.analysed_duration_ms, s.start_ms, s.end_ms, s.kind,
                        EXISTS (SELECT 1 FROM segment_reports r
                                WHERE r.segment_id = s.id AND r.user_id = $1),
                        ",
            suppressed_sql!(),
            "
                   FROM episode_segments s
                   LEFT JOIN analysis_jobs j ON j.episode_id = s.episode_id
                  WHERE s.episode_id = ANY($2)
                  ORDER BY s.episode_id, s.start_ms, s.end_ms, s.id"
        ))
        .bind(user_id)
        .bind(episode_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        rows.into_iter()
            .map(
                |(
                    episode_id,
                    analysed_duration_ms,
                    start_ms,
                    end_ms,
                    kind,
                    reported_by_me,
                    suppressed,
                )| {
                    Ok(CutRow {
                        episode_id,
                        analysed_duration_ms,
                        start_ms,
                        end_ms,
                        kind: parse_segment_kind(&kind)?,
                        reported_by_me,
                        suppressed,
                    })
                },
            )
            .collect()
    }

    async fn analysed_count(&self, podcast_id: Uuid) -> Result<i64> {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM episode_fingerprints WHERE podcast_id = $1")
                .bind(podcast_id)
                .fetch_one(&self.pool)
                .await
                .map_err(pg_err)?;
        Ok(n)
    }

    // --- reports ---

    async fn add_report(
        &self,
        segment_id: Uuid,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let result = sqlx::query(
            "INSERT INTO segment_reports (segment_id, user_id, created_at) VALUES ($1, $2, $3)
             ON CONFLICT (segment_id, user_id) DO NOTHING",
        )
        .bind(segment_id)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(result.rows_affected() > 0)
    }

    async fn remove_report(&self, segment_id: Uuid, user_id: Uuid) -> Result<bool> {
        let result =
            sqlx::query("DELETE FROM segment_reports WHERE segment_id = $1 AND user_id = $2")
                .bind(segment_id)
                .bind(user_id)
                .execute(&self.pool)
                .await
                .map_err(pg_err)?;
        Ok(result.rows_affected() > 0)
    }

    async fn find_segment(&self, segment_id: Uuid) -> Result<Option<EpisodeSegment>> {
        let row: Option<SegmentRow> = sqlx::query_as(
            "SELECT id, episode_id, start_ms, end_ms, kind, confidence, algo_version, created_at
             FROM episode_segments WHERE id = $1",
        )
        .bind(segment_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        row.map(TryInto::try_into).transpose()
    }

    async fn report_states(
        &self,
        episode_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<(Uuid, bool, bool)>> {
        let rows: Vec<(Uuid, bool, bool)> = sqlx::query_as(concat!(
            "SELECT s.id,
                    EXISTS (SELECT 1 FROM segment_reports r
                            WHERE r.segment_id = s.id AND r.user_id = $1),
                    ",
            suppressed_sql!(),
            "
             FROM episode_segments s WHERE s.episode_id = $2
             ORDER BY s.start_ms, s.end_ms, s.id"
        ))
        .bind(user_id)
        .bind(episode_id)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows)
    }

    async fn recent_reports(&self, limit: i64) -> Result<Vec<ReportedSegment>> {
        let rows: Vec<(String, String, String, i64, i64, i64, bool, DateTime<Utc>)> =
            sqlx::query_as(concat!(recent_reports_sql!(), " LIMIT $1"))
                .bind(limit.max(0))
                .fetch_all(&self.pool)
                .await
                .map_err(pg_err)?;
        rows.into_iter()
            .map(
                |(
                    episode_title,
                    podcast_title,
                    kind,
                    start_ms,
                    end_ms,
                    reports,
                    suppressed,
                    last,
                )| {
                    Ok(ReportedSegment {
                        episode_title,
                        podcast_title,
                        kind: parse_segment_kind(&kind)?,
                        start_ms,
                        end_ms,
                        reports,
                        suppressed,
                        last_report_at: last,
                    })
                },
            )
            .collect()
    }

    async fn report_count(&self) -> Result<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM segment_reports")
            .fetch_one(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(n)
    }
}
