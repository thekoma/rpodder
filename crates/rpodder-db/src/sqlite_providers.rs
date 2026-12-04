//! `ProviderRepo` for SQLite (docs/specs/provider-plugins.md, "Data &
//! migrations"). Times are written through [`ts`] and compared only in Rust.
//! The pool has a single connection: a method holding a transaction runs every
//! query on it.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{ProviderRepo, Result};
use rpodder_core::types::*;

use crate::sqlite::{SqliteRepo, SqliteUserRow, uuid_str};
use crate::sqlite_analysis::{parse_ts, ts};
use crate::{parse_provider_access, provider_cols};

fn db_err(e: sqlx::Error) -> AppError {
    AppError::Internal(e.to_string())
}

fn parse_id(s: &str) -> Result<Uuid> {
    s.parse()
        .map_err(|_| AppError::Internal(format!("invalid uuid '{s}' in provider tables")))
}

#[derive(sqlx::FromRow)]
struct ProviderDbRow {
    id: String,
    enabled: bool,
    access: String,
    config: String,
    settings_rev: i64,
    plugin_version: Option<String>,
    config_version: Option<i64>,
    disabled_reason: Option<String>,
    disabled_detail: Option<String>,
    install_repo: Option<String>,
    install_tag: Option<String>,
    latest_tag: Option<String>,
    latest_checked_at: Option<String>,
    health: Option<String>,
    health_message: Option<String>,
    health_checked_at: Option<String>,
    last_sync_at: Option<String>,
    last_sync_error: Option<String>,
    last_sync_report: Option<String>,
    created_at: String,
    updated_at: String,
}

impl TryFrom<ProviderDbRow> for ProviderRow {
    type Error = AppError;

    fn try_from(r: ProviderDbRow) -> Result<Self> {
        let access = parse_provider_access(&r.id, &r.access)?;
        Ok(ProviderRow {
            id: r.id,
            enabled: r.enabled,
            access,
            config: r.config,
            settings_rev: r.settings_rev,
            plugin_version: r.plugin_version,
            config_version: r.config_version,
            disabled_reason: r.disabled_reason,
            disabled_detail: r.disabled_detail,
            install_repo: r.install_repo,
            install_tag: r.install_tag,
            latest_tag: r.latest_tag,
            latest_checked_at: r.latest_checked_at.as_deref().map(parse_ts),
            health: r.health,
            health_message: r.health_message,
            health_checked_at: r.health_checked_at.as_deref().map(parse_ts),
            last_sync_at: r.last_sync_at.as_deref().map(parse_ts),
            last_sync_error: r.last_sync_error,
            last_sync_report: r.last_sync_report,
            created_at: parse_ts(&r.created_at),
            updated_at: parse_ts(&r.updated_at),
        })
    }
}

#[derive(sqlx::FromRow)]
struct MappingRow {
    provider_id: String,
    external_id: String,
    podcast_id: String,
    last_synced_at: Option<String>,
    subscribers: i64,
    resolved: bool,
}

async fn provider_by_id<'e>(
    ex: impl sqlx::SqliteExecutor<'e>,
    id: &str,
) -> Result<Option<ProviderRow>> {
    let row: Option<ProviderDbRow> = sqlx::query_as(concat!(
        "SELECT ",
        provider_cols!(),
        " FROM providers WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(ex)
    .await
    .map_err(db_err)?;
    row.map(ProviderRow::try_from).transpose()
}

/// The access rule of `user_can_access`, for a provider aliased `p` and the
/// user bound twice (`?`, `?`), before the provider id.
macro_rules! access_rule {
    () => {
        "FROM providers p JOIN users u ON u.id = ?
         WHERE p.enabled = 1 AND u.is_active = 1
           AND (p.access = 'all' OR EXISTS (SELECT 1 FROM provider_users pu
                WHERE pu.provider_id = p.id AND pu.user_id = ?))"
    };
}

/// The four columns `rebase_feed_urls` rewrites, each with the pairs as a set.
const REBASE_UPDATES: [&str; 4] = [
    "UPDATE podcast_urls SET url = p.new_url FROM (SELECT json_extract(value, '$[0]') AS old_url,
        json_extract(value, '$[1]') AS new_url FROM json_each(?)) AS p
     WHERE podcast_urls.url = p.old_url",
    "UPDATE subscriptions SET ref_url = p.new_url FROM (SELECT json_extract(value, '$[0]') AS old_url,
        json_extract(value, '$[1]') AS new_url FROM json_each(?)) AS p
     WHERE subscriptions.ref_url = p.old_url",
    "UPDATE subscription_changes SET ref_url = p.new_url FROM (SELECT json_extract(value, '$[0]') AS old_url,
        json_extract(value, '$[1]') AS new_url FROM json_each(?)) AS p
     WHERE subscription_changes.ref_url = p.old_url",
    "UPDATE episode_actions SET podcast_ref_url = p.new_url FROM (SELECT json_extract(value, '$[0]') AS old_url,
        json_extract(value, '$[1]') AS new_url FROM json_each(?)) AS p
     WHERE episode_actions.podcast_ref_url = p.old_url",
];

