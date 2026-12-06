-- Image cache (docs/specs/image-cache.md, "Data"): one row per cover source,
-- keyed by the sha256 of its URL; the URL itself is never stored. Both
-- variants (160 and 600 px) of a source share the row.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS image_sources (
    id              TEXT PRIMARY KEY NOT NULL,
    source_hash     TEXT NOT NULL UNIQUE,
    state           TEXT NOT NULL CHECK (state IN ('ready', 'failed')),
    ext             TEXT,                   -- jpg or png; set when ready, kept when a ready row turns failed
    bytes           INTEGER NOT NULL DEFAULT 0,  -- both variants together
    error           TEXT,                   -- an error code, never a URL
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TEXT,
    fetched_at      TEXT,
    last_used_at    TEXT NOT NULL,   -- fixed-width RFC 3339 (micros, Z): text order is time order
    created_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS image_sources_last_used ON image_sources (last_used_at);
