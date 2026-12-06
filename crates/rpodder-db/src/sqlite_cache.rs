//! `InstanceSettingsRepo` and `EpisodeCacheRepo` for SQLite
//! (docs/specs/episode-cache.md, "Interfaces"). Timestamps go through [`ts`],
//! so `created_at` and `last_used_at` compare and sort as text. The pool has a
//! single connection: a method holding a transaction runs every query on it.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{EpisodeCacheRepo, InstanceSettingsRepo, Result};
use rpodder_core::types::*;

use crate::sqlite::{SqliteRepo, uuid_str};
use crate::sqlite_analysis::{parse_ts, parse_uuid, sq_err, ts};
use crate::{alignment_to_json, cache_entry_cols, cache_entry_kinds};

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: String,
    episode_id: Option<String>,
    requested_by: Option<String>,
    state: String,
    match_kind: String,
    alignment: Option<String>,
    storage_key: String,
    mime: Option<String>,
    bytes: i64,
    duration_ms: Option<i64>,
    etag: Option<String>,
    content_length: Option<i64>,
    error: Option<String>,
    created_at: String,
    last_used_at: String,
}

impl TryFrom<EntryRow> for CacheEntry {
    type Error = AppError;

    fn try_from(r: EntryRow) -> Result<Self> {
        let id = parse_uuid(&r.id)?;
        let (state, match_kind, alignment) =
            cache_entry_kinds(id, &r.state, &r.match_kind, r.alignment.as_deref())?;
        Ok(CacheEntry {
            id,
            episode_id: r.episode_id.as_deref().map(parse_uuid).transpose()?,
            requested_by: r.requested_by.as_deref().map(parse_uuid).transpose()?,
            state,
            match_kind,
            alignment,
            storage_key: r.storage_key,
            mime: r.mime,
            bytes: r.bytes,
            duration_ms: r.duration_ms,
            etag: r.etag,
            content_length: r.content_length,
            error: r.error,
            created_at: parse_ts(&r.created_at),
            last_used_at: parse_ts(&r.last_used_at),
        })
    }
}

fn entries(rows: Vec<EntryRow>) -> Result<Vec<CacheEntry>> {
    rows.into_iter().map(CacheEntry::try_from).collect()
}

/// Whether a claim may restart the download of `e`.
fn restartable(e: &CacheEntry, reset_ready: bool) -> bool {
    e.state == CacheState::Failed || (e.state == CacheState::Ready && reset_ready)
}

/// The episode's row, on the pool or inside a transaction.
async fn episode_entry<'e>(
    ex: impl sqlx::SqliteExecutor<'e>,
    episode: &str,
) -> Result<Option<CacheEntry>> {
    let row: Option<EntryRow> = sqlx::query_as(concat!(
        "SELECT ",
        cache_entry_cols!(),
        " FROM cache_entries WHERE episode_id = ?"
    ))
    .bind(episode)
    .fetch_optional(ex)
    .await
    .map_err(sq_err)?;
    row.map(CacheEntry::try_from).transpose()
}

impl InstanceSettingsRepo for SqliteRepo {
    async fn all_settings(&self) -> Result<Vec<(String, String)>> {
        sqlx::query_as("SELECT key, value FROM instance_settings ORDER BY key")
            .fetch_all(&self.pool)
            .await
            .map_err(sq_err)
    }

    async fn apply_settings(
        &self,
        sets: &[(String, String)],
        removes: &[String],
        by: Option<Uuid>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let (by, now) = (by.map(|u| uuid_str(&u)), ts(now));
        let mut tx = self.pool.begin().await.map_err(sq_err)?;
        for key in removes {
            sqlx::query("DELETE FROM instance_settings WHERE key = ?")
                .bind(key)
                .execute(&mut *tx)
                .await
                .map_err(sq_err)?;
        }
        for (key, value) in sets {
            sqlx::query(
                "INSERT INTO instance_settings (key, value, updated_at, updated_by)
                 VALUES (?, ?, ?, ?)
                 ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, updated_at = excluded.updated_at,
                     updated_by = excluded.updated_by",
            )
            .bind(key)
            .bind(value)
            .bind(&now)
            .bind(&by)
            .execute(&mut *tx)
            .await
            .map_err(sq_err)?;
        }
        tx.commit().await.map_err(sq_err)
    }

    async fn insert_setting_if_absent(
        &self,
        key: &str,
        value: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO instance_settings (key, value, updated_at, updated_by)
             VALUES (?, ?, ?, NULL)",
        )
        .bind(key)
        .bind(value)
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(())
    }
}

impl EpisodeCacheRepo for SqliteRepo {
    async fn entry_for_episode(&self, episode_id: Uuid) -> Result<Option<CacheEntry>> {
        episode_entry(&self.pool, &uuid_str(&episode_id)).await
    }

    async fn entry_by_id(&self, id: Uuid) -> Result<Option<CacheEntry>> {
        let row: Option<EntryRow> = sqlx::query_as(concat!(
            "SELECT ",
            cache_entry_cols!(),
            " FROM cache_entries WHERE id = ?"
        ))
        .bind(uuid_str(&id))
        .fetch_optional(&self.pool)
        .await
        .map_err(sq_err)?;
        row.map(CacheEntry::try_from).transpose()
    }

