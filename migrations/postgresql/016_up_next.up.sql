-- Up next (docs/specs/player-phase-c.md): one ordered list per user.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS up_next (
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    episode_id UUID NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    position   BIGINT NOT NULL,       -- ascending; "next" inserts below the minimum, so it can be negative
    added_at   TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (user_id, episode_id)
);
CREATE INDEX IF NOT EXISTS up_next_user_position ON up_next (user_id, position);
