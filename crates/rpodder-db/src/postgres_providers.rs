//! `ProviderRepo` for PostgreSQL (docs/specs/provider-plugins.md, "Data &
//! migrations").

use chrono::{DateTime, Utc};
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::repo::{ProviderRepo, Result};
use rpodder_core::types::*;

use crate::postgres::{PgRepo, UserRow, db_err};
use crate::{parse_provider_access, provider_cols};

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
    latest_checked_at: Option<DateTime<Utc>>,
    health: Option<String>,
    health_message: Option<String>,
    health_checked_at: Option<DateTime<Utc>>,
    last_sync_at: Option<DateTime<Utc>>,
    last_sync_error: Option<String>,
    last_sync_report: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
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
            latest_checked_at: r.latest_checked_at,
            health: r.health,
            health_message: r.health_message,
            health_checked_at: r.health_checked_at,
            last_sync_at: r.last_sync_at,
            last_sync_error: r.last_sync_error,
            last_sync_report: r.last_sync_report,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct MappingRow {
    provider_id: String,
    external_id: String,
    podcast_id: Uuid,
    last_synced_at: Option<DateTime<Utc>>,
    subscribers: i64,
    resolved: bool,
}

async fn provider_by_id<'e>(
    ex: impl sqlx::PgExecutor<'e>,
    id: &str,
) -> Result<Option<ProviderRow>> {
    let row: Option<ProviderDbRow> = sqlx::query_as(concat!(
        "SELECT ",
        provider_cols!(),
        " FROM providers WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(ex)
    .await
    .map_err(db_err)?;
    row.map(ProviderRow::try_from).transpose()
}

/// The access rule of `user_can_access`, for a provider aliased `p` and the
/// user bound as `$1`.
macro_rules! access_rule {
    () => {
        "FROM providers p JOIN users u ON u.id = $1
         WHERE p.enabled AND u.is_active
           AND (p.access = 'all' OR EXISTS (SELECT 1 FROM provider_users pu
                WHERE pu.provider_id = p.id AND pu.user_id = $1))"
    };
}

/// The four columns `rebase_feed_urls` rewrites, each with the pairs as a set.
/// `$1` podcast ids, `$2` old prefixes, `$3` new prefixes (one per move).
/// substr instead of LIKE, so that `_` and `%` in a base are literal.
const MEDIA_UPDATES: [&str; 2] = [
    "UPDATE episode_urls t SET url = m.new_prefix || substr(t.url, length(m.old_prefix) + 1)
     FROM episodes e, unnest($1::uuid[], $2::text[], $3::text[]) AS m(podcast_id, old_prefix, new_prefix)
     WHERE e.id = t.episode_id AND e.podcast_id = m.podcast_id
       AND substr(t.url, 1, length(m.old_prefix)) = m.old_prefix",
    "UPDATE episode_actions t
     SET episode_ref_url = m.new_prefix || substr(t.episode_ref_url, length(m.old_prefix) + 1)
     FROM episodes e, unnest($1::uuid[], $2::text[], $3::text[]) AS m(podcast_id, old_prefix, new_prefix)
     WHERE e.id = t.episode_id AND e.podcast_id = m.podcast_id
       AND substr(t.episode_ref_url, 1, length(m.old_prefix)) = m.old_prefix",
];

const REBASE_UPDATES: [&str; 4] = [
    "UPDATE podcast_urls t SET url = p.new_url
     FROM unnest($1::text[], $2::text[]) AS p(old_url, new_url) WHERE t.url = p.old_url",
    "UPDATE subscriptions t SET ref_url = p.new_url
     FROM unnest($1::text[], $2::text[]) AS p(old_url, new_url) WHERE t.ref_url = p.old_url",
    "UPDATE subscription_changes t SET ref_url = p.new_url
     FROM unnest($1::text[], $2::text[]) AS p(old_url, new_url) WHERE t.ref_url = p.old_url",
    "UPDATE episode_actions t SET podcast_ref_url = p.new_url
     FROM unnest($1::text[], $2::text[]) AS p(old_url, new_url)
     WHERE t.podcast_ref_url = p.old_url",
];

impl ProviderRepo for PgRepo {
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
            "INSERT INTO providers (id, created_at, updated_at) VALUES ($1, $2, $2)
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(id)
        .bind(now)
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
            "UPDATE providers SET enabled = $1, access = $2, config = $3,
                    settings_rev = settings_rev + 1, updated_at = $4,
                    disabled_reason = NULL, disabled_detail = NULL,
                    health_message = CASE WHEN $1 AND $5 AND health = 'auth'
                                          THEN NULL ELSE health_message END,
                    health = CASE WHEN $1 AND $5 AND health = 'auth' THEN NULL ELSE health END
             WHERE id = $6",
        )
        .bind(s.enabled)
        .bind(s.access.as_str())
        .bind(&s.config)
        .bind(now)
        .bind(clear_auth)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query("DELETE FROM provider_users WHERE provider_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        if !s.users.is_empty() {
            sqlx::query(
                "INSERT INTO provider_users (provider_id, user_id)
                 SELECT $1, u FROM unnest($2::uuid[]) AS u
                 ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(&s.users)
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
            "UPDATE providers SET config = $1, plugin_version = $2, config_version = $3,
                    updated_at = $4,
                    enabled = CASE WHEN $5::text IS NULL THEN enabled ELSE FALSE END,
                    disabled_reason = CASE WHEN $5::text IS NULL THEN disabled_reason
                                           ELSE 'config_changed' END,
                    disabled_detail = COALESCE($5::text, disabled_detail)
             WHERE id = $6",
        )
        .bind(config)
        .bind(plugin_version)
        .bind(config_version)
        .bind(now)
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
            "UPDATE providers SET install_repo = $1, install_tag = $2, updated_at = $3,
                    latest_tag = CASE WHEN $4 THEN NULL ELSE latest_tag END,
                    latest_checked_at = CASE WHEN $4 THEN NULL ELSE latest_checked_at END
             WHERE id = $5",
        )
        .bind(repo)
        .bind(tag)
        .bind(now)
        .bind(uninstalled)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn set_latest(&self, id: &str, tag: &str, checked_at: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE providers SET latest_tag = $1, latest_checked_at = $2 WHERE id = $3")
            .bind(tag)
            .bind(checked_at)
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
            "UPDATE providers SET health = $1, health_message = $2, health_checked_at = $3
             WHERE id = $4 AND ($5::bigint IS NULL OR settings_rev = $5)",
        )
        .bind(health)
        .bind(message)
        .bind(at)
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
            "UPDATE providers SET last_sync_at = $1, last_sync_error = $2, last_sync_report = $3
             WHERE id = $4",
        )
        .bind(at)
        .bind(error)
        .bind(report)
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn provider_users(&self, id: &str) -> Result<Vec<Uuid>> {
        sqlx::query_scalar(
            "SELECT user_id FROM provider_users WHERE provider_id = $1 ORDER BY user_id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
    }

    async fn user_can_access(&self, provider_id: &str, user_id: Uuid) -> Result<bool> {
        sqlx::query_scalar(concat!(
            "SELECT EXISTS (SELECT 1 ",
            access_rule!(),
            " AND p.id = $2)"
        ))
        .bind(user_id)
        .bind(provider_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    async fn accessible_providers(&self, user_id: Uuid) -> Result<Vec<String>> {
        let mut ids: Vec<String> = sqlx::query_scalar(concat!(
            "SELECT p.id ",
            access_rule!(),
            " AND EXISTS (SELECT 1 FROM provider_podcasts pp WHERE pp.provider_id = p.id)"
        ))
        .bind(user_id)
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
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (provider_id, external_id) DO UPDATE SET
                 podcast_id = EXCLUDED.podcast_id,
                 resolved = provider_podcasts.resolved OR EXCLUDED.resolved",
        )
        .bind(provider_id)
        .bind(external_id)
        .bind(podcast_id)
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
             WHERE pp.provider_id = $1",
        )
        .bind(provider_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut out: Vec<ProviderPodcastRow> = rows
            .into_iter()
            .map(|r| ProviderPodcastRow {
                provider_id: r.provider_id,
                external_id: r.external_id,
                podcast_id: r.podcast_id,
                last_synced_at: r.last_synced_at,
                subscribers: r.subscribers,
                resolved: r.resolved,
            })
            .collect();
        // Byte order of the id: PostgreSQL's collation could order it otherwise.
        out.sort_by(|a, b| a.external_id.cmp(&b.external_id));
        Ok(out)
    }

    async fn provider_for_podcast(&self, podcast_id: Uuid) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT provider_id FROM provider_podcasts WHERE podcast_id = $1")
            .bind(podcast_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)
    }

    async fn set_podcast_synced(&self, podcast_id: Uuid, at: DateTime<Utc>) -> Result<()> {
        sqlx::query("UPDATE provider_podcasts SET last_synced_at = $1 WHERE podcast_id = $2")
            .bind(at)
            .bind(podcast_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn provider_podcast_urls(&self) -> Result<Vec<(Uuid, String, String, String)>> {
        sqlx::query_as(
            "SELECT pp.podcast_id, pp.provider_id, pp.external_id, pu.url
             FROM provider_podcasts pp
             JOIN podcast_urls pu ON pu.podcast_id = pp.podcast_id
             WHERE pu.\"order\" = (SELECT MIN(\"order\") FROM podcast_urls
                                   WHERE podcast_id = pp.podcast_id)
             ORDER BY pp.podcast_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)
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
        let (old, new): (Vec<&str>, Vec<&str>) =
            pairs.iter().map(|(o, n)| (o.as_str(), n.as_str())).unzip();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let mut changed = [0i64; 4];
        for (n, sql) in changed.iter_mut().zip(REBASE_UPDATES) {
            *n = sqlx::query(sql)
                .bind(&old)
                .bind(&new)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?
                .rows_affected() as i64;
        }
        // Own media URLs: one set-based UPDATE per column over all moves.
        let ids: Vec<Uuid> = media.iter().map(|m| m.podcast_id).collect();
        let olds: Vec<&str> = media.iter().map(|m| m.old_prefix.as_str()).collect();
        let news: Vec<&str> = media.iter().map(|m| m.new_prefix.as_str()).collect();
        let mut moved = [0i64; 2];
        for (n, sql) in moved.iter_mut().zip(MEDIA_UPDATES) {
            *n = sqlx::query(sql)
                .bind(&ids)
                .bind(&olds)
                .bind(&news)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?
                .rows_affected() as i64;
        }
        let [episode_urls, episode_refs] = moved;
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
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for sql in [
            "UPDATE episodes SET podcast_id = $1 WHERE id = $2",
            "UPDATE episode_fingerprints SET podcast_id = $1 WHERE episode_id = $2",
            "UPDATE analysis_jobs SET podcast_id = $1 WHERE episode_id = $2",
        ] {
            sqlx::query(sql)
                .bind(podcast_id)
                .bind(episode_id)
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
        sqlx::query(
            "INSERT INTO feed_tokens (user_id, token, created_at) VALUES ($1, $2, $3)
             ON CONFLICT (user_id) DO NOTHING",
        )
        .bind(user_id)
        .bind(candidate)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        sqlx::query_scalar("SELECT token FROM feed_tokens WHERE user_id = $1")
            .bind(user_id)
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
            "INSERT INTO feed_tokens (user_id, token, created_at) VALUES ($1, $2, $3)
             ON CONFLICT (user_id) DO UPDATE SET token = EXCLUDED.token,
                                                 created_at = EXCLUDED.created_at",
        )
        .bind(user_id)
        .bind(token)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn user_by_feed_token(&self, token: &str) -> Result<Option<User>> {
        let row: Option<UserRow> = sqlx::query_as(
            "SELECT u.id, u.username, u.password_hash, u.email, u.is_active, u.is_admin,
                    u.created_at
             FROM feed_tokens ft JOIN users u ON u.id = ft.user_id
             WHERE ft.token = $1",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }
}
