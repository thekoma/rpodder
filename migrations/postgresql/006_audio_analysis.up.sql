-- Recurring-segment detection (docs/specs/skip-segments-phase1.md).
-- Every statement is idempotent: migrations re-run on each start.

CREATE TABLE IF NOT EXISTS analysis_jobs (
    episode_id  UUID PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
    podcast_id  UUID NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    status      VARCHAR(16) NOT NULL,
    priority    SMALLINT NOT NULL,
    sort_rank   BIGINT NOT NULL DEFAULT 0,
    attempts    INTEGER NOT NULL DEFAULT 0,
    not_before  TIMESTAMPTZ NOT NULL,
    lease_until TIMESTAMPTZ,
    reason      VARCHAR(64),
    analysed_duration_ms BIGINT,
    enqueued_at TIMESTAMPTZ NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_analysis_jobs_claim ON analysis_jobs (status, priority, sort_rank DESC, enqueued_at);
CREATE INDEX IF NOT EXISTS idx_analysis_jobs_podcast ON analysis_jobs (podcast_id);

CREATE TABLE IF NOT EXISTS analysis_podcasts (
    podcast_id UUID PRIMARY KEY REFERENCES podcasts(id) ON DELETE CASCADE,
    started_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS analysis_usage (
    day   DATE PRIMARY KEY,
    bytes BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS episode_fingerprints (
    id             BIGSERIAL PRIMARY KEY,
    episode_id     UUID NOT NULL UNIQUE REFERENCES episodes(id) ON DELETE CASCADE,
    podcast_id     UUID NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    private        BOOLEAN NOT NULL DEFAULT FALSE,
    algo_version   SMALLINT NOT NULL,
    duration_ms    BIGINT NOT NULL,
    content_length BIGINT,
    etag           VARCHAR(256),
    fingerprint    BYTEA NOT NULL,
    energy         BYTEA NOT NULL,
    analysed_at    TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_fingerprints_podcast ON episode_fingerprints (podcast_id);

CREATE TABLE IF NOT EXISTS fingerprint_postings (
    key   BIGINT NOT NULL,
    fp_id BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    item  INTEGER NOT NULL,
    PRIMARY KEY (key, fp_id, item)
);
CREATE INDEX IF NOT EXISTS idx_fingerprint_postings_fp ON fingerprint_postings (fp_id);

CREATE TABLE IF NOT EXISTS fingerprint_matches (
    fp_a    BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    fp_b    BIGINT NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    a_start INTEGER NOT NULL,
    a_end   INTEGER NOT NULL,
    b_start INTEGER NOT NULL,
    b_end   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_fingerprint_matches_a ON fingerprint_matches (fp_a);
CREATE INDEX IF NOT EXISTS idx_fingerprint_matches_b ON fingerprint_matches (fp_b);

CREATE TABLE IF NOT EXISTS episode_segments (
    id           UUID PRIMARY KEY,
    episode_id   UUID NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    start_ms     BIGINT NOT NULL,
    end_ms       BIGINT NOT NULL,
    kind         VARCHAR(16) NOT NULL,
    confidence   REAL NOT NULL,
    algo_version SMALLINT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_segments_episode ON episode_segments (episode_id);
