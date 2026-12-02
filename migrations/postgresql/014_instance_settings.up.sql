-- Admin overrides of configuration values (docs/specs/episode-cache.md,
-- Part 1): one row per `<group>.<name>` key, the value as JSON text.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS instance_settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,              -- JSON text
    updated_at TIMESTAMPTZ NOT NULL,
    updated_by UUID REFERENCES users(id) ON DELETE SET NULL   -- NULL for the cache warning
);
