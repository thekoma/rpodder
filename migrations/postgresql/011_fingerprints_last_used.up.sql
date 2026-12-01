-- When a fingerprint was last stored or loaded for matching or a copy, for the
-- cleanup of old episodes' fingerprints (docs/specs/analysis-requests-phase1.md).
DO $$ BEGIN
    ALTER TABLE episode_fingerprints ADD COLUMN last_used_at TIMESTAMPTZ;
EXCEPTION WHEN duplicate_column THEN NULL;
END $$;
