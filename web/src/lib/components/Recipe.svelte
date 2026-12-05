<!-- How to turn a feature on or change it: one recipe per way of running it (the cache has a disk
     volume and an S3 bucket), each as Helm values, a compose override and plain env lines. The
     snippets come from the chart's own CI files, so what is shown is what the chart tests. -->
<script lang="ts">
  import { Copy, BookOpen } from '@lucide/svelte';
  import type { FeatureRecipe } from '#lib/api.js';
  import { notify } from '#lib/toast.svelte.js';

  let { recipes, initial = null, docs, testable, feature }: {
    recipes: FeatureRecipe[];
    /** The recipe to open on (the configured cache backend); the first one otherwise. */
    initial?: string | null;
    docs: string;
    testable: boolean;
    /** The feature id: plugins turn on in Server settings, not at the restart. */
    feature: string;
  } = $props();

  type Format = 'helm' | 'compose' | 'env';
  const FORMATS: { key: Format; label: string }[] = [
    { key: 'helm', label: 'Helm' },
    { key: 'compose', label: 'Compose' },
    { key: 'env', label: 'Env' },
  ];

  const uid = $props.id();
  let recipeId = $state<string | null>(null);
  let chosenTab = $state<Format | null>(null);
  let codeEl = $state<HTMLElement | null>(null);

  let recipe = $derived(recipes.find(r => r.id === (recipeId ?? initial)) ?? recipes[0]);
  let tabs = $derived(FORMATS.filter(f => (f.key === 'env' ? true : recipe?.[f.key] != null)));
  // Switching recipe keeps the tab when the new recipe has it, else its first tab.
  let tab = $derived(tabs.some(t => t.key === chosenTab) ? (chosenTab as Format) : tabs[0]?.key ?? 'env');
  let text = $derived(recipe ? (tab === 'env' ? recipe.env : recipe[tab] ?? '') : '');

  function onTabKey(e: KeyboardEvent, index: number) {
    const last = tabs.length - 1;
    const next = e.key === 'ArrowRight' ? (index === last ? 0 : index + 1)
      : e.key === 'ArrowLeft' ? (index === 0 ? last : index - 1)
      : e.key === 'Home' ? 0
      : e.key === 'End' ? last
      : -1;
    if (next < 0) return;
    e.preventDefault();
    chosenTab = tabs[next].key;
    document.getElementById(`${uid}-tab-${tabs[next].key}`)?.focus();
  }

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      notify('Copied');
    } catch {
      // No clipboard (plain http, or permission refused): select the text for a manual copy.
      if (codeEl) {
        const range = document.createRange();
        range.selectNodeContents(codeEl);
        const selection = window.getSelection();
        selection?.removeAllRanges();
        selection?.addRange(range);
      }
      notify('Press Ctrl+C to copy');
    }
  }
</script>

{#if recipe}
  <div class="mt-3 space-y-3">
    {#if recipes.length > 1}
      <fieldset class="flex flex-wrap gap-2">
        <legend class="sr-only">Where it runs</legend>
        {#each recipes as r (r.id)}
          <label class="choice">
            <input type="radio" name="{uid}-recipe" value={r.id} checked={r.id === recipe.id}
              onchange={() => { recipeId = r.id; }} class="sr-only" />
            <span class="dot" aria-hidden="true"></span>{r.label}
          </label>
        {/each}
      </fieldset>
    {/if}

    <div class="flex items-end justify-between gap-3 border-b border-rule">
      <div role="tablist" aria-label="Recipe format" class="flex gap-0.5">
        {#each tabs as t, i (t.key)}
          {@const selected = t.key === tab}
          <button type="button" role="tab" id="{uid}-tab-{t.key}" aria-selected={selected} aria-controls="{uid}-panel"
            tabindex={selected ? 0 : -1} onclick={() => { chosenTab = t.key; }} onkeydown={(e) => onTabKey(e, i)}
            class="tab relative h-[34px] px-3 text-[0.8125rem] font-semibold cursor-pointer transition-colors
              {selected ? 'text-ink' : 'text-ink-2 hover:text-ink'}">
            {t.label}
            {#if selected}<span class="absolute left-2.5 right-2.5 -bottom-px h-[3px] bg-red rounded-t-[2px]"></span>{/if}
          </button>
        {/each}
      </div>
      <button type="button" onclick={copy} class="btn btn-quiet btn-sm mb-1"><Copy class="w-4 h-4" aria-hidden="true" /> Copy</button>
    </div>

    <div role="tabpanel" id="{uid}-panel" aria-labelledby="{uid}-tab-{tab}" class="space-y-3">
      <pre class="recipe-code"><code bind:this={codeEl}>{text}</code></pre>
      {#if tab === 'env'}
        <p class="text-[0.8125rem] text-ink-3">
          Set these as environment variables: in Helm under <span class="data">controllers.rpodder.containers.main.env</span>,
          in compose in the <span class="data">.env</span> file next to <span class="data">base.yaml</span>.
        </p>
      {/if}
    </div>

    <p class="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-[0.8125rem] text-ink-3">
      <a href={docs} target="_blank" rel="noopener noreferrer"
        class="inline-flex items-center gap-1.5 font-semibold text-ink-2 underline underline-offset-[3px] hover:text-ink">
        <BookOpen class="w-4 h-4" aria-hidden="true" /> Read the docs
      </a>
      <span>{feature === 'plugins'
        ? 'After the restart, enable a plugin in Server settings.'
        : testable ? 'After the restart, press Test on this card.' : 'After the restart, this card turns On.'}</span>
    </p>
  </div>
{/if}

<style>
  .choice {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    height: 2.25rem;
    padding: 0 0.875rem 0 0.625rem;
    border: 1px solid var(--rule-strong);
    border-radius: 6px;
    background: var(--panel);
    font-size: 0.875rem;
    font-weight: 600;
    color: var(--ink-2);
    cursor: pointer;
    transition: border-color 0.15s ease-out, color 0.15s ease-out;
  }
  .choice:hover { color: var(--ink); }
  .choice:has(input:checked) { border-color: var(--ink); color: var(--ink); background: var(--panel-2); }
  .choice:has(input:focus-visible) { outline: 2px solid var(--primary); outline-offset: 2px; }
  .dot {
    width: 0.875rem;
    height: 0.875rem;
    border: 1.5px solid currentColor;
    border-radius: 9999px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .choice:has(input:checked) .dot::after {
    content: '';
    width: 0.375rem;
    height: 0.375rem;
    border-radius: 9999px;
    background: currentColor;
  }
  .tab:focus-visible { outline: 2px solid var(--primary); outline-offset: -2px; border-radius: 4px; }
  .recipe-code {
    margin: 0;
    background: var(--sunk);
    border: 1px solid var(--rule);
    border-radius: 6px;
    padding: 0.75rem 0.875rem;
    font-family: var(--font-mono);
    font-size: 0.78125rem;
    line-height: 1.65;
    color: var(--ink);
    white-space: pre;
    overflow-x: auto;
  }
</style>
