// Pure state-to-words rules for "analysis on request" (type-only imports, so `node --test` can run them).
import type { AnalysisRequestOutcome, EpisodeAnalysis } from './api';

export type RowMark =
  | { kind: 'working' | 'waiting' | 'error'; label: string }
  | { kind: 'segments'; count: number; learning: boolean; label: string };

export type Clock = (iso: string) => string;

const timeFormat = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' });

/** An RFC 3339 instant as the listener's local HH:MM. */
export const localClock: Clock = iso => timeFormat.format(new Date(iso));

function waitingLabel(a: EpisodeAnalysis, clock: Clock): string {
  const at = a.resumes_at ? ` Resumes at ${clock(a.resumes_at)}` : '';
  if (a.reason === 'user_cap') return `Waiting: your daily analysis budget is used up.${at}`;
  if (a.reason === 'instance_cap') return `Waiting: the server's daily download budget is used up.${at}`;
  return `Waiting for the daily download budget.${at}`;
}

export function rowMark(a: EpisodeAnalysis | undefined, clock: Clock = localClock): RowMark | null {
  if (!a) return null;
  switch (a.state) {
    case 'none':
      return null;
    case 'queued':
      return { kind: 'working', label: 'Queued for analysis' };
    case 'running':
      return { kind: 'working', label: 'Analysing' };
    case 'waiting':
      return { kind: 'waiting', label: waitingLabel(a, clock) };
    case 'learning':
      return {
        kind: 'segments', count: a.segments ?? 0, learning: true,
        label: 'Learning this podcast: segments appear once 3 episodes are analysed',
      };
    case 'done': {
      const n = a.segments ?? 0;
      return {
        kind: 'segments', count: n, learning: false,
        label: n > 0 ? `${n} recurring ${n === 1 ? 'segment' : 'segments'} found` : 'Analysed: no recurring segments',
      };
    }
    case 'failed':
      return { kind: 'error', label: `Analysis failed${a.reason ? ` (${a.reason})` : ''}` };
    case 'unsupported':
      return { kind: 'error', label: "This episode can't be analysed" };
  }
}

export function menuItems(a: EpisodeAnalysis, hasNewer: boolean, dated: boolean):
  { analyse: { label: string; enabled: boolean }; analyseNext: { label: string; enabled: boolean } | null } {
  let analyse: { label: string; enabled: boolean };
  switch (a.state) {
    case 'none':
      analyse = a.analysable ? { label: 'Analyse', enabled: true } : { label: "Can't analyse", enabled: false };
      break;
    case 'queued':
    case 'running':
    case 'waiting':
      analyse = { label: 'Analysing…', enabled: false };
      break;
    case 'done':
    case 'learning':
      analyse = { label: 'Analysed', enabled: false };
      break;
    default:
      analyse = { label: "Can't analyse", enabled: false };
  }
  // Newer episodes may be analysable even when this one is done or is not audio.
  const analyseNext = hasNewer && dated ? { label: 'Analyse this and the next 5', enabled: true } : null;
  return { analyse, analyseNext };
}

export function requestToast(
  r: AnalysisRequestOutcome,
  clicked: EpisodeAnalysis | undefined,
  clock: Clock = localClock,
): { text: string; error: boolean } {
  const err = (text: string) => ({ text, error: true });
  const ok = (text: string) => ({ text, error: false });
  if (!r.ok) {
    if (r.status === 403) return err('Subscribe to this podcast to request analysis');
    if (r.status === 429) return err('You already have 20 episodes waiting for analysis');
    return err("Couldn't request the analysis");
  }
  const { body } = r;
  const cannot = !!clicked && (clicked.state === 'unsupported' || !clicked.analysable);
  if (body.result === 'unsupported') return err("This episode can't be analysed");
  if (body.result === 'already') {
    if (clicked && (clicked.state === 'done' || clicked.state === 'learning')) return ok('Already analysed');
    if (clicked && clicked.state === 'failed') return err('Analysis of this episode failed earlier');
    if (cannot) return err("This episode can't be analysed");
    return ok('Already in the analysis queue');
  }
  if (body.deferred) {
    const at = clock(body.deferred.resumes_at);
    return body.deferred.reason === 'instance_cap'
      ? ok(`Queued for after ${at}: the server's daily download budget is used up`)
      : ok(`Queued for after ${at}: your daily analysis budget is used up`);
  }
  if (cannot) {
    return ok(`This episode can't be analysed; ${body.queued} newer ${body.queued === 1 ? 'episode' : 'episodes'} requested`);
  }
  return ok(body.queued > 1 ? `Analysis requested for ${body.queued} episodes` : 'Analysis requested');
}

/** True while some row is queued or running, i.e. while polling can still change something. */
export function shouldRefresh(episodes: { analysis?: EpisodeAnalysis }[]): boolean {
  return episodes.some(e => e.analysis?.state === 'queued' || e.analysis?.state === 'running');
}
