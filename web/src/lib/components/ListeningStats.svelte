<script lang="ts">
  import { browser } from '$app/env';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import { getListening, type ListeningPeriod, type ListeningSummary } from '#lib/api.js';
  import { plural } from '#lib/format.js';
  import { adsPerHour, barParts, bucketLabel, bucketTitle, formatDay, formatHours, phoneMonthLabels } from '#lib/listening.js';

  // History → Listening (docs/specs/player-phase-d.md): audio hours from every client's play
  // actions, and what the browser player skipped. Days and months are UTC.

  const BAR_AREA_PX = 200;
  const periods: { value: ListeningPeriod; label: string }[] = [
    { value: '30d', label: '30 days' },
    { value: 'year', label: String(new Date().getUTCFullYear()) },
    { value: 'all', label: 'All time' },
  ];
  const chartTitles = { day: 'By day', month: 'By month', year: 'By year' } as const;

  let period = $state<ListeningPeriod>('year');
  let summary = $state<ListeningSummary | null>(null);
  let loading = $state(true);
  let failed = $state(false);
  // A plain counter, not $state: the effect below increments it and must not depend on it.
  let seq = 0;

  function load(p: ListeningPeriod) {
    const mine = ++seq;
    loading = true;
    failed = false;
    getListening(p)
      .then((s) => { if (mine === seq) summary = s; })
      .catch((e) => {
        if (mine !== seq) return;
        if (isAuthError(e)) { sessionExpired(auth.username); return; }
        failed = true;
      })
      .finally(() => { if (mine === seq) loading = false; });
  }

  $effect(() => {
    if (!browser) return;
    load(period);
  });

  let empty = $derived(
    summary !== null
      && summary.totals.listened_seconds === 0
      && summary.totals.skips === 0
      && summary.totals.finished_episodes === 0,
  );
  // The True Scale Rule: the tallest bar (listened + ads) fills the chart.
  let maxBar = $derived(
    summary ? summary.buckets.reduce((m, b) => Math.max(m, b.listened_seconds + b.ad_seconds), 0) : 0,
  );
  let phoneLabels = $derived(summary ? phoneMonthLabels(summary.buckets.map((b) => b.start)) : []);

  function adsNote(s: ListeningSummary): string {
    if (!s.skips_since) return 'none skipped yet';
    const since = s.from === null || s.skips_since > s.from ? ` since ${formatDay(s.skips_since)}` : '';
    return `in ${formatHours(s.totals.browser_seconds)} played in the browser${since}`;
  }
</script>

