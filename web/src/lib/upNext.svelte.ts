// The listener's Up next list (docs/specs/player-phase-c.md, "Store"). The server holds the order;
// moves, removals and Clear show at once and are then sent through one promise chain, so requests
// reach the server in the order of the clicks and a response only lands when nothing newer is queued.
import {
  ApiError,
  addToUpNext,
  clearUpNext,
  getUpNext,
  removeFromUpNext,
  reorderUpNext,
  type UpNextItem,
  type UpNextList,
  type UpNextResult,
} from './api';
import { isAuthError, sessionExpired } from './auth.svelte';
import { sameUser } from './playerLogic';
import { notifyError } from './toast.svelte';
import { indexOfUrl, moveItem } from './upNextLogic';

/** `UP_NEXT_MAX` on the server, until a response says otherwise. */
const DEFAULT_MAX = 500;

export type UpNextState = 'idle' | 'loading' | 'ready' | 'error';
export type AddOutcome = UpNextResult | 'full' | 'error';

export const upNext = $state({
  items: [] as UpNextItem[],
  max: DEFAULT_MAX,
  owner: null as string | null,
  state: 'idle' as UpNextState,
});

// Plain copies of what the store decides on, so callers inside an effect do not subscribe to them.
let owner: string | null = null;
// Bumped by every owner change; work started for another account must not touch the state.
let epoch = 0;
// Requests queued or in flight for this owner.
let pending = 0;
let queue: Promise<void> = Promise.resolve();
// A load of this owner has succeeded (a response was applied).
let loaded = false;
// Set by a failure that may leave the screen unlike the server; a reload runs once nothing is pending.
let needsReload = false;
// One "Couldn't update" toast per burst of failed writes.
let writeErrorShown = false;
// An episode started before the list was loaded: taken out after the next applied load.
let takenSlot: string | null = null;

type Outcome = { ok: true; list: UpNextList } | { ok: false; error: unknown };

function apply(list: UpNextList): void {
  upNext.items = list.items;
  upNext.max = list.max;
  upNext.state = 'ready';
  loaded = true;
  const url = takenSlot;
  takenSlot = null;
  if (url && owner) takeStarted(owner, url);
}

function settle(): void {
  writeErrorShown = false;
  if (!needsReload) return;
  needsReload = false;
  void reloadUpNext();
}

/** Sends one request after those already queued; `handle` sees its outcome and whether the list
 *  it returned was applied. */
function enqueue(send: () => Promise<UpNextList>, handle: (o: Outcome, applied: boolean) => void): Promise<void> {
  const mine = epoch;
  pending++;
  queue = queue.then(async () => {
    if (mine !== epoch) return;
    let outcome: Outcome;
    try {
      outcome = { ok: true, list: await send() };
    } catch (error) {
      outcome = { ok: false, error };
    }
    if (mine !== epoch) return;
    pending--;
    // Work of an older owner returned above, so only a newer request can hold this response back.
    const applied = outcome.ok && pending === 0;
    try {
      if (outcome.ok && applied) apply(outcome.list);
      handle(outcome, applied);
    } finally {
      // A pending reload and the next burst's error toast must not wait for another request.
      if (pending === 0) settle();
    }
  }).catch((error) => {
    // A throwing handler must not leave the chain rejected: later requests would never run.
    console.warn('Up next: handling a response failed', error);
  });
  return queue;
}

/** Makes `username` (null when logged out) the list's owner; a new owner starts empty and loads. */
export function adoptUpNext(username: string | null): void {
  if (sameUser(owner, username)) return;
  owner = username;
  epoch++;
  pending = 0;
  queue = Promise.resolve();
  loaded = false;
  needsReload = false;
  writeErrorShown = false;
  takenSlot = null;
  upNext.owner = username;
  upNext.items = [];
  upNext.max = DEFAULT_MAX;
  upNext.state = 'idle';
  if (username) void reloadUpNext();
}

/** Reads the list again: the first load, Retry, error recovery and the refresh points. */
export function reloadUpNext(): Promise<void> {
  const username = owner;
  if (!username) return Promise.resolve();
  if (!loaded) upNext.state = 'loading';
  return enqueue(getUpNext, (o, applied) => {
    if (o.ok) {
      // A first load dropped for a newer request: read again if that request brings no list.
      if (!applied && !loaded) needsReload = true;
      return;
    }
    if (isAuthError(o.error)) {
      sessionExpired(username);
      return;
    }
    if (loaded) notifyError("Couldn't refresh Up next");
    else if (pending === 0) upNext.state = 'error';
    else needsReload = true;
  });
}

function write(send: () => Promise<UpNextList>): Promise<void> {
  const username = owner;
  if (!username) return Promise.resolve();
  return enqueue(send, (o) => {
    if (o.ok) return;
    if (isAuthError(o.error)) {
      sessionExpired(username);
      return;
    }
    needsReload = true;
    if (!writeErrorShown) {
      writeErrorShown = true;
      notifyError("Couldn't update Up next");
    }
  });
}

/** Adds an episode at the head (`next`) or the tail (`end`); not optimistic. The caller shows the toast. */
export function addUpNext(podcastUrl: string, episodeUrl: string, at: 'next' | 'end'): Promise<AddOutcome> {
  const username = owner;
  if (!username) return Promise.resolve('error');
  let result: AddOutcome = 'error';
  return enqueue(
    () => addToUpNext(podcastUrl, episodeUrl, at),
    (o) => {
      if (o.ok) {
        result = o.list.result ?? 'added';
        return;
      }
      const status = o.error instanceof ApiError ? o.error.status : 0;
      if (status === 409) {
        result = 'full';
        if (!loaded) needsReload = true;
        return;
      }
      // 403 here means "not subscribed", not an expired session.
      if (status === 401) {
        sessionExpired(username);
        return;
      }
      // The add may have been stored before the connection broke.
      needsReload = true;
    },
  ).then(() => result);
}

/** Moves the item at `from` so that it ends at `to`, at once, then sends the whole order. */
export function moveUpNext(from: number, to: number): Promise<void> {
  if (!owner || from === to) return Promise.resolve();
  const next = moveItem(upNext.items, from, to);
  upNext.items = next;
  const ids = next.map((item) => item.episode_id);
  return write(() => reorderUpNext(ids));
}

export function removeUpNext(episodeId: string): Promise<void> {
  if (!owner) return Promise.resolve();
  upNext.items = upNext.items.filter((item) => item.episode_id !== episodeId);
  return write(() => removeFromUpNext(episodeId));
}

export function clearAllUpNext(): Promise<void> {
  if (!owner) return Promise.resolve();
  upNext.items = [];
  return write(clearUpNext);
}

/** Starting an episode takes it out of the list (the R5 rule). */
export function takeStarted(username: string, episodeUrl: string): void {
  if (!owner || !sameUser(owner, username)) return;
  if (!loaded) {
    takenSlot = episodeUrl;
    return;
  }
  const index = indexOfUrl(upNext.items, episodeUrl);
  if (index >= 0) void removeUpNext(upNext.items[index].episode_id);
}
