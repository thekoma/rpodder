<script lang="ts">
  import { nowPlaying, type NowPlayingTab } from '#lib/nowPlaying.svelte.js';
  import { upNext } from '#lib/upNext.svelte.js';

  // WAI-ARIA tabs: the parent renders the two tab panels with the matching ids.
  let { idPrefix }: { idPrefix: string } = $props();

  const tabs: { key: NowPlayingTab; label: string }[] = [
    { key: 'episode', label: 'Episode' },
    { key: 'upnext', label: 'Up next' },
  ];
  const buttons: Record<NowPlayingTab, HTMLButtonElement | null> = $state({ episode: null, upnext: null });

  function select(key: NowPlayingTab) {
    nowPlaying.tab = key;
    buttons[key]?.focus();
  }

  function onKey(e: KeyboardEvent) {
    const i = tabs.findIndex((t) => t.key === nowPlaying.tab);
    let next: number | null = null;
    if (e.key === 'ArrowRight') next = (i + 1) % tabs.length;
    else if (e.key === 'ArrowLeft') next = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = tabs.length - 1;
    if (next === null) return;
    e.preventDefault();
    select(tabs[next].key);
  }
</script>

<div role="tablist" aria-label="Now playing sections" tabindex="-1" onkeydown={onKey}
  class="flex gap-5 px-5 border-b border-rule shrink-0">
  {#each tabs as tab (tab.key)}
    {@const selected = nowPlaying.tab === tab.key}
    <button bind:this={buttons[tab.key]} role="tab" type="button" id="{idPrefix}-tab-{tab.key}"
      aria-selected={selected} aria-controls="{idPrefix}-{tab.key}" tabindex={selected ? 0 : -1}
      onclick={() => select(tab.key)}
      class="py-2.5 -mb-px border-b-2 text-sm cursor-pointer transition-colors duration-150 ease-out
        {selected ? 'border-red font-bold text-ink' : 'border-transparent font-semibold text-ink-2 hover:text-ink'}">
      {tab.label}{#if tab.key === 'upnext' && upNext.state === 'ready'}&nbsp;<span class="data text-brass">{upNext.items.length}</span>{/if}
    </button>
  {/each}
</div>
