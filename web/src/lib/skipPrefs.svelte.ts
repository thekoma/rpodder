// The listener's skip preferences (account settings, so they follow the account across browsers):
// the account's two kinds, and per-podcast overrides under `rpodder_skip_<kind>:<podcast id>`.
import { fetchAccountSettings, postAccountSettings } from './api';
import { isAuthError, sessionExpired } from './auth.svelte';
import { notifyError } from './toast.svelte';
import {
  SKIP_KEYS,
  acceptRead,
  effective,
  mergePrefs,
  ownerChanged,
  podcastKey,
  podcastOverrides,
  prefsFor,
  withOverride,
  type Kind,
  type Overrides,
  type Prefs,
} from './skipPrefsLogic';

const TTL_MS = 60_000;

export const skipPrefs = $state({
  jingles: true,
  ads: true,
  podcasts: {} as Overrides,
  loaded: false,
  failed: false,
});

let owner: string | null = null;
// Bumped by every owner change; async work started for another account must not touch the state.
let epoch = 0;
let fetchedAt = 0;
// Bumped by every write and every owner change, so a slower read cannot overwrite newer state.
let gen = 0;
// Writes in flight per settings key, and the last value the server confirmed per key (a podcast
// key missing here has no override on the server). One queue for every key: the settings POST
// rewrites the whole account object, so two at once could lose one; POSTs also reach the server
// in the order the listener clicked.
const pending = new Map<string, number>();
const confirmed = new Map<string, boolean>();
let queue: Promise<void> = Promise.resolve();

const anyPending = () => [...pending.values()].some((n) => n > 0);

function confirmAll(account: Prefs, podcasts: Overrides): void {
  confirmed.clear();
  confirmed.set(SKIP_KEYS.jingles, account.jingles);
  confirmed.set(SKIP_KEYS.ads, account.ads);
  for (const [id, own] of Object.entries(podcasts)) {
    for (const kind of ['jingles', 'ads'] as const) {
      const value = own[kind];
      if (value !== undefined) confirmed.set(podcastKey(kind, id), value);
    }
  }
}

/** What the player may act on for a podcast (or the account, without one): until the settings
 *  are known, nothing is skipped. */
export function effectivePrefs(podcastId?: string | null): Prefs {
  return effective(prefsFor(skipPrefs, skipPrefs.podcasts, podcastId), skipPrefs.loaded);
}

// The module is a singleton: preferences of one account never serve another.
function adopt(username: string): void {
  if (!ownerChanged(owner, username)) return;
  owner = username;
  epoch++;
  gen++;
  fetchedAt = 0;
  pending.clear();
  confirmAll({ jingles: true, ads: true }, {});
  queue = Promise.resolve();
  skipPrefs.jingles = true;
  skipPrefs.ads = true;
  skipPrefs.podcasts = {};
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
    if (mineEpoch !== epoch || !acceptRead(mineGen, gen, anyPending() ? 1 : 0)) return;
    const merged = mergePrefs(account);
    const podcasts = podcastOverrides(account);
    skipPrefs.jingles = merged.jingles;
    skipPrefs.ads = merged.ads;
    skipPrefs.podcasts = podcasts;
    confirmAll(merged, podcasts);
    skipPrefs.loaded = true;
    skipPrefs.failed = false;
    fetchedAt = Date.now();
  } catch (e) {
    if (mineEpoch !== epoch || !acceptRead(mineGen, gen, anyPending() ? 1 : 0)) return;
    skipPrefs.failed = true;
    if (isAuthError(e)) sessionExpired(username);
  }
}

/** Shows `value` at once through `apply`, then stores it under `key` (undefined removes the key);
 *  on failure, when no later write of that key is queued, shows what the server holds again. */
function write(
  username: string,
  key: string,
  value: boolean | undefined,
  apply: (v: boolean | undefined) => void,
): Promise<void> {
  adopt(username);
  const mine = epoch;
  gen++;
  pending.set(key, (pending.get(key) ?? 0) + 1);
  apply(value);
  queue = queue.then(async () => {
    if (mine !== epoch) return;
    let ok = true;
    let failure: unknown = null;
    try {
      if (value === undefined) await postAccountSettings(username, {}, [key]);
      else await postAccountSettings(username, { [key]: value });
    } catch (e) {
      ok = false;
      failure = e;
    }
    if (mine !== epoch) return;
    const left = (pending.get(key) ?? 1) - 1;
    pending.set(key, left);
    if (ok) {
      if (value === undefined) confirmed.delete(key);
      else confirmed.set(key, value);
      if (skipPrefs.loaded) fetchedAt = Date.now();
    } else {
      // Only the last queued write decides the final state: roll back to what the server holds.
      if (left === 0) apply(confirmed.get(key));
      fetchedAt = 0;
      if (isAuthError(failure)) sessionExpired(username);
      else notifyError("Couldn't save the skip setting, try again.");
    }
    // Reads dropped while writes were in flight leave `loaded` false: read once more.
    if (!anyPending() && !skipPrefs.loaded) void loadSkipPrefs(username);
  });
  return queue;
}

export function setSkipPref(username: string, kind: Kind, value: boolean): Promise<void> {
  return write(username, SKIP_KEYS[kind], value, (v) => {
    skipPrefs[kind] = v ?? true;
  });
}

/** Skip (true) or keep (false) `kind` on one podcast. Choosing the account's own value removes the
 *  podcast's key, so the podcast follows the account setting again, later changes included. */
export function setPodcastSkipPref(username: string, podcastId: string, kind: Kind, skip: boolean): Promise<void> {
  adopt(username);
  const value = skip === skipPrefs[kind] ? undefined : skip;
  return write(username, podcastKey(kind, podcastId), value, (v) => {
    skipPrefs.podcasts = withOverride(skipPrefs.podcasts, podcastId, kind, v);
  });
}
