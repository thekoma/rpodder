-- An episode's own cover, from the item's <itunes:image> or <media:thumbnail>
-- (docs/specs/image-cache.md, "Parser"). The runner ignores "duplicate column".
ALTER TABLE episodes ADD COLUMN image_url TEXT;
