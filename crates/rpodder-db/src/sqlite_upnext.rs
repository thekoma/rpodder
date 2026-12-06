//! `UpNextRepo` for SQLite (docs/specs/player-phase-c.md, "Repo trait").
//! `added_at` goes through [`ts`], so it sorts as text. The upsert's SELECT
//! keeps a WHERE clause, which SQLite needs to parse `ON CONFLICT` after a
//! SELECT.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::repo::{Result, UpNextRepo};
use rpodder_core::types::*;

use crate::sqlite::{SqliteEpisodeRow, SqliteRepo, uuid_str};
use crate::sqlite_analysis::{parse_uuid, sq_err, ts};

#[derive(sqlx::FromRow)]
struct UpNextRow {
    #[sqlx(flatten)]
    episode: SqliteEpisodeRow,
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
WHERE u.user_id = ?
  AND EXISTS (SELECT 1 FROM subscriptions s WHERE s.user_id = u.user_id AND s.podcast_id = e.podcast_id)
  AND EXISTS (SELECT 1 FROM episode_urls eu WHERE eu.episode_id = e.id)
ORDER BY u.position, u.added_at, u.episode_id
"#;

const INSERT_NEXT_SQL: &str = "
INSERT INTO up_next (user_id, episode_id, position, added_at)
SELECT ?1, ?2, (SELECT COALESCE(MIN(position) - 1, 0) FROM up_next WHERE user_id = ?1), ?3
WHERE (SELECT COUNT(*) FROM up_next WHERE user_id = ?1) < ?4
ON CONFLICT (user_id, episode_id) DO NOTHING";

const INSERT_END_SQL: &str = "
INSERT INTO up_next (user_id, episode_id, position, added_at)
SELECT ?1, ?2, (SELECT COALESCE(MAX(position) + 1, 0) FROM up_next WHERE user_id = ?1), ?3
WHERE (SELECT COUNT(*) FROM up_next WHERE user_id = ?1) < ?4
ON CONFLICT (user_id, episode_id) DO NOTHING";

/// Rows of podcasts the user no longer follows; run only at the cap.
const PURGE_HIDDEN_SQL: &str = "
DELETE FROM up_next
WHERE user_id = ?
  AND NOT EXISTS (SELECT 1 FROM episodes e
                  JOIN subscriptions s ON s.podcast_id = e.podcast_id AND s.user_id = up_next.user_id
                  WHERE e.id = up_next.episode_id)";

impl SqliteRepo {
    /// Rules 1 and 2 for an episode already stored; `None` when it is absent.
    async fn up_next_existing(
        &self,
        user: &str,
        episode: &str,
        at: UpNextAt,
    ) -> Result<Option<UpNextAdd>> {
        let present: Option<i64> =
            sqlx::query_scalar("SELECT position FROM up_next WHERE user_id = ? AND episode_id = ?")
                .bind(user)
                .bind(episode)
                .fetch_optional(&self.pool)
                .await
                .map_err(sq_err)?;
        if present.is_none() {
            return Ok(None);
        }
        if at == UpNextAt::End {
            return Ok(Some(UpNextAdd::Unchanged));
        }
        let first: Option<String> = sqlx::query_scalar(
            "SELECT episode_id FROM up_next WHERE user_id = ?
             ORDER BY position, added_at, episode_id LIMIT 1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await
        .map_err(sq_err)?;
        if first.as_deref() == Some(episode) {
            return Ok(Some(UpNextAdd::Unchanged));
        }
        sqlx::query(
            "UPDATE up_next
             SET position = (SELECT MIN(position) FROM up_next WHERE user_id = ?1) - 1
             WHERE user_id = ?1 AND episode_id = ?2",
        )
        .bind(user)
        .bind(episode)
        .execute(&self.pool)
        .await
        .map_err(sq_err)?;
        Ok(Some(UpNextAdd::Moved))
    }
}

impl UpNextRepo for SqliteRepo {
    async fn up_next(&self, user_id: Uuid) -> Result<Vec<UpNextEntry>> {
        let rows: Vec<UpNextRow> = sqlx::query_as(LIST_SQL)
            .bind(uuid_str(&user_id))
            .fetch_all(&self.pool)
            .await
            .map_err(sq_err)?;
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
        let user = uuid_str(&user_id);
        let episode = uuid_str(&episode_id);
        if let Some(done) = self.up_next_existing(&user, &episode, at).await? {
            return Ok(done);
        }
        let max = i64::try_from(max).unwrap_or(i64::MAX);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM up_next WHERE user_id = ?")
            .bind(&user)
            .fetch_one(&self.pool)
            .await
            .map_err(sq_err)?;
        if count >= max {
            sqlx::query(PURGE_HIDDEN_SQL)
                .bind(&user)
                .execute(&self.pool)
                .await
                .map_err(sq_err)?;
        }
        let sql = match at {
            UpNextAt::Next => INSERT_NEXT_SQL,
            UpNextAt::End => INSERT_END_SQL,
        };
        let inserted = sqlx::query(sql)
            .bind(&user)
            .bind(&episode)
            .bind(ts(now))
            .bind(max)
            .execute(&self.pool)
            .await
            .map_err(sq_err)?
            .rows_affected();
        if inserted > 0 {
            return Ok(UpNextAdd::Added);
        }
        Ok(self
            .up_next_existing(&user, &episode, at)
            .await?
            .unwrap_or(UpNextAdd::Full))
    }

    async fn up_next_remove(&self, user_id: Uuid, episode_id: Uuid) -> Result<bool> {
        let deleted = sqlx::query("DELETE FROM up_next WHERE user_id = ? AND episode_id = ?")
            .bind(uuid_str(&user_id))
            .bind(uuid_str(&episode_id))
            .execute(&self.pool)
            .await
            .map_err(sq_err)?
            .rows_affected();
        Ok(deleted > 0)
    }

    async fn up_next_clear(&self, user_id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM up_next WHERE user_id = ?")
            .bind(uuid_str(&user_id))
            .execute(&self.pool)
            .await
            .map_err(sq_err)?;
        Ok(())
    }

    async fn up_next_reorder(&self, user_id: Uuid, wanted: &[Uuid]) -> Result<()> {
        let user = uuid_str(&user_id);
        let mut tx = self.pool.begin().await.map_err(sq_err)?;
        let stored: Vec<String> = sqlx::query_scalar(
            "SELECT episode_id FROM up_next WHERE user_id = ?
             ORDER BY position, added_at, episode_id",
        )
        .bind(&user)
        .fetch_all(&mut *tx)
        .await
        .map_err(sq_err)?;
        let current = stored
            .iter()
            .map(|s| parse_uuid(s))
            .collect::<Result<Vec<Uuid>>>()?;
        for (position, episode_id) in (0_i64..).zip(up_next_order(&current, wanted)) {
            sqlx::query("UPDATE up_next SET position = ? WHERE user_id = ? AND episode_id = ?")
                .bind(position)
                .bind(&user)
                .bind(uuid_str(&episode_id))
                .execute(&mut *tx)
                .await
                .map_err(sq_err)?;
        }
        tx.commit().await.map_err(sq_err)?;
        Ok(())
    }
}
