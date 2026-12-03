// Pure helpers for the shared episode cache (no runtime imports, so `node --test` can run them).
import type { AdminCache, CacheView } from './api';

/** The player stops waiting for a download after this long and offers the publisher. */
export const CACHE_GIVE_UP_MS = 20 * 60_000;
/** While a cached file plays, the player looks its entry up this often (it touches the entry). */
export const CACHE_HEARTBEAT_MS = 5 * 60_000;
/** A presigned URL this close to its expiry is replaced by a fresh one. */
export const CACHE_REFRESH_AHEAD_MS = 2 * 60_000;
const FAST_POLL_MS = 1000;
const SLOW_POLL_MS = 3000;
const FAST_POLL_FOR_MS = 30_000;

const MIB = 2 ** 20;
const GIB = 2 ** 30;

/**
 * 50 ms of silence (MPEG-1 Layer III, 44.1 kHz mono, 32 kbit/s), made with
 * `ffmpeg -f lavfi -i anullsrc=r=44100:cl=mono -t 0.05 -c:a libmp3lame -b:a 32k`.
 * Played inside the user gesture, it unlocks the <audio> element in WebKit without contacting the publisher.
 */
export const SILENT_MP3 = 'data:audio/mpeg;base64,'
  + '//sQxAADwAABpAAAACAAADSAAAAETEFNRTMuMTAwVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVV'
  + 'VVVVVVVVVVVVVVVVVVVVVVVVVVVVX/+xLEKYPAAAGkAAAAIAAANIAAAARVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVV'
  + 'VVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVX/+xDEU4PAAAGkAAAAIAAANIAAAARVVVVVVVVVVVVVVVVVVVVVVV'
  + 'VVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVQ==';

/** What the player shows while the server downloads the episode. */
export function progressText(v: { received: number; total: number | null }): string {
  const base = 'Preparing the episode';
  if (!(v.received > 0)) return base;
  const pct = progressPercent(v);
  return pct !== null ? `${base} · ${pct}%` : `${base} · ${Math.round(v.received / MIB)} MB`;
}

/**
 * The percentage for the progress ring, or null when the total is unknown (indeterminate).
 * It stops at 99: 100% is the ready view, once the file is stored.
 */
export function progressPercent(v: { received: number; total: number | null }): number | null {
  if (v.total === null || !(v.total > 0)) return null;
  return Math.min(99, Math.max(0, Math.floor((v.received * 100) / v.total)));
}

/** A ready view whose presigned URL expires within `CACHE_REFRESH_AHEAD_MS` of `now` (ms since the epoch). */
export function needsRefresh(v: CacheView | null, now: number): boolean {
  if (!v || v.state !== 'ready' || v.expires_at === null) return false;
  const expires = Date.parse(v.expires_at);
  return Number.isFinite(expires) && expires - now <= CACHE_REFRESH_AHEAD_MS;
}

/** The delay before the next look at a download, from how long the player has been waiting. */
export function nextPollMs(elapsedMs: number): number {
  return elapsedMs < FAST_POLL_FOR_MS ? FAST_POLL_MS : SLOW_POLL_MS;
}

const ERROR_TEXT: Record<string, string> = {
  busy: 'Too many downloads are in progress.',
  too_large: 'The episode is too large to keep on the server.',
  download: "The server couldn't download the episode.",
  store: "The server couldn't store the episode.",
  timeout: 'The download is taking too long.',
};

/** Why the cache couldn't prepare the episode, from the `failed` view's error (or `busy` / `timeout`). */
export function cacheErrorText(code: string): string {
  return ERROR_TEXT[code] ?? "The server couldn't prepare the episode.";
}

/** "300 MB" under a GiB, "12.4 GB" above (GiB and MiB, labelled GB and MB). */
export function formatSize(bytes: number): string {
  const b = Math.max(0, bytes);
  if (b < GIB) return `${Math.round(b / MIB)} MB`;
  const gb = b / GIB;
  return gb >= 100 ? `${Math.round(gb)} GB` : `${Math.round(gb * 10) / 10} GB`;
}

/** How full the cache is, 0 to 1; 0 when there is no limit to compare with. */
export function usageFraction(bytes: number, maxBytes: number): number {
  if (!(maxBytes > 0)) return 0;
  return Math.min(1, Math.max(0, bytes / maxBytes));
}

/** The admin notice for the last automatic deletion; `dateText` is its date, formatted by the caller. */
export function cacheWarningText(w: NonNullable<AdminCache['warning']>, dateText: string): string {
  const episodes = w.deleted === 1 ? 'episode' : 'episodes';
  const because = w.reason === 'low_space' ? 'the disk was almost full' : 'the size limit was exceeded';
  const still = w.still_low ? ', and the disk is still almost full' : '';
  return `Deleted ${w.deleted} ${episodes} (${formatSize(w.freed_bytes)}) on ${dateText} because ${because}${still}.`;
}

/**
 * The episode's length for positions and "finished": the element's own length only while it plays the
 * episode file, never the silent unlock clip; otherwise the length the feed gives.
 */
export function mediaDurationFor(elementDuration: number, playsEpisode: boolean, feedDuration: number | null | undefined): number | null {
  if (playsEpisode && Number.isFinite(elementDuration) && elementDuration > 0) return elementDuration;
  return feedDuration ?? null;
}

export interface MediaErrorState {
  /** The cache entry the element plays, or null for the publisher's file. */
  cacheId: string | null;
  /** The cached file came from a restore after a reload. */
  restoredIdle: boolean;
  /** The listener wants it playing (Play was pressed, or it was playing). */
  wantPlay: boolean;
}

/**
 * What a media error does. `fail`: the error row, as without the cache. `recover`: ask the cache again
 * (its answer decides, see `recoveryContinues`). `publisher`: a restored file nobody played goes back to
 * the publisher's file, paused, so a reload never starts a download.
 */
export function mediaErrorAction(s: MediaErrorState): 'fail' | 'recover' | 'publisher' {
  if (s.cacheId === null) return 'fail';
  if (s.restoredIdle && !s.wantPlay) return 'publisher';
  return 'recover';
}

/**
 * After a media error on the cached file, whether the cache's answer keeps the episode going: the
 * publisher's file when the cache was switched off (`off`), or the cache's file again (`ready`,
 * `preparing`) unless it is the entry `failed`, which already failed after a recovery (null on the
 * first recovery). So each entry is asked again once, and an `off` answer always reaches the publisher.
 */
export function recoveryContinues(view: { state: string; id?: string } | null | undefined, failed: string | null): boolean {
  if (!view) return false;
  if (view.state === 'off') return true;
  if (view.state !== 'ready' && view.state !== 'preparing') return false;
  return failed === null || view.id !== failed;
}

/**
 * The value to send for the cache switch: null (back to the configuration) when `on` is the configured
 * value, else 1 or 0. Switching back leaves no override behind.
 */
export function cacheSwitchPatch(on: boolean, config: number): number | null {
  if (on === (config === 1)) return null;
  return on ? 1 : 0;
}
