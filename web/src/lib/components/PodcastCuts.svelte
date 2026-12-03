<script lang="ts">
  // "Cuts on this podcast": what the analysis found in the analysed episodes, and the listener's
  // Skip / Keep for this podcast only (stored in the account settings, read by the web player).
  import type { CutSummary } from '#lib/api.js';
  import { auth } from '#lib/auth.svelte.js';
  import { loadSkipPrefs, setPodcastSkipPref, skipPrefs } from '#lib/skipPrefs.svelte.js';
  import { prefsFor, type Kind } from '#lib/skipPrefsLogic.js';
  import { cutTime, sharePct } from '#lib/podcastCuts.js';

  let { summary }: { summary: CutSummary } = $props();

  let shown = $derived(prefsFor(skipPrefs, skipPrefs.podcasts, summary.podcast_id));
  let share = $derived(sharePct(summary.ad_ms, summary.analysed_ms));

  const groups: { kind: Kind; label: string; name: string }[] = [
    { kind: 'ads', label: 'Ads', name: 'Ads on this podcast' },
    { kind: 'jingles', label: 'Intros, outros', name: 'Intros and outros on this podcast' },
  ];
  const choices = [
    { value: true, label: 'Skip' },
    { value: false, label: 'Keep' },
  ];

  function choose(kind: Kind, value: boolean, pressed: boolean) {
    if (pressed || !auth.username) return;
    void setPodcastSkipPref(auth.username, summary.podcast_id, kind, value);
  }
</script>

<section aria-labelledby="cuts-heading" class="border-t border-card-rule px-5 sm:px-6 py-5 space-y-4">
  <h2 id="cuts-heading" class="text-base font-bold">Cuts on this podcast</h2>
  {#if summary.analysed === 0}
    <p class="text-sm text-ink-2">No episodes analysed yet: use Analyse in an episode's menu below.</p>
  {:else}
    <dl class="grid grid-cols-2 lg:grid-cols-4 gap-3 sm:gap-4">
      <div class="rounded-[6px] border border-rule bg-sunk px-3.5 py-3">
        <dt class="text-[0.8125rem] text-ink-2">Episodes analysed</dt>
        <dd class="data mt-1 text-[1.375rem] leading-tight font-semibold text-brass">
          {summary.analysed.toLocaleString('en')}
          <span class="text-sm font-normal text-ink-3">of {summary.episodes.toLocaleString('en')}</span>
        </dd>
      </div>
      <div class="rounded-[6px] border border-rule bg-sunk px-3.5 py-3">
        <dt class="text-[0.8125rem] text-ink-2">Ads found</dt>
        <dd class="data mt-1 text-[1.375rem] leading-tight font-semibold text-brass">{cutTime(summary.ad_ms)}</dd>
      </div>
      <div class="rounded-[6px] border border-rule bg-sunk px-3.5 py-3">
        <dt class="text-[0.8125rem] text-ink-2">Per episode</dt>
        <dd class="data mt-1 text-[1.375rem] leading-tight font-semibold text-brass">
          {cutTime(Math.round(summary.ad_ms / summary.analysed))}
          {#if share}<span class="text-sm font-normal text-ink-3">{share} of the audio</span>{/if}
        </dd>
      </div>
      <div class="rounded-[6px] border border-rule bg-sunk px-3.5 py-3">
        <dt class="text-[0.8125rem] text-ink-2">Intros and outros</dt>
        <dd class="data mt-1 text-[1.375rem] leading-tight font-semibold text-brass">
          {summary.intros} <span class="text-sm font-normal text-ink-3">and</span> {summary.outros}
        </dd>
      </div>
    </dl>
  {/if}
  <div class="flex flex-wrap items-center gap-x-5 gap-y-3">
    {#each groups as g (g.kind)}
      <div class="flex items-center gap-2.5">
        <span class="text-sm font-semibold">{g.label}</span>
        <div role="group" aria-label={g.name} class="inline-flex rounded-[4px] border border-rule-strong overflow-hidden">
          {#each choices as c (c.label)}
            <!-- Neither button is pressed until the settings are known. -->
            {@const pressed = skipPrefs.loaded && shown[g.kind] === c.value}
            <button type="button" aria-pressed={pressed} disabled={!skipPrefs.loaded}
              onclick={() => choose(g.kind, c.value, pressed)}
              class="px-2.5 py-1.5 text-[0.8125rem] transition-colors disabled:opacity-60
                {pressed ? 'bg-primary text-primary-ink font-semibold' : 'bg-panel text-ink-2 hover:text-ink'}">
              {c.label}
            </button>
          {/each}
        </div>
      </div>
    {/each}
    <span class="text-[0.8125rem] text-ink-3">Overrides your account setting for this podcast only</span>
  </div>
  {#if !skipPrefs.loaded && skipPrefs.failed}
    <p class="text-xs text-ink-2">
      Couldn't load skip settings.
      <button type="button" class="underline hover:text-ink" onclick={() => auth.username && loadSkipPrefs(auth.username)}>Try again</button>
    </p>
  {/if}
</section>