/// `?1` podcast id, `?2` old prefix, `?3` new prefix.
const MEDIA_URL_UPDATE: &str = "UPDATE episode_urls SET url = ?3 || substr(url, length(?2) + 1)
     WHERE episode_id IN (SELECT id FROM episodes WHERE podcast_id = ?1)
       AND substr(url, 1, length(?2)) = ?2";
const MEDIA_REF_UPDATE: &str =
    "UPDATE episode_actions SET episode_ref_url = ?3 || substr(episode_ref_url, length(?2) + 1)
     WHERE episode_id IN (SELECT id FROM episodes WHERE podcast_id = ?1)
       AND substr(episode_ref_url, 1, length(?2)) = ?2";

impl ProviderRepo for SqliteRepo {
    async fn list_providers(&self) -> Result<Vec<ProviderRow>> {
        let rows: Vec<ProviderDbRow> =
            sqlx::query_as(concat!("SELECT ", provider_cols!(), " FROM providers"))
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
        let mut rows = rows
            .into_iter()
            .map(ProviderRow::try_from)
            .collect::<Result<Vec<_>>>()?;
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(rows)
    }

    async fn get_provider(&self, id: &str) -> Result<Option<ProviderRow>> {
        provider_by_id(&self.pool, id).await
    }

    async fn ensure_provider(&self, id: &str, now: DateTime<Utc>) -> Result<ProviderRow> {
        sqlx::query(
            "INSERT INTO providers (id, created_at, updated_at) VALUES (?, ?, ?)
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(id)
        .bind(ts(now))
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        provider_by_id(&self.pool, id)
            .await?
            .ok_or_else(|| AppError::Internal(format!("provider {id} inserted but not found")))
    }

    async fn update_provider_settings(
        &self,
        id: &str,
        s: &ProviderSettings,
        clear_auth: bool,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(
            "UPDATE providers SET enabled = ?1, access = ?2, config = ?3,
                    settings_rev = settings_rev + 1, updated_at = ?4,
                    disabled_reason = NULL, disabled_detail = NULL,
                    health_message = CASE WHEN ?1 AND ?5 AND health = 'auth'
                                          THEN NULL ELSE health_message END,
                    health = CASE WHEN ?1 AND ?5 AND health = 'auth' THEN NULL ELSE health END
             WHERE id = ?6",
        )
        .bind(s.enabled)
        .bind(s.access.as_str())
        .bind(&s.config)
        .bind(ts(now))
        .bind(clear_auth)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query("DELETE FROM provider_users WHERE provider_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        for user in &s.users {
            sqlx::query(
                "INSERT INTO provider_users (provider_id, user_id) VALUES (?, ?)
                 ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(uuid_str(user))
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    async fn reconcile_provider(
        &self,
        id: &str,
        config: &str,
        plugin_version: &str,
        config_version: i64,
        disable_detail: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE providers SET config = ?1, plugin_version = ?2, config_version = ?3,
                    updated_at = ?4,
                    enabled = CASE WHEN ?5 IS NULL THEN enabled ELSE 0 END,
                    disabled_reason = CASE WHEN ?5 IS NULL THEN disabled_reason
                                           ELSE 'config_changed' END,
                    disabled_detail = COALESCE(?5, disabled_detail)
             WHERE id = ?6",
        )
        .bind(config)
        .bind(plugin_version)
        .bind(config_version)
        .bind(ts(now))
        .bind(disable_detail)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn set_install(
        &self,
        id: &str,
        repo: Option<&str>,
        tag: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let uninstalled = repo.is_none() && tag.is_none();
        sqlx::query(
            "UPDATE providers SET install_repo = ?1, install_tag = ?2, updated_at = ?3,
                    latest_tag = CASE WHEN ?4 THEN NULL ELSE latest_tag END,
                    latest_checked_at = CASE WHEN ?4 THEN NULL ELSE latest_checked_at END
             WHERE id = ?5",
        )
        .bind(repo)
        .bind(tag)
        .bind(ts(now))
        .bind(uninstalled)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn set_latest(&self, id: &str, tag: &str, checked_at: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE providers SET latest_tag = ?, latest_checked_at = ? WHERE id = ?")
            .bind(tag)
            .bind(ts(checked_at))
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn set_health(
        &self,
        id: &str,
        health: &str,
        message: Option<&str>,
        at: DateTime<Utc>,
        if_rev: Option<i64>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE providers SET health = ?1, health_message = ?2, health_checked_at = ?3
             WHERE id = ?4 AND (?5 IS NULL OR settings_rev = ?5)",
        )
        .bind(health)
        .bind(message)
        .bind(ts(at))
        .bind(id)
        .bind(if_rev)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn set_sync_result(
        &self,
        id: &str,
        at: DateTime<Utc>,
        error: Option<&str>,
        report: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE providers SET last_sync_at = ?, last_sync_error = ?, last_sync_report = ?
             WHERE id = ?",
        )
        .bind(ts(at))
        .bind(error)
        .bind(report)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn provider_users(&self, id: &str) -> Result<Vec<Uuid>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT user_id FROM provider_users WHERE provider_id = ? ORDER BY user_id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(|(u,)| parse_id(u)).collect()
    }

    async fn user_can_access(&self, provider_id: &str, user_id: Uuid) -> Result<bool> {
        let user = uuid_str(&user_id);
        let found: i64 = sqlx::query_scalar(concat!(
            "SELECT EXISTS (SELECT 1 ",
            access_rule!(),
            " AND p.id = ?)"
        ))
        .bind(&user)
        .bind(&user)
        .bind(provider_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(found == 1)
    }

    async fn accessible_providers(&self, user_id: Uuid) -> Result<Vec<String>> {
        let user = uuid_str(&user_id);
        let mut ids: Vec<String> = sqlx::query_scalar(concat!(
            "SELECT p.id ",
            access_rule!(),
            " AND EXISTS (SELECT 1 FROM provider_podcasts pp WHERE pp.provider_id = p.id)"
        ))
        .bind(&user)
        .bind(&user)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        ids.sort();
        Ok(ids)
    }

    async fn map_podcast(
        &self,
        provider_id: &str,
        external_id: &str,
        podcast_id: Uuid,
        resolved: bool,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO provider_podcasts (provider_id, external_id, podcast_id, resolved)
             VALUES (?, ?, ?, ?)
             ON CONFLICT (provider_id, external_id) DO UPDATE SET
                 podcast_id = excluded.podcast_id,
                 resolved = provider_podcasts.resolved OR excluded.resolved",
        )
        .bind(provider_id)
        .bind(external_id)
        .bind(uuid_str(&podcast_id))
        .bind(resolved)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn provider_podcasts(&self, provider_id: &str) -> Result<Vec<ProviderPodcastRow>> {
        let rows: Vec<MappingRow> = sqlx::query_as(
            "SELECT pp.provider_id, pp.external_id, pp.podcast_id, pp.last_synced_at,
                    p.subscribers, pp.resolved
             FROM provider_podcasts pp JOIN podcasts p ON p.id = pp.podcast_id
             WHERE pp.provider_id = ?",
        )
        .bind(provider_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut out = rows
            .into_iter()
            .map(|r| {
                Ok(ProviderPodcastRow {
                    podcast_id: parse_id(&r.podcast_id)?,
                    provider_id: r.provider_id,
                    external_id: r.external_id,
                    last_synced_at: r.last_synced_at.as_deref().map(parse_ts),
                    subscribers: r.subscribers,
                    resolved: r.resolved,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // Byte order of the id, whatever the database's collation.
        out.sort_by(|a, b| a.external_id.cmp(&b.external_id));
        Ok(out)
    }

    async fn provider_for_podcast(&self, podcast_id: Uuid) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT provider_id FROM provider_podcasts WHERE podcast_id = ?")
            .bind(uuid_str(&podcast_id))
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    async fn set_podcast_synced(&self, podcast_id: Uuid, at: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE provider_podcasts SET last_synced_at = ? WHERE podcast_id = ?")
            .bind(ts(at))
            .bind(uuid_str(&podcast_id))
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn provider_podcast_urls(&self) -> Result<Vec<(Uuid, String, String, String)>> {
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT pp.podcast_id, pp.provider_id, pp.external_id, pu.url
             FROM provider_podcasts pp
             JOIN podcast_urls pu ON pu.podcast_id = pp.podcast_id
             WHERE pu.\"order\" = (SELECT MIN(\"order\") FROM podcast_urls
                                   WHERE podcast_id = pp.podcast_id)
             ORDER BY pp.podcast_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|(podcast, provider, external, url)| {
                Ok((parse_id(&podcast)?, provider, external, url))
            })
            .collect()
    }

    async fn rebase_feed_urls(
        &self,
        pairs: &[(String, String)],
        media: &[MediaMove],
        apply: bool,
    ) -> Result<RebaseCounts> {
        if pairs.is_empty() && media.is_empty() {
            return Ok(RebaseCounts::default());
        }
        // `[[old, new], …]`: one bound parameter for any number of pairs.
        let json = serde_json::to_string(pairs).map_err(|e| AppError::Internal(e.to_string()))?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let mut changed = [0i64; 4];
        for (n, sql) in changed.iter_mut().zip(REBASE_UPDATES) {
            *n = sqlx::query(sql)
                .bind(&json)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?
                .rows_affected() as i64;
        }
        // Own media URLs: two statements per podcast, with substr instead of
        // LIKE so that `_` and `%` in a base are literal.
        let (mut episode_urls, mut episode_refs) = (0i64, 0i64);
        for m in media {
            let podcast = uuid_str(&m.podcast_id);
            for (n, sql) in [
                (&mut episode_urls, MEDIA_URL_UPDATE),
                (&mut episode_refs, MEDIA_REF_UPDATE),
            ] {
                *n += sqlx::query(sql)
                    .bind(&podcast)
                    .bind(&m.old_prefix)
                    .bind(&m.new_prefix)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?
                    .rows_affected() as i64;
            }
        }
        if apply {
            tx.commit().await.map_err(db_err)?;
        } else {
            tx.rollback().await.map_err(db_err)?;
        }
        let [
            podcasts,
            subscriptions,
            subscription_changes,
            episode_actions,
        ] = changed;
        Ok(RebaseCounts {
            podcasts,
            subscriptions,
            subscription_changes,
            episode_actions,
            episode_urls,
            episode_refs,
        })
    }

    async fn adopt_episode(&self, episode_id: Uuid, podcast_id: Uuid) -> Result<()> {
        let episode = uuid_str(&episode_id);
        let podcast = uuid_str(&podcast_id);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for sql in [
            "UPDATE episodes SET podcast_id = ? WHERE id = ?",
            "UPDATE episode_fingerprints SET podcast_id = ? WHERE episode_id = ?",
            "UPDATE analysis_jobs SET podcast_id = ? WHERE episode_id = ?",
        ] {
            sqlx::query(sql)
                .bind(&podcast)
                .bind(&episode)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    async fn feed_token(
        &self,
        user_id: Uuid,
        candidate: &str,
        now: DateTime<Utc>,
    ) -> Result<String> {
        let user = uuid_str(&user_id);
        sqlx::query(
            "INSERT INTO feed_tokens (user_id, token, created_at) VALUES (?, ?, ?)
             ON CONFLICT (user_id) DO NOTHING",
        )
        .bind(&user)
        .bind(candidate)
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        sqlx::query_scalar("SELECT token FROM feed_tokens WHERE user_id = ?")
            .bind(&user)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    async fn rotate_feed_token(
        &self,
        user_id: Uuid,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO feed_tokens (user_id, token, created_at) VALUES (?, ?, ?)
             ON CONFLICT (user_id) DO UPDATE SET token = excluded.token,
                                                 created_at = excluded.created_at",
        )
        .bind(uuid_str(&user_id))
        .bind(token)
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn user_by_feed_token(&self, token: &str) -> Result<Option<User>> {
        let row: Option<SqliteUserRow> = sqlx::query_as(
            "SELECT u.id, u.username, u.password_hash, u.email, u.is_active, u.is_admin,
                    u.created_at
             FROM feed_tokens ft JOIN users u ON u.id = ft.user_id
             WHERE ft.token = ?",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }
}
