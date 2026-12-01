<script lang="ts">
  import { Scissors } from '@lucide/svelte';
  import type { RowMark } from '#lib/analysisState.js';

  let { mark }: { mark: RowMark | null } = $props();
</script>

{#if mark}
  {#if mark.kind === 'segments'}
    <span class="inline-flex items-center gap-1 text-ink-2" role="img" aria-label={mark.label} title={mark.label}>
      <Scissors class="w-3.5 h-3.5" aria-hidden="true" />
      <span class="data" aria-hidden="true">{mark.learning ? '–' : mark.count}</span>
    </span>
  {:else}
    <span class="status-led status-led-inline status-led-{mark.kind === 'working' ? 'working' : mark.kind === 'waiting' ? 'hidden' : 'error'}"
      role="img" aria-label={mark.label} title={mark.label}></span>
  {/if}
{/if}
