-- When a fingerprint was last stored or loaded for matching or a copy, for the
-- cleanup of old episodes' fingerprints (docs/specs/analysis-requests-phase1.md).
-- The ALTER is the only statement: on a re-run, its "duplicate column" error
-- skips this file, so nothing else may live here.
ALTER TABLE episode_fingerprints ADD COLUMN last_used_at TEXT;
