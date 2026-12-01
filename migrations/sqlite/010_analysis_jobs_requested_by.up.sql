-- The user charged for a requested job's download; cleared when the job ends
-- (docs/specs/analysis-requests-phase1.md). No REFERENCES: SQLite cannot drop
-- a column with a foreign key, and a stale id is harmless.
-- The ALTER is the only statement: on a re-run, its "duplicate column" error
-- skips this file, so nothing else may live here.
ALTER TABLE analysis_jobs ADD COLUMN requested_by TEXT;
