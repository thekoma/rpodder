<script lang="ts">
  import { ChevronLeft, ChevronRight } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import { getHistory, type HistoryItem } from '#lib/api.js';
  import { goto } from '$app/navigation';
  import { browser } from '$app/env';
  // Aliased: `page` is loadPage's page number below.
  import { page as route } from '$app/state';
  import { dayLabel, feedFallbackTitle, formatClock, formatTime } from '#lib/format.js';
  import ListeningStats from '#lib/components/ListeningStats.svelte';
  import { episodeLink } from '#lib/episodeLink.js';

  const PAGE_SIZE = 50;

  // The view lives in the URL (`?tab=listening`), so reload and Back keep it.
  let view = $derived(route.url.searchParams.get('tab') === 'listening' ? 'listening' : 'plays');
  const views = [
    { id: 'plays', label: 'Plays', href: '/history' },
    { id: 'listening', label: 'Listening', href: '/history?tab=listening' },
  ] as const;

  let items = $state<HistoryItem[]>([]);
  let loading = $state(true);
  // A plain flag, not $state: the effect below sets it and must not re-run on its own write.
  let playsLoaded = false;
  let currentPage = $state(0);
  let hasMore = $state(false);
  let failed = $state(false);

  $effect(() => {
    if (browser && !auth.username) goto('/login');
  });

  // The list loads on the first Plays view and keeps its page when the user comes back to it.
  $effect(() => {
    if (!browser || view !== 'plays' || playsLoaded || !auth.username) return;
    playsLoaded = true;
    loadPage(0);
  });

  function loadPage(page: number) {
    loading = true;
    failed = false;
    currentPage = page;
    getHistory(auth.username!, page).then(data => {
      items = data;
      hasMore = data.length >= PAGE_SIZE;
    }).catch(() => { failed = true; }).finally(() => { loading = false; });
    if (browser) window.scrollTo({ top: 0 });
  }

  // The stamp each action leaves on the slip.
  const stamps: Record<string, { label: string; tone: string }> = {
    play: { label: 'Played', tone: 'text-primary' },
    download: { label: 'Downloaded', tone: 'text-brass' },
    delete: { label: 'Deleted', tone: 'text-ink-3' },
    new: { label: 'Marked new', tone: 'text-red' },
  };

  let days = $derived.by(() => {
    const out: { label: string; items: HistoryItem[] }[] = [];
    for (const item of items) {
      const label = dayLabel(item.timestamp);
      const last = out[out.length - 1];
      if (last && last.label === label) last.items.push(item);
      else out.push({ label, items: [item] });
    }
    return out;
  });
</script>

<svelte:head><title>History · rpodder</title></svelte:head>

<div class="space-y-6">
  <header class="space-y-4">
    <h1 class="text-[1.75rem] font-bold tracking-[-0.02em] leading-tight">History</h1>
    <nav aria-label="History views" class="flex items-center gap-1 border-b border-rule">
      {#each views as v (v.id)}
        {@const active = view === v.id}
        <a href={v.href} aria-current={active ? 'page' : undefined}
          class="relative px-3 py-2.5 text-sm font-semibold whitespace-nowrap transition-colors
            {active ? 'text-ink' : 'text-ink-2 hover:text-ink'}">
          {v.label}
          {#if active}<span class="absolute left-3 right-3 -bottom-px h-[3px] bg-red rounded-t-[2px]"></span>{/if}
        </a>
      {/each}
    </nav>
    <p class="text-sm text-ink-2">
      {view === 'plays'
        ? 'Every play, download and delete your apps reported, newest first.'
        : 'How long you listened and what rpodder skipped for you.'}
    </p>
  </header>

  {#if view === 'listening'}
    {#if auth.username}<ListeningStats />{/if}
  {:else if loading && items.length === 0}
    <div class="panel divide-y divide-rule" aria-busy="true">
      {#each [0, 1, 2, 3, 4] as i (i)}
        <div class="flex items-center gap-4 px-4 py-3"><div class="skeleton h-4 w-12"></div><div class="skeleton h-5 w-16"></div><div class="flex-1 space-y-2"><div class="skeleton h-4 w-1/2"></div><div class="skeleton h-3 w-1/4"></div></div></div>
      {/each}
    </div>
  {:else if failed}
    <div class="panel p-6 space-y-3">
      <p class="font-semibold">Couldn't load your history.</p>
      <button onclick={() => loadPage(currentPage)} class="btn btn-secondary btn-sm">Try again</button>
    </div>
  {:else if items.length === 0}
    <div class="catalog-card p-6 sm:p-8 max-w-2xl space-y-2">
      <h2 class="text-lg font-bold">Nothing on the slip yet</h2>
      <p class="text-ink-2">When you play or download an episode in a synced app, or here in the browser, it is stamped on this list.</p>
    </div>
  {:else}
    <div class="space-y-6 {loading ? 'opacity-60' : ''}">
      {#each days as day (day.label)}
        <section aria-label={day.label} class="space-y-2">
          <h2 class="text-sm font-bold text-ink-2">{day.label}</h2>
          <ol class="panel divide-y divide-card-rule">
            {#each day.items as item, i (i)}
              {@const stamp = stamps[item.action] ?? { label: item.action, tone: 'text-ink-2' }}
              <li>
                <a href={episodeLink(item.podcast_url, item.episode_url) ?? `/discover/podcast?url=${encodeURIComponent(item.podcast_url)}`}
                  class="group grid grid-cols-[4.5rem_1fr] sm:grid-cols-[5rem_7.5rem_1fr_auto] items-center gap-x-3 gap-y-1 px-4 py-3 hover:bg-panel-2 transition-colors">
                  <span class="data text-xs text-ink-3 whitespace-nowrap">{formatTime(item.timestamp)}</span>
                  <span class="hidden sm:block"><span class="stamp {stamp.tone}">{stamp.label}</span></span>
                  <span class="min-w-0">
                    <span class="block font-semibold leading-snug line-clamp-1 group-hover:underline">{item.episode_title || 'Untitled episode'}</span>
                    <span class="block text-sm text-ink-2 truncate">{item.podcast_title || feedFallbackTitle(item.podcast_url)}</span>
                  </span>
                  <span class="col-start-2 sm:col-start-auto flex items-center gap-2">
                    <span class="sm:hidden stamp {stamp.tone}">{stamp.label}</span>
                    {#if item.position && item.total}
                      <span class="data text-xs text-ink-2">{formatClock(item.position)} / {formatClock(item.total)}</span>
                    {/if}
                  </span>
                </a>
              </li>
            {/each}
          </ol>
        </section>
      {/each}
    </div>

    {#if currentPage > 0 || hasMore}
      <nav aria-label="History pages" class="flex items-center justify-center gap-2">
        <button onclick={() => loadPage(currentPage - 1)} disabled={currentPage === 0 || loading} class="btn btn-secondary btn-sm">
          <ChevronLeft class="w-4 h-4" /> Newer
        </button>
        <span class="px-3 text-sm text-ink-2 data">Page {currentPage + 1}</span>
        <button onclick={() => loadPage(currentPage + 1)} disabled={!hasMore || loading} class="btn btn-secondary btn-sm">
          Older <ChevronRight class="w-4 h-4" />
        </button>
      </nav>
    {/if}
  {/if}
</div>
