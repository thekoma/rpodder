// The listener's skip preferences (account settings, so they follow the account across browsers).
import { fetchAccountSettings, postAccountSettings } from './api';
import { isAuthError, sessionExpired } from './auth.svelte';
import { notifyError } from './toast.svelte';
import { SKIP_KEYS, acceptRead, effective, mergePrefs, ownerChanged } from './skipPrefsLogic';

const TTL_MS = 60_000;

type Kind = 'jingles' | 'ads';

export const skipPrefs = $state({ jingles: true, ads: true, loaded: false, failed: false });

let owner: string | null = null;
// Bumped by every owner change; async work started for another account must not touch the state.
let epoch = 0;
let fetchedAt = 0;
// Bumped by every write and every owner change, so a slower read cannot overwrite newer state.
let gen = 0;
// Writes in flight per key, the last value the server confirmed per key, and one queue per key
// so POSTs reach the server in the order the listener toggled.
const pending: Record<Kind, number> = { jingles: 0, ads: 0 };
const confirmed: Record<Kind, boolean> = { jingles: true, ads: true };
let queue: Record<Kind, Promise<void>> = { jingles: Promise.resolve(), ads: Promise.resolve() };

const anyPending = () => pending.jingles + pending.ads > 0;

/** What the player may act on: until the settings are known, nothing is skipped. */
export function effectivePrefs(): { jingles: boolean; ads: boolean } {
  return effective(skipPrefs, skipPrefs.loaded);
}

// The module is a singleton: preferences of one account never serve another.
function adopt(username: string): void {
  if (!ownerChanged(owner, username)) return;
  owner = username;
  epoch++;
  gen++;
  fetchedAt = 0;
  pending.jingles = 0;
  pending.ads = 0;
  confirmed.jingles = true;
  confirmed.ads = true;
  queue = { jingles: Promise.resolve(), ads: Promise.resolve() };
  skipPrefs.jingles = true;
  skipPrefs.ads = true;
  skipPrefs.loaded = false;
  skipPrefs.failed = false;
}

export async function loadSkipPrefs(username: string): Promise<void> {
  adopt(username);
  if (skipPrefs.loaded && Date.now() - fetchedAt < TTL_MS) return;
  const mineGen = gen;
  const mineEpoch = epoch;
  try {
    const account = await fetchAccountSettings(username);
    if (mineEpoch !== epoch || !acceptRead(mineGen, gen, pending.jingles + pending.ads)) return;
    const merged = mergePrefs(account);
    skipPrefs.jingles = merged.jingles;
    skipPrefs.ads = merged.ads;
    confirmed.jingles = merged.jingles;
    confirmed.ads = merged.ads;
    skipPrefs.loaded = true;
    skipPrefs.failed = false;
    fetchedAt = Date.now();
  } catch (e) {
    if (mineEpoch !== epoch || !acceptRead(mineGen, gen, pending.jingles + pending.ads)) return;
    skipPrefs.failed = true;
    if (isAuthError(e)) sessionExpired(username);
  }
}

export function setSkipPref(username: string, kind: Kind, value: boolean): Promise<void> {
  adopt(username);
  const mine = epoch;
  gen++;
  pending[kind]++;
  skipPrefs[kind] = value;
  queue[kind] = queue[kind].then(async () => {
    if (mine !== epoch) return;
    let ok = true;
    let failure: unknown = null;
    try {
      await postAccountSettings(username, { [SKIP_KEYS[kind]]: value });
    } catch (e) {
      ok = false;
      failure = e;
    }
    if (mine !== epoch) return;
    pending[kind]--;
    if (ok) {
      confirmed[kind] = value;
      if (skipPrefs.loaded) fetchedAt = Date.now();
    } else {
      // Only the last queued write decides the final state: roll back to what the server holds.
      if (pending[kind] === 0) skipPrefs[kind] = confirmed[kind];
      fetchedAt = 0;
      if (isAuthError(failure)) sessionExpired(username);
      else notifyError("Couldn't save the skip setting, try again.");
    }
    // Reads dropped while writes were in flight leave `loaded` false: read once more.
    if (!anyPending() && !skipPrefs.loaded) void loadSkipPrefs(username);
  });
  return queue[kind];
}
