// Pure helpers for covers served by the image cache (docs/specs/image-cache.md, "UX flow"); no
// runtime imports, so `node --test` can run them. `withBase` is api.ts's `apiUrl`.

/** The prefix of a cover URL the server signed. */
const CACHED = '/api/2/images/';
/** Sizes whose box a 160 px image covers up to a 2.85× screen (md is 56 px). */
const SMALL_SIZES = new Set(['xs', 'list', 'sm', 'md']);
/** A `w` query parameter of the route itself; `u`'s value is percent-encoded, so it holds no `&w=`. */
const HAS_WIDTH = /[?&]w=/;

const isCached = (src: string | null | undefined): src is string => !!src && src.startsWith(CACHED);

/**
 * The `src` a Cover of `size` loads: a cached cover gets `&w=160` at the small sizes (unless it names
 * a width) and the API base; any other URL is used unchanged.
 */
export function coverSrc(src: string | null | undefined, size: string, withBase: (path: string) => string): string | null {
  if (!src) return null;
  if (!isCached(src)) return src;
  const sized = SMALL_SIZES.has(size) && !HAS_WIDTH.test(src) ? `${src}&w=160` : src;
  return withBase(sized);
}

/**
 * Delays before Cover retries a failed load. A cached cover may wait for the server's first fetch
 * (a cold grid of 100 on a Raspberry Pi takes 30–60 s), so it gets two more tries.
 */
export function coverRetryDelays(src: string | null | undefined): number[] {
  return isCached(src) ? [2000, 8000, 30000, 60000] : [2000, 8000];
}

/** An absolute artwork URL for MediaSession, which rejects relative ones; null stays null. */
export function artworkUrl(src: string | null | undefined, withBase: (path: string) => string, origin: string): string | null {
  if (!src) return null;
  if (!src.startsWith('/')) return src;
  return new URL(withBase(src), origin).href;
}
