// Pure rules behind the skip preferences (no runtime imports, so `node --test` can run them).

export const SKIP_KEYS = { jingles: 'rpodder_skip_jingles', ads: 'rpodder_skip_ads' } as const;

export interface Prefs { jingles: boolean; ads: boolean }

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
