<script lang="ts">
  // One episode's length and cuts at true scale on its row of the podcast page. Decorative: the
  // row's analysis mark names the count, and the page's Skip / Keep groups say what is skipped.
  import type { CutMap } from '#lib/api.js';
  import type { SkipPrefs } from '#lib/skipScheduler.js';
  import { cutBoxes, mapWidthPct } from '#lib/podcastCuts.js';

  let {
    map,
    durationS,
    longestS,
    position,
    total,
    prefs,
  }: { map?: CutMap; durationS: number; longestS: number; position: number; total: number; prefs: SkipPrefs } = $props();

  let boxes = $derived(cutBoxes(map, durationS * 1000, prefs));
</script>

<span class="block flex-1 sm:flex-none sm:w-[21.25rem]" aria-hidden="true">
  <span class="relative block h-2 bg-rule overflow-hidden" style="width: max({mapWidthPct(durationS, longestS)}%, 6px)">
    {#if total > 0 && position > 0}
      <span class="absolute inset-y-0 left-0 bg-red/35" style="width: {Math.min(100, (position / total) * 100)}%"></span>
    {/if}
    {#each boxes as b, i (i)}
      <span class="cut cut-{b.style}" style="left: min({b.left}%, calc(100% - 6px)); width: {b.width}%"></span>
    {/each}
  </span>
</span>

<style>
  .cut {
    position: absolute;
    top: 0;
    bottom: 0;
    min-width: 6px;
  }
  .cut-ad {
    background: repeating-linear-gradient(135deg, var(--seg-ad) 0 2px, transparent 2px 4px);
  }
  .cut-jingle {
    background: var(--seg-jingle);
  }
  .cut-kept {
    outline: 1px solid var(--ink-2);
    outline-offset: -1px;
  }
</style>
