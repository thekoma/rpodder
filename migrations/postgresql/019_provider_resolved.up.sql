-- A provider podcast a user added by pasting a page address (resolve). The
-- sync reads its episodes even when the plugin's podcasts() does not list it.
DO $$ BEGIN
    ALTER TABLE provider_podcasts ADD COLUMN resolved BOOLEAN NOT NULL DEFAULT FALSE;
EXCEPTION WHEN duplicate_column THEN NULL;
END $$;
