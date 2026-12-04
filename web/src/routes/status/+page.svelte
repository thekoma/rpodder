<!-- The server's status for administrators: what this server is (version, database, feed updater,
     totals), then every optional feature as a row with its lamp, why it is in that state, what it
     needs, its Test and how to turn it on. Settings live behind the gear (/settings). -->
<script lang="ts">
  import { RefreshCw, BookOpen } from '@lucide/svelte';
  import { tick } from 'svelte';
  import { goto } from '$app/navigation';
  import { browser } from '$app/env';
  import { auth, sessionExpired } from '#lib/auth.svelte.js';
  import {
    ApiError, getFeatures, getBuildInfo, getAdminStats, getAnalysisAdmin, forceUpdateFeeds,
    type FeatureView, type FeatureGroup, type BuildInfo, type AdminStats, type AnalysisAdmin,
  } from '#lib/api.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import Lamp from '#lib/components/Lamp.svelte';
  import FeatureCard from '#lib/components/FeatureCard.svelte';
  import AnalysisOps from '#lib/components/AnalysisOps.svelte';
  import { scrollToHash } from '#lib/features.js';

  const DATABASE_NAMES: Record<string, string> = { sqlite: 'SQLite', postgresql: 'PostgreSQL' };
  const GROUPS: { key: FeatureGroup; label: string }[] = [
    { key: 'audio', label: 'Audio' },
    { key: 'access', label: 'Access' },
    { key: 'integrations', label: 'Integrations' },
    { key: 'operations', label: 'Operations' },
  ];
  const MINUTE = 60_000;

  let features = $state<FeatureView[]>([]);
  let databasePath = $state<string | null>(null);
  let build = $state<BuildInfo | null>(null);
  let stats = $state<AdminStats | null>(null);
  let analysisAdmin = $state<AnalysisAdmin | null>(null);
  let loading = $state(true);
  let loadError = $state(false);
  let loaded = $state(false);
  let scrolled = false;
  let feedUpdating = $state(false);
  // "3 min ago" stays true while the page is open.
  let now = $state(new Date());

  $effect(() => {
    if (!browser || loaded) return;
    loaded = true;
    if (!auth.username || !auth.isAdmin) { goto('/'); return; }
    void load();
  });

  $effect(() => {
    if (!browser) return;
    const timer = setInterval(() => { now = new Date(); }, MINUTE);
    return () => clearInterval(timer);
  });

  /** A rejected session goes to the login page, a lost admin role to the start page. */
  function authFailure(e: unknown): boolean {
    if (!(e instanceof ApiError)) return false;
    if (e.status === 401) { sessionExpired(auth.username); return true; }
    if (e.status === 403) { goto('/'); return true; }
    return false;
  }

  async function load() {
    loading = true;
    loadError = false;
    try {
      const [f, b, s, a] = await Promise.all([getFeatures(), getBuildInfo(), getAdminStats(), getAnalysisAdmin()]);
      build = b;
      stats = s;
      analysisAdmin = a;
      if (!f) { loadError = true; return; }
      features = f.features;
      databasePath = f.core.database_path;
      auth.setAttention(f.attention);
    } catch (e) {
      if (authFailure(e)) return;
      loadError = true;
      return;
    } finally {
      loading = false;
    }
    if (scrolled) return;
    scrolled = true;
    await tick();
    scrollToHash();
  }

  async function reloadFeatures() {
    try {
      const f = await getFeatures();
      if (!f) return;
      features = f.features;
      databasePath = f.core.database_path;
      auth.setAttention(f.attention);
    } catch (e) {
      authFailure(e);
    }
  }

  async function reloadAnalysis() {
    const [a] = await Promise.all([getAnalysisAdmin(), reloadFeatures()]);
    analysisAdmin = a ?? analysisAdmin;
  }

  // A Test answered with the feature's new state: swap the row, recount the badge.
  function updateFeature(next: FeatureView) {
    features = features.map(f => (f.id === next.id ? next : f));
    auth.setAttention(features.filter(f => f.state === 'attention' || f.state === 'failing').length);
  }

  async function handleForceUpdate() {
    feedUpdating = true;
    const ok = await forceUpdateFeeds();
    feedUpdating = false;
    if (ok) notify('Refreshing every feed in the background');
    else notifyError("Couldn't start the feed refresh.");
  }

  let groups = $derived(GROUPS
    .map(g => ({ ...g, features: features.filter(f => f.group === g.key) }))
    .filter(g => g.features.length > 0));

  let totals = $derived(stats ? [
    { label: 'users', value: stats.users },
    { label: 'devices', value: stats.devices },
    { label: 'subscriptions', value: stats.subscriptions },
    { label: 'podcasts', value: stats.podcasts },
    { label: 'episode actions', value: stats.episode_actions },
  ] : []);
  let shortSha = $derived(build && build.build_sha && build.build_sha !== 'local' && build.build_sha !== 'unknown'
    ? build.build_sha.slice(0, 7) : null);
  let tag = $derived(build && build.build_tag && build.build_tag !== build.version && build.build_tag !== `v${build.version}`
    ? build.build_tag : null);
