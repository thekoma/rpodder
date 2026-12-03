// Pure formatting for the History → Listening view (docs/specs/player-phase-d.md). Type-only
// imports, so `node --test` can run them. Every date is a `YYYY-MM-DD` UTC day, read with the
// getUTC* methods and fixed English month names, never the browser's time zone.
import type { ListeningBucket, ListeningUnit } from './api';

const MONTHS_SHORT = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const MONTHS_LONG = [
  'January', 'February', 'March', 'April', 'May', 'June',
  'July', 'August', 'September', 'October', 'November', 'December',
];

const HOUR = 3600;
const HOURS_WITHOUT_MINUTES = 100;
const DAY_LABEL_EVERY = 5;
const PHONE_MONTH_LABELS = 12;

function utcDay(day: string): Date {
  return new Date(`${day}T00:00:00Z`);
}

const pad2 = (n: number): string => String(n).padStart(2, '0');

/** "2 Dec 2026". */
export function formatDay(day: string): string {
  const d = utcDay(day);
  return `${d.getUTCDate()} ${MONTHS_SHORT[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
}

/** "0 h", "<1 m", "25 m", "3 h 05 m", "412 h" (always rounded down). */
export function formatHours(secs: number): string {
  if (secs <= 0) return '0 h';
  if (secs < 60) return '<1 m';
  if (secs < HOUR) return `${Math.floor(secs / 60)} m`;
  const hours = Math.floor(secs / HOUR);
  if (hours >= HOURS_WITHOUT_MINUTES) return `${hours} h`;
  return `${hours} h ${pad2(Math.floor((secs % HOUR) / 60))} m`;
}

/** Ads skipped per hour played in the browser: "—", "none skipped", "<1 s", "12 s", "2 m 52 s". */
export function adsPerHour(adSecs: number, browserSecs: number): string {
  if (browserSecs <= 0) return '—';
  if (adSecs <= 0) return 'none skipped';
  const per = Math.round((adSecs * HOUR) / browserSecs);
  if (per === 0) return '<1 s';
  if (per < 60) return `${per} s`;
  return `${Math.floor(per / 60)} m ${pad2(per % 60)} s`;
}

/** The label under bar `index` of `count`; "" where a day label would crowd the axis. */
export function bucketLabel(start: string, unit: ListeningUnit, index: number, count: number): string {
  const d = utcDay(start);
  if (unit === 'year') return String(d.getUTCFullYear());
  if (unit === 'day') {
    const shown = index % DAY_LABEL_EVERY === 0 || index === count - 1;
    return shown ? String(d.getUTCDate()) : '';
  }
  const month = d.getUTCMonth();
  const name = MONTHS_SHORT[month];
  return index === 0 || month === 0 ? `${name} ’${pad2(d.getUTCFullYear() % 100)}` : name;
}

/**
 * Which month labels a phone shows. Up to 12 months, all of them; past that, every label that
 * carries a year (the first one and each January) and otherwise every other one, never two
 * side by side. A first December gives way to the January next to it.
 */
export function phoneMonthLabels(starts: string[]): boolean[] {
  if (starts.length <= PHONE_MONTH_LABELS) return starts.map(() => true);
  const hasYear = starts.map((s, i) => i === 0 || utcDay(s).getUTCMonth() === 0);
  return starts.reduce<boolean[]>((shown, _, i) => {
    const show = i === 0 ? !hasYear[1]
      : hasYear[i] || (!shown[i - 1] && !hasYear[i + 1]);
    return [...shown, show];
  }, []);
}

/** "2 Dec 2026: 1 h 05 m listened, 3 m of ads skipped": the bar's tooltip and accessible name. */
export function bucketTitle(b: ListeningBucket, unit: ListeningUnit): string {
  const d = utcDay(b.start);
  const when = unit === 'day' ? formatDay(b.start)
    : unit === 'month' ? `${MONTHS_LONG[d.getUTCMonth()]} ${d.getUTCFullYear()}`
    : String(d.getUTCFullYear());
  const listened = b.listened_seconds > 0 ? `${formatHours(b.listened_seconds)} listened` : 'nothing listened';
  const ads = b.ad_seconds > 0 ? `, ${formatHours(b.ad_seconds)} of ads skipped` : '';
  return `${when}: ${listened}${ads}`;
}

/**
 * Pixel heights of a bar's two parts, on the scale where `max` (the largest listened + ad
 * total) fills `heightPx`. A non-zero part gets at least 1 px; the larger part gives up any
 * excess that rounding adds.
 */
export function barParts(b: ListeningBucket, max: number, heightPx: number): { listenedPx: number; adPx: number } {
  if (max <= 0) return { listenedPx: 0, adPx: 0 };
  const scale = (secs: number): number => (secs > 0 ? Math.max(1, Math.round((secs / max) * heightPx)) : 0);
  const listened = scale(b.listened_seconds);
  const ad = scale(b.ad_seconds);
  const excess = Math.max(0, listened + ad - heightPx);
  return listened >= ad
    ? { listenedPx: listened - excess, adPx: ad }
    : { listenedPx: listened, adPx: ad - excess };
}
