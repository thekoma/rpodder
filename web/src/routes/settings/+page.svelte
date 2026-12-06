<!-- Server settings, behind the gear, for administrators: the settings of each configured feature
     (episode cache, audio analysis), a one-line pointer to Status for a feature that is off, and the
     accounts on this server. A member's own settings are on /account. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { goto } from '$app/navigation';
  import { browser } from '$app/env';
  import { auth, sessionExpired } from '#lib/auth.svelte.js';
  import { ApiError, getFeatures, type FeatureView } from '#lib/api.js';
  import Lamp from '#lib/components/Lamp.svelte';
  import ServerSettings from '#lib/components/ServerSettings.svelte';
  import ProvidersAdmin from '#lib/components/ProvidersAdmin.svelte';
  import UsersAdmin from '#lib/components/UsersAdmin.svelte';
  import { scrollToHash } from '#lib/features.js';

  let features = $state<FeatureView[] | null>(null);
  // getFeatures() answered or failed: only then do the sections render, so none appears and then
  // turns into an off line.
  let settled = $state(false);
  let loaded = $state(false);
  let scrolled = false;

  $effect(() => {
    if (!browser || loaded) return;
    loaded = true;
    if (!auth.username) { goto('/'); return; }
    if (!auth.isAdmin) { goto('/account', { replaceState: true }); return; }
    void loadFeatures();
  });

  async function loadFeatures() {
    try {
      const f = await getFeatures();
      if (f) {
        features = f.features;
        auth.setAttention(f.attention);
      }
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) { sessionExpired(auth.username); return; }
      if (e instanceof ApiError && e.status === 403) { goto('/account', { replaceState: true }); return; }
    } finally {
      settled = true;
    }
    // ServerSettings scrolls to /settings#cache once its sections exist; with both features off it
    // has no such section, so the off line is found here.
    if (!showCache && !showAnalysis && !scrolled) {
      scrolled = true;
      await tick();
      scrollToHash();
    }
  }

  const byId = (id: string) => features?.find(f => f.settings === id) ?? null;
  // Without the feature list both forms show; the server refuses edits that do not apply.
  let cacheFeature = $derived(byId('cache'));
  let analysisFeature = $derived(byId('analysis'));
  let showCache = $derived(features === null || (cacheFeature?.configured ?? true));
  let showAnalysis = $derived(features === null || (analysisFeature?.configured ?? true));

  function offText(f: FeatureView): string {
    const need = f.requirements.find(r => r.kind === 'needs' && r.met === false);
    return need ? `Off · needs ${need.label}` : f.reason;
  }
</script>

<svelte:head><title>Server settings · rpodder</title></svelte:head>

{#snippet offLine(f: FeatureView)}
  <div id={f.settings} class="off-line scroll-mt-20">
    <Lamp state={f.in_build ? f.state : 'not_in_build'} size="sm" />
    <span class="font-bold">{f.label}</span>
    <span class="text-ink-2 min-w-0">{offText(f)}</span>
    <a href="/status#{f.id}" class="ml-auto font-semibold text-ink-2 underline underline-offset-[3px] hover:text-ink">Status</a>
  </div>
{/snippet}

<div class="space-y-10 max-w-4xl">
  <header>
    <h1 class="text-[1.75rem] font-bold tracking-[-0.02em] leading-tight">Server settings</h1>
    <p class="text-ink-2 mt-1.5">
      Settings for the whole server. Your own settings are under
      <a href="/account" class="font-semibold text-ink underline underline-offset-[3px]">Account</a>.
    </p>
  </header>

  {#if !settled}
    <div class="space-y-3" aria-busy="true"><div class="skeleton h-5 w-2/3"></div><div class="skeleton h-24 w-full"></div></div>
  {:else}
    <div class="stack -mt-4">
      {#if cacheFeature && !showCache}{@render offLine(cacheFeature)}{/if}
      <ServerSettings {showCache} {showAnalysis} onsaved={loadFeatures} />
      {#if analysisFeature && !showAnalysis}{@render offLine(analysisFeature)}{/if}
    </div>
  {/if}

  <ProvidersAdmin onsaved={loadFeatures} />

  <UsersAdmin />
</div>

<style>
  /* The off lines and the settings sections share one hairline between them. */
  .stack > :global(* + *) { margin-top: -1px; }
  .off-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 0.75rem;
    padding: 1rem 0;
    border-top: 1px solid var(--rule);
    border-bottom: 1px solid var(--rule);
    font-size: 0.875rem;
  }
</style>
