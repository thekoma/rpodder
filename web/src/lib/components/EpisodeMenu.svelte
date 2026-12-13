<script lang="ts">
  import { tick } from 'svelte';
  import { Ellipsis } from '@lucide/svelte';

  interface Item { label: string; disabled?: boolean; onSelect: () => void }

  // A disclosure, not an ARIA menu: the panel is a group of ordinary buttons reached with Tab.
  // `up` opens the panel above the trigger, for rows near the bottom of a scrolling list.
  // `large` gives the trigger a 44 px target on phones, next to full-size buttons (the episode page).
  let { label, items, up = false, large = false }: { label: string; items: Item[]; up?: boolean; large?: boolean } = $props();

  // Unique per instance: the page shows one menu per episode row.
  const uid = $props.id();
  const id = `episode-menu-${uid}`;

  let open = $state(false);
  let root = $state<HTMLElement | null>(null);
  let trigger = $state<HTMLButtonElement | null>(null);
  let panel = $state<HTMLElement | null>(null);

  async function toggle() {
    open = !open;
    if (open) {
      await tick();
      panel?.querySelector<HTMLButtonElement>('button')?.focus();
    }
  }

  function close(returnFocus: boolean) {
    if (!open) return;
    open = false;
    if (returnFocus) trigger?.focus();
  }

  function onKey(e: KeyboardEvent) {
    if (open && e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close(true);
    }
  }

  // Tab (or a click) leaving the group closes it without stealing focus back.
  function onFocusOut(e: FocusEvent) {
    const to = e.relatedTarget;
    if (open && to instanceof Node && root && !root.contains(to)) close(false);
  }

  function onWindowClick(e: MouseEvent) {
    if (open && root && !root.contains(e.target as Node)) close(false);
  }

  function select(item: Item) {
    if (item.disabled) return;
    close(true);
    item.onSelect();
  }
</script>

<svelte:window onclick={onWindowClick} />

<div class="relative inline-flex" bind:this={root} onkeydown={onKey} onfocusout={onFocusOut} role="presentation">
  <button bind:this={trigger} onclick={toggle} aria-label={label} title={label}
    aria-expanded={open} aria-controls={id}
    class="btn btn-quiet btn-sm btn-icon {large ? 'max-sm:h-11 max-sm:w-11' : ''}">
    <Ellipsis class="w-4 h-4" />
  </button>
  <!-- Always in the DOM, so aria-controls has a target. -->
  <div {id} role="group" aria-label={label} hidden={!open} bind:this={panel}
    class="absolute right-0 {up ? 'bottom-full mb-1' : 'top-full mt-1'} z-20 min-w-56 max-w-[calc(100vw-2rem)] p-1 flex flex-col rounded-[6px] border border-rule bg-panel text-ink shadow-[var(--shadow-lift)]">
    {#each items as item (item.label)}
      <button type="button" onclick={() => select(item)} aria-disabled={item.disabled ? 'true' : undefined}
        class="text-left text-sm px-2.5 min-h-8 rounded-[4px] hover:bg-panel-2 focus-visible:bg-panel-2 {item.disabled ? 'text-ink-3 cursor-default' : 'cursor-pointer'}">
        {item.label}
      </button>
    {/each}
  </div>
</div>
