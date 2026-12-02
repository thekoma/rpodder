// Pure rules of the seek bar. The two runtime imports are plain modules, so `node --test` can run this.
import type { Segment } from './api';
import { formatClock } from './format.ts';
import { eligible, type SkipPrefs } from './skipScheduler.ts';

export type CutState = 'skipped' | 'will-skip' | 'kept';

export function cutState(
  seg: Segment,
  o: { skipped: readonly string[]; disarmed: ReadonlySet<string>; restoredAt: number | null; prefs: SkipPrefs },
): CutState {
  if (o.skipped.includes(seg.id)) return 'skipped';
  // Replayed, undone or played anyway: not skipped again in this play.
  if (o.disarmed.has(seg.id)) return 'kept';
  const ok = eligible(seg, o.prefs);
  // Derived after a reload: the playhead was restored beyond this cut.
  if (o.restoredAt !== null && seg.end_ms / 1000 <= o.restoredAt && ok) return 'skipped';
  return ok ? 'will-skip' : 'kept';
}

/** `cutState` for each segment, in order. */
export function cutStates(
  segs: Segment[],
  o: { skipped: readonly string[]; disarmed: ReadonlySet<string>; restoredAt: number | null; prefs: SkipPrefs },
): CutState[] {
  return segs.map(s => cutState(s, o));
}

/** Where a key moves the playhead, clamped to [0, duration]; null for any other key. */
export function keyTarget(key: string, now: number, duration: number): number | null {
  let t: number;
  switch (key) {
    case 'ArrowLeft':
    case 'ArrowDown': t = now - 5; break;
    case 'ArrowRight':
    case 'ArrowUp': t = now + 5; break;
    case 'PageDown': t = now - 60; break;
    case 'PageUp': t = now + 60; break;
    case 'Home': t = 0; break;
    case 'End': t = duration; break;
    default: return null;
  }
  return Math.min(Math.max(t, 0), Math.max(duration, 0));
}

const KIND_NAME: Record<string, string> = { ad: 'Ad', intro: 'Intro', outro: 'Outro', unknown: 'Marked segment' };
const STATE_TEXT: Record<CutState, string> = {
  skipped: 'skipped · click to replay',
  'will-skip': 'will skip',
  kept: 'kept',
};

/** A segment's length: "17 s" under a minute, "1:15" from then on. */
export function cutLength(seg: Segment): string {
  const d = Math.round((seg.end_ms - seg.start_ms) / 1000);
  return d < 60 ? `${d} s` : formatClock(d);
}

export function kindName(kind: string): string {
  return KIND_NAME[kind] ?? KIND_NAME.unknown;
}

export function hoverLabel(t: number, seg: Segment | null, state: CutState | null): string {
  if (!seg) return formatClock(t);
  return `${formatClock(t)} · ${kindName(seg.kind)}, ${cutLength(seg)} · ${STATE_TEXT[state ?? 'kept']}`;
}

export function valueText(shown: number, duration: number, seg: Segment | null): string {
  const base = `${formatClock(shown)} of ${formatClock(duration)}`;
  if (!seg) return base;
  return `${base}, in ${seg.kind === 'unknown' ? 'marked segment' : seg.kind}`;
}

export function spaceToggles(e: {
  key: string; repeat: boolean; isComposing: boolean; ctrlKey: boolean; metaKey: boolean;
  altKey: boolean; shiftKey: boolean; targetIsPage: boolean;
}): boolean {
  return e.key === ' ' && !e.repeat && !e.isComposing && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && e.targetIsPage;
}
