# Image Cache

rpodder serves podcast logos and episode covers itself. The first time someone needs an image, the server fetches it from the publisher, stores it at two sizes (600 px for the player and the podcast page, 160 px for lists) and from then on answers from its copy. Browsers never load covers from the publishers' sites, so a CDN that blocks or rate-limits browsers can't break them, and those sites don't learn who looks at which podcast.

The image cache is always on. It doesn't depend on the [episode cache](episode-cache.md): it runs with `RPODDER_CACHE_BACKEND=off`, and the episode cache switch in Server settings doesn't affect it.

## What it covers

- **Podcast logos** wherever the web interface shows them.
- **Episode covers**: when a feed item carries its own image (`<itunes:image>`, `<media:thumbnail>` or an image `<media:content>`), the player, the mini player, the episode page and Continue listening show it. Episodes without one show the podcast's logo, as before.
- **Podcast Index results** (search and trending).

Images are stored as JPEG, or PNG when they have transparency, and never enlarged. A 600 px cover is about 40–80 KB, a 160 px one about 6–10 KB.

gpodder clients keep getting the publisher's `logo_url`, as before. When `RPODDER_BASE_URL` is set they also get `scaled_logo_url`, the 160 px copy served by rpodder, the same field gpodder.net offered.

## Storage

| `RPODDER_CACHE_BACKEND` | Where covers go |
|-------------------------|-----------------|
| `off` or `disk` | `RPODDER_IMAGES_DIR` (default `./data/image-cache`; `/app/data/image-cache` in the Docker image, inside the data volume) |
| `s3` | The episode cache's bucket, under `images/`. Only temporary files stay in `RPODDER_IMAGES_DIR` |

`RPODDER_IMAGES_DIR` must not be the same folder as `RPODDER_CACHE_DIR`, because each cache empties its own `tmp/` folder at start-up. A subfolder such as `/app/data/cache/images` is fine, and shares the episode cache's volume.

The disk backend assumes one replica. With several replicas, use S3; otherwise each replica fetches again the files it lacks.

If the folder is lost (a container without a volume), nothing breaks: rpodder fetches each cover again the next time someone needs it.

## Limits

Server settings (the gear in the top bar) has an **Images** section with where the covers are stored, the space they use, and two limits:

| Setting | Default | Range | Variable |
|---------|---------|-------|----------|
| Keep unused images | 90 days | 1 to 365 | `RPODDER_IMAGES_RETENTION_DAYS` |
| Maximum size | 512 MB | 16 to 100000 | `RPODDER_IMAGES_MAX_MB` |

Once an hour rpodder deletes the covers nobody viewed for longer than the first limit, then, while the total is above the second, the least recently viewed ones. A deleted cover is fetched again when someone needs it. The variable is the default; a value saved in Server settings replaces it without a restart.

## When a cover can't be fetched

Some images can't be stored: the publisher answers with an error or an HTML page, or the format is one rpodder can't read (SVG, AVIF). The browser is then sent to the original image, so it shows as it did before the cache. rpodder tries again later: after 5, 15, 60 and then 360 minutes for errors that may pass (a timeout, a `429`), after 6 hours, 1 day and then 3 days for lasting ones.

rpodder fetches images with the same protections as feeds: no private or local addresses unless `RPODDER_ALLOW_PRIVATE_FEEDS` is on, at most 10 MB and 20 seconds per image, at most 4096 px on a side.

## When it doesn't start

If the cache can't start, the Images section of Server settings says why, and the web interface loads covers from the publishers as it did before. The reasons:

- `RPODDER_IMAGES_DIR` is the same folder as `RPODDER_CACHE_DIR`, or inside its `tmp/` folder;
- `RPODDER_IMAGES_DIR` can't be written;
- the S3 settings of the episode cache are incomplete or invalid (with `RPODDER_CACHE_BACKEND=s3`);
- the signing key can't be stored in the database.

Image URLs carry a signature made with a key kept in the database, so the route serves only images rpodder itself linked to. Every replica shares the key.
