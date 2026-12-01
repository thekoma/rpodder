-- Recurring-segment detection (docs/specs/skip-segments-phase1.md).
-- Every statement is idempotent: migrations re-run on each start. No ALTER
-- TABLE here, so the runner's "duplicate column" short-circuit never applies.

CREATE TABLE IF NOT EXISTS analysis_jobs (
    episode_id  TEXT PRIMARY KEY NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    podcast_id  TEXT NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    status      TEXT NOT NULL,
    priority    INTEGER NOT NULL,
    sort_rank   INTEGER NOT NULL DEFAULT 0,
    attempts    INTEGER NOT NULL DEFAULT 0,
    not_before  TEXT NOT NULL,
    lease_until TEXT,
    reason      TEXT,
    analysed_duration_ms INTEGER,
    enqueued_at TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_analysis_jobs_claim ON analysis_jobs (status, priority, sort_rank DESC, enqueued_at);
CREATE INDEX IF NOT EXISTS idx_analysis_jobs_podcast ON analysis_jobs (podcast_id);

CREATE TABLE IF NOT EXISTS analysis_podcasts (
    podcast_id TEXT PRIMARY KEY NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    started_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS analysis_usage (
    day   TEXT PRIMARY KEY NOT NULL,
    bytes INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS episode_fingerprints (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    episode_id     TEXT NOT NULL UNIQUE REFERENCES episodes(id) ON DELETE CASCADE,
    podcast_id     TEXT NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
    private        INTEGER NOT NULL DEFAULT 0,
    algo_version   INTEGER NOT NULL,
    duration_ms    INTEGER NOT NULL,
    content_length INTEGER,
    etag           TEXT,
    fingerprint    BLOB NOT NULL,
    energy         BLOB NOT NULL,
    analysed_at    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_fingerprints_podcast ON episode_fingerprints (podcast_id);

CREATE TABLE IF NOT EXISTS fingerprint_postings (
    key   INTEGER NOT NULL,
    fp_id INTEGER NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    item  INTEGER NOT NULL,
    PRIMARY KEY (key, fp_id, item)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_fingerprint_postings_fp ON fingerprint_postings (fp_id);

CREATE TABLE IF NOT EXISTS fingerprint_matches (
    fp_a    INTEGER NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    fp_b    INTEGER NOT NULL REFERENCES episode_fingerprints(id) ON DELETE CASCADE,
    a_start INTEGER NOT NULL,
    a_end   INTEGER NOT NULL,
    b_start INTEGER NOT NULL,
    b_end   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_fingerprint_matches_a ON fingerprint_matches (fp_a);
CREATE INDEX IF NOT EXISTS idx_fingerprint_matches_b ON fingerprint_matches (fp_b);

CREATE TABLE IF NOT EXISTS episode_segments (
    id           TEXT PRIMARY KEY NOT NULL,
    episode_id   TEXT NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    start_ms     INTEGER NOT NULL,
    end_ms       INTEGER NOT NULL,
    kind         TEXT NOT NULL,
    confidence   REAL NOT NULL,
    algo_version INTEGER NOT NULL,
    created_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_episode_segments_episode ON episode_segments (episode_id);
