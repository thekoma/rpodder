<!-- A provider plugin's icon, or its monogram when it declares none or the image fails to load. -->
<script lang="ts">
  import { apiUrl, type PodcastProvider } from '#lib/api.js';
  import { monogram } from '#lib/providers.js';

  // `card` heads a /providers card, `line` sits in "From {name}", `mark` follows a title in a list.
  let { provider, size }: { provider: PodcastProvider; size: 'mark' | 'card' | 'line' } = $props();

  // The URL that failed, so a new icon (another version) gets its own try.
  let failedUrl = $state<string | null>(null);
  let src = $derived(provider.icon_url && provider.icon_url !== failedUrl ? provider.icon_url : null);

  const boxes = {
    card: 'w-8 h-8 rounded-[6px] text-base',
    line: 'w-5 h-5 rounded-[4px] text-xs',
    mark: 'w-4 h-4 rounded-[3px] text-[10px]',
  };
  // Only `mark` stands alone; `card` and `line` sit beside the provider's name.
  let label = $derived(size === 'mark' ? `From ${provider.name}` : undefined);
</script>

{#if src}
  <img src={apiUrl(src)} alt={label ?? ''} title={label} aria-hidden={label ? undefined : 'true'}
    onerror={() => (failedUrl = src)}
    class="{boxes[size]} shrink-0 object-contain" />
{:else}
  <span role={label ? 'img' : undefined} aria-label={label} title={label} aria-hidden={label ? undefined : 'true'}
    class="{boxes[size]} shrink-0 inline-flex items-center justify-center bg-brass-soft text-brass border border-rule font-bold leading-none select-none">{monogram(provider.name)}</span>
{/if}
