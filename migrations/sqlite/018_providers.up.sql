-- Provider plugins (docs/specs/provider-plugins.md). Idempotent: migrations
-- re-run on each start.
CREATE TABLE IF NOT EXISTS providers (
    id                TEXT PRIMARY KEY NOT NULL,
    enabled           INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    access            TEXT NOT NULL DEFAULT 'all' CHECK (access IN ('all', 'users')),
    config            TEXT NOT NULL DEFAULT '{}',   -- JSON object; secrets in plaintext
    settings_rev      INTEGER NOT NULL DEFAULT 0,   -- +1 at each update_provider_settings
    plugin_version    TEXT,                         -- as last registered; NULL before the first registration
    config_version    INTEGER,
    disabled_reason   TEXT CHECK (disabled_reason IN ('config_changed')),
    disabled_detail   TEXT,
    install_repo      TEXT,
    install_tag       TEXT,
    latest_tag        TEXT,
    latest_checked_at TEXT,                         -- times: fixed-width RFC 3339 (micros, Z)
    health            TEXT,                         -- 'ok' or a ProviderError kind
    health_message    TEXT,
    health_checked_at TEXT,
    last_sync_at      TEXT,
    last_sync_error   TEXT,
    last_sync_report  TEXT,                         -- JSON of the last SyncReport
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS provider_users (
    provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (provider_id, user_id)
);
CREATE TABLE IF NOT EXISTS provider_podcasts (
    provider_id    TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    external_id    TEXT NOT NULL,
    podcast_id     TEXT NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    last_synced_at TEXT,
    PRIMARY KEY (provider_id, external_id)
);
-- One provider mapping per podcast; also the index behind the NOT EXISTS
-- clause that keeps provider podcasts out of toplist and search.
CREATE UNIQUE INDEX IF NOT EXISTS provider_podcasts_podcast ON provider_podcasts (podcast_id);
CREATE TABLE IF NOT EXISTS feed_tokens (
    user_id    TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token      TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL
);
