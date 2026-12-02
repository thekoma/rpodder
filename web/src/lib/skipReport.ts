// Pure rules for the skip counters the player reports to the server (type-only imports, so
// `node --test` can run them).
import type { Segment } from './api';

export type SkipEntry = { kind: 'ad' | 'intro' | 'outro'; seconds: number };
export type SkipReport = { podcast: string; episode: string; skipped: SkipEntry[] };

/**
 * Per kind: the sum over the chain of max(0, min(end, toS·1000) − max(start, fromS·1000)) ms, rounded
 * to seconds; entries under 1 s are dropped and `unknown` is left out. Order: first appearance.
 */
export function secondsByKind(chain: Segment[], fromS: number, toS: number): SkipEntry[] {
  if (!Number.isFinite(fromS) || !Number.isFinite(toS) || !(toS > fromS)) return [];
  const ms = new Map<SkipEntry['kind'], number>();
  for (const s of chain) {
    if (s.kind === 'unknown') continue;
    const part = Math.max(0, Math.min(s.end_ms, toS * 1000) - Math.max(s.start_ms, fromS * 1000));
    ms.set(s.kind, (ms.get(s.kind) ?? 0) + part);
  }
  const out: SkipEntry[] = [];
  for (const [kind, total] of ms) {
    const seconds = Math.round(total / 1000);
    if (Number.isFinite(seconds) && seconds >= 1) out.push({ kind, seconds });
  }
  return out;
}

/** The report to send when a toast is replaced or closed: the old toast's, unless `drop` (an Undo, or a reset). */
export function reportOnToastChange(prev: { report: SkipReport | null } | null, drop: boolean): SkipReport | null {
  if (drop || !prev) return null;
  return prev.report;
}

/** Takes the report off the toast, so it is sent once however many paths flush it. */
export function takeReport<T extends { report: SkipReport | null }>(toast: T | null): { toast: T | null; send: SkipReport | null } {
  if (!toast) return { toast: null, send: null };
  return { toast: { ...toast, report: null }, send: toast.report };
}
