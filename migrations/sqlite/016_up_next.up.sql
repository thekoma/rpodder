-- Up next (docs/specs/player-phase-c.md): one ordered list per user.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS up_next (
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    episode_id TEXT NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,      -- ascending; "next" inserts below the minimum, so it can be negative
    added_at   TEXT NOT NULL,         -- fixed-width RFC 3339 (micros, Z): text order is time order
    PRIMARY KEY (user_id, episode_id)
);
CREATE INDEX IF NOT EXISTS up_next_user_position ON up_next (user_id, position);
