-- Shared episode cache (docs/specs/episode-cache.md, Part 2): at most one
-- stored file per episode, shared by every user who may play it.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS cache_entries (
    id             TEXT PRIMARY KEY NOT NULL,
    episode_id     TEXT REFERENCES episodes(id) ON DELETE SET NULL,   -- NULL: episode deleted, the next eviction pass removes the entry
    requested_by   TEXT REFERENCES users(id) ON DELETE SET NULL,      -- the user whose request started the current download
    state          TEXT NOT NULL CHECK (state IN ('preparing', 'ready', 'failed')),
    match_kind     TEXT NOT NULL DEFAULT 'pending' CHECK (match_kind IN ('pending', 'identical', 'aligned', 'unmatched')),
    alignment      TEXT,                   -- JSON CacheAlignment when match_kind = 'aligned'
    storage_key    TEXT NOT NULL,          -- "episodes/<uuid>.<ext>", a fresh UUID v7 per download
    mime           TEXT,                   -- safe_mime output, never the raw Content-Type
    bytes          INTEGER NOT NULL DEFAULT 0,
    duration_ms    INTEGER,
    etag           TEXT,
    content_length INTEGER,
    error          TEXT,
    created_at     TEXT NOT NULL,          -- fixed-width RFC 3339 (micros, Z): text order is time order
    last_used_at   TEXT NOT NULL
);
-- Unique, yet several NULL episode_id rows (deleted episodes) coexist.
CREATE UNIQUE INDEX IF NOT EXISTS cache_entries_episode ON cache_entries (episode_id);
CREATE INDEX IF NOT EXISTS cache_entries_last_used ON cache_entries (last_used_at);
CREATE INDEX IF NOT EXISTS cache_entries_requested_by ON cache_entries (requested_by) WHERE state = 'preparing';
