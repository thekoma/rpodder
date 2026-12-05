// Pure helpers for the provider plugins' admin cards and the /providers page (only `.ts` imports, so
// `node --test` can run them).
import type { ProviderConfigField, ProviderConfigValue, ProviderSyncReport } from './api';
import { fileLetter } from './format.ts';

/** One value per config field, as the form edits it: text for inputs, a boolean for checkboxes. */
export type ProviderForm = Record<string, string | boolean>;

/** The stored values as form values: a `text_list` one item per line, a secret always `""`. */
export function configToForm(fields: ProviderConfigField[], config: Record<string, ProviderConfigValue>): ProviderForm {
  const form: ProviderForm = {};
  for (const f of fields) {
    const v = config[f.key] ?? null;
    if (f.kind === 'secret') form[f.key] = '';
    else if (f.kind === 'bool') form[f.key] = v === true;
    else if (f.kind === 'text_list') form[f.key] = Array.isArray(v) ? v.join('\n') : '';
    else form[f.key] = v === null || typeof v === 'object' ? '' : String(v);
  }
  return form;
}

/** A form value as the API stores it. An emptied input is `null`, which unsets the value. */
function formValue(field: ProviderConfigField, value: string | boolean | undefined): ProviderConfigValue {
  if (field.kind === 'bool') return value === true;
  const text = typeof value === 'string' ? value : '';
  if (field.kind === 'text_list') return text.split('\n').map(s => s.trim()).filter(s => s !== '');
  if (field.kind === 'number') return text.trim() === '' ? null : Number(text);
  return text === '' ? null : text;
}

/**
 * The PUT `config` patch: only the keys whose value differs from `original`, so an untouched form
 * gives `{}`. A secret is sent only when something was typed: an empty input keeps the stored one.
 */
export function formToConfig(
  fields: ProviderConfigField[],
  form: ProviderForm,
  original: ProviderForm,
): Record<string, ProviderConfigValue> {
  const patch: Record<string, ProviderConfigValue> = {};
  for (const f of fields) {
    if (f.kind === 'secret') {
      const typed = form[f.key];
      if (typeof typed === 'string' && typed !== '') patch[f.key] = typed;
      continue;
    }
    const next = formValue(f, form[f.key]);
    if (JSON.stringify(next) !== JSON.stringify(formValue(f, original[f.key]))) patch[f.key] = next;
  }
  return patch;
}

/**
 * The text under each field of a 422 that names `keys`. `invalid_value` joins one "key: problem" per
 * field with "; ", so each field shows its own problem; `missing_config` names them all, so each
 * field just says it needs a value. Any other text stays whole.
 */
export function fieldErrors(code: string | undefined, keys: string[], message: string): Record<string, string> {
  const parts = message.split('; ');
  return Object.fromEntries(keys.map(k => {
    if (code === 'missing_config') return [k, 'Needs a value'];
    const own = parts.find(p => p.startsWith(`${k}: `));
    return [k, own ? own.slice(k.length + 2) : message];
  }));
}

/** The same table as `health_label` in crates/rpodder-server/src/features/rules/plugins.rs (the plugins
 *  reason on Status): keep them together. */
const HEALTH_LABELS: Record<string, string> = {
  ok: 'OK',
  auth: 'Credentials rejected',
  limited: 'Rate limited',
  blocked: 'Blocked',
  timeout: 'Timed out',
  crashed: 'Plugin crashed',
};

/** "Credentials rejected: invalid credentials": the label of `health.status`, then its message. */
export function healthText(status: string, message: string | null): string {
  const label = HEALTH_LABELS[status] ?? 'Error';
  return message ? `${label}: ${message}` : label;
}

/** The skipped counts of the last sync, one line each, only those above zero. */
export function skippedLines(report: ProviderSyncReport | null): { count: number; text: string }[] {
  if (!report) return [];
  const lines = [
    { count: report.episodes_skipped_foreign, one: 'episode', many: 'episodes', why: 'another podcast already has them' },
    { count: report.episodes_skipped_no_media, one: 'episode', many: 'episodes', why: 'no audio' },
    { count: report.podcasts_invalid, one: 'podcast', many: 'podcasts', why: 'invalid id' },
  ];
  return lines
    .filter(l => Number.isFinite(l.count) && l.count > 0)
    .map(l => ({ count: l.count, text: `${l.count === 1 ? l.one : l.many} skipped: ${l.why}` }));
}

