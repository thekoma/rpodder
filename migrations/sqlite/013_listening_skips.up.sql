-- Per-user skip counters (docs/specs/player-phase-a.md): seconds and skip
-- events per user, podcast, UTC day (YYYY-MM-DD) and segment kind.
-- Idempotent: migrations re-run on each start.
CREATE TABLE IF NOT EXISTS listening_skips (
    user_id    TEXT    NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    podcast_id TEXT    NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    day        TEXT    NOT NULL,
    kind       TEXT    NOT NULL CHECK (kind IN ('ad', 'intro', 'outro')),
    seconds    INTEGER NOT NULL DEFAULT 0,
    skips      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, podcast_id, day, kind)
);
