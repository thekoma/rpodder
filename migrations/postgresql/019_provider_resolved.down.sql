-- Reverts 019_provider_resolved.
ALTER TABLE provider_podcasts DROP COLUMN IF EXISTS resolved;
