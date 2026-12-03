// Pure rules behind the skip preferences (no runtime imports, so `node --test` can run them).

export const SKIP_KEYS = { jingles: 'rpodder_skip_jingles', ads: 'rpodder_skip_ads' } as const;

export interface Prefs { jingles: boolean; ads: boolean }

export type Kind = 'jingles' | 'ads';

/** Podcast id → the kinds that podcast overrides. */
export type Overrides = Record<string, Partial<Prefs>>;

const KINDS: readonly Kind[] = ['jingles', 'ads'];

/** The account settings key of a podcast's own preference, e.g. "rpodder_skip_ads:<id>". */
export function podcastKey(kind: Kind, podcastId: string): string {
  return `${SKIP_KEYS[kind]}:${podcastId}`;
}

/** Every per-podcast key with a boolean value; any other key, or a non-boolean value, is ignored. */
export function podcastOverrides(account: Record<string, unknown>): Overrides {
  return Object.entries(account).reduce<Overrides>((out, [key, value]) => {
    if (typeof value !== 'boolean') return out;
    const kind = KINDS.find((k) => key.startsWith(`${SKIP_KEYS[k]}:`));
    const id = kind ? key.slice(SKIP_KEYS[kind].length + 1) : '';
    return kind && id ? { ...out, [id]: { ...out[id], [kind]: value } } : out;
  }, {});
}

/** A new Overrides with `kind` of `podcastId` set to `value`, or removed when `value` is undefined
 *  (an emptied podcast entry is dropped). Never mutates `o`. */
export function withOverride(o: Overrides, podcastId: string, kind: Kind, value: boolean | undefined): Overrides {
  const { [kind]: _dropped, ...rest } = o[podcastId] ?? {};
  const entry: Partial<Prefs> = value === undefined ? rest : { ...rest, [kind]: value };
  const { [podcastId]: _old, ...others } = o;
  return Object.keys(entry).length === 0 ? others : { ...others, [podcastId]: entry };
}

/** The account prefs with the podcast's overrides on top; no id (or no entry) → the account prefs. */
export function prefsFor(account: Prefs, o: Overrides, podcastId: string | null | undefined): Prefs {
  const own = podcastId ? o[podcastId] : undefined;
  return { jingles: own?.jingles ?? account.jingles, ads: own?.ads ?? account.ads };
}

/** Account settings to preferences: a missing or non-boolean key means true. */
export function mergePrefs(account: Record<string, unknown>): Prefs {
  const flag = (key: string) => (typeof account[key] === 'boolean' ? (account[key] as boolean) : true);
  return { jingles: flag(SKIP_KEYS.jingles), ads: flag(SKIP_KEYS.ads) };
}

/** A read may be applied only if no write happened since it started and none is still in flight. */
export function acceptRead(started: number, current: number, pendingWrites = 0): boolean {
  return started === current && pendingWrites === 0;
}

/** The stored preferences belong to another account (or to nobody). */
export function ownerChanged(owner: string | null, username: string): boolean {
  return owner !== username;
}

/** What may be acted on: until the preferences are known, nothing is skipped. */
export function effective(prefs: Prefs, loaded: boolean): Prefs {
  return loaded ? { jingles: prefs.jingles, ads: prefs.ads } : { jingles: false, ads: false };
}
