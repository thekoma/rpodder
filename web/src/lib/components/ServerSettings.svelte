<!-- The instance settings on the Server settings page, grouped by feature: the episode cache (its
     space, its cleanups and its limits), the image cache and the analysis limits. The page shows the
     episode cache and analysis sections only when that feature is configured; the image cache is
     always built in. The environment is the default; a value saved here is stored in
     the database and overrides it until Reset. -->
<script lang="ts">
  import { HardDrive, Cloud, RotateCcw, CircleAlert, TriangleAlert } from '@lucide/svelte';
  import { tick } from 'svelte';
  import { browser } from '$app/env';
  import {
    getAdminSettings, putAdminSettings, getAdminCache, getAdminImages,
    type AdminSettings, type AdminCache, type AdminImages, type SettingField, type SettingsGroup, type SettingsPatch,
  } from '#lib/api.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { formatDate } from '#lib/format.js';
  import { cacheSwitchPatch, cacheWarningText, formatSize, usageFraction } from '#lib/cacheLogic.js';
  import { scrollToHash } from '#lib/features.js';

  let { showCache, showAnalysis, onsaved }: { showCache: boolean; showAnalysis: boolean; onsaved?: () => void } = $props();

  let settings = $state<AdminSettings | null>(null);
  let cache = $state<AdminCache | null>(null);
  let images = $state<AdminImages | null>(null);
  let loadFailed = $state(false);
  let loaded = $state(false);
  // The limit inputs, by `group.name`; null while an input is empty.
  let drafts = $state<Record<string, number | null>>({});
  let fieldErrors = $state<Record<string, string>>({});
  let savingGroup = $state<SettingsGroup | null>(null);

  $effect(() => {
    if (!browser || loaded) return;
    loaded = true;
    void load();
  });

  async function load() {
    const [s, c, i] = await Promise.all([getAdminSettings(), getAdminCache(), getAdminImages()]);
    loadFailed = s === null;
    applySettings(s);
    cache = c;
    images = i;
    // A link from Status (#cache, #analysis) arrives before these sections exist.
    await tick();
    scrollToHash();
  }

  interface LimitMeta { name: string; label: string; unit: string; hint: string }
  const LIMITS: Record<SettingsGroup, LimitMeta[]> = {
    analysis: [
      { name: 'backfill_episodes', label: 'Episodes analysed when a podcast starts', unit: 'episodes', hint: 'The newest episodes queued when a podcast enters analysis.' },
      { name: 'episodes_per_podcast', label: 'Episodes kept per podcast', unit: 'episodes', hint: 'Newest fingerprints always kept, and how many neighbours each episode is compared with.' },
      { name: 'daily_mb', label: 'Daily download limit', unit: 'MB', hint: '-1 or 0: no limit. Counted per UTC day.' },
      { name: 'user_daily_mb', label: 'Daily download limit per user', unit: 'MB', hint: 'For the analyses a user asks for. -1 or 0: no limit.' },
      { name: 'max_rate_kb', label: 'Download speed', unit: 'KB/s', hint: 'For each download. 0: no limit.' },
      { name: 'max_episode_mb', label: 'Largest episode', unit: 'MB', hint: 'Bigger downloads stop. The episode cache uses the same limit.' },
    ],
    cache: [
      { name: 'retention_days', label: 'Keep unused episodes', unit: 'days', hint: 'An episode nobody played for this long is deleted.' },
      { name: 'max_gb', label: 'Maximum size', unit: 'GB', hint: 'Above it, the least recently played episodes are deleted.' },
      { name: 'low_space_gb', label: 'Keep free on the disk', unit: 'GB', hint: 'Below it, the least recently played episodes are deleted, 20 at a time. 0: off.' },
      { name: 'prefetch_episodes', label: 'Plugin episodes downloaded ahead', unit: 'episodes', hint: 'Newest episodes of followed plugin podcasts without a public audio link, kept in the cache. 0: only when played.' },
    ],
    images: [
      { name: 'retention_days', label: 'Keep unused images', unit: 'days', hint: 'An image nobody viewed for this long is deleted.' },
      { name: 'max_mb', label: 'Maximum size', unit: 'MB', hint: 'Above it, the least recently viewed images are deleted.' },
    ],
  };

  const draftKey = (group: SettingsGroup, name: string) => `${group}.${name}`;

  // The known limits the server sent, in this page's order; `hidden` names are left out.
  function limitsOf(s: AdminSettings, group: SettingsGroup, hidden: string[] = []): (LimitMeta & { field: SettingField })[] {
    return LIMITS[group].flatMap(m => {
      const field = s[group][m.name];
      return field && !hidden.includes(m.name) ? [{ ...m, field }] : [];
    });
  }

  // New settings from the server. An input the admin changed and has not saved keeps its value.
  function applySettings(next: AdminSettings | null) {
    const prev = settings;
    settings = next;
    if (!next) return;
    const d: Record<string, number | null> = {};
    for (const group of ['analysis', 'cache', 'images'] as const) {
      for (const [name, field] of Object.entries(next[group])) {
        const key = draftKey(group, name);
        const before = prev?.[group][name]?.value;
        const edited = before !== undefined && key in drafts && drafts[key] !== before;
        d[key] = edited ? drafts[key] : field.value;
      }
    }
    drafts = d;
  }

  const groupPatch = (group: SettingsGroup, values: Record<string, number | null>): SettingsPatch =>
    ({ [group]: values });

  /** Saves `patch`; true when the server took it. */
  async function saveSettings(group: SettingsGroup, patch: SettingsPatch, done: string): Promise<boolean> {
    savingGroup = group;
    try {
      const r = await putAdminSettings(patch);
      if (r.ok) {
        applySettings(r.settings);
        notify(done);
        if (group === 'images') images = await getAdminImages() ?? images;
        else cache = await getAdminCache() ?? cache;
        onsaved?.();
        return true;
      }
      if (r.field) fieldErrors = { ...fieldErrors, [r.field]: r.error };
      else notifyError(r.error);
      return false;
    } finally {
      savingGroup = null;
    }
  }

  // The cache switch: back to the configuration (null) when the choice matches it. A refused save puts
  // the box back to the server's value.
  async function toggleCache(input: HTMLInputElement, next: boolean) {
    const s = settings;
    const field = s?.cache.enabled;
    if (!s || !field || savingGroup) { input.checked = !next; return; }
    const ok = await saveSettings('cache', { cache: { enabled: cacheSwitchPatch(next, field.config) } },
      next ? 'Episode cache on' : 'Episode cache off');
    if (!ok) input.checked = settings?.cache.enabled?.value === 1;
  }

  function saveLimits(e: Event, group: SettingsGroup, names: string[]) {
    e.preventDefault();
    const s = settings;
    if (!s || savingGroup) return;
    const changes: Record<string, number> = {};
    const errors = { ...fieldErrors };
    let invalid = false;
    for (const name of names) {
      const key = draftKey(group, name);
      delete errors[key];
      const v = drafts[key];
      if (typeof v !== 'number' || !Number.isInteger(v)) {
        errors[key] = 'Enter a whole number.';
        invalid = true;
      } else if (v !== s[group][name]?.value) {
        changes[name] = v;
      }
    }
    fieldErrors = errors;
    if (invalid) return;
    if (Object.keys(changes).length === 0) { notify('Nothing to save'); return; }
    void saveSettings(group, groupPatch(group, changes), 'Limits saved');
  }

  async function resetLimit(group: SettingsGroup, name: string) {
    if (savingGroup) return;
    const errors = { ...fieldErrors };
    delete errors[draftKey(group, name)];
    fieldErrors = errors;
    await saveSettings(group, groupPatch(group, { [name]: null }), 'Back to the configuration value');
    // The ↺ button is gone once the value is back to the configuration: keep focus on its field.
    await tick();
    document.getElementById(`limit-${group}-${name}`)?.focus();
  }

  // The image cache's cap in bytes, from the effective `max_mb`.
  let imagesCap = $derived((settings?.images.max_mb?.value ?? 0) * 2 ** 20);
  let imagesUsage = $derived(images ? usageFraction(images.usage.bytes, imagesCap) : 0);
  // The label may pass 100%: the cap is enforced hourly, so usage can exceed it for a while.
  let imagesPercent = $derived(images && imagesCap > 0 ? Math.floor((images.usage.bytes / imagesCap) * 100) : 0);

  let cacheIsS3 = $derived(cache?.backend === 's3' || settings?.fixed.cache_backend === 's3');
  let cacheUsage = $derived(cache ? usageFraction(cache.bytes, cache.limits.max_bytes) : 0);
  // Disk only: free space has fallen under the "keep free" threshold, so the cache is deleting episodes.
  let cacheLowSpace = $derived(
    cache?.backend === 'disk' && cache.free_bytes !== null && cache.limits.low_space_bytes > 0
      && cache.free_bytes < cache.limits.low_space_bytes,
  );
