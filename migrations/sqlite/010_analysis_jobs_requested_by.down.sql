-- Reverts 010_analysis_jobs_requested_by.
ALTER TABLE analysis_jobs DROP COLUMN requested_by;
