/** The episode page of `episodeUrl` in `podcastUrl` (docs/specs/episode-details.md). */
export function episodeHref(podcastUrl: string, episodeUrl: string): string {
  return `/discover/episode?podcast=${encodeURIComponent(podcastUrl)}&url=${encodeURIComponent(episodeUrl)}`;
}

// The query parameter names the server's `has_token_query` looks for: a copy of `TOKEN_PARAMS` in
// crates/rpodder-core/src/privacy.rs, kept equal by a test in showNotes.test.ts.
export const TOKEN_PARAMS = [
  'token=', 'key=', 'auth=', 'access=', 'api_key=', 'apikey=', 'secret=', 'pass=', 'password=',
  'credential=', 'sid=', 'access_token=', 'api-key=',
];

/** Whether `url` has a token-like query parameter. Only the query is read: long ids in a media path are normal. */
export function hasTokenQuery(url: string): boolean {
  const i = url.indexOf('?');
  if (i < 0) return false;
  const query = url.slice(i + 1).toLowerCase();
  return TOKEN_PARAMS.some((param) => query.includes(param));
}

/**
 * The episode page link for a title, or null when the title stays plain text: no podcast URL or no
 * episode URL (the page needs both), or an episode URL whose query carries a token, which an
 * episode page URL would otherwise copy.
 */
export function episodeLink(podcastUrl: string | null | undefined, episodeUrl: string | null | undefined): string | null {
  if (!podcastUrl || !episodeUrl || hasTokenQuery(episodeUrl)) return null;
  return episodeHref(podcastUrl, episodeUrl);
}
