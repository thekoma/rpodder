//! `UpNextRepo` for PostgreSQL (docs/specs/player-phase-c.md, "Repo trait").
//! List order is always `position, added_at, episode_id`. Adds are one
//! `INSERT … SELECT … ON CONFLICT DO NOTHING`, so a concurrent add of the same
//! episode is not an error; two concurrent adds may pass the cap by one
//! (accepted, R12).

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::repo::{Result, UpNextRepo};
use rpodder_core::types::*;

use crate::postgres::{EpisodeRow, PgRepo, db_err};

#[derive(sqlx::FromRow)]
struct UpNextRow {
    #[sqlx(flatten)]
    episode: EpisodeRow,
    podcast_url: String,
    episode_url: String,
}

const LIST_SQL: &str = r#"
SELECT e.id, e.podcast_id, e.guid, e.title, '' AS description, e.link, e.released, e.duration,
       e.filesize, e.mimetype, e.image_url, e.content_hash, e.created_at, e.updated_at,
       (SELECT s.ref_url FROM subscriptions s
         WHERE s.user_id = u.user_id AND s.podcast_id = e.podcast_id
         ORDER BY s.created_at, s.id LIMIT 1) AS podcast_url,
       (SELECT eu.url FROM episode_urls eu
         WHERE eu.episode_id = e.id ORDER BY eu."order", eu.id LIMIT 1) AS episode_url
FROM up_next u JOIN episodes e ON e.id = u.episode_id
WHERE u.user_id = $1
  AND EXISTS (SELECT 1 FROM subscriptions s WHERE s.user_id = u.user_id AND s.podcast_id = e.podcast_id)
  AND EXISTS (SELECT 1 FROM episode_urls eu WHERE eu.episode_id = e.id)
ORDER BY u.position, u.added_at, u.episode_id
"#;

const INSERT_NEXT_SQL: &str = "
INSERT INTO up_next (user_id, episode_id, position, added_at)
SELECT $1::uuid, $2::uuid,
       (SELECT COALESCE(MIN(position) - 1, 0) FROM up_next WHERE user_id = $1::uuid),
       $3::timestamptz
WHERE (SELECT COUNT(*) FROM up_next WHERE user_id = $1::uuid) < $4
ON CONFLICT (user_id, episode_id) DO NOTHING";

const INSERT_END_SQL: &str = "
INSERT INTO up_next (user_id, episode_id, position, added_at)
SELECT $1::uuid, $2::uuid,
       (SELECT COALESCE(MAX(position) + 1, 0) FROM up_next WHERE user_id = $1::uuid),
       $3::timestamptz
WHERE (SELECT COUNT(*) FROM up_next WHERE user_id = $1::uuid) < $4
ON CONFLICT (user_id, episode_id) DO NOTHING";

/// Rows of podcasts the user no longer follows; run only at the cap.
const PURGE_HIDDEN_SQL: &str = "
DELETE FROM up_next
WHERE user_id = $1
  AND NOT EXISTS (SELECT 1 FROM episodes e
                  JOIN subscriptions s ON s.podcast_id = e.podcast_id AND s.user_id = up_next.user_id
                  WHERE e.id = up_next.episode_id)";

impl PgRepo {
    /// Rules 1 and 2 for an episode already stored; `None` when it is absent.
    async fn up_next_existing(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        at: UpNextAt,
    ) -> Result<Option<UpNextAdd>> {
        let present: Option<i64> = sqlx::query_scalar(
            "SELECT position FROM up_next WHERE user_id = $1 AND episode_id = $2",
        )
        .bind(user_id)
        .bind(episode_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if present.is_none() {
            return Ok(None);
        }
        if at == UpNextAt::End {
            return Ok(Some(UpNextAdd::Unchanged));
        }
        let first: Option<Uuid> = sqlx::query_scalar(
            "SELECT episode_id FROM up_next WHERE user_id = $1
             ORDER BY position, added_at, episode_id LIMIT 1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        if first == Some(episode_id) {
            return Ok(Some(UpNextAdd::Unchanged));
        }
        sqlx::query(
            "UPDATE up_next
             SET position = (SELECT MIN(position) FROM up_next WHERE user_id = $1) - 1
             WHERE user_id = $1 AND episode_id = $2",
        )
        .bind(user_id)
        .bind(episode_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(Some(UpNextAdd::Moved))
    }
}

impl UpNextRepo for PgRepo {
    async fn up_next(&self, user_id: Uuid) -> Result<Vec<UpNextEntry>> {
        let rows: Vec<UpNextRow> = sqlx::query_as(LIST_SQL)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| UpNextEntry {
                episode: r.episode.into(),
                podcast_url: r.podcast_url,
                episode_url: r.episode_url,
            })
            .collect())
    }

    async fn up_next_add(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        at: UpNextAt,
        max: usize,
        now: DateTime<Utc>,
    ) -> Result<UpNextAdd> {
        if let Some(done) = self.up_next_existing(user_id, episode_id, at).await? {
            return Ok(done);
        }
        let max = i64::try_from(max).unwrap_or(i64::MAX);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM up_next WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        if count >= max {
            sqlx::query(PURGE_HIDDEN_SQL)
                .bind(user_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        }
        let sql = match at {
            UpNextAt::Next => INSERT_NEXT_SQL,
            UpNextAt::End => INSERT_END_SQL,
        };
        let inserted = sqlx::query(sql)
            .bind(user_id)
            .bind(episode_id)
            .bind(now)
            .bind(max)
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected();
        if inserted > 0 {
            return Ok(UpNextAdd::Added);
        }
        Ok(self
            .up_next_existing(user_id, episode_id, at)
            .await?
            .unwrap_or(UpNextAdd::Full))
    }

    async fn up_next_remove(&self, user_id: Uuid, episode_id: Uuid) -> Result<bool> {
        let deleted = sqlx::query("DELETE FROM up_next WHERE user_id = $1 AND episode_id = $2")
            .bind(user_id)
            .bind(episode_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?
            .rows_affected();
        Ok(deleted > 0)
    }

    async fn up_next_clear(&self, user_id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM up_next WHERE user_id = $1")
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn up_next_reorder(&self, user_id: Uuid, wanted: &[Uuid]) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let current: Vec<Uuid> = sqlx::query_scalar(
            "SELECT episode_id FROM up_next WHERE user_id = $1
             ORDER BY position, added_at, episode_id",
        )
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        for (position, episode_id) in (0_i64..).zip(up_next_order(&current, wanted)) {
            sqlx::query("UPDATE up_next SET position = $3 WHERE user_id = $1 AND episode_id = $2")
                .bind(user_id)
                .bind(episode_id)
                .bind(position)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }
}