    async fn claim_entry(
        &self,
        requested_by: Option<Uuid>,
        episode_id: Uuid,
        new_id: Uuid,
        new_key: &str,
        reset_ready: bool,
        max_preparing: i64,
        now: DateTime<Utc>,
    ) -> Result<ClaimOutcome> {
        let user = requested_by.as_ref().map(uuid_str);
        let (episode, now) = (uuid_str(&episode_id), ts(now));
        let mut tx = self.pool.begin().await.map_err(sq_err)?;
        let seen = match episode_entry(&mut *tx, &episode).await? {
            Some(e) if !restartable(&e, reset_ready) => {
                tx.commit().await.map_err(sq_err)?;
                return Ok(ClaimOutcome::Claimed {
                    entry: e,
                    started: false,
                });
            }
            seen => seen,
        };
        // Two forms, so that a NULL requester (a prefetch) counts the NULL rows.
        let preparing: i64 = match &user {
            Some(user) => sqlx::query_scalar(
                "SELECT COUNT(*) FROM cache_entries WHERE requested_by = ? AND state = 'preparing'",
            )
            .bind(user),
            None => sqlx::query_scalar(
                "SELECT COUNT(*) FROM cache_entries
                 WHERE requested_by IS NULL AND state = 'preparing'",
            ),
        }
        .fetch_one(&mut *tx)
        .await
        .map_err(sq_err)?;
        if preparing >= max_preparing {
            tx.rollback().await.map_err(sq_err)?;
            return Ok(ClaimOutcome::LimitReached);
        }
        let changed = match &seen {
            None => sqlx::query(
                "INSERT INTO cache_entries
                     (id, episode_id, requested_by, state, match_kind, storage_key, bytes,
                      created_at, last_used_at)
                 VALUES (?, ?, ?, 'preparing', 'pending', ?, 0, ?, ?)
                 ON CONFLICT (episode_id) DO NOTHING",
            )
            .bind(uuid_str(&new_id))
            .bind(&episode)
            .bind(&user)
            .bind(new_key)
            .bind(&now)
            .bind(&now),
            Some(e) => sqlx::query(
                "UPDATE cache_entries
                 SET state = 'preparing', requested_by = ?, error = NULL, match_kind = 'pending',
                     alignment = NULL, duration_ms = NULL, bytes = 0, storage_key = ?,
                     last_used_at = ?
                 WHERE id = ? AND state = ? AND storage_key = ?",
            )
            .bind(&user)
            .bind(new_key)
            .bind(&now)
            .bind(uuid_str(&e.id))
            .bind(e.state.as_str())
            .bind(&e.storage_key),
        }
        .execute(&mut *tx)
        .await
        .map_err(sq_err)?
        .rows_affected();
        let Some(entry) = episode_entry(&mut *tx, &episode).await? else {
            tx.rollback().await.map_err(sq_err)?;
            return Err(AppError::Conflict(
                "the cache entry was deleted concurrently".to_string(),
            ));
        };
        tx.commit().await.map_err(sq_err)?;
        Ok(ClaimOutcome::Claimed {
            entry,
            started: changed == 1,
        })
    }

    async fn adopt_entry(
        &self,
        new_id: Uuid,
        episode_id: Uuid,
        key: &str,
        ready: &ReadyFile,
        duration_ms: i64,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let (episode, now) = (uuid_str(&episode_id), ts(now));
        let mut tx = self.pool.begin().await.map_err(sq_err)?;
        let changed = match episode_entry(&mut *tx, &episode).await? {
            None => sqlx::query(
                "INSERT INTO cache_entries
                     (id, episode_id, requested_by, state, match_kind, alignment, storage_key,
                      mime, bytes, duration_ms, etag, content_length, error, created_at,
                      last_used_at)
                 VALUES (?, ?, NULL, 'ready', 'identical', NULL, ?, ?, ?, ?, ?, ?, NULL, ?, ?)
                 ON CONFLICT (episode_id) DO NOTHING",
            )
            .bind(uuid_str(&new_id))
            .bind(&episode)
            .bind(key)
            .bind(&ready.mime)
            .bind(ready.bytes)
            .bind(duration_ms)
            .bind(&ready.etag)
            .bind(ready.content_length)
            .bind(&now)
            .bind(&now),
            Some(e) if e.state == CacheState::Failed => sqlx::query(
                "UPDATE cache_entries
                 SET requested_by = NULL, state = 'ready', match_kind = 'identical',
                     alignment = NULL, storage_key = ?, mime = ?, bytes = ?, duration_ms = ?,
                     etag = ?, content_length = ?, error = NULL, last_used_at = ?
                 WHERE id = ? AND state = 'failed'",
            )
            .bind(key)
            .bind(&ready.mime)
            .bind(ready.bytes)
            .bind(duration_ms)
            .bind(&ready.etag)
            .bind(ready.content_length)
            .bind(&now)
            .bind(uuid_str(&e.id)),
            Some(_) => {
                tx.commit().await.map_err(sq_err)?;
                return Ok(false);
            }
        }
        .execute(&mut *tx)
        .await
        .map_err(sq_err)?
        .rows_affected();
        tx.commit().await.map_err(sq_err)?;
        Ok(changed == 1)
    }

