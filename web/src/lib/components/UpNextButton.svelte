<script lang="ts">
  import { ListChecks, ListPlus } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import { player } from '#lib/player.svelte.js';
  import { normalizeUrl } from '#lib/playerLogic.js';
  import { notify } from '#lib/toast.svelte.js';
  import { queueEpisode, queuedIndex, unqueueEpisode } from '#lib/queue.js';

  // The direct Up next toggle of an episode: adds it at the end, and pressed again takes it out.
  // Its name never changes; aria-pressed carries the state. Adding can be unavailable (podcast not
  // followed, or the episode in the player): the button then stays in place, focusable, and says
  // why. Taking a listed episode out always works.
  let { podcastUrl, episodeUrl, title, playable, followed, labelled = false }: {
    podcastUrl: string;
    episodeUrl: string;
    title: string;
    playable: boolean;
    followed: boolean;
    labelled?: boolean;
  } = $props();

  const FOLLOW = 'Follow the podcast to queue its episodes';
  const PLAYING = 'Playing now';

  let busy = $state(false);
  let inPlayer = $derived(!!player.episode && normalizeUrl(player.episode.url) === normalizeUrl(episodeUrl));
  let queued = $derived(queuedIndex(episodeUrl) >= 0);
  let reason = $derived(queued ? null : !followed ? FOLLOW : inPlayer ? PLAYING : null);
  // The reason, when there is one, is read from the button's own hidden copy.
  const reasonId = $props.id();

  async function onclick() {
    if (busy) return;
    if (reason) {
      notify(reason);
      return;
    }
    busy = true;
    try {
      if (queued) await unqueueEpisode(episodeUrl);
      else await queueEpisode(podcastUrl, episodeUrl, 'end');
    } finally {
      busy = false;
    }
  }
</script>

{#if auth.loggedIn && playable}
  <button type="button" {onclick}
    aria-pressed={queued}
    aria-disabled={reason !== null || busy ? 'true' : undefined}
    aria-describedby={reason ? reasonId : undefined}
    aria-label={labelled ? undefined : `Add ${title} to Up next`}
    title={reason ?? (queued ? 'In Up next: press to remove' : 'Add to Up next')}
    class="{labelled ? 'btn btn-secondary max-sm:h-11' : 'btn btn-quiet btn-sm btn-icon shrink-0'} {queued ? 'bg-panel-2' : ''}">
    {#if queued}
      <ListChecks class="w-4 h-4 text-success" aria-hidden="true" />
    {:else}
      <ListPlus class="w-4 h-4" aria-hidden="true" />
    {/if}
    {#if labelled}Add to Up next{/if}
  </button>
  {#if reason}<span id={reasonId} class="sr-only">{reason}</span>{/if}
{/if}
