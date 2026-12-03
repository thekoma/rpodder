// Pure decision logic for skipping recurring segments (type-only imports, so `node --test` can run it).
import type { Segment } from './api';

export const NATURAL_STEP_S = 1.5; // a position change larger than this between two ticks is a seek
export const LAND_BEFORE_END_S = 1.0;
export const MERGE_GAP_S = 1.0;
export const END_SLACK_S = 2.0;

export interface SkipPrefs { jingles: boolean; ads: boolean }

export interface SkipInput {
  segs: Segment[];
  prev: number;
  now: number;
  userSeeked: boolean;
  justPositioned: boolean;
  durationS: number;
  prefs: SkipPrefs;
  disarmed: ReadonlySet<string>;
}

export type SkipDecision =
  | { action: 'none' }
  | { action: 'skip'; segment: Segment; to: number; finishes: boolean; chain: Segment[] }
  | { action: 'offer'; segment: Segment };

export function eligible(seg: Pick<Segment, 'kind' | 'reported_by_me' | 'suppressed'>, prefs: SkipPrefs): boolean {
  if (seg.reported_by_me || seg.suppressed) return false;
  if (seg.kind === 'intro' || seg.kind === 'outro') return prefs.jingles;
  if (seg.kind === 'ad') return prefs.ads;
  return false;
}

/** `from` plus the following segments that are eligible and start less than MERGE_GAP_S after the previous one ends. */
export function chain(segs: Segment[], from: Segment, prefs: SkipPrefs): Segment[] {
  const sorted = [...segs].sort((a, b) => a.start_ms - b.start_ms);
  const out = [from];
  for (const s of sorted) {
    const last = out[out.length - 1];
    if (s.id === from.id || s.start_ms < from.start_ms || s.start_ms < last.start_ms) continue;
    if (s.id === last.id) continue;
    if (!eligible(s, prefs)) break;
    if ((s.start_ms - last.end_ms) / 1000 >= MERGE_GAP_S) break;
    out.push(s);
  }
  return out;
}

export function decide(input: SkipInput): SkipDecision {
  const { segs, prev, now, userSeeked, justPositioned, durationS, prefs, disarmed } = input;
  const ms = now * 1000;
  const inside = segs.find(s => eligible(s, prefs) && !disarmed.has(s.id) && s.start_ms <= ms && ms < s.end_ms);
  if (!inside) return { action: 'none' };
  // A segment that starts at 0 can never be crossed from before it, so prev == start counts as crossing.
  const crossed = prev * 1000 < inside.start_ms || inside.start_ms === 0;
  const natural = !userSeeked && now - prev >= 0 && now - prev <= NATURAL_STEP_S && crossed;
  if (!natural && !justPositioned) return { action: 'offer', segment: inside };
  const ch = chain(segs, inside, prefs);
  const end = ch[ch.length - 1].end_ms / 1000;
  return {
    action: 'skip',
    segment: inside,
    to: Math.max(now, end - LAND_BEFORE_END_S),
    finishes: end >= durationS - END_SLACK_S,
    chain: ch,
  };
}
