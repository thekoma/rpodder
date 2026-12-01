-- Why an analysis job exists (docs/specs/analysis-requests-phase1.md).
DO $$ BEGIN
    ALTER TABLE analysis_jobs ADD COLUMN origin TEXT;
EXCEPTION WHEN duplicate_column THEN NULL;
END $$;
