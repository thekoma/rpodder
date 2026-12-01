<script lang="ts">
  import { player } from '#lib/player.svelte.js';
  import { formatClock } from '#lib/format.js';

  const SHOW_MS = 8000;

  let hovered = $state(false);
  let focused = $state(false);
  let holding = $derived(hovered || focused);

  let timer: ReturnType<typeof setTimeout> | null = null;
  let remaining = SHOW_MS;
  let startedAt = 0;
  let lastId = 0;
  let box = $state<HTMLElement | null>(null);
  let prevFocus: HTMLElement | null = null;
  let restoreFocus = false;

  // Whatever clears the toast (Undo, Esc, the timer, close(), another episode), focus that was
  // inside it goes back to where it came from. The check runs before the DOM update removes it.
  $effect.pre(() => {
    if (player.toast) return;
    restoreFocus = !!box && box.contains(document.activeElement);
  });

  // The countdown restarts for each new toast and pauses while the toast is hovered or focused.
  $effect(() => {
    const t = player.toast;
    const hold = holding;
    if (timer) { clearTimeout(timer); timer = null; }
    if (!t) {
      lastId = 0; remaining = SHOW_MS; hovered = false; focused = false;
      if (restoreFocus) {
        restoreFocus = false;
        if (prevFocus && prevFocus.isConnected) prevFocus.focus();
      }
      prevFocus = null;
      return;
    }
    if (t.id !== lastId) { lastId = t.id; remaining = SHOW_MS; }
    if (hold) return;
    startedAt = Date.now();
    timer = setTimeout(() => { dismiss(); }, remaining);
    return () => {
      if (timer) { clearTimeout(timer); timer = null; remaining = Math.max(0, remaining - (Date.now() - startedAt)); }
    };
  });

  const KIND: Record<string, string> = { intro: 'intro', outro: 'outro', ad: 'ad', unknown: 'segment' };

  let text = $derived.by(() => {
    const t = player.toast;
    if (!t) return '';
    const kind = KIND[t.chain[0].kind] ?? 'segment';
    const total = t.chain.reduce((n, s) => n + (s.end_ms - s.start_ms) / 1000, 0);
    return t.finished ? `Skipped ${kind} · Episode finished` : `Skipped ${kind} · ${formatClock(total)}`;
  });

  function dismiss() {
    player.dismissToast();
  }

  function onFocusIn(e: FocusEvent) {
    focused = true;
    const from = e.relatedTarget;
    // Only focus arriving from outside the toast counts; anything else forgets the old target.
    if (!(box && from instanceof Node && box.contains(from))) {
      prevFocus = from instanceof HTMLElement ? from : null;
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    if (player.toast && e.key === 'Escape') dismiss();
  }
</script>

<svelte:window onkeydown={onKey} />

<!-- Always in the page, so assistive tech registers the live region before the first skip. -->
<div role="status" aria-live="polite"
  class="fixed z-[65] inset-x-0 px-4 flex justify-center pointer-events-none
    bottom-[calc(3.5rem+4rem+env(safe-area-inset-bottom)+0.75rem)] md:bottom-[calc(4.5rem+0.75rem)]">
  {#if player.toast}
    <div class="pointer-events-auto flex items-center gap-2 pl-3 pr-1.5 py-1.5 rounded-[6px] border border-rule bg-panel shadow-[var(--shadow-lift)] text-sm"
      role="presentation" bind:this={box}
      onmouseenter={() => { hovered = true; }} onmouseleave={() => { hovered = false; }}
      onfocusin={onFocusIn} onfocusout={() => { focused = false; }}>
      <span>{text}</span>
      <button onclick={() => player.undoSkip()} class="btn btn-secondary btn-sm min-w-6 min-h-6">Undo</button>
    </div>
  {/if}
</div>
