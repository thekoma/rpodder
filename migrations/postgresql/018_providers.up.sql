-- Provider plugins (docs/specs/provider-plugins.md). Idempotent: migrations
-- re-run on each start.
CREATE TABLE IF NOT EXISTS providers (
    id                TEXT PRIMARY KEY,
    enabled           BOOLEAN NOT NULL DEFAULT FALSE,
    access            TEXT NOT NULL DEFAULT 'all' CHECK (access IN ('all', 'users')),
    config            TEXT NOT NULL DEFAULT '{}',   -- JSON object; secrets in plaintext
    settings_rev      BIGINT NOT NULL DEFAULT 0,    -- +1 at each update_provider_settings
    plugin_version    TEXT,                         -- as last registered; NULL before the first registration
    config_version    BIGINT,
    disabled_reason   TEXT CHECK (disabled_reason IN ('config_changed')),
    disabled_detail   TEXT,
    install_repo      TEXT,
    install_tag       TEXT,
    latest_tag        TEXT,
    latest_checked_at TIMESTAMPTZ,
    health            TEXT,                         -- 'ok' or a ProviderError kind
    health_message    TEXT,
    health_checked_at TIMESTAMPTZ,
    last_sync_at      TIMESTAMPTZ,
    last_sync_error   TEXT,
    last_sync_report  TEXT,                         -- JSON of the last SyncReport
    created_at        TIMESTAMPTZ NOT NULL,
    updated_at        TIMESTAMPTZ NOT NULL
);
CREATE TABLE IF NOT EXISTS provider_users (
    provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (provider_id, user_id)
);
CREATE TABLE IF NOT EXISTS provider_podcasts (
    provider_id    TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    external_id    TEXT NOT NULL,
    podcast_id     UUID NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    last_synced_at TIMESTAMPTZ,
    PRIMARY KEY (provider_id, external_id)
);
-- One provider mapping per podcast; also the index behind the NOT EXISTS
-- clause that keeps provider podcasts out of toplist and search.
CREATE UNIQUE INDEX IF NOT EXISTS provider_podcasts_podcast ON provider_podcasts (podcast_id);
CREATE TABLE IF NOT EXISTS feed_tokens (
    user_id    UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    token      TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL
);