<div class="space-y-6">
  <div class="flex justify-end">
    <div role="group" aria-label="Period" class="inline-flex rounded-[4px] border border-rule-strong overflow-hidden">
      {#each periods as p (p.value)}
        {@const pressed = period === p.value}
        <button type="button" aria-pressed={pressed} onclick={() => (period = p.value)}
          class="px-3 py-1.5 text-[0.8125rem] transition-colors
            {pressed ? 'bg-primary text-primary-ink font-semibold' : 'bg-panel text-ink-2 hover:text-ink'}">
          {p.label}
        </button>
      {/each}
    </div>
  </div>

  {#if failed}
    <div class="panel p-6 space-y-3">
      <p class="font-semibold">Couldn't load your listening stats.</p>
      <button type="button" onclick={() => load(period)} class="btn btn-secondary btn-sm">Try again</button>
    </div>
  {:else if summary === null}
    <div class="space-y-6" aria-busy="true">
      <div class="grid grid-cols-2 lg:grid-cols-4 gap-4">
        {#each [0, 1, 2, 3] as i (i)}<div class="skeleton h-[7.5rem]"></div>{/each}
      </div>
      <div class="skeleton h-[16rem]"></div>
    </div>
  {:else if empty}
    <div class="catalog-card p-6 sm:p-8 max-w-2xl space-y-2 transition-opacity {loading ? 'opacity-60' : ''}" aria-busy={loading}>
      <h2 class="text-lg font-bold">Nothing to count in this period</h2>
      <p class="text-ink-2">Listening time comes from the play positions your apps sync, and skips from playing here in the browser.</p>
    </div>
  {:else}
    {@const s = summary}
    {@const t = s.totals}
    <div class="space-y-6 transition-opacity {loading ? 'opacity-60' : ''}" aria-busy={loading}>
      <dl class="grid grid-cols-2 lg:grid-cols-4 gap-4">
        <div class="catalog-card shadow-[var(--shadow)] p-4 sm:px-[1.125rem] space-y-1">
          <dt class="text-sm text-ink-2">Listened</dt>
          <dd class="data text-[1.5rem] sm:text-[2rem] leading-tight font-semibold text-brass">{formatHours(t.listened_seconds)}</dd>
          <dd class="text-[0.8125rem] text-ink-3">audio hours, from every device that syncs plays</dd>
        </div>
        <div class="panel p-4 sm:px-[1.125rem] space-y-1">
          <dt class="text-sm text-ink-2">Ads skipped</dt>
          <dd class="data text-[1.5rem] sm:text-[2rem] leading-tight font-semibold text-brass">{formatHours(t.ad_seconds)}</dd>
          <dd class="text-[0.8125rem] text-ink-3">{adsNote(s)}</dd>
        </div>
        <div class="panel p-4 sm:px-[1.125rem] space-y-1">
          <dt class="text-sm text-ink-2">Intros and outros skipped</dt>
          <dd class="data text-[1.5rem] sm:text-[2rem] leading-tight font-semibold text-brass">{formatHours(t.intro_outro_seconds)}</dd>
          <dd class="text-[0.8125rem] text-ink-3">{t.skips.toLocaleString('en')} cuts in all</dd>
        </div>
        <div class="panel p-4 sm:px-[1.125rem] space-y-1">
          <dt class="text-sm text-ink-2">Episodes finished</dt>
          <dd class="data text-[1.5rem] sm:text-[2rem] leading-tight font-semibold text-brass">{t.finished_episodes.toLocaleString('en')}</dd>
          <dd class="text-[0.8125rem] text-ink-3">across {plural(t.finished_podcasts, 'podcast')}</dd>
        </div>
      </dl>

      <section aria-labelledby="listening-chart-title" class="panel p-4 sm:px-5 sm:py-[1.125rem] space-y-4">
        <div class="flex flex-wrap items-baseline justify-between gap-3">
          <h2 id="listening-chart-title" class="text-base font-bold">{chartTitles[s.unit]}</h2>
          <ul class="flex flex-wrap gap-x-[1.125rem] gap-y-1 text-[0.8125rem] text-ink-2">
            <li class="inline-flex items-center gap-1.5"><span aria-hidden="true" class="w-3 h-3 bg-primary"></span>listened</li>
            <li class="inline-flex items-center gap-1.5"><span aria-hidden="true" class="w-3 h-3 hatch-ad"></span>ads skipped in the browser</li>
          </ul>
        </div>
        <div>
          <ol aria-label="Audio hours by {s.unit}" class="grid items-end h-[200px] gap-[2px] sm:gap-2 border-b border-rule-strong"
            style="grid-template-columns: repeat({s.buckets.length}, minmax(0, 1fr))">
            {#each s.buckets as b (b.start)}
              {@const parts = barParts(b, maxBar, BAR_AREA_PX)}
              {@const title = bucketTitle(b, s.unit)}
              <li class="flex flex-col justify-end h-full min-w-0" {title} aria-label={title}>
                <div class="hatch-ad" style="height: {parts.adPx}px"></div>
                <div class="bg-primary" style="height: {parts.listenedPx}px"></div>
              </li>
            {/each}
          </ol>
          <div aria-hidden="true" class="grid gap-[2px] sm:gap-2 mt-1.5"
            style="grid-template-columns: repeat({s.buckets.length}, minmax(0, 1fr))">
            <!-- "Jan ’26" wraps under its bar when the column is narrow; past 12 months a phone
                 thins the month labels (phoneMonthLabels) so they don't run into each other. -->
            {#each s.buckets as b, i (b.start)}
              {@const crowded = s.unit === 'month' && !phoneLabels[i]}
              <span class="data text-xs leading-tight text-ink-3 text-center {crowded ? 'max-sm:invisible' : ''}">{bucketLabel(b.start, s.unit, i, s.buckets.length)}</span>
            {/each}
          </div>
        </div>
      </section>

      <section aria-label="By podcast" class="panel overflow-x-auto">
        <table class="w-full min-w-[36rem] table-fixed text-left">
          <colgroup>
            <col />
            <col class="w-[7.5rem]" />
            <col class="w-[8.75rem]" />
            <col class="w-[10rem]" />
          </colgroup>
          <thead class="text-xs text-ink-3 border-b border-rule">
            <tr>
              <th scope="col" class="font-normal pl-5 pr-2 py-3">Podcast</th>
              <th scope="col" class="font-normal px-2 py-3 text-right">Listened</th>
              <th scope="col" class="font-normal px-2 py-3 text-right">Ads skipped</th>
              <th scope="col" class="font-normal pl-2 pr-5 py-3 text-right">Ads per hour heard</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-rule">
            {#each s.podcasts as p (p.id)}
              {@const rated = p.browser_seconds > 0 && p.ad_seconds > 0}
              <tr>
                <td class="pl-5 pr-2 py-2.5 font-semibold truncate">{p.title || 'Untitled podcast'}</td>
                <td class="data px-2 py-2.5 text-right">{formatHours(p.listened_seconds)}</td>
                <td class="data px-2 py-2.5 text-right">{formatHours(p.ad_seconds)}</td>
                <td class="data pl-2 pr-5 py-2.5 text-right {rated ? 'text-brass' : 'text-ink-3'}">{adsPerHour(p.ad_seconds, p.browser_seconds)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </section>

      <p class="text-sm text-ink-3">Listening time is estimated from the play positions your apps sync, in audio time; apps that don't report where playback started count nothing. Only this browser skips cuts, so skipped time and ads per hour come from it.</p>
    </div>
  {/if}
</div>

<style>
  /* The SeekBar's ad hatch (SeekBar.svelte), so skipped ads look the same everywhere. */
  .hatch-ad {
    background: repeating-linear-gradient(135deg, var(--seg-ad) 0 3px, transparent 3px 6px);
  }
</style>
