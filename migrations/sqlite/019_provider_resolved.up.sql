-- A provider podcast a user added by pasting a page address (resolve). The
-- sync reads its episodes even when the plugin's podcasts() does not list it.
-- Re-running it fails with "duplicate column", which the runner ignores.
ALTER TABLE provider_podcasts ADD COLUMN resolved INTEGER NOT NULL DEFAULT 0;