    async fn preparing_entries(&self) -> Result<Vec<CacheEntry>> {
        let rows: Vec<EntryRow> = sqlx::query_as(concat!(
            "SELECT ",
            cache_entry_cols!(),
            " FROM cache_entries WHERE state = 'preparing' ORDER BY created_at, id"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        entries(rows)
    }

    async fn pending_matches(&self) -> Result<Vec<CacheEntry>> {
        let rows: Vec<EntryRow> = sqlx::query_as(concat!(
            "SELECT ",
            cache_entry_cols!(),
            " FROM cache_entries WHERE state = 'ready' AND match_kind = 'pending'
              ORDER BY last_used_at DESC, id DESC"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        entries(rows)
    }

    async fn entry_ready(&self, id: Uuid, key: &str, ready: &ReadyFile) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE cache_entries
             SET state = 'ready', bytes = ?, mime = ?, etag = ?, content_length = ?, error = NULL
             WHERE id = ? AND state = 'preparing' AND storage_key = ?",
        )
        .bind(ready.bytes)
        .bind(&ready.mime)
        .bind(&ready.etag)
        .bind(ready.content_length)
        .bind(uuid_str(&id))
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(done.rows_affected() == 1)
    }

    async fn entry_failed(
        &self,
        id: Uuid,
        key: &str,
        error: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE cache_entries SET state = 'failed', error = ?, last_used_at = ?
             WHERE id = ? AND state = 'preparing' AND storage_key = ?",
        )
        .bind(error)
        .bind(ts(now))
        .bind(uuid_str(&id))
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(())
    }

    async fn entry_matched(
        &self,
        id: Uuid,
        key: &str,
        m: CacheMatch,
        duration_ms: Option<i64>,
        alignment: Option<&CacheAlignment>,
    ) -> Result<bool> {
        let alignment = alignment.map(alignment_to_json).transpose()?;
        let done = sqlx::query(
            "UPDATE cache_entries SET match_kind = ?, duration_ms = ?, alignment = ?
             WHERE id = ? AND state = 'ready' AND storage_key = ?",
        )
        .bind(m.as_str())
        .bind(duration_ms)
        .bind(alignment)
        .bind(uuid_str(&id))
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(done.rows_affected() == 1)
    }

    async fn touch_entry(&self, id: Uuid, now: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE cache_entries SET last_used_at = ? WHERE id = ?")
            .bind(ts(now))
            .bind(uuid_str(&id))
            .execute(&self.pool)
            .await
            .map_err(sq_err)?;
        Ok(())
    }

    async fn delete_entry(&self, id: Uuid, key: &str) -> Result<()> {
        sqlx::query("DELETE FROM cache_entries WHERE id = ? AND storage_key = ?")
            .bind(uuid_str(&id))
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(sq_err)?;
        Ok(())
    }

    async fn evictable_entries(
        &self,
        used_before: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<CacheEntry>> {
        let rows: Vec<EntryRow> = sqlx::query_as(concat!(
            "SELECT ",
            cache_entry_cols!(),
            " FROM cache_entries WHERE state = 'ready' AND last_used_at < ?
              ORDER BY last_used_at, id LIMIT ?"
        ))
        .bind(ts(used_before))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        entries(rows)
    }

    async fn entries_to_expire(&self, before: DateTime<Utc>) -> Result<Vec<CacheEntry>> {
        let rows: Vec<EntryRow> = sqlx::query_as(concat!(
            "SELECT ",
            cache_entry_cols!(),
            " FROM cache_entries
              WHERE (state = 'ready' AND last_used_at < ?) OR episode_id IS NULL
              ORDER BY last_used_at, id"
        ))
        .bind(ts(before))
        .fetch_all(&self.pool)
        .await
        .map_err(sq_err)?;
        entries(rows)
    }

    async fn delete_failed_entries(&self, before: DateTime<Utc>) -> Result<u64> {
        let done =
            sqlx::query("DELETE FROM cache_entries WHERE state = 'failed' AND last_used_at < ?")
                .bind(ts(before))
                .execute(&self.pool)
                .await
                .map_err(sq_err)?;
        Ok(done.rows_affected())
    }

    async fn cache_usage(&self) -> Result<CacheUsage> {
        let (entries, bytes, preparing, oldest): (i64, i64, i64, Option<String>) = sqlx::query_as(
            "SELECT COUNT(CASE WHEN state = 'ready' THEN 1 END),
                        CAST(COALESCE(SUM(CASE WHEN state = 'ready' THEN bytes END), 0) AS INTEGER),
                        COUNT(CASE WHEN state = 'preparing' THEN 1 END),
                        MIN(CASE WHEN state = 'ready' THEN last_used_at END)
                 FROM cache_entries",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(CacheUsage {
            entries,
            bytes,
            preparing,
            oldest_used: oldest.as_deref().map(parse_ts),
        })
    }
}
