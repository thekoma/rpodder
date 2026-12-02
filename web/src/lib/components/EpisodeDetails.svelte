<script module lang="ts">
  import type { EpisodeData } from '#lib/api.js';

  // One entry for the whole page: the last episode shown, so opening the panel or the sheet again
  // does not fetch again. A null answer is never stored.
  let cached: { key: string; data: EpisodeData } | null = null;
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';
  import { browser } from '$app/env';
  import { player } from '#lib/player.svelte.js';
  import { getEpisodeData } from '#lib/api.js';
  import { normalizeUrl } from '#lib/playerLogic.js';
  import { formatClock, formatDate, plainText } from '#lib/format.js';
  import Cover from './Cover.svelte';

  // `children` is drawn between the meta line and the description, so a long description cannot push it away.
  let { compact = false, children }: { compact?: boolean; children?: Snippet } = $props();

  let data = $state<EpisodeData | null>(null);
  let loading = $state(false);

  const keyOf = (podcastUrl: string, url: string) => `${normalizeUrl(podcastUrl)} ${normalizeUrl(url)}`;

  $effect(() => {
    const ep = player.episode;
    if (!browser || !ep) return;
    const key = keyOf(ep.podcastUrl, ep.url);
    if (cached?.key === key) {
      data = cached.data;
      loading = false;
      return;
    }
    data = null;
    loading = true;
    getEpisodeData(ep.podcastUrl, ep.url).then(d => {
      // A quick episode switch must not show the wrong description.
      const now = player.episode;
      if (!now || keyOf(now.podcastUrl, now.url) !== key) return;
      loading = false;
      if (!d) return;
      cached = { key, data: d };
      data = d;
    });
  });

  let ep = $derived(player.episode);
  let released = $derived.by(() => {
    const r = data?.released;
    if (!r) return '';
    return formatDate(r) || formatDate(r.slice(0, 10));
  });
  let length = $derived(player.duration || data?.duration || ep?.duration || 0);
  let meta = $derived([released, length > 0 ? formatClock(length) : ''].filter(Boolean).join(' · '));
  let description = $derived(plainText(data?.description));
</script>

{#if ep}
  <div class="space-y-4">
    {#if !compact}
      <div class="flex gap-4">
        <Cover src={ep.imageUrl} title={ep.podcastTitle} size="panel" />
        <div class="min-w-0">
          <h3 class="text-base font-bold leading-snug">{ep.title}</h3>
          <a href="/discover/podcast?url={encodeURIComponent(ep.podcastUrl)}"
            class="inline-block mt-1 text-sm text-ink-2 hover:text-ink hover:underline">{ep.podcastTitle}</a>
        </div>
      </div>
    {/if}
    {#if meta}<p class="text-xs text-ink-2 data">{meta}</p>{/if}
    {@render children?.()}
    {#if loading}
      <p class="text-sm text-ink-3">Loading…</p>
    {:else if description}
      <p class="text-sm leading-relaxed text-ink-2 max-w-[70ch]">{description}</p>
    {/if}
  </div>
{/if}