</script>

{#snippet section(id: string, title: string, description: string)}
  <div>
    <h3 id={id} class="text-base font-bold scroll-mt-20">{title}</h3>
    <p class="text-sm text-ink-2 mt-1 max-w-[34ch]">{description}</p>
  </div>
{/snippet}

<!-- One row per limit: what it does on the left, the value and its unit lined up on the right.
     ↺ appears on a value set here and puts the configuration value back. -->
{#snippet limitsForm(s: AdminSettings, group: SettingsGroup, hidden: string[], labelledby: string)}
  {@const limits = limitsOf(s, group, hidden)}
  {#if limits.length > 0}
    <form onsubmit={(e) => saveLimits(e, group, limits.map(l => l.name))} aria-labelledby={labelledby} class="space-y-4">
      <div class="divide-y divide-rule border-y border-rule">
        {#each limits as l (l.name)}
          {@const key = draftKey(group, l.name)}
          {@const id = `limit-${group}-${l.name}`}
          {@const overridden = l.field.source === 'admin'}
          <div class="flex flex-wrap sm:flex-nowrap items-start justify-between gap-x-6 gap-y-2 py-3">
            <div class="min-w-0">
              <label for={id} class="block text-sm font-semibold">{l.label}</label>
              <p id="{id}-hint" class="hint mt-0.5">
                {l.hint} <span class="data whitespace-nowrap">{l.field.min}–{l.field.max}.</span>
                {#if overridden}<span class="whitespace-nowrap">Set here; configuration: <span class="data">{l.field.config}</span>.</span>{/if}
              </p>
              {#if fieldErrors[key]}
                <p id="{id}-error" class="text-sm text-danger mt-1">{fieldErrors[key]}</p>
              {/if}
            </div>
            <div class="flex items-center gap-2 shrink-0">
              {#if overridden}
                <button type="button" onclick={() => resetLimit(group, l.name)} disabled={savingGroup !== null}
                  title="Back to the configuration value ({l.field.config})"
                  aria-label="Reset {l.label} to the configuration value, {l.field.config}"
                  class="btn btn-quiet btn-icon"><RotateCcw class="w-4 h-4" /></button>
              {/if}
              <input {id} type="number" inputmode="numeric" step="1" min={l.field.min} max={l.field.max} required
                bind:value={drafts[key]} aria-invalid={fieldErrors[key] ? 'true' : undefined}
                aria-describedby="{id}-unit {id}-hint{fieldErrors[key] ? ` ${id}-error` : ''}"
                class="field data w-28 text-right" />
              <span id="{id}-unit" class="w-16 text-sm text-ink-2">{l.unit}</span>
            </div>
          </div>
        {/each}
      </div>
      <button type="submit" disabled={savingGroup !== null} class="btn btn-primary btn-sm">
        {savingGroup === group ? 'Saving…' : 'Save'}
      </button>
    </form>
  {/if}
{/snippet}

<div class="space-y-4">
  {#if loadFailed}
    <p class="text-sm text-danger" role="alert">Couldn't load the server settings. Reload the page to try again.</p>
  {:else if !settings}
    <div class="space-y-3" aria-busy="true"><div class="skeleton h-5 w-2/3"></div><div class="skeleton h-24 w-full"></div></div>
  {:else}
    <div class="divide-y divide-rule border-y border-rule">
      {#if showCache}
      <!-- Episode cache -->
      <section aria-labelledby="cache" class="grid gap-4 md:grid-cols-[16rem_1fr] py-7">
        {@render section('cache', 'Episode cache', 'The episodes the web player plays from this server, one copy shared by every user.')}
        <div class="space-y-5 min-w-0">
          {#if cache?.problem}
            <div class="notice border-danger/40">
              <CircleAlert class="w-5 h-5 text-danger shrink-0" />
              <p>{cache.problem}</p>
            </div>
          {:else if cache?.backend === 'off'}
            <p class="text-sm text-ink-2">The episode cache is off (RPODDER_CACHE_BACKEND). The web player plays from the publisher.</p>
          {:else if cache}
            {@const cacheField = settings.cache.enabled}
            {#if cacheField}
              {@const on = cacheField.value === 1}
              <label class="flex items-start gap-3 cursor-pointer">
                <input type="checkbox" checked={on} disabled={savingGroup !== null}
                  onchange={(e) => toggleCache(e.currentTarget, e.currentTarget.checked)}
                  aria-describedby="cache-switch-hint" class="mt-1 w-4 h-4 cursor-pointer" />
                <span>
                  <span class="block font-semibold">Play episodes from this server</span>
                  <span id="cache-switch-hint" class="block text-sm text-ink-2 mt-0.5">
                    {#if on}The web player plays the publisher's file, unchanged, from this server's copy, so skip markers fit shows that insert different ads for each listener.
                    {:else}The web player plays from the publisher, and the server stores no new episodes. Stored episodes are deleted after {cache.limits.retention_days} days without use; lower "Keep unused episodes" below to free the space sooner.{/if}
                    {#if cacheField.source === 'admin'}<span class="whitespace-nowrap">Set here; configuration: {cacheField.config === 1 ? 'on' : 'off'}.</span>{/if}
                  </span>
                </span>
              </label>
            {/if}

            <div class="space-y-1.5">
              <p class="flex items-center gap-2 text-sm text-ink-2 min-w-0">
                {#if cache.backend === 's3'}<Cloud class="w-4 h-4 shrink-0" aria-hidden="true" />{:else}<HardDrive class="w-4 h-4 shrink-0" aria-hidden="true" />{/if}
                <span>{cache.backend === 's3' ? 'S3 object storage' : 'Disk'}</span>
                {#if cache.where}<span class="data truncate" title={cache.where}>{cache.where}</span>{/if}
              </p>
            </div>

            <div class="space-y-1.5">
              <p class="flex flex-wrap items-baseline justify-between gap-x-3 text-sm">
                <span id="cache-usage-label" class="font-semibold">Space used</span>
                <span class="data">
                  {formatSize(cache.bytes)} of {formatSize(cache.limits.max_bytes)}
                  <span class="text-ink-3">· {cache.bytes > 0 && cacheUsage < 0.01 ? '<1' : Math.floor(cacheUsage * 100)}%</span>
                </span>
              </p>
              <div role="meter" aria-labelledby="cache-usage-label" aria-valuemin={0} aria-valuemax={cache.limits.max_bytes}
                aria-valuenow={Math.min(cache.bytes, cache.limits.max_bytes)}
                aria-valuetext="{formatSize(cache.bytes)} of {formatSize(cache.limits.max_bytes)}"
                class="h-2.5 rounded-full bg-sunk border border-rule-strong overflow-hidden">
                <div class="h-full rounded-full {cacheUsage >= 1 ? 'bg-warning' : 'bg-primary'} transition-[width] duration-200 ease-out"
                  style="width: {cache.bytes > 0 ? Math.max(1, Math.round(cacheUsage * 1000) / 10) : 0}%"></div>
              </div>
              {#if cache.backend === 'disk'}
                <p class="text-[0.8125rem] flex flex-wrap gap-x-1.5 {cacheLowSpace ? 'text-warning' : 'text-ink-3'}">
                  <span><span class="data">{cache.free_bytes !== null ? formatSize(cache.free_bytes) : '—'}</span> free on the disk</span>
                  {#if cache.limits.low_space_bytes > 0}
                    <span>· keeps at least <span class="data">{formatSize(cache.limits.low_space_bytes)}</span> free</span>
                  {/if}
                </p>
              {/if}
            </div>

            <dl aria-label="Episode cache contents" class="flex flex-wrap gap-x-5 gap-y-1 text-sm">
              <div class="flex items-baseline gap-1.5">
                <dt class="order-2 text-ink-2">{cache.entries === 1 ? 'episode' : 'episodes'}</dt>
                <dd class="order-1 data font-semibold text-brass">{cache.entries.toLocaleString()}</dd>
              </div>
              <div class="flex items-baseline gap-1.5">
                <dt class="order-2 text-ink-2">preparing</dt>
                <dd class="order-1 data font-semibold text-brass">{cache.preparing.toLocaleString()}</dd>
              </div>
              <div class="flex items-baseline gap-1.5">
                <dt class="text-ink-2">oldest use</dt>
                <dd class="data">{cache.oldest_used ? formatDate(cache.oldest_used) : '—'}</dd>
              </div>
            </dl>

            {#if cache.warning}
              <div class="notice border-warning/40">
                <TriangleAlert class="w-5 h-5 text-warning shrink-0" />
                <p>{cacheWarningText(cache.warning, formatDate(cache.warning.at))}</p>
              </div>
            {/if}
          {/if}

          {@render limitsForm(settings, 'cache', cacheIsS3 ? ['low_space_gb'] : [], 'cache')}
        </div>
      </section>
      {/if}

      <!-- Images: the cover cache, always built in -->
      <section aria-labelledby="images" class="grid gap-4 md:grid-cols-[16rem_1fr] py-7">
        {@render section('images', 'Images', 'Podcast and episode covers this server keeps, so browsers never load them from other sites.')}
        <div class="space-y-5 min-w-0">
          {#if images && !images.on}
            {#if images.problem}
              <div class="notice border-danger/40" role="alert">
                <CircleAlert class="w-5 h-5 text-danger shrink-0" />
                <p>{images.problem}</p>
              </div>
            {/if}
          {:else if images}
            <p class="flex items-center gap-2 text-sm text-ink-2 min-w-0">
              {#if images.backend === 's3'}<Cloud class="w-4 h-4 shrink-0" aria-hidden="true" />{:else}<HardDrive class="w-4 h-4 shrink-0" aria-hidden="true" />{/if}
              <span>{images.backend === 's3' ? 'S3 object storage' : 'Disk'}</span>
              {#if images.where}<span class="data truncate" title={images.where}>{images.where}</span>{/if}
            </p>

            <div class="space-y-1.5">
              <p class="flex flex-wrap items-baseline justify-between gap-x-3 text-sm">
                <span id="images-usage-label" class="font-semibold">Space used</span>
                <span class="data">
                  {formatSize(images.usage.bytes)} of {formatSize(imagesCap)}
                  <span class="text-ink-3">· {images.usage.bytes > 0 && imagesUsage < 0.01 ? '<1' : imagesPercent}%</span>
                </span>
              </p>
              <div role="meter" aria-labelledby="images-usage-label" aria-valuemin={0} aria-valuemax={imagesCap}
                aria-valuenow={Math.min(images.usage.bytes, imagesCap)}
                aria-valuetext="{formatSize(images.usage.bytes)} of {formatSize(imagesCap)}"
                class="h-2.5 rounded-full bg-sunk border border-rule-strong overflow-hidden">
                <div class="h-full rounded-full {imagesUsage >= 1 ? 'bg-warning' : 'bg-primary'} transition-[width] duration-200 ease-out"
                  style="width: {images.usage.bytes > 0 ? Math.max(1, Math.round(imagesUsage * 1000) / 10) : 0}%"></div>
              </div>
            </div>

            {#if images.usage.images > 0}
              <dl aria-label="Images contents" class="flex flex-wrap gap-x-5 gap-y-1 text-sm">
                <div class="flex items-baseline gap-1.5">
                  <dt class="order-2 text-ink-2">{images.usage.images === 1 ? 'image' : 'images'}</dt>
                  <dd class="order-1 data font-semibold text-brass">{images.usage.images.toLocaleString()}</dd>
                </div>
              </dl>
            {:else}
              <p class="text-sm text-ink-2">No images yet</p>
            {/if}
          {/if}

          {@render limitsForm(settings, 'images', [], 'images')}
        </div>
      </section>

      {#if showAnalysis}
      <!-- Audio analysis -->
      <section aria-labelledby="analysis" class="grid gap-4 md:grid-cols-[16rem_1fr] py-7">
        {@render section('analysis', 'Audio analysis', 'How much the server downloads to find intros, outros and ads. A value set here replaces the configuration until you reset it.')}
        <div class="space-y-4 min-w-0">
          {#if settings.fixed.analysis_enabled === false}
            <p class="text-sm text-ink-2">Audio analysis is turned off (RPODDER_AUDIO_ANALYSIS_ENABLED=false). These limits apply when it is on.</p>
          {/if}
          {@render limitsForm(settings, 'analysis', [], 'analysis')}
        </div>
      </section>
      {/if}
    </div>
  {/if}
</div>
