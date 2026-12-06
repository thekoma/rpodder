<script lang="ts">
  import {
    ArrowLeft, Copy, Check, Plus, BookmarkCheck, RefreshCw, Globe, Download, ExternalLink, ChevronLeft, ChevronRight,
  } from '@lucide/svelte';
  import { getPodcastEpisodes, forceUpdateSingleFeed, requestAnalysis, type EpisodeListItem, type PodcastEpisodesResponse } from '#lib/api.js';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import { browser } from '$app/env';
  import { page } from '$app/state';
  import PlayButton from '#lib/components/PlayButton.svelte';
  import Cover from '#lib/components/Cover.svelte';
  import ProviderMark from '#lib/components/ProviderMark.svelte';
  import EpisodeMenu from '#lib/components/EpisodeMenu.svelte';
  import UpNextButton from '#lib/components/UpNextButton.svelte';
  import { episodeLink } from '#lib/episodeLink.js';
  import { queueEpisode } from '#lib/queue.js';
  import AnalysisMark from '#lib/components/AnalysisMark.svelte';
  import EpisodeCutMap from '#lib/components/EpisodeCutMap.svelte';
  import PodcastCuts from '#lib/components/PodcastCuts.svelte';
  import { effectivePrefs, loadSkipPrefs, skipPrefs } from '#lib/skipPrefs.svelte.js';
  import { prefsFor } from '#lib/skipPrefsLogic.js';
  import { menuItems, requestToast, rowMark, shouldRefresh } from '#lib/analysisState.js';
  import { POLL_MAX_MS, POLL_MS } from '#lib/segments.js';
  import { podcastPositions } from '#lib/positions.js';
  import { isPlayable, isSafeMediaUrl, normalizeUrl, type KnownPosition } from '#lib/playerLogic.js';
  import { shownProgress } from '#lib/progress.svelte.js';
  import { formatDate, formatDuration, minutesLeft, plainText, plural } from '#lib/format.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { reloadUpNext } from '#lib/upNext.svelte.js';
  import {
    fetchHoldings, getWebSettingsCached, groupIndex, subscribe, unsubscribe, type Holdings as HoldingsData,
  } from '#lib/webDevice.js';

  let data = $state<PodcastEpisodesResponse | null>(null);
  // The ?url= value `data` was loaded for (podcastUrl changes before the new data arrives).
  let dataUrl = $state('');
  let loading = $state(true);
  let isSubscribed = $state(false);
  let subscribing = $state(false);
  let refreshing = $state(false);
  let refreshingUrl = $state('');
  let podcastUrl = $state('');
  let currentPage = $state(0);
  let positions = $state.raw(new Map<string, KnownPosition>());
  let holdings = $state.raw<HoldingsData | null>(null);
  let copied = $state(false);
  let showAbout = $state(false);
  // The server is re-reading a stale feed; page 0 is fetched again once.
  let checkingFeed = $state(false);
  let recheckTimer: ReturnType<typeof setTimeout> | undefined;
  let lastUrl = '';
  // Every fetch of the episode list takes a number; only the one started last may apply its answer.
  let fetchSeq = 0;
  // Episodes with an analysis request in flight (their menu items are disabled).
  let pending = $state.raw(new Set<string>());
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  let refreshStarted = 0;
  let refreshGen = 0;

  $effect(() => () => { clearTimeout(recheckTimer); stopRefresh(); });

  // React to URL changes
  $effect(() => {
    if (!browser) return;
    const params = new URLSearchParams(page.url.search);
    const url = params.get('url') || '';
    if (url === lastUrl) return;
    lastUrl = url;
    clearTimeout(recheckTimer);
    stopRefresh();
    checkingFeed = false;
    podcastUrl = url;
    data = null;
    dataUrl = '';
    positions = new Map();
    holdings = null;
    isSubscribed = false;
    showAbout = false;
    if (!url) { loading = false; return; }
    currentPage = 0;
    loadData(0).then(() => { if (data && dataUrl === url) loadPositions(url); });
    refreshSubscribed().catch(() => {});
  });

  function loadData(pg: number): Promise<void> {
    const url = podcastUrl;
    const seq = ++fetchSeq;
    loading = true;
    currentPage = pg;
    checkingFeed = false;
    clearTimeout(recheckTimer);
    stopRefresh();
    return getPodcastEpisodes(url, pg).then(d => {
      if (seq !== fetchSeq || url !== podcastUrl) return;
      data = d;
      dataUrl = url;
      loading = false;
      if (pg === 0 && d?.refreshing) recheckFeed(url);
      if (d && shouldRefresh(d.episodes)) startRefresh();
    }).catch(() => { if (seq === fetchSeq && url === podcastUrl) loading = false; });
  }

  // Re-read the current page in place (no spinner). True when its answer was applied.
  async function refreshPage(): Promise<boolean> {
    const url = podcastUrl;
    const pg = currentPage;
    const seq = ++fetchSeq;
    try {
      const d = await getPodcastEpisodes(url, pg);
      if (seq !== fetchSeq || url !== podcastUrl || pg !== currentPage) return false;
      loading = false;
      if (!d) return false;
      data = d;
      dataUrl = url;
      return true;
    } catch {
      if (seq === fetchSeq) loading = false;
      return false;
    }
  }

  function stopRefresh() {
    clearTimeout(refreshTimer);
    refreshTimer = undefined;
    // A tick already awaiting its fetch must not schedule the next one.
    refreshGen++;
  }

  function scheduleRefresh() {
    if (refreshTimer) return;
    const gen = refreshGen;
    refreshTimer = setTimeout(async () => {
      refreshTimer = undefined;
      await refreshPage();
      if (gen !== refreshGen) return;
      if (data && shouldRefresh(data.episodes) && Date.now() - refreshStarted < POLL_MAX_MS) scheduleRefresh();
    }, POLL_MS);
  }

  // Poll while some row is queued or running, for at most POLL_MAX_MS.
  function startRefresh() {
    if (refreshTimer) return;
    refreshStarted = Date.now();
    scheduleRefresh();
  }

  // The episode menu: Play next for a playable episode of a followed podcast that is not in the player
  // (the Up next button beside the menu adds to the end), then the analysis requests.
  function episodeMenu(ep: EpisodeListItem, n: number, loaded: boolean) {
    const items: { label: string; disabled?: boolean; onSelect: () => void }[] = [];
    const url = ep.url;
    if (!url) return items;
    if (auth.loggedIn && isSubscribed && isPlayable(ep) && !loaded) {
      items.push({ label: 'Play next', onSelect: () => void queueEpisode(dataUrl, url, 'next') });
    }
    if (ep.analysis) {
      const mi = menuItems(ep.analysis, n > 1, !!ep.released);
      const busy = pending.has(url);
      items.push({ label: mi.analyse.label, disabled: !mi.analyse.enabled || busy, onSelect: () => analyse(ep, 0) });
      if (mi.analyseNext) items.push({ label: mi.analyseNext.label, disabled: busy, onSelect: () => analyse(ep, 5) });
    }
    return items;
  }

  async function analyse(ep: EpisodeListItem, following: 0 | 5) {
    const episodeUrl = ep.url;
    if (!episodeUrl || pending.has(episodeUrl)) return;
    const url = dataUrl;
    const before = ep.analysis;
    pending = new Set(pending).add(episodeUrl);
    try {
      const r = await requestAnalysis(url, episodeUrl, following);
      // Where the row stands now; the state it had before when the re-fetch fails.
      let clicked = before;
      if (r.ok && url === podcastUrl && (await refreshPage())) {
        clicked = data?.episodes.find(e => e.url === episodeUrl)?.analysis ?? before;
      }
      const t = requestToast(r, clicked);
      if (t.error) notifyError(t.text); else notify(t.text);
      if (r.ok && url === podcastUrl) startRefresh();
    } finally {
      const next = new Set(pending);
      next.delete(episodeUrl);
      pending = next;
    }
  }

  // Fetch page 0 again after a while, up to `tries` times while the server
  // still reports the feed as being read.
  function recheckFeed(url: string, tries = 1) {
    checkingFeed = true;
    clearTimeout(recheckTimer);
    recheckTimer = setTimeout(() => {
      if (url !== podcastUrl || currentPage !== 0 || !checkingFeed) return;
      const seq = ++fetchSeq;
      getPodcastEpisodes(url, 0).then(d => {
        if (seq !== fetchSeq || url !== podcastUrl || currentPage !== 0) return;
        if (!d) { checkingFeed = false; return; }
        data = d;
        if (d.refreshing && tries > 1) recheckFeed(url, tries - 1);
        else checkingFeed = false;
      }).catch(() => { if (url === podcastUrl) checkingFeed = false; });
    }, 6000);
  }

  async function loadPositions(url: string) {
    const username = auth.username;
    if (!username) return;
    let sync = false;
    try {
      sync = (await getWebSettingsCached(username)).syncPositions;
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
    }
    try {
      const result = await podcastPositions(username, url, sync);
      if (url === podcastUrl) positions = result.positions;
    } catch {
      // auth errors already handled by podcastPositions
    }
  }

  async function refreshSubscribed() {
    const username = auth.username;
    if (!username) return;
    const url = podcastUrl;
    // One source for both: subscribed means some device holds the feed.
    const h = await fetchHoldings(username, url);
    if (url !== podcastUrl) return;
    isSubscribed = (h.held.get(normalizeUrl(url))?.size ?? 0) > 0;
    holdings = h;
  }

  async function toggleSubscribe() {
    const username = auth.username;
    if (!username) return;
    subscribing = true;
    const wasSubscribed = isSubscribed;
    // Pinned: the page may switch to another podcast while this runs.
    const url = podcastUrl;
    const title = data?.podcast.title || url;
    try {
      if (wasSubscribed) {
        // Fresh: an app may have synced since the page loaded.
        const h = await fetchHoldings(username, url);
        if (url !== podcastUrl) return;
        holdings = h;
        const owners = h.devices.filter(d => h.held.get(normalizeUrl(url))?.has(d.id));
        if (owners.length === 0) {
          notifyError('Not subscribed on any device.');
        } else {
          const names = owners.map(d => d.caption || d.id).join(', ');
          if (confirm(`Unsubscribe from ${title} on: ${names}?`)) {
            await unsubscribe(username, owners, url);
            notify(`Removed ${title}`);
            // Its episodes leave Up next and the count.
            void reloadUpNext();
          }
        }
      } else {
        await subscribe(username, url);
        notify(`Subscribed to ${title}`);
      }
      await refreshSubscribed();
      // The analysis field (and the menu) appears or goes away with the subscription.
      if (url === podcastUrl && isSubscribed !== wasSubscribed) await loadData(currentPage);
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
      notifyError(wasSubscribed ? "Couldn't unsubscribe, try again." : "Couldn't subscribe, try again.");
      await refreshSubscribed().catch(() => {});
    } finally {
      subscribing = false;
    }
  }

  async function refreshFeed() {
    const url = podcastUrl;
    refreshing = true;
    refreshingUrl = url;
    try {
      const result = await forceUpdateSingleFeed(url);
      if (result.status === 'failed') {
        notifyError(`Couldn't read the feed${result.error ? `: ${result.error}` : '.'}`);
        return;
      }
      const d = await getPodcastEpisodes(url, currentPage);
      if (url !== podcastUrl) return;
      if (!d) { notifyError("Feed refreshed, but the episode list couldn't be reloaded."); return; }
      data = d;
      dataUrl = url;
      if (result.status === 'updated') {
        const n = result.new_episodes;
        notify(n > 0 ? `${plural(n, 'new episode')}` : 'Feed read: no new episodes');
      } else if (result.status === 'running') {
        notify('Still reading the feed; new episodes appear shortly');
        if (currentPage === 0) recheckFeed(url, 5);
      } else {
        notify('Feed refreshed');
      }
    } catch {
      notifyError("Couldn't refresh the feed.");
    } finally {
      refreshing = false;
    }
  }

  async function copyFeedUrl() {
    try {
      await navigator.clipboard.writeText(podcastUrl);
      copied = true;
      setTimeout(() => { copied = false; }, 2000);
    } catch {
      notifyError("Couldn't copy, select the address instead.");
    }
  }

  let heldBy = $derived(holdings?.held.get(normalizeUrl(podcastUrl)) ?? new Set<string>());

  let rows = $derived.by(() => {
    if (!data) return [];
    return data.episodes.map((episode, i) => {
      const p = episode.url ? shownProgress(episode.url, episode.duration, positions.get(normalizeUrl(episode.url))) : { position: 0, total: episode.duration ?? 0, loaded: false };
      const played = p.position > 0 && p.total > 0 && p.position >= p.total - 30;
      const started = !played && p.position > 0 && p.total > 0;
      return { episode, n: currentPage * data!.per_page + i + 1, ...p, played, started, summary: plainText(episode.description) };
    });
  });
  let about = $derived(plainText(data?.podcast.description));
  // Durations share one scale across the page.
  let longest = $derived(Math.max(1, ...rows.map(r => r.episode.duration ?? 0)));
  // What the cut maps draw as skipped: this podcast's own choice over the account's. While the
  // settings load the marks show the defaults; after a failed load the player skips nothing, so
  // they show every cut as kept.
  let cutPrefs = $derived(
    skipPrefs.failed && !skipPrefs.loaded
      ? effectivePrefs(data?.cut_summary?.podcast_id)
      : prefsFor(skipPrefs, skipPrefs.podcasts, data?.cut_summary?.podcast_id),
  );

  // The cuts section shows the listener's skip choices (cached for 60 s once read).
  $effect(() => {
    if (browser && data?.cut_summary && auth.username) void loadSkipPrefs(auth.username);
  });
