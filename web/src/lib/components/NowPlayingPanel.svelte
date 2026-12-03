<script lang="ts">
  import { X } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import { player } from '#lib/player.svelte.js';
  import { nowPlaying, setNowPlayingOpen } from '#lib/nowPlaying.svelte.js';
  import EpisodeDetails from './EpisodeDetails.svelte';
  import CutsList from './CutsList.svelte';
  import UpNextTabs from './UpNextTabs.svelte';
  import UpNextList from './UpNextList.svelte';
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
    <UpNextTabs idPrefix="np" />
    <div class="flex-1 overflow-y-auto">
      <div id="np-episode" role="tabpanel" aria-labelledby="np-tab-episode" hidden={nowPlaying.tab !== 'episode'}
        class="p-5 pb-4 space-y-6">
        {#if nowPlaying.tab === 'episode'}
          <EpisodeDetails>
            <CutsList />
          </EpisodeDetails>
        {/if}
      </div>
      <div id="np-upnext" role="tabpanel" aria-labelledby="np-tab-upnext" hidden={nowPlaying.tab !== 'upnext'}>
        {#if nowPlaying.tab === 'upnext' && auth.username}
          <UpNextList username={auth.username} idPrefix="np" />
        {/if}
      </div>
    </div>
  </aside>
{/if}
