// Pure helpers of the podcast page's cuts (type-only and plain imports, so `node --test` can run them).
import type { CutMap } from './api';
import { eligible, type SkipPrefs } from './skipScheduler.ts';

const pad2 = (n: number): string => String(n).padStart(2, '0');
const clamp = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v));

/** "46 s", "34 m 46 s" or "2 h 05 m"; 0 → "0 s". */
export function cutTime(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} m ${pad2(s % 60)} s`;
  return `${Math.floor(s / 3600)} h ${pad2(Math.floor((s % 3600) / 60))} m`;
}

/** The ads' share of the audio with one decimal; null without audio, "<0.1 %" when it would round to 0.0. */
export function sharePct(adMs: number, totalMs: number): string | null {
  if (totalMs <= 0) return null;
  if (adMs <= 0) return '0 %';
  const p = (adMs * 100) / totalMs;
  return p < 0.05 ? '<0.1 %' : `${p.toFixed(1)} %`;
}

/** Width of a row's map as a percentage of the map box: true scale against the page's longest episode. */
export function mapWidthPct(durationS: number, longestS: number): number {
  if (longestS <= 0) return 100;
  return clamp((durationS * 100) / longestS, 1.5, 100);
}

export type CutStyle = 'ad' | 'jingle' | 'kept';

export interface CutBox {
  left: number;
  width: number;
  style: CutStyle;
}

/** Each cut as a box in percent of the file's length (the analysed one, else `fallbackMs`). A cut
 *  starting past the end is dropped; one that is not skipped (reported, suppressed, unknown, or a
 *  kind the listener keeps) draws as 'kept'. */
export function cutBoxes(map: CutMap | undefined, fallbackMs: number, prefs: SkipPrefs): CutBox[] {
  const d = map?.duration_ms ?? fallbackMs;
  if (!map || d <= 0) return [];
  return map.cuts
    .filter((c) => c.start_ms < d)
    .map((c) => {
      const left = clamp((c.start_ms * 100) / d, 0, 100);
      const right = clamp((c.end_ms * 100) / d, 0, 100);
      const style: CutStyle = !eligible(c, prefs) ? 'kept' : c.kind === 'ad' ? 'ad' : 'jingle';
      return { left, width: Math.max(0, right - left), style };
    });
}
