//! `CopyRepo` for PostgreSQL (docs/specs/skip-segments-dai-copies.md, "Data"
//! and "Core types and repo").

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{CopyRepo, Result};
use rpodder_core::types::*;

use crate::postgres::PgRepo;
use crate::{CopyColumns, analysis_db_err, copy_from_json, copy_primary_slots, copy_to_json};

fn pg_err(e: sqlx::Error) -> AppError {
    analysis_db_err(e, "23503")
}

#[derive(sqlx::FromRow)]
struct CopyRow {
    id: Uuid,
    episode_id: Uuid,
    fingerprint_id: i64,
    duration_ms: i64,
    pieces: String,
    primary_slots: String,
    copy_slots: String,
    created_at: DateTime<Utc>,
}

impl CopyRow {
    fn into_copy(self) -> Option<EpisodeCopy> {
        copy_from_json(&CopyColumns {
            id: self.id,
            episode_id: self.episode_id,
            fingerprint_id: self.fingerprint_id,
            duration_ms: self.duration_ms,
            pieces: &self.pieces,
            primary_slots: &self.primary_slots,
            copy_slots: &self.copy_slots,
            created_at: self.created_at,
        })
    }
}

impl CopyRepo for PgRepo {
    async fn store_copy(&self, copy: &NewCopy, now: DateTime<Utc>) -> Result<Option<StoredCopy>> {
        let (pieces, primary_slots, copy_slots) = copy_to_json(copy)?;
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        // Locking the fingerprint row serialises stores for one episode and
        // makes a concurrent re-analysis wait for this transaction.
        let exists: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM episode_fingerprints WHERE id = $1 FOR UPDATE")
                .bind(copy.fingerprint_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(pg_err)?;
        if exists.is_none() {
            tx.rollback().await.map_err(pg_err)?;
            return Ok(None);
        }
        let old: Vec<(Uuid, i64, String)> = sqlx::query_as(
            "SELECT id, duration_ms, primary_slots FROM episode_copies WHERE episode_id = $1",
        )
        .bind(copy.episode_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(pg_err)?;
        let mut removed_slots = false;
        for (id, duration_ms, slots) in &old {
            if (duration_ms - copy.duration_ms).abs() <= COPY_TOLERANCE_MS {
                let had_slots = !copy_primary_slots(slots).is_empty();
                // A listener's copy never replaces the server's own.
                if had_slots && copy.primary_slots.is_empty() {
                    continue;
                }
                removed_slots |= had_slots;
                sqlx::query("DELETE FROM episode_copies WHERE id = $1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(pg_err)?;
            }
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO episode_copies
                 (id, episode_id, fingerprint_id, duration_ms, pieces, primary_slots,
                  copy_slots, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(copy.episode_id)
        .bind(copy.fingerprint_id)
        .bind(copy.duration_ms)
        .bind(&pieces)
        .bind(&primary_slots)
        .bind(&copy_slots)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?;
        let evicted: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, primary_slots FROM episode_copies WHERE episode_id = $1 AND id <> $2
             ORDER BY (primary_slots <> '[]') DESC, created_at DESC, id DESC OFFSET $3",
        )
        .bind(copy.episode_id)
        .bind(id)
        .bind(MAX_COPIES_PER_EPISODE as i64 - 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(pg_err)?;
        for (evicted_id, slots) in &evicted {
            removed_slots |= !copy_primary_slots(slots).is_empty();
            sqlx::query("DELETE FROM episode_copies WHERE id = $1")
                .bind(evicted_id)
                .execute(&mut *tx)
                .await
                .map_err(pg_err)?;
        }
        tx.commit().await.map_err(pg_err)?;
        Ok(Some(StoredCopy { id, removed_slots }))
    }

    async fn copies_for_episode(&self, episode_id: Uuid) -> Result<Vec<EpisodeCopy>> {
        let rows: Vec<CopyRow> = sqlx::query_as(
            "SELECT id, episode_id, fingerprint_id, duration_ms, pieces, primary_slots,
                    copy_slots, created_at
             FROM episode_copies WHERE episode_id = $1
             ORDER BY created_at DESC, id DESC",
        )
        .bind(episode_id)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(rows.into_iter().filter_map(CopyRow::into_copy).collect())
    }

    async fn primary_slots(&self, episode_id: Uuid) -> Result<Vec<(i64, i64)>> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, primary_slots FROM episode_copies WHERE episode_id = $1
             ORDER BY created_at DESC, id DESC",
        )
        .bind(episode_id)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        let mut slots = Vec::new();
        for (id, json) in rows {
            match serde_json::from_str::<Vec<(i64, i64)>>(&json) {
                Ok(s) => slots.extend(s),
                Err(e) => {
                    tracing::warn!(copy_id = %id, error = %e, "skipping an episode copy that does not parse")
                }
            }
        }
        Ok(slots)
    }

    async fn analysed_content_length(&self, episode_id: Uuid) -> Result<Option<i64>> {
        let row: Option<(Option<i64>,)> =
            sqlx::query_as("SELECT content_length FROM episode_fingerprints WHERE episode_id = $1")
                .bind(episode_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(pg_err)?;
        Ok(row.and_then(|(n,)| n))
    }
}
