-- Copies of an episode aligned to the analysed copy, for hosts with dynamic ad
-- insertion (docs/specs/skip-segments-dai-copies.md).
-- Every statement is idempotent: migrations re-run on each start.
-- A copy goes with the fingerprint it was aligned to (re-analysis, pruning).

CREATE TABLE IF NOT EXISTS episode_copies (
    id             UUID PRIMARY KEY NOT NULL,
    episode_id     UUID NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    fingerprint_id BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    duration_ms    BIGINT NOT NULL,
    pieces         TEXT NOT NULL,   -- JSON [[start_ms, end_ms, offset_ms], ...]
    primary_slots  TEXT NOT NULL,   -- JSON [[start_ms, end_ms], ...]; [] unless fetched from the own URL
    copy_slots     TEXT NOT NULL,   -- JSON [["<uuid>", start_ms, end_ms], ...]
    created_at     TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_copies_episode ON episode_copies (episode_id);
CREATE INDEX IF NOT EXISTS idx_episode_copies_fingerprint ON episode_copies (fingerprint_id);
