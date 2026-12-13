<script lang="ts">
  import { Play, Pause } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import { player, type PlayerEpisode } from '#lib/player.svelte.js';
  import { normalizeUrl } from '#lib/playerLogic.js';

  // Round icon button in rows; with `label`, a primary button that shows its text (the episode page).
  let { episode, playable, size = 'md', label }: {
    episode: PlayerEpisode;
    playable: boolean;
    size?: 'md' | 'lg';
    label?: string;
  } = $props();

  let loaded = $derived(!!player.episode && normalizeUrl(player.episode.url) === normalizeUrl(episode.url));
  let playing = $derived(loaded && player.playing);

  function onclick(e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    if (!playable || !auth.username) return;
    player.play(auth.username, episode);
  }

  let ariaLabel = $derived(playable ? (playing ? 'Pause' : `Play ${episode.title}`) : 'No audio file');
  // The labelled button's name starts with its visible text.
  let shown = $derived(!playable ? 'No audio file' : playing ? 'Pause' : (label ?? 'Play'));
  let labelledName = $derived(playable && !playing ? `${shown} ${episode.title}` : shown);
</script>

{#if auth.loggedIn}
  {#if label}
    <button {onclick} disabled={!playable} aria-label={labelledName} class="btn btn-primary max-sm:h-11">
      {#if playing}
        <Pause class="w-4 h-4" fill="currentColor" />
      {:else}
        <Play class="w-4 h-4" fill="currentColor" />
      {/if}
      {shown}
    </button>
  {:else}
    <button {onclick} disabled={!playable} title={playable ? (playing ? 'Pause' : 'Play') : 'No audio file'} aria-label={ariaLabel}
      class="{size === 'lg' ? 'w-11 h-11' : 'w-9 h-9'} shrink-0 rounded-full flex items-center justify-center transition-colors
        {playable
          ? (loaded
            ? 'bg-primary text-primary-ink hover:bg-primary-hover cursor-pointer'
            : 'border border-primary/60 text-primary hover:bg-primary hover:text-primary-ink cursor-pointer')
          : 'border border-rule text-ink-3/60 cursor-not-allowed'}">
      {#if playing}
        <Pause class="w-4 h-4" fill="currentColor" />
      {:else}
        <Play class="w-4 h-4 ml-0.5" fill="currentColor" />
      {/if}
    </button>
  {/if}
{/if}
