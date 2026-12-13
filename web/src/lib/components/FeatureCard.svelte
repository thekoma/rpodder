<!-- One feature on the Status page, as a row of its group's panel: the lamp, what the feature does,
     why it is in that state, what it needs, its Test, and how to turn it on or change it. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import { ArrowRight, ChevronRight, CircleCheck, Circle, TriangleAlert, CircleHelp } from '@lucide/svelte';
  import Lamp from './Lamp.svelte';
  import Recipe from './Recipe.svelte';
  import { testFeature, type FeatureView, type TestOutcome } from '#lib/api.js';
  import { ago, requirementGlyph } from '#lib/features.js';

  let { feature, now, onupdate, onreload, children }: {
    feature: FeatureView;
    now: Date;
    onupdate: (f: FeatureView) => void;
    onreload: () => void;
    children?: Snippet;
  } = $props();

  const OUTCOME: Record<TestOutcome, string> = {
    ok: 'OK', unreachable: 'Unreachable', rejected: 'Rejected', misconfigured: 'Misconfigured', could_not_check: 'Could not check',
  };
  const GLYPH = {
    met: { icon: CircleCheck, cls: 'text-success', word: 'Met' },
    missing: { icon: Circle, cls: 'text-ink-3', word: 'Missing' },
    blocking: { icon: TriangleAlert, cls: 'text-warning', word: 'Missing' },
    unknown: { icon: CircleHelp, cls: 'text-ink-3', word: 'Not checked' },
  } as const;

  let testing = $state(false);
  let statusText = $state<string | null>(null);

  let off = $derived(feature.state === 'off');
  let howTitle = $derived(feature.state === 'failing' ? 'How to fix it' : off ? 'How to turn it on' : 'How to change it');
  let lastOk = $derived(feature.test?.last?.outcome === 'ok' ? feature.test.last : null);

  async function runTest() {
    testing = true;
    statusText = null;
    const result = await testFeature(feature.id);
    testing = false;
    if (result.ok) {
      onupdate(result.feature);
      if (result.outcome === 'could_not_check') statusText = 'Could not check. Try again.';
      return;
    }
    statusText = result.status === 409 ? 'Not configured'
      : result.status === 404 ? 'Test not available'
      : result.status === 0 ? 'Could not reach the server'
      : "Couldn't run the Test";
    onreload();
  }
</script>

{#snippet requirements()}
  {#if feature.requirements.length > 0}
    <ul class="space-y-1">
      {#each feature.requirements as req (req.label)}
        {@const g = GLYPH[requirementGlyph(req, feature.configured && feature.state !== 'off')]}
        {@const Icon = g.icon}
        <li class="flex items-start gap-2 text-[0.8125rem]">
          <Icon class="w-3.5 h-3.5 mt-[3px] shrink-0 {g.cls}" aria-hidden="true" />
          <span class="text-ink-3 min-w-[4.5rem] shrink-0">{req.kind === 'needs' ? 'Needs' : 'Better with'}</span>
          <span class="min-w-0">{req.label} <span class="text-ink-3 whitespace-nowrap">· {g.word}</span></span>
        </li>
      {/each}
    </ul>
  {/if}
{/snippet}

<article id={feature.id} aria-labelledby="{feature.id}-title" class="feature-row scroll-mt-20">
  <div class="pt-px"><Lamp state={feature.state} /></div>

  <div class="min-w-0 space-y-2">
    <h3 id="{feature.id}-title" class="text-[0.9375rem] font-bold leading-snug">
      {feature.label} <span class="ml-1 text-[0.8125rem] font-normal text-ink-3">{feature.summary}</span>
    </h3>
    <p class="text-sm -mt-1 {off ? 'text-ink-2' : 'text-ink'}">
      {feature.reason}{#if feature.since}<span class="data text-ink-3 ml-1">· {ago(feature.since, now)}</span>{/if}
    </p>

    {#if !off}{@render requirements()}{/if}

    {#if statusText}
      <p class="text-[0.8125rem] text-ink-2" role="status">{statusText}</p>
    {:else if lastOk}
      <p class="text-[0.8125rem] text-ink-3">Last test: OK · <span class="data">{ago(lastOk.at, now)}</span></p>
    {/if}

    {@render children?.()}

    {#if feature.recipes.length > 0}
      <details class="how" open={feature.state === 'failing'}>
        <summary class="inline-flex items-center gap-1.5 py-0.5 rounded-[4px] text-[0.8125rem] font-semibold text-ink-2 hover:text-ink cursor-pointer">
          <ChevronRight class="chev w-4 h-4" aria-hidden="true" />{howTitle}
        </summary>
        {#if off}<div class="mt-3">{@render requirements()}</div>{/if}
        <Recipe recipes={feature.recipes} initial={feature.current_recipe} docs={feature.docs} testable={feature.test !== null} feature={feature.id} />
      </details>
    {/if}
  </div>

  <div class="flex items-start gap-2 sm:justify-end">
    {#if feature.test?.available}
      <button type="button" onclick={runTest} disabled={testing} class="btn btn-secondary btn-sm">
        {testing ? 'Testing…' : 'Test'}
      </button>
    {/if}
    {#if feature.settings && feature.configured}
      <a href="/settings#{feature.settings}" class="btn btn-quiet btn-sm">Settings <ArrowRight class="w-4 h-4" aria-hidden="true" /></a>
    {/if}
  </div>
</article>

<style>
  .feature-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.625rem 1rem;
    padding: 1rem 1.25rem;
  }
  @media (min-width: 640px) {
    .feature-row { grid-template-columns: 8rem minmax(0, 1fr) auto; }
  }
  .how > summary { list-style: none; }
  .how > summary::-webkit-details-marker { display: none; }
  .how > summary:focus-visible { outline: 2px solid var(--primary); outline-offset: 2px; }
  .how :global(.chev) { transition: transform 0.15s ease-out; }
  .how[open] :global(.chev) { transform: rotate(90deg); }
  @media (prefers-reduced-motion: reduce) {
    .how :global(.chev) { transition: none; }
  }
</style>