/** "2 min ago", "1 h ago", "4 days ago" for the last sync. */
export function timeAgo(iso: string, now: number = Date.now()): string {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return '—';
  const minutes = Math.floor(Math.max(0, now - then) / 60_000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.floor(hours / 24);
  return `${days} ${days === 1 ? 'day' : 'days'} ago`;
}

/** The built-in's name in the 409 `replaces_builtin` message ("…replaces the built-in Il Post; …"). */
export function replacedBuiltinName(message: string): string | null {
  const m = /the built-in (.+?);/.exec(message);
  return m ? m[1] : null;
}

/** The fields Add feed reads from a 200 of `POST /api/2/me/providers/resolve`. */
export interface ResolveBody {
  feed_url: string;
  provider: string;
}

/**
 * What Add feed does with a pasted address: subscribe to the plugin's feed, try the address as RSS
 * (no plugin handles it, or the plugin turned it down), or show the message.
 */
export type ResolveOutcome =
  | { kind: 'added'; feedUrl: string; provider: string }
  | { kind: 'not_mine' }
  | { kind: 'error'; message: string };

const RESOLVE_FAILED = "Couldn't add the address, try again.";

/** The outcome of a resolve answer: `status` 0 is a network error, `code` the body's `error`. */
export function resolveOutcome(status: number, code?: string, body?: ResolveBody): ResolveOutcome {
  if (status === 200) {
    if (!body || typeof body.feed_url !== 'string' || body.feed_url === '') {
      return { kind: 'error', message: RESOLVE_FAILED };
    }
    return { kind: 'added', feedUrl: body.feed_url, provider: body.provider };
  }
  // 404 only with rpodder's own code: a proxy's 404 must not turn into an RSS subscription.
  if ((status === 404 && code === 'no_provider') || status === 422) return { kind: 'not_mine' };
  const message =
    status === 409 ? 'This plugin already holds as many podcasts as it can.'
    : status === 429 ? 'Too many attempts, try again in a while.'
    : status === 502 ? 'The plugin for this address is not available right now.'
    : status === 503 && code === 'cache_off' ? 'Episodes from this plugin need the episode cache, which is off.'
    : status === 504 || status === 0 ? 'The server did not answer in time. The channel may have been added: try again.'
    : RESOLVE_FAILED;
  return { kind: 'error', message };
}

// --- /providers: the cards ---

export const COPY_HINT = 'Paste this in AntennaPod, Kasts or any podcast app. It contains your personal key.';
/** How long "Copied" stays on a copy button. */
export const COPIED_MS = 2000;

/** True where a row opens a drawer: its letter differs from the row before (the first row's from `prevLetter`). */
export function drawerTags(rows: { letter: string }[], prevLetter: string | null): boolean[] {
  return rows.map((row, i) => row.letter !== (i === 0 ? prevLetter : rows[i - 1].letter));
}

/**
 * `text` in at most three parts around the first match of `q`, ignoring case. The parts always join
 * back into `text`: when lowercasing changes the length ("İ"), the whole text is one plain part, so a
 * mark never lands on the wrong characters.
 */
export function highlight(text: string, q: string): { text: string; hit: boolean }[] {
  const lower = text.toLowerCase();
  const needle = q.toLowerCase();
  const at = needle && lower.length === text.length ? lower.indexOf(needle) : -1;
  if (at < 0) return [{ text, hit: false }];
  const end = at + needle.length;
  return [
    { text: text.slice(0, at), hit: false },
    { text: text.slice(at, end), hit: true },
    { text: text.slice(end), hit: false },
  ].filter(part => part.text !== '');
}

/** The "+N" after a cover strip. */
export function moreCount(total: number, shown: number): number {
  return Math.max(0, total - shown);
}

/** The letter a provider without an icon shows. */
export function monogram(name: string): string {
  return fileLetter(name);
}

/** "20 of 81" from the start of the list, "41–60 of 81" from a letter. */
export function footerText(start: number, shown: number, matched: number): string {
  return start === 0 ? `${shown} of ${matched}` : `${start + 1}–${start + shown} of ${matched}`;
}

/** `rows` followed by the rows of `more` whose url is not listed yet. */
export function appendPage<T extends { url: string }>(rows: T[], more: T[]): T[] {
  const seen = new Set(rows.map(row => row.url));
  return [...rows, ...more.filter(row => !seen.has(row.url))];
}

/** A copy of `rows` where the row of `url` is subscribed. */
export function markSubscribed<T extends { url: string; subscribed: boolean }>(rows: T[], url: string): T[] {
  return rows.map(row => (row.url === url ? { ...row, subscribed: true } : row));
}

/** One card's filter answer: its number of matches, still waiting, or failed. */
export type CardMatch = number | 'pending' | 'failed';

/**
 * The status line under the filter, once every shown card has answered: "4 podcasts match “q”". A
 * failed card adds nothing; it says so itself.
 */
export function matchSummary(q: string, ids: string[], results: Record<string, CardMatch>): string | null {
  if (!q) return null;
  let sum = 0;
  for (const id of ids) {
    const r = results[id];
    if (r === undefined || r === 'pending') return null;
    if (typeof r === 'number') sum += r;
  }
  return `${sum} ${sum === 1 ? 'podcast matches' : 'podcasts match'} “${q}”`;
}