</script>

<svelte:head><title>Status · rpodder</title></svelte:head>

<div class="space-y-9">
  <header>
    <h1 class="text-[1.75rem] font-bold tracking-[-0.02em] leading-tight">Status</h1>
  </header>

  {#if loading && features.length === 0}
    <div class="space-y-4" aria-busy="true">
      <div class="skeleton h-40 w-full"></div>
      <div class="skeleton h-5 w-24"></div>
      <div class="skeleton h-48 w-full"></div>
    </div>
  {:else if loadError}
    <div class="notice items-center justify-between flex-wrap" role="alert">
      <p>Couldn't load the server status.</p>
      <button type="button" onclick={load} disabled={loading} class="btn btn-secondary btn-sm">{loading ? 'Retrying…' : 'Retry'}</button>
    </div>
  {:else}
    <section aria-label="This server" class="catalog-card shadow-[var(--shadow)] px-5 py-5 sm:px-6 -mt-3">
      <p class="text-ink-2">Episodes play from the publisher. Every feature below is optional.</p>
      <dl class="core-dl mt-4 pt-3.5 border-t border-card-rule text-sm">
        <dt>Version</dt>
        <dd>
          {#if build}
            <span class="data">v{build.version}</span>{#if tag}<span class="data text-ink-3 ml-1">· {tag}</span>{/if}{#if shortSha}<span class="data text-ink-3 ml-1">· {shortSha}</span>{/if}
          {:else}<span class="text-ink-3">—</span>{/if}
        </dd>
        <dt>Database</dt>
        <dd class="min-w-0">
          {#if build}<span>{DATABASE_NAMES[build.database] ?? build.database}</span>{:else}<span class="text-ink-3">—</span>{/if}
          {#if databasePath}<span class="data text-ink-2 ml-1.5 break-all">{databasePath}</span>{/if}
        </dd>
        <dt>Feed updater</dt>
        <dd class="flex flex-wrap items-center gap-x-3 gap-y-2">
          Every 30 minutes
          <button type="button" onclick={handleForceUpdate} disabled={feedUpdating} class="btn btn-secondary btn-sm">
            <RefreshCw class="w-4 h-4 {feedUpdating ? 'animate-spin' : ''}" aria-hidden="true" /> Refresh all feeds
          </button>
        </dd>
        <dt>Totals</dt>
        <dd>
          {#if totals.length > 0}
            <ul aria-label="Server totals" class="flex flex-wrap gap-x-[1.125rem] gap-y-1">
              {#each totals as t (t.label)}
                <li><span class="data font-semibold text-brass">{t.value.toLocaleString()}</span> <span class="text-ink-2">{t.label}</span></li>
              {/each}
            </ul>
          {:else}<span class="text-ink-3">—</span>{/if}
        </dd>
      </dl>
    </section>

    {#each groups as g (g.key)}
      <section aria-labelledby="group-{g.key}">
        <h2 id="group-{g.key}" class="text-base font-bold mb-3">{g.label}</h2>
        <div class="panel divide-y divide-rule">
          {#each g.features as f (f.id)}
            {#if !f.in_build}
              <article id={f.id} aria-labelledby="{f.id}-title" class="nib-row scroll-mt-20">
                <div class="pt-px"><Lamp state="not_in_build" /></div>
                <div class="min-w-0 space-y-1">
                  <h3 id="{f.id}-title" class="text-[0.9375rem] font-bold leading-snug">
                    {f.label} <span class="ml-1 text-[0.8125rem] font-normal text-ink-3">{f.summary}</span>
                  </h3>
                  <a href={f.docs} target="_blank" rel="noopener noreferrer"
                    class="inline-flex items-center gap-1.5 text-[0.8125rem] font-semibold text-ink-2 underline underline-offset-[3px] hover:text-ink">
                    <BookOpen class="w-4 h-4" aria-hidden="true" /> Read the docs
                  </a>
                </div>
              </article>
            {:else}
              <FeatureCard feature={f} {now} onupdate={updateFeature} onreload={reloadFeatures}>
                {#if f.id === 'analysis' && f.configured && analysisAdmin}
                  <AnalysisOps analysis={analysisAdmin} onchange={reloadAnalysis} />
                {/if}
              </FeatureCard>
            {/if}
          {/each}
        </div>
      </section>
    {/each}
  {/if}
</div>

<style>
  .core-dl {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem 1rem;
    align-items: baseline;
  }
  .core-dl dt { color: var(--ink-3); font-weight: 600; }
  .core-dl dd { margin: 0 0 0.5rem; }
  @media (min-width: 640px) {
    .core-dl { grid-template-columns: 8.75rem minmax(0, 1fr); gap: 0.75rem 1rem; }
    .core-dl dd { margin: 0; }
  }
  .nib-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.625rem 1rem;
    padding: 1rem 1.25rem;
  }
  @media (min-width: 640px) {
    .nib-row { grid-template-columns: 8rem minmax(0, 1fr); }
  }
</style>
