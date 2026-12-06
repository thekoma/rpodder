<script lang="ts">
  import { showNotes, type Block } from '#lib/showNotes.js';

  // Episode notes with their paragraphs and links. Only text and checked http(s) links from the
  // feed reach the page, never its raw HTML: see showNotes.ts.
  // `blocks` takes notes the caller already parsed (it also decides whether to show them);
  // otherwise `raw` is parsed here.
  let { raw, blocks: given, size = 'base', headingLevel = 3 }: {
    raw?: string | null;
    blocks?: Block[];
    size?: 'base' | 'sm';
    headingLevel?: 3 | 4;
  } = $props();

  let blocks = $derived(given ?? showNotes(raw));

  // Consecutive list items render as one list.
  let groups = $derived.by(() => {
    const out: { list: boolean; blocks: Block[] }[] = [];
    for (const block of blocks) {
      const list = block.kind === 'li';
      const last = out.at(-1);
      if (last && last.list && list) last.blocks.push(block);
      else out.push({ list, blocks: [block] });
    }
    return out;
  });
</script>

{#snippet inline(block: Block)}
  {#each block.parts as part, i (i)}
    {#if part.href}
      <a href={part.href} target="_blank" rel="noopener noreferrer nofollow"
        class="text-ink underline underline-offset-[3px] decoration-rule-strong hover:text-primary hover:decoration-current [overflow-wrap:anywhere]">{part.text}</a>
    {:else}{part.text}{/if}
  {/each}
{/snippet}

{#if blocks.length}
  <div class="flex flex-col gap-3 max-w-[70ch] leading-[1.65] {size === 'sm' ? 'text-sm text-ink-2' : 'text-[0.9375rem] text-ink'}">
    {#each groups as group, g (g)}
      {#if group.list}
        <ul class="list-disc pl-5 flex flex-col gap-1">
          {#each group.blocks as block, i (i)}<li>{@render inline(block)}</li>{/each}
        </ul>
      {:else}
        {#each group.blocks as block, i (i)}
          {#if block.kind === 'h'}
            <svelte:element this={`h${headingLevel}`} class="mt-2 text-sm font-bold text-ink">{@render inline(block)}</svelte:element>
          {:else}
            <p>{@render inline(block)}</p>
          {/if}
        {/each}
      {/if}
    {/each}
  </div>
{/if}