</script>

<svelte:head><title>{data?.podcast.title ?? 'Podcast'} · rpodder</title></svelte:head>

{#if loading && !data}
  <div class="space-y-6" aria-busy="true" aria-label="Loading podcast">
    <div class="catalog-card p-5 sm:p-6 flex gap-6">
      <div class="skeleton w-36 h-36 sm:w-40 sm:h-40 shrink-0"></div>
      <div class="flex-1 space-y-3 pt-2"><div class="skeleton h-6 w-2/3"></div><div class="skeleton h-4 w-1/3"></div><div class="skeleton h-4 w-full"></div></div>
    </div>
  </div>
{:else if !data}
  <div class="catalog-card p-8 max-w-xl space-y-3">
    <h1 class="text-xl font-bold">Podcast not found</h1>
    <p class="text-ink-2">rpodder couldn't read this feed. Check the address, or try again later if the publisher is down.</p>
    <a href="/discover" class="btn btn-secondary"><ArrowLeft class="w-4 h-4" /> Back to Discover</a>
  </div>
{:else}
  {@const podcast = data.podcast}
  <div class="space-y-8">
    <!-- The catalog card -->
    <article class="catalog-card shadow-[var(--shadow)]">
      <div class="p-5 sm:p-6 flex flex-col sm:flex-row gap-5 sm:gap-6">
        <Cover src={podcast.cover_url} title={podcast.title} size="lg" />
        <div class="flex-1 min-w-0 space-y-4">
          <div>
            <h1 class="text-[1.625rem] sm:text-[1.875rem] font-bold tracking-[-0.02em] leading-tight">{podcast.title}</h1>
            {#if podcast.author}<p class="text-ink-2 mt-1">{podcast.author}</p>{/if}
            {#if podcast.provider}
              <a href="/providers#provider-{podcast.provider.id}" class="mt-1.5 inline-flex items-center gap-2 text-sm text-ink-2 hover:text-ink hover:underline underline-offset-[3px]">
                <ProviderMark provider={podcast.provider} size="line" /> From {podcast.provider.name}
              </a>
            {/if}
          </div>

          <div class="flex flex-wrap items-center gap-2">
            {#if auth.loggedIn}
              <button onclick={toggleSubscribe} disabled={subscribing}
                class="btn {isSubscribed ? 'btn-secondary' : 'btn-primary'}">
                {#if isSubscribed}<BookmarkCheck class="w-4 h-4 text-primary" /> Subscribed{:else}<Plus class="w-4 h-4" /> Subscribe{/if}
              </button>
              {#if auth.isAdmin}
                <button onclick={refreshFeed} disabled={refreshing && refreshingUrl === podcastUrl} class="btn btn-quiet">
                  <RefreshCw class="w-4 h-4 {refreshing && refreshingUrl === podcastUrl ? 'animate-spin' : ''}" /> {refreshing && refreshingUrl === podcastUrl ? 'Refreshing…' : 'Refresh feed'}
                </button>
              {/if}
            {:else}
              <a href="/login" class="btn btn-primary">Sign in to subscribe</a>
            {/if}
            {#if podcast.website && isSafeMediaUrl(podcast.website)}
              <a href={podcast.website} target="_blank" rel="noopener noreferrer" class="btn btn-quiet"><Globe class="w-4 h-4" /> Website</a>
            {/if}
          </div>

          <!-- Card fields: call number, holdings, circulation -->
          <dl class="grid gap-x-6 gap-y-2.5 text-sm sm:grid-cols-[7rem_1fr] border-t border-card-rule pt-4">
            <dt class="text-ink-3 font-semibold">Feed</dt>
            <dd class="flex items-center gap-1.5 min-w-0">
              <span class="data text-[0.8125rem] text-ink-2 truncate" title={podcastUrl}>{podcastUrl}</span>
              <button onclick={copyFeedUrl} class="btn btn-quiet btn-sm btn-icon shrink-0" aria-label="Copy feed address" title="Copy feed address">
                {#if copied}<Check class="w-4 h-4 text-success" />{:else}<Copy class="w-4 h-4" />{/if}
              </button>
            </dd>

            {#if holdings && holdings.devices.length > 0}
              <dt class="text-ink-3 font-semibold">On devices</dt>
              <dd class="flex flex-wrap gap-1.5">
                {#each holdings.devices as d (d.id)}
                  {@const on = heldBy.has(d.id)}
                  {@const g = groupIndex(holdings.groups, d.id)}
                  <span class="tag border {on ? 'border-rule-strong bg-panel text-ink' : 'border-dashed border-rule text-ink-3'}">
                    <span class="w-2 h-2 rounded-[2px] border"
                      style="border-color: {g >= 0 ? `var(--group-${(g % 4) + 1})` : 'var(--ink-3)'}; background: {on ? (g >= 0 ? `var(--group-${(g % 4) + 1})` : 'var(--ink-2)') : 'transparent'}"></span>
                    {d.caption || d.id}
                  </span>
                {/each}
              </dd>
            {/if}

            <dt class="text-ink-3 font-semibold">Listeners</dt>
            <dd class="text-ink-2">
              {plural(podcast.subscribers, 'subscriber')} on this server
            </dd>

            {#if podcast.language}
              <dt class="text-ink-3 font-semibold">Language</dt>
              <dd class="text-ink-2 uppercase data text-[0.8125rem]">{podcast.language}</dd>
            {/if}
          </dl>
        </div>
      </div>

      {#if about}
        <div class="px-5 sm:px-6 pb-5 sm:pb-6 -mt-1">
          <p class="text-[0.9375rem] text-ink-2 leading-relaxed max-w-[70ch] {showAbout ? '' : 'line-clamp-3'}">{about}</p>
          {#if about.length > 240}
            <button onclick={() => { showAbout = !showAbout; }} class="mt-1 text-sm font-semibold text-primary hover:underline cursor-pointer">
              {showAbout ? 'Show less' : 'Read more'}
            </button>
          {/if}
        </div>
      {/if}
      {#if data.cut_summary}<PodcastCuts summary={data.cut_summary} />{/if}
    </article>

    <!-- Episodes -->
    <section aria-labelledby="episodes-heading" class="space-y-3">
      <div class="flex items-baseline justify-between gap-3">
        <h2 id="episodes-heading" class="text-base font-bold">Episodes</h2>
        {#if checkingFeed}
          <span class="flex items-center gap-1.5 text-sm text-ink-3" role="status">
            <RefreshCw class="w-3.5 h-3.5 animate-spin" /> Checking the feed for new episodes…
          </span>
        {:else if data.total > 0}<span class="text-sm text-brass font-semibold data">{data.total}</span>{/if}
      </div>

      {#if data.episodes.length === 0}
        <p class="panel p-6 text-ink-2">No episodes indexed yet. rpodder reads the feed in the background; check back in a few minutes.</p>
      {:else}
        <ol class="panel divide-y divide-card-rule">
          {#each rows as r (r.episode.url ?? r.n)}
            {@const ep = r.episode}
            {@const menu = episodeMenu(ep, r.n, r.loaded)}
            {@const href = episodeLink(dataUrl, ep.url)}
            <li class="flex gap-3 sm:gap-4 px-3 sm:px-4 py-3.5 {r.loaded ? 'bg-red-soft/40' : ''}">
              <PlayButton
                episode={{ url: ep.url ?? '', title: ep.title, podcastUrl: dataUrl, podcastTitle: podcast.title, imageUrl: ep.cover_url ?? podcast.cover_url ?? null, duration: ep.duration }}
                playable={isPlayable(ep)} />
              <div class="min-w-0 flex-1">
                <div class="flex items-start justify-between gap-3">
                  <h3 class="font-semibold leading-snug {r.played ? 'text-ink-2' : ''}">
                    {#if href}
                      <a {href} class="hover:underline underline-offset-[3px]">{ep.title}</a>
                    {:else}{ep.title}{/if}
                  </h3>
                  <div class="flex items-center shrink-0 -mt-1 -mr-1">
                    {#if ep.url}
                      <UpNextButton podcastUrl={dataUrl} episodeUrl={ep.url} title={ep.title} playable={isPlayable(ep)} followed={isSubscribed} />
                    {/if}
                    {#if menu.length}
                      <EpisodeMenu label="More actions for {ep.title}" items={menu} />
                    {/if}
                    {#if ep.url && isSafeMediaUrl(ep.url)}
                      {#if ep.media}
                        <a href={ep.url} download target="_blank" rel="noopener noreferrer"
                          class="btn btn-quiet btn-sm btn-icon shrink-0" aria-label="Download {ep.title}" title="Download episode">
                          <Download class="w-4 h-4" />
                        </a>
                      {:else}
                        <a href={ep.url} target="_blank" rel="noopener noreferrer"
                          class="btn btn-quiet btn-sm btn-icon shrink-0" aria-label="Open {ep.title}" title="Open episode page">
                          <ExternalLink class="w-4 h-4" />
                        </a>
                      {/if}
                    {/if}
                  </div>
                </div>
                {#if r.summary}<p class="text-sm text-ink-2 mt-1 line-clamp-2 max-w-[75ch]">{r.summary}</p>{/if}
                <div class="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-ink-3">
                  {#if ep.released}<span class="data">{formatDate(ep.released)}</span>{/if}
                  {#if ep.duration}
                    <span class="flex items-center gap-2 w-full sm:w-auto">
                      <EpisodeCutMap map={ep.cut_map} durationS={ep.duration} longestS={longest}
                        position={r.position} total={r.total} prefs={cutPrefs} />
                      <span class="data shrink-0">{formatDuration(ep.duration)}</span>
                    </span>
                  {/if}
                  {#if r.played}
                    <span class="stamp text-success">Played</span>
                  {:else if r.started}
                    <span class="stamp text-red">{minutesLeft(r.position, r.total)} min left</span>
                  {/if}
                  <AnalysisMark mark={rowMark(ep.analysis)} />
                </div>
              </div>
            </li>
          {/each}
        </ol>

        {#if data.episodes.length >= data.per_page || currentPage > 0}
          <nav aria-label="Episode pages" class="flex items-center justify-center gap-2 pt-2">
            <button onclick={() => loadData(currentPage - 1)} disabled={currentPage === 0 || loading} class="btn btn-secondary btn-sm">
              <ChevronLeft class="w-4 h-4" /> Newer
            </button>
            <span class="px-3 text-sm text-ink-2 data">Page {currentPage + 1}</span>
            <button onclick={() => loadData(currentPage + 1)} disabled={data.episodes.length < data.per_page || loading} class="btn btn-secondary btn-sm">
              Older <ChevronRight class="w-4 h-4" />
            </button>
          </nav>
        {/if}
      {/if}
    </section>
  </div>
{/if}
