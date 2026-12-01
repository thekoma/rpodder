-- Data fill for rows created before 009-011 (docs/specs/analysis-requests-phase1.md).
-- Safe on every start: it touches only rows whose origin or last_used_at is
-- still NULL, which new code never writes.
-- Priorities move to five levels (playing 1, soon 2, new 3, backfill 4, low 5);
-- both SET expressions read the old priority.
UPDATE analysis_jobs
   SET origin = CASE priority WHEN 1 THEN 'playing' WHEN 2 THEN 'new' WHEN 3 THEN 'backfill' ELSE 'requeue' END,
       priority = CASE WHEN priority >= 2 THEN priority + 1 ELSE priority END
 WHERE origin IS NULL;
UPDATE episode_fingerprints SET last_used_at = analysed_at WHERE last_used_at IS NULL;
