//! `CopyRepo` for SQLite (docs/specs/skip-segments-dai-copies.md, "Data" and
//! "Core types and repo"). The pool has a single connection: `store_copy`
//! runs every query on its transaction.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::repo::{CopyRepo, Result};
use rpodder_core::types::*;

use crate::sqlite::{SqliteRepo, uuid_str};
use crate::sqlite_analysis::{sq_err, ts};
use crate::{CopyColumns, copy_from_json, copy_primary_slots, copy_to_json};

#[derive(sqlx::FromRow)]
struct CopyRow {
    id: String,
    episode_id: String,
    fingerprint_id: i64,
    duration_ms: i64,
    pieces: String,
    primary_slots: String,
    copy_slots: String,
    created_at: String,
}

impl CopyRow {
    fn into_copy(self) -> Option<EpisodeCopy> {
        let (Ok(id), Ok(episode_id)) = (self.id.parse(), self.episode_id.parse()) else {
            tracing::warn!(copy_id = %self.id, "skipping an episode copy with an invalid id");
            return None;
        };
        copy_from_json(&CopyColumns {
            id,
            episode_id,
            fingerprint_id: self.fingerprint_id,
            duration_ms: self.duration_ms,
            pieces: &self.pieces,
            primary_slots: &self.primary_slots,
            copy_slots: &self.copy_slots,
            created_at: self.created_at.parse().unwrap_or_default(),
        })
    }
}

impl CopyRepo for SqliteRepo {
    async fn store_copy(&self, copy: &NewCopy, now: DateTime<Utc>) -> Result<Option<StoredCopy>> {
        let (pieces, primary_slots, copy_slots) = copy_to_json(copy)?;
        let episode_s = uuid_str(&copy.episode_id);
        let mut tx = self.pool.begin().await.map_err(sq_err)?;
        let exists: Option<(i64,)> =
            sqlx::query_as("SELECT id FROM episode_fingerprints WHERE id = ?")
                .bind(copy.fingerprint_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(sq_err)?;
        if exists.is_none() {
            tx.rollback().await.map_err(sq_err)?;
            return Ok(None);
        }
        let old: Vec<(String, i64, String)> = sqlx::query_as(
            "SELECT id, duration_ms, primary_slots FROM episode_copies WHERE episode_id = ?",
        )
        .bind(&episode_s)
        .fetch_all(&mut *tx)
        .await
        .map_err(sq_err)?;
        let mut removed_slots = false;
        for (id, duration_ms, slots) in &old {
            if (duration_ms - copy.duration_ms).abs() <= COPY_TOLERANCE_MS {
                let had_slots = !copy_primary_slots(slots).is_empty();
                // A listener's copy never replaces the server's own.
                if had_slots && copy.primary_slots.is_empty() {
                    continue;
                }
                removed_slots |= had_slots;
                sqlx::query("DELETE FROM episode_copies WHERE id = ?")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(sq_err)?;
            }
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO episode_copies
                 (id, episode_id, fingerprint_id, duration_ms, pieces, primary_slots,
                  copy_slots, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(uuid_str(&id))
        .bind(&episode_s)
        .bind(copy.fingerprint_id)
        .bind(copy.duration_ms)
        .bind(&pieces)
        .bind(&primary_slots)
        .bind(&copy_slots)
        .bind(ts(now))
        .execute(&mut *tx)
        .await
        .map_err(sq_err)?;
        let evicted: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, primary_slots FROM episode_copies WHERE episode_id = ? AND id <> ?
             ORDER BY (primary_slots <> '[]') DESC, created_at DESC, id DESC LIMIT -1 OFFSET ?",
        )
        .bind(&episode_s)
        .bind(uuid_str(&id))
        .bind(MAX_COPIES_PER_EPISODE as i64 - 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(sq_err)?;
        for (evicted_id, slots) in &evicted {
            removed_slots |= !copy_primary_slots(slots).is_empty();
            sqlx::query("DELETE FROM episode_copies WHERE id = ?")
                .bind(evicted_id)
                .execute(&mut *tx)
                .await
                .map_err(sq_err)?;
        }
        tx.commit().await.map_err(sq_err)?;
        Ok(Some(StoredCopy { id, removed_slots }))
    }

    async fn copies_for_episode(&self, episode_id: Uuid) -> Result<Vec<EpisodeCopy>> {
        let rows: Vec<CopyRow> = sqlx::query_as(
            "SELECT id, episode_id, fingerprint_id, duration_ms, pieces, primary_slots,
                    copy_slots, created_at
             FROM episode_copies WHERE episode_id = ?
             ORDER BY created_at DESC, id DESC",
        )
        .bind(uuid_str(&episode_id))
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(rows.into_iter().filter_map(CopyRow::into_copy).collect())
    }

    async fn primary_slots(&self, episode_id: Uuid) -> Result<Vec<(i64, i64)>> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, primary_slots FROM episode_copies WHERE episode_id = ?
             ORDER BY created_at DESC, id DESC",
        )
        .bind(uuid_str(&episode_id))
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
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
            sqlx::query_as("SELECT content_length FROM episode_fingerprints WHERE episode_id = ?")
                .bind(uuid_str(&episode_id))
                .fetch_optional(&self.pool)
                .await
                .map_err(sq_err)?;
        Ok(row.and_then(|(n,)| n))
    }
}
