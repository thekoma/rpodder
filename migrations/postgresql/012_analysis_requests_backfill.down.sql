-- Reverts 012_analysis_requests_backfill: back to four priority levels.
-- Clearing origin lets a later 012.up shift the rows again.
UPDATE analysis_jobs
   SET priority = CASE WHEN priority >= 3 THEN priority - 1 ELSE priority END,
       origin = NULL;
