-- Reverts 015_cache_entries. Stored objects are orphaned (accepted for
-- development).
DROP TABLE IF EXISTS cache_entries;
