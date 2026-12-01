-- Why an analysis job exists (docs/specs/analysis-requests-phase1.md).
-- The ALTER is the only statement: on a re-run, its "duplicate column" error
-- skips this file, so nothing else may live here.
ALTER TABLE analysis_jobs ADD COLUMN origin TEXT;
