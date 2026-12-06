// Pure rules of the Up next list (docs/specs/player-phase-c.md, "Pure logic"); type-only and plain
// imports, so `node --test` can run them.
import type { UpNextItem } from './api';
import type { PlayerEpisode } from './player.svelte';
import { isFinished, isSafeMediaUrl, normalizeUrl, sameUser, type KnownPosition } from './playerLogic.ts';

/** How many items at the head are analysed ahead (`UP_NEXT_ANALYSED` on the server). */
export const ANALYSED_AHEAD = 3;

/** A copy of `list` with the item at `from` removed and inserted so that it ends at index `to`. */
export function moveItem<T>(list: readonly T[], from: number, to: number): T[] {
  const copy = [...list];
  if (from < 0 || from >= copy.length) return copy;
  const target = Math.max(0, Math.min(to, copy.length - 1));
  const [item] = copy.splice(from, 1);
  copy.splice(target, 0, item);
  return copy;
}

/** The final index of the lifted item for a pointer at `y`: how many midpoints of the other items
 *  lie above it. `others` holds those midpoints in list order, measured once at lift. */
export function dropIndex(others: readonly number[], y: number): number {
  let count = 0;
  for (const mid of others) if (mid < y) count++;
  return count;
}

/** The total of the known durations, in seconds. */
export function totalSeconds(items: readonly UpNextItem[]): number {
  let sum = 0;
  for (const item of items) {
    if (item.duration != null && Number.isFinite(item.duration) && item.duration > 0) sum += item.duration;
  }
  return sum;
}

/** The index of the item whose episode URL matches `url` once normalised, or -1. */
export function indexOfUrl(items: readonly UpNextItem[], url: string): number {
  const key = normalizeUrl(url);
  return items.findIndex((item) => normalizeUrl(item.episode_url) === key);
}

/** The PlayerEpisode of an item, or null when its URL is not http(s). */
export function toPlayerEpisode(item: UpNextItem | null): PlayerEpisode | null {
  if (!item || !isSafeMediaUrl(item.episode_url)) return null;
  return {
    url: item.episode_url,
    title: item.title,
    podcastUrl: item.podcast_url,
    podcastTitle: item.podcast_title,
    imageUrl: item.cover_url ?? item.podcast_logo_url ?? undefined,
    duration: item.duration ?? undefined,
  };
}

/** The first item that can play and is not `exceptUrl` (normalised), or null. */
export function playableHead(items: readonly UpNextItem[], exceptUrl?: string | null): UpNextItem | null {
  const except = exceptUrl ? normalizeUrl(exceptUrl) : null;
  for (const item of items) {
    if (!isSafeMediaUrl(item.episode_url)) continue;
    if (except !== null && normalizeUrl(item.episode_url) === except) continue;
    return item;
  }
  return null;
}

export type ItemLabel =
  | { kind: 'cuts'; count: number }
  | { kind: 'nocuts' }
  | { kind: 'learning' }
  | { kind: 'analysing' }
  | { kind: 'waiting' }
  | { kind: 'later' }
  | null;

/** The analysis label of the item at `index`. */
export function itemLabel(item: UpNextItem, index: number): ItemLabel {
  const a = item.analysis;
  if (!a) return null;
  switch (a.state) {
    case 'done':
      return (a.segments ?? 0) > 0 ? { kind: 'cuts', count: a.segments ?? 0 } : { kind: 'nocuts' };
    case 'learning':
      return { kind: 'learning' };
    case 'queued':
    case 'running':
      return { kind: 'analysing' };
    case 'waiting':
      return { kind: 'waiting' };
    case 'none':
      return index >= ANALYSED_AHEAD && a.analysable ? { kind: 'later' } : null;
    default:
      return null;
  }
}

/** The words of a label; the text is always shown, colour is never the only cue. */
export function labelText(label: Exclude<ItemLabel, null>): string {
  switch (label.kind) {
    case 'cuts':
      return label.count === 1 ? '1 cut' : `${label.count} cuts`;
    case 'nocuts':
      return 'no cuts';
    case 'learning':
      return 'learning the podcast';
    case 'analysing':
      return 'analysing';
    case 'waiting':
      return 'waiting';
    case 'later':
      return 'analysed when it is 3rd';
  }
}

/** The live-region text after a move; `position` is 1-based. */
export function movedMessage(position: number, total: number): string {
  return `Moved to position ${position} of ${total}`;
}

/** "resume m:ss" and the bar's fraction, or null when there is nothing to resume. */
export function resumeInfo(
  pos: KnownPosition | null,
  duration: number | null,
): { at: number; fraction: number | null } | null {
  if (!pos || !(pos.position > 0) || isFinished(pos, duration)) return null;
  const total = pos.total ?? duration;
  const fraction = total != null && total > 0 ? Math.min(1, pos.position / total) : null;
  return { at: pos.position, fraction };
}

export interface UpNextView {
  owner: string | null;
  state: 'idle' | 'loading' | 'ready' | 'error';
  items: readonly UpNextItem[];
}

function listReadyFor(username: string | null, list: UpNextView): username is string {
  return !!username && list.state === 'ready' && sameUser(list.owner, username);
}

/** The layout's cue rule: the item to cue and its key, or null. */
export function cueTarget(input: {
  username: string | null;
  list: UpNextView;
  playerBusy: boolean;
  closed: boolean;
  cued: string | null;
}): { item: UpNextItem; key: string } | null {
  const { username, list, playerBusy, closed, cued } = input;
  if (!listReadyFor(username, list) || playerBusy || closed) return null;
  const head = playableHead(list.items);
  if (!head) return null;
  const key = `${username.toLowerCase()}:${head.episode_id}`;
  return key === cued ? null : { item: head, key };
}

/** The player's auto-advance: the episode to start after `endedUrl`, or null to stop. */
export function advanceTarget(username: string | null, list: UpNextView, endedUrl: string | null): PlayerEpisode | null {
  if (!listReadyFor(username, list) || !endedUrl) return null;
  return toPlayerEpisode(playableHead(list.items, endedUrl));
}
