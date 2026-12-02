// Pure helpers for the recurring-segment markers (no runtime imports, so `node --test` can run them).
import type { AnalysisStatus, CopyInfo, Segment, SegmentKind, SegmentsResponse } from './api';

export const DURATION_TOLERANCE_S = 2;
export const POLL_MS = 15_000;
export const POLL_MAX_MS = 15 * 60_000;

/** Whether the playing copy has the length that was analysed; null while either side is unknown. */
export function durationMatches(mediaDuration: number, analysedMs: number | null): boolean | null {
  if (!Number.isFinite(mediaDuration) || mediaDuration <= 0 || analysedMs === null) return null;
  return Math.abs(mediaDuration - analysedMs / 1000) <= DURATION_TOLERANCE_S;
}

/**
 * Whether the analysed segments apply to the playing file; null while unknown. A response for a cache
 * entry (`cache_entry`) refers to the file the server holds, so its `copy` decides, whatever length the
 * browser measures (VBR MP3 estimates differ). Every other response needs the analysed length.
 */
export function segmentsApply(r: SegmentsResponse | null, mediaDuration: number): boolean | null {
  if (!r) return null;
  if (r.cache_entry === true && r.copy) return r.copy.status === 'matched';
  return durationMatches(mediaDuration, r.analysed_duration_ms);
}

/** Whether a response warrants another poll: analysis in progress, a copy being matched, or a busy server. */
export function shouldPoll(r: SegmentsResponse): boolean {
  const s: AnalysisStatus = r.status;
  if (s === 'queued' || s === 'running' || s === 'learning') return true;
  return r.copy?.status === 'pending' || (r.copy?.status === 'unavailable' && r.copy.reason === 'busy');
}

/** The analysis is final and the playing copy has another length. */
export function mismatchKnown(r: SegmentsResponse | null, mediaDuration: number): boolean {
  if (!r || (r.status !== 'done' && r.status !== 'learning')) return false;
  return segmentsApply(r, mediaDuration) === false;
}

/** Ask the server to match this copy: once per load, on a known mismatch it has not yet answered. */
export function shouldAskCopy(r: SegmentsResponse | null, mediaDuration: number, copyAsked: boolean): boolean {
  return !copyAsked && r !== null && mismatchKnown(r, mediaDuration) && r.copy === null;
}

export function visibleSegments(r: SegmentsResponse | null, mediaDuration: number): Segment[] {
  if (!r) return [];
  return segmentsApply(r, mediaDuration) === true ? r.segments : [];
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

function failureTitle(reason: string | null): string {
  if (reason === 'not_subscribed') return 'Subscribe to analyse this podcast';
  if (reason === 'not_audio' || reason === 'unsupported_format' || reason === 'unsupported_codec') {
    return 'Format not supported';
  }
  return "Couldn't analyse this episode";
}

const UNAVAILABLE_TITLES: Record<string, string> = {
  same_copy: "This player measures this file's length differently",
  different_copy: 'The server got a different copy than this player',
  rejected_url: "The server couldn't use this player's copy",
  not_aligned: "This copy doesn't match the analysed one",
  daily_cap: "Today's analysis limit is reached",
  busy: 'Too many requests; trying again',
};

function copyLabel(copy: CopyInfo, pollingStopped: boolean): { text: string; title: string } | null {
  if (copy.status === 'pending') {
    return pollingStopped
      ? { text: 'Markers hidden', title: 'Matching this copy is taking long; reopen the episode to try again' }
      : { text: 'Matching markers…', title: 'This copy has different ads; matching it to the analysed one' };
  }
  if (copy.status === 'unavailable') {
    return {
      text: 'Markers hidden',
      title: UNAVAILABLE_TITLES[copy.reason ?? ''] ?? 'This copy differs from the analysed one',
    };
  }
  return null;
}

/** What the status LED on the skip button shows; `null` draws no LED. */
export type StatusLed = 'working' | 'hidden' | 'error';

/**
 * The LED for the analysis state: `working` while the server analyses the episode or matches this
 * copy (also while a full queue retries), `hidden` when the markers can't be used on this copy,
 * `error` when the episode can't be analysed; nothing when markers are ready, absent or still
 * being learned. The words for each state come from `statusLabel` (same arguments).
 */
export function statusLed(
  r: SegmentsResponse | null,
  durationOk: boolean | null,
  pollingStopped = false,
  copyUnanswered = false,
): StatusLed | null {
  if (!r) return null;
  if (r.status === 'queued' || r.status === 'running') return 'working';
  if (r.status === 'failed' || r.status === 'unsupported') return 'error';
  if ((r.status === 'done' || r.status === 'learning') && durationOk === false) {
    const c = r.copy;
    // No copy answer: still about to ask, or asked and answered without one (nothing will change).
    if (!c) return copyUnanswered ? 'hidden' : 'working';
    if (c.status === 'pending') return pollingStopped ? 'hidden' : 'working';
    if (c.status === 'unavailable') return c.reason === 'busy' ? 'working' : 'hidden';
  }
  return null;
}

export function statusLabel(
  r: SegmentsResponse | null,
  durationOk: boolean | null,
  pollingStopped = false,
  copyUnanswered = false,
): { text: string; title: string } | null {
  if (!r || r.status === 'disabled') return null;
  if ((r.status === 'done' || r.status === 'learning') && durationOk === false) {
    // No copy answer yet: the player is about to ask the server about its copy (an answer to that
    // request without one means nothing more will come).
    if (!r.copy) {
      return copyUnanswered
        ? { text: 'Markers hidden', title: 'This copy differs from the analysed one' }
        : { text: 'Matching markers…', title: 'Checking this copy against the analysed one' };
    }
    const c = copyLabel(r.copy, pollingStopped);
    if (c) return c;
  }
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
        const title = r.copy?.status === 'matched'
          ? 'Recurring segments found by audio analysis, matched to this copy'
          : 'Recurring segments found by audio analysis';
        return { text: summary(r.segments), title };
      }
      return { text: 'No segments', title: 'No recurring jingles or ads found' };
    }
    case 'failed':
    case 'unsupported':
      return { text: 'Analysis unavailable', title: failureTitle(r.reason) };
  }
}
