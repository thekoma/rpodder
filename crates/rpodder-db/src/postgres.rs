use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use rpodder_core::error::AppError;
use rpodder_core::listening::{self, ListeningData, PodcastRef, SkipRow, Stretch};
use rpodder_core::repo::{self, Result};
use rpodder_core::types::*;

#[derive(Clone)]
pub struct PgRepo {
    pub pool: PgPool,
}

impl PgRepo {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

pub(crate) fn db_err(e: sqlx::Error) -> AppError {
    AppError::Internal(e.to_string())
}

// ---------------------------------------------------------------------------
// UserRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    username: String,
    password_hash: String,
    email: Option<String>,
    is_active: bool,
    is_admin: bool,
    created_at: DateTime<Utc>,
}

impl From<UserRow> for User {
    fn from(r: UserRow) -> Self {
        User {
            id: r.id,
            username: r.username,
            password_hash: r.password_hash,
            email: r.email,
            is_active: r.is_active,
            is_admin: r.is_admin,
            created_at: r.created_at,
        }
    }
}

impl repo::UserRepo for PgRepo {
    async fn create(
        &self,
        username: &str,
        password_hash: &str,
        email: Option<&str>,
    ) -> Result<User> {
        let id = Uuid::now_v7();
        let row: UserRow = sqlx::query_as(
            "INSERT INTO users (id, username, password_hash, email)
             VALUES ($1, $2, $3, $4)
             RETURNING id, username, password_hash, email, is_active, is_admin, created_at",
        )
        .bind(id)
        .bind(username)
        .bind(password_hash)
        .bind(email)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(dbe) if dbe.is_unique_violation() => {
                AppError::Conflict(format!("user '{username}' already exists"))
            }
            _ => db_err(e),
        })?;
        Ok(row.into())
    }

    async fn find_by_username(&self, username: &str) -> Result<Option<User>> {
        let row: Option<UserRow> = sqlx::query_as(
            "SELECT id, username, password_hash, email, is_active, is_admin, created_at
             FROM users WHERE LOWER(username) = LOWER($1)",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn find_by_id(&self, id: Uuid) -> Result<Option<User>> {
        let row: Option<UserRow> = sqlx::query_as(
            "SELECT id, username, password_hash, email, is_active, is_admin, created_at
             FROM users WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn list_all(&self) -> Result<Vec<User>> {
        let rows: Vec<UserRow> = sqlx::query_as(
            "SELECT id, username, password_hash, email, is_active, is_admin, created_at
             FROM users ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn set_admin(&self, user_id: Uuid, is_admin: bool) -> Result<()> {
        sqlx::query("UPDATE users SET is_admin = $1 WHERE id = $2")
            .bind(is_admin)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn set_active(&self, user_id: Uuid, is_active: bool) -> Result<()> {
        sqlx::query("UPDATE users SET is_active = $1 WHERE id = $2")
            .bind(is_active)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn delete(&self, user_id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn count_active(&self) -> Result<i64> {
        let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE is_active = true")
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(row.0)
    }

    async fn update_password(&self, user_id: Uuid, password_hash: &str) -> Result<()> {
        sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
            .bind(password_hash)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn find_by_email(&self, email: &str) -> Result<Option<User>> {
        let row: Option<UserRow> = sqlx::query_as(
            "SELECT id, username, password_hash, email, is_active, is_admin, created_at
             FROM users WHERE LOWER(email) = LOWER($1)",
        )
        .bind(email)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn find_by_sso_subject(&self, subject: &str) -> Result<Option<User>> {
        let row: Option<UserRow> = sqlx::query_as(
            "SELECT id, username, password_hash, email, is_active, is_admin, created_at
             FROM users WHERE sso_subject = $1",
        )
        .bind(subject)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn sso_grace_open(&self, user_id: Uuid) -> Result<bool> {
        let found: Option<(i32,)> =
            sqlx::query_as("SELECT 1 FROM users WHERE id = $1 AND sso_grace_until > NOW()")
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(found.is_some())
    }

    async fn link_sso_subject(&self, user_id: Uuid, subject: &str) -> Result<bool> {
        let result =
            sqlx::query("UPDATE users SET sso_subject = $1 WHERE id = $2 AND sso_subject IS NULL")
                .bind(subject)
                .bind(user_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(result.rows_affected() == 1)
    }
}

// ---------------------------------------------------------------------------
// SessionRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: Uuid,
    user_id: Uuid,
    token: String,
    expires_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

impl From<SessionRow> for Session {
    fn from(r: SessionRow) -> Self {
        Session {
            id: r.id,
            user_id: r.user_id,
            token: r.token,
            expires_at: r.expires_at,
            created_at: r.created_at,
        }
    }
}

// ---------------------------------------------------------------------------
// DeviceRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct DeviceRow {
    id: Uuid,
    user_id: Uuid,
    device_id: String,
    caption: String,
    device_type: String,
    sync_group_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<DeviceRow> for Device {
    fn from(r: DeviceRow) -> Self {
        Device {
            id: r.id,
            user_id: r.user_id,
            device_id: r.device_id,
            caption: r.caption,
            device_type: parse_device_type(&r.device_type),
            sync_group_id: r.sync_group_id,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

fn parse_device_type(s: &str) -> DeviceType {
    match s {
        "desktop" => DeviceType::Desktop,
        "laptop" => DeviceType::Laptop,
        "mobile" => DeviceType::Mobile,
        "server" => DeviceType::Server,
        "tablet" => DeviceType::Tablet,
        _ => DeviceType::Other,
    }
}

fn device_type_str(dt: DeviceType) -> &'static str {
    match dt {
        DeviceType::Desktop => "desktop",
        DeviceType::Laptop => "laptop",
        DeviceType::Mobile => "mobile",
        DeviceType::Server => "server",
        DeviceType::Tablet => "tablet",
        DeviceType::Other => "other",
    }
}

impl repo::DeviceRepo for PgRepo {
    async fn upsert(&self, device: &Device) -> Result<Device> {
        let row: DeviceRow = sqlx::query_as(
            "INSERT INTO devices (id, user_id, device_id, caption, device_type, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (user_id, device_id)
             DO UPDATE SET caption = EXCLUDED.caption, device_type = EXCLUDED.device_type, updated_at = EXCLUDED.updated_at
             RETURNING id, user_id, device_id, caption, device_type, sync_group_id, created_at, updated_at",
        )
        .bind(device.id)
        .bind(device.user_id)
        .bind(&device.device_id)
        .bind(&device.caption)
        .bind(device_type_str(device.device_type))
        .bind(device.created_at)
        .bind(device.updated_at)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.into())
    }

    async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<Device>> {
        let rows: Vec<DeviceRow> = sqlx::query_as(
            "SELECT id, user_id, device_id, caption, device_type, sync_group_id, created_at, updated_at
             FROM devices WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn find_by_uid(&self, user_id: Uuid, device_id: &str) -> Result<Option<Device>> {
        let row: Option<DeviceRow> = sqlx::query_as(
            "SELECT id, user_id, device_id, caption, device_type, sync_group_id, created_at, updated_at
             FROM devices WHERE user_id = $1 AND device_id = $2",
        )
        .bind(user_id)
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }
}

// ---------------------------------------------------------------------------
// PodcastRepo (partial — get_or_create_for_url needed for subscriptions)
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct PodcastRow {
    id: Uuid,
    title: String,
    description: String,
    link: Option<String>,
    language: Option<String>,
    logo_url: Option<String>,
    author: Option<String>,
    subscribers: i64,
    episode_count: i64,
    last_update: Option<DateTime<Utc>>,
    update_interval_hours: i32,
    content_hash: i64,
    etag: Option<String>,
    http_last_modified: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<PodcastRow> for Podcast {
    fn from(r: PodcastRow) -> Self {
        Podcast {
            id: r.id,
            title: r.title,
            description: r.description,
            link: r.link,
            language: r.language,
            logo_url: r.logo_url,
            author: r.author,
            subscribers: r.subscribers,
            episode_count: r.episode_count,
            last_update: r.last_update,
            update_interval_hours: r.update_interval_hours,
            content_hash: r.content_hash,
            etag: r.etag,
            http_last_modified: r.http_last_modified,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

impl repo::PodcastRepo for PgRepo {
    async fn titles_by_ids(&self, ids: &[Uuid]) -> Result<HashMap<Uuid, String>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(Uuid, String)> =
            sqlx::query_as("SELECT id, title FROM podcasts WHERE id = ANY($1)")
                .bind(ids)
                .fetch_all(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(rows.into_iter().collect())
    }

    async fn add_url(&self, podcast_id: Uuid, url: &str) -> Result<()> {
        let max_order: Option<(i32,)> = sqlx::query_as(
            "SELECT COALESCE(MAX(\"order\"), -1) FROM podcast_urls WHERE podcast_id = $1",
        )
        .bind(podcast_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let next_order = max_order.map(|r| r.0 + 1).unwrap_or(0);

        sqlx::query(
            "INSERT INTO podcast_urls (id, podcast_id, url, \"order\") VALUES ($1, $2, $3, $4) ON CONFLICT (url) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(podcast_id)
        .bind(url)
        .bind(next_order)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn get_or_create_for_url(&self, url: &str) -> Result<(Podcast, bool)> {
        // Check if a podcast with this URL already exists
        if let Some(podcast) = self.find_by_url(url).await? {
            return Ok((podcast, false));
        }

        // Create a stub podcast and its URL entry
        let id = Uuid::now_v7();
        let url_id = Uuid::now_v7();
        let now = Utc::now();

        // Podcast and URL rows commit together; a concurrent caller that
        // claimed the URL first wins and its podcast is returned instead.
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row: PodcastRow = sqlx::query_as(
            "INSERT INTO podcasts (id, title, created_at, updated_at)
             VALUES ($1, $2, $3, $3)
             RETURNING id, title, description, link, language, logo_url, author,
                       subscribers, episode_count, last_update, update_interval_hours,
                       content_hash, etag, http_last_modified, created_at, updated_at",
        )
        .bind(id)
        .bind(url) // Use URL as initial title
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;

        let claimed = sqlx::query(
            "INSERT INTO podcast_urls (id, podcast_id, url, \"order\")
             VALUES ($1, $2, $3, 0)
             ON CONFLICT (url) DO NOTHING",
        )
        .bind(url_id)
        .bind(id)
        .bind(url)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1;
        if !claimed {
            tx.rollback().await.map_err(db_err)?;
            let podcast = self.find_by_url(url).await?.ok_or_else(|| {
                AppError::Internal(format!("podcast URL {url} claimed but not found"))
            })?;
            return Ok((podcast, false));
        }
        tx.commit().await.map_err(db_err)?;

        Ok((row.into(), true))
    }

    async fn find_by_url(&self, url: &str) -> Result<Option<Podcast>> {
        let row: Option<PodcastRow> = sqlx::query_as(
            "SELECT p.id, p.title, p.description, p.link, p.language, p.logo_url, p.author,
                    p.subscribers, p.episode_count, p.last_update, p.update_interval_hours,
                    p.content_hash, p.etag, p.http_last_modified, p.created_at, p.updated_at
             FROM podcasts p
             JOIN podcast_urls pu ON pu.podcast_id = p.id
             WHERE pu.url = $1",
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn find_by_id(&self, id: Uuid) -> Result<Option<Podcast>> {
        let row: Option<PodcastRow> = sqlx::query_as(
            "SELECT id, title, description, link, language, logo_url, author,
                    subscribers, episode_count, last_update, update_interval_hours,
                    content_hash, etag, http_last_modified, created_at, updated_at
             FROM podcasts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn update(&self, podcast: &Podcast) -> Result<()> {
        sqlx::query(
            "UPDATE podcasts SET title = $2, description = $3, link = $4, language = $5,
                    logo_url = $6, author = $7, episode_count = $8,
                    last_update = $9, update_interval_hours = $10,
                    content_hash = $11, etag = $12, http_last_modified = $13, updated_at = $14
             WHERE id = $1",
        )
        .bind(podcast.id)
        .bind(&podcast.title)
        .bind(&podcast.description)
        .bind(&podcast.link)
        .bind(&podcast.language)
        .bind(&podcast.logo_url)
        .bind(&podcast.author)
        .bind(podcast.episode_count)
        .bind(podcast.last_update)
        .bind(podcast.update_interval_hours)
        .bind(podcast.content_hash)
        .bind(&podcast.etag)
        .bind(&podcast.http_last_modified)
        .bind(podcast.updated_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn delete(&self, id: Uuid) -> Result<()> {
        // CASCADE will handle podcast_urls, episodes, episode_urls, tags
        sqlx::query("DELETE FROM podcast_urls WHERE podcast_id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM podcasts WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn toplist(&self, count: i64, language: Option<&str>) -> Result<Vec<Podcast>> {
        let rows: Vec<PodcastRow> = if let Some(lang) = language {
            sqlx::query_as(
                "SELECT id, title, description, link, language, logo_url, author,
                        subscribers, episode_count, last_update, update_interval_hours,
                        content_hash, etag, http_last_modified, created_at, updated_at
                 FROM podcasts WHERE language = $1 ORDER BY subscribers DESC LIMIT $2",
            )
            .bind(lang)
            .bind(count)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        } else {
            sqlx::query_as(
                "SELECT id, title, description, link, language, logo_url, author,
                        subscribers, episode_count, last_update, update_interval_hours,
                        content_hash, etag, http_last_modified, created_at, updated_at
                 FROM podcasts ORDER BY subscribers DESC LIMIT $1",
            )
            .bind(count)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        };
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn search(&self, query: &str, limit: i64) -> Result<Vec<Podcast>> {
        // Try prefix matching with to_tsquery first, fallback to ILIKE
        let prefix_query = query
            .split_whitespace()
            .map(|w| format!("{w}:*"))
            .collect::<Vec<_>>()
            .join(" & ");

        let rows: Vec<PodcastRow> = sqlx::query_as(
            "SELECT id, title, description, link, language, logo_url, author,
                    subscribers, episode_count, last_update, update_interval_hours,
                    content_hash, etag, http_last_modified, created_at, updated_at
             FROM podcasts
             WHERE search_vector @@ to_tsquery('english', $1)
             ORDER BY subscribers DESC LIMIT $2",
        )
        .bind(&prefix_query)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        if !rows.is_empty() {
            return Ok(rows.into_iter().map(Into::into).collect());
        }

        // Fallback: ILIKE
        let like_pattern = format!("%{query}%");
        let rows: Vec<PodcastRow> = sqlx::query_as(
            "SELECT id, title, description, link, language, logo_url, author,
                    subscribers, episode_count, last_update, update_interval_hours,
                    content_hash, etag, http_last_modified, created_at, updated_at
             FROM podcasts
             WHERE title ILIKE $1 OR author ILIKE $1 OR description ILIKE $1
             ORDER BY subscribers DESC LIMIT $2",
        )
        .bind(&like_pattern)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

// ---------------------------------------------------------------------------
// SubscriptionRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct SubscriptionRow {
    id: Uuid,
    user_id: Uuid,
    device_id: Uuid,
    podcast_id: Uuid,
    ref_url: String,
    created_at: DateTime<Utc>,
}

impl From<SubscriptionRow> for Subscription {
    fn from(r: SubscriptionRow) -> Self {
        Subscription {
            id: r.id,
            user_id: r.user_id,
            device_id: r.device_id,
            podcast_id: r.podcast_id,
            ref_url: r.ref_url,
            created_at: r.created_at,
        }
    }
}

#[derive(sqlx::FromRow)]
struct SubChangeRow {
    id: Uuid,
    user_id: Uuid,
    device_id: Uuid,
    podcast_id: Uuid,
    action: String,
    ref_url: String,
    timestamp: DateTime<Utc>,
}

impl From<SubChangeRow> for SubscriptionChange {
    fn from(r: SubChangeRow) -> Self {
        SubscriptionChange {
            id: r.id,
            user_id: r.user_id,
            device_id: r.device_id,
            podcast_id: r.podcast_id,
            action: match r.action.as_str() {
                "subscribe" => SubscriptionAction::Subscribe,
                _ => SubscriptionAction::Unsubscribe,
            },
            ref_url: r.ref_url,
            timestamp: r.timestamp,
        }
    }
}

impl repo::SubscriptionRepo for PgRepo {
    async fn subscribe(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        podcast_id: Uuid,
        ref_url: &str,
    ) -> Result<()> {
        let sub_id = Uuid::now_v7();
        let result = sqlx::query(
            "INSERT INTO subscriptions (id, user_id, device_id, podcast_id, ref_url)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (user_id, device_id, podcast_id) DO NOTHING",
        )
        .bind(sub_id)
        .bind(user_id)
        .bind(device_id)
        .bind(podcast_id)
        .bind(ref_url)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // Only log change and update count if a row was actually inserted
        if result.rows_affected() > 0 {
            let change_id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO subscription_changes (id, user_id, device_id, podcast_id, action, ref_url)
                 VALUES ($1, $2, $3, $4, 'subscribe', $5)",
            )
            .bind(change_id)
            .bind(user_id)
            .bind(device_id)
            .bind(podcast_id)
            .bind(ref_url)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

            let _ = sqlx::query(
                "UPDATE podcasts SET subscribers = (
                    SELECT COUNT(DISTINCT user_id) FROM subscriptions WHERE podcast_id = $1
                 ) WHERE id = $1",
            )
            .bind(podcast_id)
            .execute(&self.pool)
            .await;
        }

        Ok(())
    }

    async fn unsubscribe(&self, user_id: Uuid, device_id: Uuid, podcast_id: Uuid) -> Result<()> {
        // Get the ref_url before deleting
        let row: Option<SubscriptionRow> = sqlx::query_as(
            "SELECT id, user_id, device_id, podcast_id, ref_url, created_at
             FROM subscriptions WHERE user_id = $1 AND device_id = $2 AND podcast_id = $3",
        )
        .bind(user_id)
        .bind(device_id)
        .bind(podcast_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        let ref_url = row.map(|r| r.ref_url).unwrap_or_default();

        sqlx::query(
            "DELETE FROM subscriptions WHERE user_id = $1 AND device_id = $2 AND podcast_id = $3",
        )
        .bind(user_id)
        .bind(device_id)
        .bind(podcast_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // Record the change
        let change_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO subscription_changes (id, user_id, device_id, podcast_id, action, ref_url)
             VALUES ($1, $2, $3, $4, 'unsubscribe', $5)",
        )
        .bind(change_id)
        .bind(user_id)
        .bind(device_id)
        .bind(podcast_id)
        .bind(&ref_url)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        // Update subscriber count
        let _ = sqlx::query(
            "UPDATE podcasts SET subscribers = (
                SELECT COUNT(DISTINCT user_id) FROM subscriptions WHERE podcast_id = $1
             ) WHERE id = $1",
        )
        .bind(podcast_id)
        .execute(&self.pool)
        .await;

        Ok(())
    }

    async fn list_for_device(&self, user_id: Uuid, device_id: Uuid) -> Result<Vec<Subscription>> {
        let rows: Vec<SubscriptionRow> = sqlx::query_as(
            "SELECT id, user_id, device_id, podcast_id, ref_url, created_at
             FROM subscriptions WHERE user_id = $1 AND device_id = $2",
        )
        .bind(user_id)
        .bind(device_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<Subscription>> {
        let rows: Vec<SubscriptionRow> = sqlx::query_as(
            "SELECT DISTINCT ON (podcast_id) id, user_id, device_id, podcast_id, ref_url, created_at
             FROM subscriptions WHERE user_id = $1
             ORDER BY podcast_id, created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn changes_since(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        since: DateTime<Utc>,
    ) -> Result<Vec<SubscriptionChange>> {
        let rows: Vec<SubChangeRow> = sqlx::query_as(
            "SELECT id, user_id, device_id, podcast_id, action, ref_url, timestamp
             FROM subscription_changes
             WHERE user_id = $1 AND device_id = $2 AND timestamp > $3
             ORDER BY timestamp",
        )
        .bind(user_id)
        .bind(device_id)
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn is_subscribed(&self, user_id: Uuid, podcast_id: Uuid) -> Result<bool> {
        let (subscribed,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM subscriptions WHERE user_id = $1 AND podcast_id = $2)",
        )
        .bind(user_id)
        .bind(podcast_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(subscribed)
    }

    async fn migrate_podcast(&self, from_podcast_id: Uuid, to_podcast_id: Uuid) -> Result<()> {
        sqlx::query("UPDATE subscriptions SET podcast_id = $2 WHERE podcast_id = $1")
            .bind(from_podcast_id)
            .bind(to_podcast_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        sqlx::query("UPDATE subscription_changes SET podcast_id = $2 WHERE podcast_id = $1")
            .bind(from_podcast_id)
            .bind(to_podcast_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// EpisodeRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
pub(crate) struct EpisodeRow {
    id: Uuid,
    podcast_id: Uuid,
    guid: Option<String>,
    title: String,
    description: String,
    link: Option<String>,
    released: Option<DateTime<Utc>>,
    duration: Option<i64>,
    filesize: Option<i64>,
    mimetype: Option<String>,
    content_hash: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<EpisodeRow> for Episode {
    fn from(r: EpisodeRow) -> Self {
        Episode {
            id: r.id,
            podcast_id: r.podcast_id,
            guid: r.guid,
            title: r.title,
            description: r.description,
            link: r.link,
            released: r.released,
            duration: r.duration,
            filesize: r.filesize,
            mimetype: r.mimetype,
            content_hash: r.content_hash,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

impl PgRepo {
    async fn episode_by_url(&self, url: &str) -> Result<Option<Episode>> {
        let row: Option<EpisodeRow> = sqlx::query_as(
            "SELECT e.id, e.podcast_id, e.guid, e.title, e.description, e.link,
                    e.released, e.duration, e.filesize, e.mimetype, e.content_hash,
                    e.created_at, e.updated_at
             FROM episodes e
             JOIN episode_urls eu ON eu.episode_id = e.id
             WHERE eu.url = $1",
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }
}

impl repo::EpisodeRepo for PgRepo {
    async fn delete_superseded(
        &self,
        podcast_id: Uuid,
        guids: &[String],
        links: &[String],
        keep: &[Uuid],
    ) -> Result<u64> {
        if guids.is_empty() || links.is_empty() {
            return Ok(0);
        }
        let result = sqlx::query(
            "DELETE FROM episodes
             WHERE podcast_id = $1 AND mimetype IS NULL
               AND guid = ANY($2)
               AND id IN (SELECT episode_id FROM episode_urls WHERE url = ANY($3))
               AND NOT (id = ANY($4))",
        )
        .bind(podcast_id)
        .bind(guids)
        .bind(links)
        .bind(keep)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(result.rows_affected())
    }

    async fn find_podcast_id_by_episode_url(&self, url: &str) -> Result<Option<Uuid>> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "SELECT e.podcast_id FROM episodes e JOIN episode_urls eu ON eu.episode_id = e.id WHERE eu.url = $1 LIMIT 1",
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(|r| r.0))
    }

    async fn get_or_create_for_url(&self, podcast_id: Uuid, url: &str) -> Result<(Episode, bool)> {
        if let Some(episode) = self.episode_by_url(url).await? {
            return Ok((episode, false));
        }

        let id = Uuid::now_v7();
        let url_id = Uuid::now_v7();
        let now = Utc::now();

        // Episode and URL rows commit together; a concurrent caller that
        // claimed the URL first wins and its episode is returned instead.
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row: EpisodeRow = sqlx::query_as(
            "INSERT INTO episodes (id, podcast_id, title, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $4)
             RETURNING id, podcast_id, guid, title, description, link,
                       released, duration, filesize, mimetype, content_hash,
                       created_at, updated_at",
        )
        .bind(id)
        .bind(podcast_id)
        .bind(url)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;

        let claimed = sqlx::query(
            "INSERT INTO episode_urls (id, episode_id, url, \"order\")
             VALUES ($1, $2, $3, 0)
             ON CONFLICT (url) DO NOTHING",
        )
        .bind(url_id)
        .bind(id)
        .bind(url)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected()
            == 1;
        if !claimed {
            tx.rollback().await.map_err(db_err)?;
            let episode = self.episode_by_url(url).await?.ok_or_else(|| {
                AppError::Internal(format!("episode URL {url} claimed but not found"))
            })?;
            return Ok((episode, false));
        }
        tx.commit().await.map_err(db_err)?;

        Ok((row.into(), true))
    }

    async fn find_by_id(&self, id: Uuid) -> Result<Option<Episode>> {
        let row: Option<EpisodeRow> = sqlx::query_as(
            "SELECT id, podcast_id, guid, title, description, link,
                    released, duration, filesize, mimetype, content_hash, created_at, updated_at
             FROM episodes WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn list_for_podcast(
        &self,
        podcast_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Episode>> {
        let rows: Vec<EpisodeRow> = sqlx::query_as(
            "SELECT id, podcast_id, guid, title, description, link,
                    released, duration, filesize, mimetype, content_hash, created_at, updated_at
             FROM episodes WHERE podcast_id = $1
             ORDER BY released DESC NULLS LAST, created_at DESC, id DESC
             LIMIT $2 OFFSET $3",
        )
        .bind(podcast_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn primary_urls(&self, episode_ids: &[Uuid]) -> Result<HashMap<Uuid, String>> {
        let mut urls = HashMap::new();
        if episode_ids.is_empty() {
            return Ok(urls);
        }
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT episode_id, url FROM episode_urls
             WHERE episode_id = ANY($1)
             ORDER BY episode_id, \"order\"",
        )
        .bind(episode_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        for (id, url) in rows {
            urls.entry(id).or_insert(url);
        }
        Ok(urls)
    }

    async fn update(&self, episode: &Episode) -> Result<()> {
        sqlx::query(
            "UPDATE episodes SET guid = $2, title = $3, description = $4, link = $5,
                    released = $6, duration = $7, filesize = $8, mimetype = $9,
                    content_hash = $10, updated_at = $11
             WHERE id = $1",
        )
        .bind(episode.id)
        .bind(&episode.guid)
        .bind(&episode.title)
        .bind(&episode.description)
        .bind(&episode.link)
        .bind(episode.released)
        .bind(episode.duration)
        .bind(episode.filesize)
        .bind(&episode.mimetype)
        .bind(episode.content_hash)
        .bind(episode.updated_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn find_by_url(&self, podcast_id: Uuid, url: &str) -> Result<Option<Episode>> {
        let row: Option<EpisodeRow> = sqlx::query_as(
            "SELECT e.id, e.podcast_id, e.guid, e.title, e.description, e.link,
                    e.released, e.duration, e.filesize, e.mimetype, e.content_hash,
                    e.created_at, e.updated_at
             FROM episodes e
             JOIN episode_urls eu ON eu.episode_id = e.id
             WHERE e.podcast_id = $1 AND eu.url = $2
             LIMIT 1",
        )
        .bind(podcast_id)
        .bind(url)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }
}

// ---------------------------------------------------------------------------
// EpisodeActionRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct EpActionRow {
    id: Uuid,
    user_id: Uuid,
    device_id: Option<Uuid>,
    episode_id: Uuid,
    action: String,
    podcast_ref_url: Option<String>,
    episode_ref_url: Option<String>,
    started: Option<i32>,
    position: Option<i32>,
    total: Option<i32>,
    timestamp: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

fn parse_action_type(s: &str) -> EpisodeActionType {
    match s {
        "download" => EpisodeActionType::Download,
        "play" => EpisodeActionType::Play,
        "delete" => EpisodeActionType::Delete,
        _ => EpisodeActionType::New,
    }
}

fn action_type_str(a: EpisodeActionType) -> &'static str {
    match a {
        EpisodeActionType::Download => "download",
        EpisodeActionType::Play => "play",
        EpisodeActionType::Delete => "delete",
        EpisodeActionType::New => "new",
    }
}

impl From<EpActionRow> for EpisodeAction {
    fn from(r: EpActionRow) -> Self {
        EpisodeAction {
            id: r.id,
            user_id: r.user_id,
            device_id: r.device_id,
            episode_id: r.episode_id,
            action: parse_action_type(&r.action),
            podcast_ref_url: r.podcast_ref_url,
            episode_ref_url: r.episode_ref_url,
            started: r.started,
            position: r.position,
            total: r.total,
            timestamp: r.timestamp,
            created_at: r.created_at,
        }
    }
}

impl repo::EpisodeActionRepo for PgRepo {
    async fn create(&self, action: &EpisodeAction) -> Result<()> {
        sqlx::query(
            "INSERT INTO episode_actions
                (id, user_id, device_id, episode_id, action, podcast_ref_url, episode_ref_url,
                 started, position, total, timestamp, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (user_id, episode_id, COALESCE(device_id, '00000000-0000-0000-0000-000000000000'), action, timestamp)
             DO UPDATE SET position = EXCLUDED.position, started = EXCLUDED.started, total = EXCLUDED.total,
                           created_at = EXCLUDED.created_at
             WHERE episode_actions.position IS DISTINCT FROM EXCLUDED.position
                OR episode_actions.started IS DISTINCT FROM EXCLUDED.started
                OR episode_actions.total IS DISTINCT FROM EXCLUDED.total",
        )
        .bind(action.id)
        .bind(action.user_id)
        .bind(action.device_id)
        .bind(action.episode_id)
        .bind(action_type_str(action.action))
        .bind(&action.podcast_ref_url)
        .bind(&action.episode_ref_url)
        .bind(action.started)
        .bind(action.position)
        .bind(action.total)
        .bind(action.timestamp)
        .bind(action.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn list(
        &self,
        user_id: Uuid,
        device_id: Option<Uuid>,
        podcast_id: Option<Uuid>,
        since: Option<DateTime<Utc>>,
        limit: Option<i64>,
    ) -> Result<Vec<EpisodeAction>> {
        // Build query dynamically based on filters
        let mut sql = String::from(
            "SELECT ea.id, ea.user_id, ea.device_id, ea.episode_id, ea.action,
                    ea.podcast_ref_url, ea.episode_ref_url,
                    ea.started, ea.position, ea.total, ea.timestamp, ea.created_at
             FROM episode_actions ea
             WHERE ea.user_id = $1",
        );
        let mut param_idx = 2u32;

        if device_id.is_some() {
            sql.push_str(&format!(" AND ea.device_id = ${param_idx}"));
            param_idx += 1;
        }
        if podcast_id.is_some() {
            sql.push_str(&format!(
                " AND ea.episode_id IN (SELECT id FROM episodes WHERE podcast_id = ${param_idx})"
            ));
            param_idx += 1;
        }
        if since.is_some() {
            sql.push_str(&format!(" AND ea.created_at > ${param_idx}"));
            param_idx += 1;
        }
        sql.push_str(" ORDER BY ea.created_at, ea.timestamp");
        if limit.is_some() {
            sql.push_str(&format!(" LIMIT ${param_idx}"));
        }

        let mut q = sqlx::query_as::<_, EpActionRow>(sqlx::AssertSqlSafe(sql)).bind(user_id);
        if let Some(did) = device_id {
            q = q.bind(did);
        }
        if let Some(pid) = podcast_id {
            q = q.bind(pid);
        }
        if let Some(s) = since {
            q = q.bind(s);
        }
        if let Some(l) = limit {
            q = q.bind(l);
        }

        let rows = q.fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn latest_plays(
        &self,
        user_id: Uuid,
        filter: &LatestPlaysFilter,
    ) -> Result<Vec<LatestPlay>> {
        let limit_param = if filter.podcast_id.is_some() {
            "$3"
        } else {
            "$2"
        };
        let sql = crate::latest_plays_sql(
            "$1",
            filter.podcast_id.map(|_| "$2"),
            filter.in_progress_only,
            filter.limit.map(|_| limit_param),
            "::INT8",
        );
        let mut q = sqlx::query_as::<_, PgLatestPlayRow>(sqlx::AssertSqlSafe(sql)).bind(user_id);
        if let Some(pid) = filter.podcast_id {
            q = q.bind(pid);
        }
        if let Some(limit) = filter.limit {
            q = q.bind(limit);
        }
        let rows = q.fetch_all(&self.pool).await.map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|r| LatestPlay {
                podcast_title: crate::meaningful_title(r.podcast_title, &r.podcast_url),
                episode_title: crate::meaningful_title(r.episode_title, &r.episode_url),
                podcast_url: r.podcast_url,
                podcast_logo_url: r.podcast_logo_url,
                episode_url: r.episode_url,
                mimetype: r.mimetype,
                position: r.pos,
                total: r.eff_total.and_then(|t| i32::try_from(t).ok()),
                timestamp: r.ts,
                device_uid: r.device_uid,
            })
            .collect())
    }
}

#[derive(sqlx::FromRow)]
struct PgLatestPlayRow {
    podcast_url: String,
    podcast_title: Option<String>,
    podcast_logo_url: Option<String>,
    episode_url: String,
    episode_title: Option<String>,
    mimetype: Option<String>,
    pos: i32,
    eff_total: Option<i64>,
    ts: DateTime<Utc>,
    device_uid: Option<String>,
}

// ---------------------------------------------------------------------------
// TagRepo
// ---------------------------------------------------------------------------

impl repo::TagRepo for PgRepo {
    async fn top_tags(&self, count: i64) -> Result<Vec<(String, i64)>> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT tag, COUNT(DISTINCT podcast_id) as cnt
             FROM tags
             GROUP BY tag
             ORDER BY cnt DESC
             LIMIT $1",
        )
        .bind(count)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows)
    }

    async fn podcasts_for_tag(&self, tag: &str, count: i64) -> Result<Vec<Podcast>> {
        let rows: Vec<PodcastRow> = sqlx::query_as(
            "SELECT DISTINCT p.id, p.title, p.description, p.link, p.language, p.logo_url, p.author,
                    p.subscribers, p.episode_count, p.last_update, p.update_interval_hours,
                    p.content_hash, p.etag, p.http_last_modified, p.created_at, p.updated_at
             FROM podcasts p
             JOIN tags t ON t.podcast_id = p.id
             WHERE LOWER(t.tag) = LOWER($1)
             ORDER BY p.subscribers DESC
             LIMIT $2",
        )
        .bind(tag)
        .bind(count)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn set_tags_for_podcast(&self, podcast_id: Uuid, tags: &[Tag]) -> Result<()> {
        // Delete existing feed tags for this podcast
        sqlx::query("DELETE FROM tags WHERE podcast_id = $1 AND source = 'feed'")
            .bind(podcast_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        for tag in tags {
            sqlx::query(
                "INSERT INTO tags (id, tag, source, user_id, podcast_id)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (tag, source, user_id, podcast_id) DO NOTHING",
            )
            .bind(tag.id)
            .bind(&tag.tag)
            .bind(match tag.source {
                TagSource::Feed => "feed",
                TagSource::User => "user",
            })
            .bind(tag.user_id)
            .bind(tag.podcast_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// SyncGroupRepo
// ---------------------------------------------------------------------------

impl repo::SyncGroupRepo for PgRepo {
    async fn create_group(
        &self,
        user_id: Uuid,
        device_ids: &[Uuid],
        name: &str,
    ) -> Result<SyncGroup> {
        let id = Uuid::now_v7();
        let now = Utc::now();

        sqlx::query(
            "INSERT INTO sync_groups (id, user_id, name, created_at) VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(user_id)
        .bind(name)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;

        for did in device_ids {
            sqlx::query("UPDATE devices SET sync_group_id = $1 WHERE id = $2 AND user_id = $3")
                .bind(id)
                .bind(did)
                .bind(user_id)
                .execute(&self.pool)
                .await
                .map_err(db_err)?;
        }

        Ok(SyncGroup {
            id,
            user_id,
            name: name.to_string(),
            created_at: now,
        })
    }

    async fn rename_group(&self, group_id: Uuid, user_id: Uuid, name: &str) -> Result<()> {
        sqlx::query("UPDATE sync_groups SET name = $1 WHERE id = $2 AND user_id = $3")
            .bind(name)
            .bind(group_id)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn get_groups_for_user(&self, user_id: Uuid) -> Result<Vec<(SyncGroup, Vec<Device>)>> {
        let groups: Vec<(Uuid, Uuid, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT id, user_id, name, created_at FROM sync_groups WHERE user_id = $1",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut result = Vec::new();
        for (id, uid, name, created_at) in groups {
            let devices: Vec<DeviceRow> = sqlx::query_as(
                "SELECT id, user_id, device_id, caption, device_type, sync_group_id, created_at, updated_at
                 FROM devices WHERE sync_group_id = $1",
            )
            .bind(id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;

            let group = SyncGroup {
                id,
                user_id: uid,
                name,
                created_at,
            };
            result.push((group, devices.into_iter().map(Into::into).collect()));
        }
        Ok(result)
    }

    async fn remove_device_from_group(&self, device_id: Uuid) -> Result<()> {
        sqlx::query("UPDATE devices SET sync_group_id = NULL WHERE id = $1")
            .bind(device_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// SettingsRepo
// ---------------------------------------------------------------------------

fn scope_str(s: SettingsScope) -> &'static str {
    match s {
        SettingsScope::Account => "account",
        SettingsScope::Device => "device",
        SettingsScope::Podcast => "podcast",
        SettingsScope::Episode => "episode",
    }
}

fn parse_scope(s: &str) -> SettingsScope {
    match s {
        "device" => SettingsScope::Device,
        "podcast" => SettingsScope::Podcast,
        "episode" => SettingsScope::Episode,
        _ => SettingsScope::Account,
    }
}

impl repo::SettingsRepo for PgRepo {
    async fn get(
        &self,
        user_id: Uuid,
        scope: SettingsScope,
        scope_id: Option<Uuid>,
    ) -> Result<Option<UserSettings>> {
        let row: Option<(Uuid, Uuid, String, Option<Uuid>, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT id, user_id, scope, scope_id, settings::text, updated_at
             FROM user_settings
             WHERE user_id = $1 AND scope = $2 AND COALESCE(scope_id, '00000000-0000-0000-0000-000000000000') = COALESCE($3, '00000000-0000-0000-0000-000000000000')",
        )
        .bind(user_id)
        .bind(scope_str(scope))
        .bind(scope_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;

        Ok(row.map(
            |(id, user_id, scope_s, scope_id, settings_s, updated_at)| UserSettings {
                id,
                user_id,
                scope: parse_scope(&scope_s),
                scope_id,
                settings: serde_json::from_str(&settings_s).unwrap_or_default(),
                updated_at,
            },
        ))
    }

    async fn save(&self, settings: &UserSettings) -> Result<()> {
        let settings_str = settings.settings.to_string();
        sqlx::query(
            "INSERT INTO user_settings (id, user_id, scope, scope_id, settings, updated_at)
             VALUES ($1, $2, $3, $4, $5::jsonb, $6)
             ON CONFLICT (user_id, scope, COALESCE(scope_id, '00000000-0000-0000-0000-000000000000'))
             DO UPDATE SET settings = EXCLUDED.settings, updated_at = EXCLUDED.updated_at",
        )
        .bind(settings.id)
        .bind(settings.user_id)
        .bind(scope_str(settings.scope))
        .bind(settings.scope_id)
        .bind(&settings_str)
        .bind(settings.updated_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// PodcastListRepo
// ---------------------------------------------------------------------------

impl repo::PodcastListRepo for PgRepo {
    async fn create(&self, list: &PodcastList) -> Result<()> {
        sqlx::query(
            "INSERT INTO podcast_lists (id, user_id, title, slug, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(list.id)
        .bind(list.user_id)
        .bind(&list.title)
        .bind(&list.slug)
        .bind(list.created_at)
        .bind(list.updated_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn find_by_slug(&self, user_id: Uuid, slug: &str) -> Result<Option<PodcastList>> {
        let row: Option<(Uuid, Uuid, String, String, DateTime<Utc>, DateTime<Utc>)> =
            sqlx::query_as(
                "SELECT id, user_id, title, slug, created_at, updated_at
             FROM podcast_lists WHERE user_id = $1 AND slug = $2",
            )
            .bind(user_id)
            .bind(slug)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;

        Ok(row.map(
            |(id, user_id, title, slug, created_at, updated_at)| PodcastList {
                id,
                user_id,
                title,
                slug,
                created_at,
                updated_at,
            },
        ))
    }

    async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<PodcastList>> {
        let rows: Vec<(Uuid, Uuid, String, String, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
            "SELECT id, user_id, title, slug, created_at, updated_at
             FROM podcast_lists WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        Ok(rows
            .into_iter()
            .map(
                |(id, user_id, title, slug, created_at, updated_at)| PodcastList {
                    id,
                    user_id,
                    title,
                    slug,
                    created_at,
                    updated_at,
                },
            )
            .collect())
    }

    async fn set_entries(&self, list_id: Uuid, podcast_ids: &[Uuid]) -> Result<()> {
        sqlx::query("DELETE FROM podcast_list_entries WHERE list_id = $1")
            .bind(list_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;

        for (i, pid) in podcast_ids.iter().enumerate() {
            sqlx::query(
                "INSERT INTO podcast_list_entries (id, list_id, podcast_id, \"order\") VALUES ($1, $2, $3, $4)",
            )
            .bind(Uuid::now_v7())
            .bind(list_id)
            .bind(pid)
            .bind(i as i32)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        }
        Ok(())
    }

    async fn get_entries(&self, list_id: Uuid) -> Result<Vec<Podcast>> {
        let rows: Vec<PodcastRow> = sqlx::query_as(
            "SELECT p.id, p.title, p.description, p.link, p.language, p.logo_url, p.author,
                    p.subscribers, p.episode_count, p.last_update, p.update_interval_hours,
                    p.content_hash, p.etag, p.http_last_modified, p.created_at, p.updated_at
             FROM podcasts p
             JOIN podcast_list_entries ple ON ple.podcast_id = p.id
             WHERE ple.list_id = $1
             ORDER BY ple.\"order\"",
        )
        .bind(list_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn delete(&self, list_id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM podcast_lists WHERE id = $1")
            .bind(list_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ChapterRepo
// ---------------------------------------------------------------------------

impl repo::ChapterRepo for PgRepo {
    async fn upsert(&self, chapter: &Chapter) -> Result<()> {
        sqlx::query(
            "INSERT INTO chapters (id, user_id, episode_id, start_sec, end_sec, label, advertisement, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (id) DO UPDATE SET label = EXCLUDED.label, advertisement = EXCLUDED.advertisement",
        )
        .bind(chapter.id)
        .bind(chapter.user_id)
        .bind(chapter.episode_id)
        .bind(chapter.start_sec)
        .bind(chapter.end_sec)
        .bind(&chapter.label)
        .bind(chapter.advertisement)
        .bind(chapter.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn list_for_episode(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        since: Option<DateTime<Utc>>,
    ) -> Result<Vec<Chapter>> {
        let rows: Vec<(Uuid, Uuid, Uuid, i32, i32, String, bool, DateTime<Utc>)> = if let Some(
            since,
        ) = since
        {
            sqlx::query_as(
                "SELECT id, user_id, episode_id, start_sec, end_sec, label, advertisement, created_at
                 FROM chapters WHERE user_id = $1 AND episode_id = $2 AND created_at > $3
                 ORDER BY start_sec",
            )
            .bind(user_id)
            .bind(episode_id)
            .bind(since)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        } else {
            sqlx::query_as(
                "SELECT id, user_id, episode_id, start_sec, end_sec, label, advertisement, created_at
                 FROM chapters WHERE user_id = $1 AND episode_id = $2
                 ORDER BY start_sec",
            )
            .bind(user_id)
            .bind(episode_id)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
        };

        Ok(rows
            .into_iter()
            .map(
                |(
                    id,
                    user_id,
                    episode_id,
                    start_sec,
                    end_sec,
                    label,
                    advertisement,
                    created_at,
                )| Chapter {
                    id,
                    user_id,
                    episode_id,
                    start_sec,
                    end_sec,
                    label,
                    advertisement,
                    created_at,
                },
            )
            .collect())
    }

    async fn delete(
        &self,
        user_id: Uuid,
        episode_id: Uuid,
        start_sec: i32,
        end_sec: i32,
    ) -> Result<()> {
        sqlx::query(
            "DELETE FROM chapters WHERE user_id = $1 AND episode_id = $2 AND start_sec = $3 AND end_sec = $4",
        )
        .bind(user_id)
        .bind(episode_id)
        .bind(start_sec)
        .bind(end_sec)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// FavoriteRepo
// ---------------------------------------------------------------------------

impl repo::FavoriteRepo for PgRepo {
    async fn add(&self, user_id: Uuid, episode_id: Uuid) -> Result<()> {
        sqlx::query(
            "INSERT INTO favorite_episodes (id, user_id, episode_id) VALUES ($1, $2, $3)
             ON CONFLICT (user_id, episode_id) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(episode_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn remove(&self, user_id: Uuid, episode_id: Uuid) -> Result<()> {
        sqlx::query("DELETE FROM favorite_episodes WHERE user_id = $1 AND episode_id = $2")
            .bind(user_id)
            .bind(episode_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<Episode>> {
        let rows: Vec<EpisodeRow> = sqlx::query_as(
            "SELECT e.id, e.podcast_id, e.guid, e.title, e.description, e.link,
                    e.released, e.duration, e.filesize, e.mimetype, e.created_at, e.updated_at
             FROM episodes e
             JOIN favorite_episodes fe ON fe.episode_id = e.id
             WHERE fe.user_id = $1
             ORDER BY fe.created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
}

impl repo::SessionRepo for PgRepo {
    async fn create(&self, session: &Session) -> Result<()> {
        sqlx::query(
            "INSERT INTO sessions (id, user_id, token, expires_at, created_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(session.id)
        .bind(session.user_id)
        .bind(&session.token)
        .bind(session.expires_at)
        .bind(session.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn create_login(&self, session: &Session, password_hash: Option<&str>) -> Result<bool> {
        // FOR SHARE conflicts with the row lock of a concurrent password or
        // is_active UPDATE: the insert either commits first (and the revoke
        // that follows the UPDATE deletes it) or waits and re-checks the
        // committed row, which then no longer matches.
        let result = sqlx::query(
            "WITH u AS (
                 SELECT id FROM users
                 WHERE id = $5 AND is_active
                   AND ($6::text IS NULL OR password_hash = $6::text)
                 FOR SHARE
             )
             INSERT INTO sessions (id, user_id, token, expires_at, created_at)
             SELECT $1, u.id, $2, $3, $4 FROM u",
        )
        .bind(session.id)
        .bind(&session.token)
        .bind(session.expires_at)
        .bind(session.created_at)
        .bind(session.user_id)
        .bind(password_hash)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn find_by_token(&self, token: &str) -> Result<Option<Session>> {
        let row: Option<SessionRow> = sqlx::query_as(
            "SELECT id, user_id, token, expires_at, created_at
             FROM sessions WHERE token = $1 AND expires_at > NOW()",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn delete(&self, token: &str) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE token = $1")
            .bind(token)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    async fn delete_for_user(
        &self,
        user_id: Uuid,
        keep: Option<&str>,
        keep_prefix: Option<&str>,
    ) -> Result<u64> {
        let result = sqlx::query(
            "DELETE FROM sessions
             WHERE user_id = $1 AND token IS DISTINCT FROM $2
               AND ($3::text IS NULL OR left(token, length($3::text)) <> $3::text)",
        )
        .bind(user_id)
        .bind(keep)
        .bind(keep_prefix)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(result.rows_affected())
    }

    async fn delete_expired(&self) -> Result<u64> {
        let result = sqlx::query("DELETE FROM sessions WHERE expires_at <= NOW()")
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(result.rows_affected())
    }
}

// ---------------------------------------------------------------------------
// AppPasswordRepo
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct AppPasswordRow {
    id: Uuid,
    user_id: Uuid,
    name: String,
    token_hash: String,
    created_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
}

impl From<AppPasswordRow> for AppPassword {
    fn from(r: AppPasswordRow) -> Self {
        AppPassword {
            id: r.id,
            user_id: r.user_id,
            name: r.name,
            token_hash: r.token_hash,
            created_at: r.created_at,
            last_used_at: r.last_used_at,
        }
    }
}

#[derive(sqlx::FromRow)]
struct LoginFlowRow {
    id: Uuid,
    poll_token_hash: String,
    login_token_hash: String,
    client_name: String,
    user_id: Option<Uuid>,
    redeemed_at: Option<DateTime<Utc>>,
    expires_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

impl From<LoginFlowRow> for LoginFlow {
    fn from(r: LoginFlowRow) -> Self {
        LoginFlow {
            id: r.id,
            poll_token_hash: r.poll_token_hash,
            login_token_hash: r.login_token_hash,
            client_name: r.client_name,
            user_id: r.user_id,
            redeemed_at: r.redeemed_at,
            expires_at: r.expires_at,
            created_at: r.created_at,
        }
    }
}

impl repo::AppPasswordRepo for PgRepo {
    async fn create(&self, p: &AppPassword) -> Result<()> {
        sqlx::query(
            "INSERT INTO app_passwords (id, user_id, name, token_hash, created_at, last_used_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(p.id)
        .bind(p.user_id)
        .bind(&p.name)
        .bind(&p.token_hash)
        .bind(p.created_at)
        .bind(p.last_used_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<AppPassword>> {
        let rows: Vec<AppPasswordRow> = sqlx::query_as(
            "SELECT id, user_id, name, token_hash, created_at, last_used_at FROM app_passwords
             WHERE user_id = $1 ORDER BY created_at DESC, id DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn find_by_token_hash(&self, token_hash: &str) -> Result<Option<AppPassword>> {
        let row: Option<AppPasswordRow> = sqlx::query_as(
            "SELECT id, user_id, name, token_hash, created_at, last_used_at FROM app_passwords WHERE token_hash = $1"
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn exists_for_user(&self, id: Uuid, user_id: Uuid) -> Result<bool> {
        let row: Option<(i32,)> =
            sqlx::query_as("SELECT 1 FROM app_passwords WHERE id = $1 AND user_id = $2")
                .bind(id)
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        Ok(row.is_some())
    }

    async fn touch(&self, id: Uuid, now: DateTime<Utc>) -> Result<()> {
        sqlx::query(
            "UPDATE app_passwords SET last_used_at = $1
             WHERE id = $2 AND (last_used_at IS NULL OR last_used_at < $3)",
        )
        .bind(now)
        .bind(id)
        .bind(now - chrono::Duration::hours(1))
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let removed = sqlx::query("DELETE FROM app_passwords WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?
            .rows_affected();
        if removed == 0 {
            return Ok(false);
        }
        sqlx::query(
            "DELETE FROM sessions WHERE user_id = $1 AND left(token, length($2::text)) = $2::text",
        )
        .bind(user_id)
        .bind(format!("app-{id}-"))
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    async fn delete_all_for_user(&self, user_id: Uuid) -> Result<u64> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let removed = sqlx::query("DELETE FROM app_passwords WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?
            .rows_affected();
        sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND left(token, 4) = 'app-'")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::query("DELETE FROM login_flows WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(removed)
    }

    async fn create_flow(&self, f: &LoginFlow) -> Result<()> {
        sqlx::query(
            "INSERT INTO login_flows (id, poll_token_hash, login_token_hash, client_name,
                                      user_id, redeemed_at, expires_at, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(f.id)
        .bind(&f.poll_token_hash)
        .bind(&f.login_token_hash)
        .bind(&f.client_name)
        .bind(f.user_id)
        .bind(f.redeemed_at)
        .bind(f.expires_at)
        .bind(f.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn delete_expired_flows(&self, now: DateTime<Utc>) -> Result<u64> {
        let result = sqlx::query("DELETE FROM login_flows WHERE expires_at <= $1")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(result.rows_affected())
    }

    async fn evict_flows_over(&self, keep: i64, now: DateTime<Utc>) -> Result<u64> {
        let (count,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM login_flows WHERE expires_at > $1")
                .bind(now)
                .fetch_one(&self.pool)
                .await
                .map_err(db_err)?;
        let excess = count - keep;
        if excess <= 0 {
            return Ok(0);
        }
        let result = sqlx::query(
            "DELETE FROM login_flows WHERE id IN (
                 SELECT id FROM login_flows
                 WHERE user_id IS NULL AND expires_at > $1
                 ORDER BY created_at, id LIMIT $2)",
        )
        .bind(now)
        .bind(excess)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(result.rows_affected())
    }

    async fn find_flow_by_login_hash(
        &self,
        login_token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<LoginFlow>> {
        let row: Option<LoginFlowRow> = sqlx::query_as(
            "SELECT id, poll_token_hash, login_token_hash, client_name, user_id,
                    redeemed_at, expires_at, created_at FROM login_flows
             WHERE login_token_hash = $1 AND expires_at > $2",
        )
        .bind(login_token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.map(Into::into))
    }

    async fn approve_flow(
        &self,
        login_token_hash: &str,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Option<Uuid>> {
        sqlx::query(
            "UPDATE login_flows SET user_id = $1
             WHERE login_token_hash = $2 AND user_id IS NULL AND expires_at > $3",
        )
        .bind(user_id)
        .bind(login_token_hash)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        let row: Option<(Option<Uuid>,)> = sqlx::query_as(
            "SELECT user_id FROM login_flows WHERE login_token_hash = $1 AND expires_at > $2",
        )
        .bind(login_token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(row.and_then(|(u,)| u))
    }

    async fn deny_flow(
        &self,
        login_token_hash: &str,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let result = sqlx::query(
            "DELETE FROM login_flows
             WHERE login_token_hash = $1 AND expires_at > $2 AND redeemed_at IS NULL
               AND (user_id IS NULL OR user_id = $3)",
        )
        .bind(login_token_hash)
        .bind(now)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn redeem_flow(
        &self,
        poll_token_hash: &str,
        password_id: Uuid,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Uuid>> {
        // Returning early drops `tx`, which rolls back.
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let flow: Option<(Uuid, String)> = sqlx::query_as(
            "UPDATE login_flows SET redeemed_at = $1
             WHERE poll_token_hash = $2 AND user_id IS NOT NULL
               AND redeemed_at IS NULL AND expires_at > $1
             RETURNING user_id, client_name",
        )
        .bind(now)
        .bind(poll_token_hash)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some((user_id, client_name)) = flow else {
            return Ok(None);
        };
        let inserted = sqlx::query(
            "INSERT INTO app_passwords (id, user_id, name, token_hash, created_at, last_used_at)
             SELECT $1, id, $2, $3, $4, NULL FROM users WHERE id = $5 AND is_active",
        )
        .bind(password_id)
        .bind(&client_name)
        .bind(token_hash)
        .bind(now)
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected();
        if inserted != 1 {
            return Ok(None);
        }
        tx.commit().await.map_err(db_err)?;
        Ok(Some(user_id))
    }
}

impl repo::ListeningRepo for PgRepo {
    async fn add_skips(
        &self,
        user_id: Uuid,
        podcast_id: Uuid,
        day: chrono::NaiveDate,
        skips: &[(SegmentKind, i64)],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for (kind, seconds) in skips {
            sqlx::query(
                "INSERT INTO listening_skips (user_id, podcast_id, day, kind, seconds, skips)
                 VALUES ($1, $2, $3, $4, $5, 1)
                 ON CONFLICT (user_id, podcast_id, day, kind) DO UPDATE
                 SET seconds = listening_skips.seconds + excluded.seconds,
                     skips = listening_skips.skips + 1",
            )
            .bind(user_id)
            .bind(podcast_id)
            .bind(day)
            .bind(kind.as_str())
            .bind(seconds)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        tx.commit().await.map_err(db_err)
    }

    async fn listening_data(
        &self,
        user_id: Uuid,
        from: Option<chrono::NaiveDate>,
    ) -> Result<ListeningData> {
        let stretch_rows: Vec<PgStretchRow> = sqlx::query_as(
            "SELECT p.id AS podcast_id, p.title, ea.episode_id, MIN(ea.timestamp) AS first_at,
                    ea.started, MAX(ea.position) AS position, MAX(ea.total) AS total,
                    MAX(CASE WHEN d.device_id = $1 THEN 1 ELSE 0 END) AS web
             FROM episode_actions ea
             JOIN episodes e ON e.id = ea.episode_id
             JOIN podcasts p ON p.id = e.podcast_id
             LEFT JOIN devices d ON d.id = ea.device_id
             WHERE ea.user_id = $2 AND ea.action = 'play' AND ea.timestamp >= $3
             GROUP BY ea.episode_id, ea.device_id, ea.started, p.id, p.title",
        )
        .bind(listening::WEB_DEVICE)
        .bind(user_id)
        .bind(listening::lower_bound(from))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let skip_rows: Vec<PgSkipRow> = sqlx::query_as(
            "SELECT p.id AS podcast_id, p.title, s.day, s.kind, s.seconds, s.skips
             FROM listening_skips s JOIN podcasts p ON p.id = s.podcast_id
             WHERE s.user_id = $1",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let read = stretch_rows.len() + skip_rows.len();
        let data = ListeningData {
            stretches: stretch_rows
                .into_iter()
                .map(PgStretchRow::into_stretch)
                .collect(),
            skips: skip_rows
                .into_iter()
                .filter_map(PgSkipRow::into_skip)
                .collect(),
        };
        crate::warn_unreadable_listening_rows(read, &data);
        Ok(data)
    }
}

#[derive(sqlx::FromRow)]
struct PgStretchRow {
    podcast_id: Uuid,
    title: String,
    episode_id: Uuid,
    first_at: DateTime<Utc>,
    started: Option<i32>,
    position: Option<i32>,
    total: Option<i32>,
    web: i32,
}

impl PgStretchRow {
    fn into_stretch(self) -> Stretch {
        Stretch {
            podcast: PodcastRef {
                id: self.podcast_id,
                title: self.title,
            },
            episode_id: self.episode_id,
            first_at: self.first_at,
            started: self.started.map(i64::from),
            position: self.position.map(i64::from),
            total: self.total.map(i64::from),
            web: self.web != 0,
        }
    }
}

#[derive(sqlx::FromRow)]
struct PgSkipRow {
    podcast_id: Uuid,
    title: String,
    day: chrono::NaiveDate,
    kind: String,
    seconds: i64,
    skips: i32,
}

impl PgSkipRow {
    fn into_skip(self) -> Option<SkipRow> {
        Some(SkipRow {
            podcast: PodcastRef {
                id: self.podcast_id,
                title: self.title,
            },
            day: self.day,
            kind: crate::counted_skip_kind(&self.kind)?,
            seconds: self.seconds,
            skips: i64::from(self.skips),
        })
    }
}
