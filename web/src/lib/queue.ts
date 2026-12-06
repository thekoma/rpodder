// Adding an episode to Up next and taking it out, with the toasts that say what
// happened: shared by the podcast page, its rows and the episode page.
import { addUpNext, removeUpNext, upNext } from './upNext.svelte';
import { indexOfUrl } from './upNextLogic';
import { notify, notifyError } from './toast.svelte';

/** Where `episodeUrl` is in Up next (URLs compared normalised); -1 when it is not there. */
export function queuedIndex(episodeUrl: string): number {
  return indexOfUrl(upNext.items, episodeUrl);
}

export async function queueEpisode(podcastUrl: string, episodeUrl: string, at: 'next' | 'end'): Promise<void> {
  const outcome = await addUpNext(podcastUrl, episodeUrl, at);
  if (outcome === 'added') notify(at === 'next' ? 'Plays next' : 'Added to Up next');
  else if (outcome === 'moved') notify('Plays next');
  else if (outcome === 'unchanged') notify('Already in Up next');
  else if (outcome === 'full') notifyError(`Up next is full (${upNext.max} episodes)`);
  else notifyError("Couldn't add to Up next");
}

/** Takes the episode out of Up next; nothing when it already left. A failure shows the store's own toast. */
export async function unqueueEpisode(episodeUrl: string): Promise<void> {
  const i = queuedIndex(episodeUrl);
  if (i < 0) return;
  await removeUpNext(upNext.items[i].episode_id);
  // The removal is optimistic; a failed write reloads the list and may bring it back.
  if (queuedIndex(episodeUrl) < 0) notify('Removed from Up next');
}
