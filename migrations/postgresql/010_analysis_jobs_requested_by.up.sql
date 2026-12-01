-- The user charged for a requested job's download; cleared when the job ends
-- (docs/specs/analysis-requests-phase1.md). No REFERENCES, as on SQLite: a
-- stale id is harmless.
DO $$ BEGIN
    ALTER TABLE analysis_jobs ADD COLUMN requested_by UUID;
EXCEPTION WHEN duplicate_column THEN NULL;
END $$;
