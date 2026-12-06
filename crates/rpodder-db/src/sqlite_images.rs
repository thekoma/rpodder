//! `ImageRepo` for SQLite (docs/specs/image-cache.md, "Data"). Timestamps go
//! through [`ts`], so the `last_used_at < ?` comparisons and the
//! `ORDER BY last_used_at` sort correctly as text. The SQL matches
//! `postgres_images.rs` apart from placeholders and timestamp binding.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{ImageRepo, Result};
use rpodder_core::types::{ImageSource, ImageUsage};

use crate::image_source_cols;
use crate::sqlite::{SqliteRepo, uuid_str};
use crate::sqlite_analysis::{parse_ts, parse_uuid, sq_err, ts};

#[derive(sqlx::FromRow)]
struct ImageRow {
    id: String,
    source_hash: String,
    state: String,
    ext: Option<String>,
    bytes: i64,
    error: Option<String>,
    attempts: i32,
    next_attempt_at: Option<String>,
    fetched_at: Option<String>,
    last_used_at: String,
    created_at: String,
}

impl TryFrom<ImageRow> for ImageSource {
    type Error = AppError;

    fn try_from(r: ImageRow) -> Result<Self> {
        Ok(ImageSource {
            id: parse_uuid(&r.id)?,
            source_hash: r.source_hash,
            state: r.state,
            ext: r.ext,
            bytes: r.bytes,
            error: r.error,
            attempts: r.attempts,
            next_attempt_at: r.next_attempt_at.as_deref().map(parse_ts),
            fetched_at: r.fetched_at.as_deref().map(parse_ts),
            last_used_at: parse_ts(&r.last_used_at),
            created_at: parse_ts(&r.created_at),
        })
    }
}

fn rows(rows: Vec<ImageRow>) -> Result<Vec<ImageSource>> {
    rows.into_iter().map(ImageSource::try_from).collect()
}

impl ImageRepo for SqliteRepo {
    async fn image(&self, source_hash: &str) -> Result<Option<ImageSource>> {
        let row: Option<ImageRow> = sqlx::query_as(concat!(
            "SELECT ",
            image_source_cols!(),
            " FROM image_sources WHERE source_hash = ?"
        ))
        .bind(source_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(sq_err)?;
        row.map(ImageSource::try_from).transpose()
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
             VALUES (?, ?, 'ready', ?, ?, 0, ?, ?, ?)
             ON CONFLICT (source_hash) DO UPDATE
             SET state = 'ready', ext = excluded.ext, bytes = excluded.bytes, attempts = 0,
                 error = NULL, next_attempt_at = NULL, fetched_at = excluded.fetched_at,
                 last_used_at = excluded.last_used_at",
        )
        .bind(uuid_str(&Uuid::now_v7()))
        .bind(source_hash)
        .bind(ext)
        .bind(bytes)
        .bind(ts(now))
        .bind(ts(now))
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(sq_err)?;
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
             VALUES (?, ?, 'failed', 0, ?, 1, ?, ?, ?)
             ON CONFLICT (source_hash) DO UPDATE
             SET state = 'failed', attempts = image_sources.attempts + 1,
                 error = excluded.error, next_attempt_at = excluded.next_attempt_at,
                 last_used_at = excluded.last_used_at
             RETURNING attempts",
        )
        .bind(uuid_str(&Uuid::now_v7()))
        .bind(source_hash)
        .bind(code)
        .bind(ts(next_attempt_at))
        .bind(ts(now))
        .bind(ts(now))
        .fetch_one(&self.pool)
        .await
        .map_err(sq_err)
    }

    async fn touch_image(&self, source_hash: &str, now: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE image_sources SET last_used_at = ? WHERE source_hash = ?")
            .bind(ts(now))
            .bind(source_hash)
            .execute(&self.pool)
            .await
            .map_err(sq_err)?;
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
            " FROM image_sources WHERE last_used_at < ? ORDER BY last_used_at, id LIMIT ?"
        ))
        .bind(ts(before))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        rows(found)
    }

    async fn evictable_images(&self, limit: i64) -> Result<Vec<ImageSource>> {
        let found: Vec<ImageRow> = sqlx::query_as(concat!(
            "SELECT ",
            image_source_cols!(),
            " FROM image_sources WHERE ext IS NOT NULL ORDER BY last_used_at, id LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        rows(found)
    }

    async fn delete_image(&self, source_hash: &str) -> Result<()> {
        sqlx::query("DELETE FROM image_sources WHERE source_hash = ?")
            .bind(source_hash)
            .execute(&self.pool)
            .await
            .map_err(sq_err)?;
        Ok(())
    }

    async fn image_usage(&self) -> Result<ImageUsage> {
        let (images, bytes): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(SUM(CASE WHEN state = 'ready' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN ext IS NOT NULL THEN bytes ELSE 0 END), 0)
             FROM image_sources",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(ImageUsage { images, bytes })
    }
}
