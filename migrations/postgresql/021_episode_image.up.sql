-- An episode's own cover, from the item's <itunes:image> or <media:thumbnail>
-- (docs/specs/image-cache.md, "Parser").
DO $$ BEGIN
    ALTER TABLE episodes ADD COLUMN image_url TEXT;
EXCEPTION WHEN duplicate_column THEN NULL;
END $$;
