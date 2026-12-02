<script lang="ts">
  import { X } from '@lucide/svelte';
  import { player } from '#lib/player.svelte.js';
  import { nowPlaying, setNowPlayingOpen } from '#lib/nowPlaying.svelte.js';
  import EpisodeDetails from './EpisodeDetails.svelte';
  import CutsList from './CutsList.svelte';
</script>

{#if nowPlaying.open && player.episode}
  <!-- Not modal: no focus trap, and Esc does not close it. -->
  <aside id="now-playing-panel" aria-label="Now playing"
    class="hidden lg:flex fixed right-0 top-14 bottom-[calc(4.5rem+1px)] w-[25rem] z-30 flex-col bg-panel border-l border-rule">
    <header class="h-12 px-4 flex items-center justify-between border-b border-rule shrink-0">
      <h2 class="text-sm font-bold">Now playing</h2>
      <button onclick={() => setNowPlayingOpen(false)} aria-label="Close panel" title="Close panel"
        class="btn btn-quiet btn-sm btn-icon"><X class="w-4 h-4" /></button>
    </header>
    <div class="flex-1 overflow-y-auto p-5 pb-4 space-y-6">
      <EpisodeDetails>
        <CutsList />
      </EpisodeDetails>
    </div>
  </aside>
{/if}
