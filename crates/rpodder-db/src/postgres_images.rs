//! `ImageRepo` for PostgreSQL (docs/specs/image-cache.md, "Data"). The SQL
//! matches `sqlite_images.rs` apart from placeholders and timestamp binding.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{ImageRepo, Result};
use rpodder_core::types::{ImageSource, ImageUsage};

use crate::postgres::PgRepo;
use crate::{analysis_db_err, image_source_cols};

fn pg_err(e: sqlx::Error) -> AppError {
    analysis_db_err(e, "23503")
}

#[derive(sqlx::FromRow)]
struct ImageRow {
    id: Uuid,
    source_hash: String,
    state: String,
    ext: Option<String>,
    bytes: i64,
    error: Option<String>,
    attempts: i32,
    next_attempt_at: Option<DateTime<Utc>>,
    fetched_at: Option<DateTime<Utc>>,
    last_used_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

impl From<ImageRow> for ImageSource {
    fn from(r: ImageRow) -> Self {
        ImageSource {
            id: r.id,
            source_hash: r.source_hash,
            state: r.state,
            ext: r.ext,
            bytes: r.bytes,
            error: r.error,
            attempts: r.attempts,
            next_attempt_at: r.next_attempt_at,
            fetched_at: r.fetched_at,
            last_used_at: r.last_used_at,
            created_at: r.created_at,
        }
    }
}

fn rows(rows: Vec<ImageRow>) -> Result<Vec<ImageSource>> {
    Ok(rows.into_iter().map(ImageSource::from).collect())
}

impl ImageRepo for PgRepo {
    async fn image(&self, source_hash: &str) -> Result<Option<ImageSource>> {
        let row: Option<ImageRow> = sqlx::query_as(concat!(
            "SELECT ",
            image_source_cols!(),
            " FROM image_sources WHERE source_hash = $1"
        ))
        .bind(source_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(row.map(ImageSource::from))
    }

    async fn image_ready(
        &self,
        source_hash: &str,
        ext: &str,
        bytes: i64,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO image_sources (id, source_hash, state, ext, bytes, attempts,
                                        fetched_at, last_used_at, created_at)
             VALUES ($1, $2, 'ready', $3, $4, 0, $5, $6, $7)
             ON CONFLICT (source_hash) DO UPDATE
             SET state = 'ready', ext = excluded.ext, bytes = excluded.bytes, attempts = 0,
                 error = NULL, next_attempt_at = NULL, fetched_at = excluded.fetched_at,
                 last_used_at = excluded.last_used_at",
        )
        .bind(Uuid::now_v7())
        .bind(source_hash)
        .bind(ext)
        .bind(bytes)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn image_failed(
        &self,
        source_hash: &str,
        code: &str,
        next_attempt_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<i32> {
        sqlx::query_scalar(
            "INSERT INTO image_sources (id, source_hash, state, bytes, error, attempts,
                                        next_attempt_at, last_used_at, created_at)
             VALUES ($1, $2, 'failed', 0, $3, 1, $4, $5, $6)
             ON CONFLICT (source_hash) DO UPDATE
             SET state = 'failed', attempts = image_sources.attempts + 1,
                 error = excluded.error, next_attempt_at = excluded.next_attempt_at,
                 last_used_at = excluded.last_used_at
             RETURNING attempts",
        )
        .bind(Uuid::now_v7())
        .bind(source_hash)
        .bind(code)
        .bind(next_attempt_at)
        .bind(now)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(pg_err)
    }

    async fn touch_image(&self, source_hash: &str, now: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE image_sources SET last_used_at = $1 WHERE source_hash = $2")
            .bind(now)
            .bind(source_hash)
            .execute(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(())
    }

    async fn images_to_expire(
        &self,
        before: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<ImageSource>> {
        let found: Vec<ImageRow> = sqlx::query_as(concat!(
            "SELECT ",
            image_source_cols!(),
            " FROM image_sources WHERE last_used_at < $1 ORDER BY last_used_at, id LIMIT $2"
        ))
        .bind(before)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        rows(found)
    }

    async fn evictable_images(&self, limit: i64) -> Result<Vec<ImageSource>> {
        let found: Vec<ImageRow> = sqlx::query_as(concat!(
            "SELECT ",
            image_source_cols!(),
            " FROM image_sources WHERE ext IS NOT NULL ORDER BY last_used_at, id LIMIT $1"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        rows(found)
    }

    async fn delete_image(&self, source_hash: &str) -> Result<()> {
        sqlx::query("DELETE FROM image_sources WHERE source_hash = $1")
            .bind(source_hash)
            .execute(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(())
    }

    async fn image_usage(&self) -> Result<ImageUsage> {
        let (images, bytes): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(CASE WHEN state = 'ready' THEN 1 ELSE 0 END), 0)::BIGINT,
                    COALESCE(SUM(CASE WHEN ext IS NOT NULL THEN bytes ELSE 0 END), 0)::BIGINT
             FROM image_sources",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(ImageUsage { images, bytes })
    }
}
