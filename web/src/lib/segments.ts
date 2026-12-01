// Pure helpers for the recurring-segment markers (no runtime imports, so `node --test` can run them).
import type { AnalysisStatus, Segment, SegmentKind, SegmentsResponse } from './api';

export const DURATION_TOLERANCE_S = 2;
export const POLL_MS = 15_000;
export const POLL_MAX_MS = 15 * 60_000;

/** Whether the playing copy has the length that was analysed; null while either side is unknown. */
export function durationMatches(mediaDuration: number, analysedMs: number | null): boolean | null {
  if (!Number.isFinite(mediaDuration) || mediaDuration <= 0 || analysedMs === null) return null;
  return Math.abs(mediaDuration - analysedMs / 1000) <= DURATION_TOLERANCE_S;
}

export function shouldPoll(status: AnalysisStatus): boolean {
  return status === 'queued' || status === 'running' || status === 'learning';
}

export function visibleSegments(r: SegmentsResponse | null, mediaDuration: number): Segment[] {
  if (!r) return [];
  return durationMatches(mediaDuration, r.analysed_duration_ms) === true ? r.segments : [];
}

export function segmentAt(segs: Segment[], seconds: number): Segment | null {
  const ms = seconds * 1000;
  return segs.find(s => s.start_ms <= ms && ms < s.end_ms) ?? null;
}

const clampPct = (v: number) => Math.min(100, Math.max(0, v));

export function markerBoxes(segs: Segment[], durationS: number): { left: number; width: number; kind: SegmentKind }[] {
  if (!(durationS > 0)) return [];
  const total = durationS * 1000;
  return segs.map(s => {
    const left = clampPct((s.start_ms / total) * 100);
    const right = clampPct((s.end_ms / total) * 100);
    return { left, width: Math.max(0, right - left), kind: s.kind };
  });
}

const NOUNS: Record<SegmentKind, [string, string]> = {
  intro: ['intro', 'intros'],
  outro: ['outro', 'outros'],
  ad: ['ad', 'ads'],
  unknown: ['other segment', 'other segments'],
};
const ORDER: SegmentKind[] = ['intro', 'outro', 'ad', 'unknown'];

export function summary(segs: Segment[]): string {
  const parts: string[] = [];
  for (const kind of ORDER) {
    const n = segs.filter(s => s.kind === kind).length;
    if (n > 0) parts.push(`${n} ${NOUNS[kind][n === 1 ? 0 : 1]}`);
  }
  if (parts.length === 0) return '';
  const joined = parts.length === 1
    ? parts[0]
    : `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`;
  return `${joined} marked`;
}

/** The note on a popover row: why a segment will not be skipped, or '' when it will be. */
export function skipNote(seg: Segment, willSkip: boolean): string {
  if (seg.suppressed || seg.reported_by_me) return 'Not skipped (reported)';
  return willSkip ? '' : 'Not skipped';
}

function failureTitle(reason: string | null): string {
  if (reason === 'not_subscribed') return 'Subscribe to analyse this podcast';
  if (reason === 'not_audio' || reason === 'unsupported_format' || reason === 'unsupported_codec') {
    return 'Format not supported';
  }
  return "Couldn't analyse this episode";
}

export function statusLabel(
  r: SegmentsResponse | null,
  durationOk: boolean | null,
): { text: string; title: string } | null {
  if (!r || r.status === 'disabled') return null;
  switch (r.status) {
    case 'queued':
    case 'running':
      return { text: 'Analysing…', title: 'This episode is being analysed' };
    case 'learning':
      return { text: 'Learning this podcast', title: 'Segments appear once 3 episodes are analysed' };
    case 'done': {
      if (durationOk === null) return null;
      if (durationOk === false) return { text: 'Markers hidden', title: 'This copy differs from the analysed one' };
      if (r.segments.length > 0) {
        return { text: summary(r.segments), title: 'Recurring segments found by audio analysis' };
      }
      return { text: 'No segments', title: 'No recurring jingles or ads found' };
    }
    case 'failed':
    case 'unsupported':
      return { text: 'Analysis unavailable', title: failureTitle(r.reason) };
  }
}
