-- Reverts 011_fingerprints_last_used.
ALTER TABLE episode_fingerprints DROP COLUMN IF EXISTS last_used_at;
