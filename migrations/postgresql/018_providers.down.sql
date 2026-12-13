-- Reverts 018_providers. Provider podcasts and their episodes stay, as
-- ordinary private podcasts.
DROP TABLE IF EXISTS feed_tokens;
DROP TABLE IF EXISTS provider_podcasts;
DROP TABLE IF EXISTS provider_users;
DROP TABLE IF EXISTS providers;
