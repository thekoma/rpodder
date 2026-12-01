-- Reverts 009_analysis_jobs_origin.
ALTER TABLE analysis_jobs DROP COLUMN IF EXISTS origin;
