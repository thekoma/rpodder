// Pure helpers for the Status page and the Status badge (unit-tested in features.test.ts).

export type RequirementGlyph = 'met' | 'missing' | 'blocking' | 'unknown';

interface RequirementLike {
  kind: 'needs' | 'better_with';
  met: boolean | null;
}

/** The accessible text of the Status badge: "1 feature needs attention", "3 features need attention". */
export function attentionLabel(n: number): string {
  return n === 1 ? '1 feature needs attention' : `${n} features need attention`;
}

/**
 * How a requirement row is drawn. An unmet "needs" only blocks a feature that is configured;
 * on an off feature it is simply what turning it on takes. "Better with" never blocks.
 */
export function requirementGlyph(req: RequirementLike, configured: boolean): RequirementGlyph {
  if (req.met === true) return 'met';
  if (req.met === null) return 'unknown';
  if (req.kind === 'needs' && configured) return 'blocking';
  return 'missing';
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** "just now", "5 min ago", "3 h ago", "1 day ago", "4 days ago". A future time reads "just now". */
export function ago(iso: string, now: Date): string {
  const elapsed = now.getTime() - new Date(iso).getTime();
  if (!Number.isFinite(elapsed) || elapsed < MINUTE) return 'just now';
  if (elapsed < HOUR) return `${Math.floor(elapsed / MINUTE)} min ago`;
  if (elapsed < DAY) return `${Math.floor(elapsed / HOUR)} h ago`;
  if (elapsed < 2 * DAY) return '1 day ago';
  return `${Math.floor(elapsed / DAY)} days ago`;
}

/** Scrolls to the element the URL's hash names. A link such as /status#cache arrives before the page has drawn it. */
export function scrollToHash(): void {
  const id = location.hash.slice(1);
  if (id) document.getElementById(id)?.scrollIntoView({ block: 'start' });
}
