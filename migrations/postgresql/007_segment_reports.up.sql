-- Shared reports of wrongly marked segments (docs/specs/skip-segments-phase2-3.md).
-- Every statement is idempotent: migrations re-run on each start.
-- Reports follow segment identity: a recompute that keeps a segment keeps its
-- id and its reports; a segment that is dropped takes its reports with it.

CREATE TABLE IF NOT EXISTS segment_reports (
    segment_id UUID NOT NULL REFERENCES episode_segments(id) ON DELETE CASCADE,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (segment_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_segment_reports_user ON segment_reports (user_id);
