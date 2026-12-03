<script lang="ts">
  import { browser } from '$app/env';
  import { player } from '#lib/player.svelte.js';
  import { effectivePrefs } from '#lib/skipPrefs.svelte.js';
  import { markerBoxes, segmentAt, summary, visibleSegments } from '#lib/segments.js';
  import { cutStates, hoverLabel, keyTarget, valueText } from '#lib/seekBar.js';

  // One bar for the whole player: the thin red line on top of the docked row, or the sheet's fat one.
  let { variant }: { variant: 'bar' | 'sheet' } = $props();

  // From md the docked bar is a control; on phones it is display only (the sheet seeks).
  let wide = $state(false);
  $effect(() => {
    if (!browser) return;
    const mq = matchMedia('(min-width: 768px)');
    wide = mq.matches;
    const on = () => { wide = mq.matches; };
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  });
  let interactive = $derived(variant === 'sheet' || wide);

  let hit = $state<HTMLElement | null>(null);
  let labelWidth = $state(0);
  let dragging = $state(false);
  let dragValue = $state(0);
  let hoverX = $state<number | null>(null);
  let hoverT = $state(0);
  let downX = 0;

  let duration = $derived(player.duration);
  let shown = $derived(dragging ? dragValue : player.position);
  let pct = $derived(duration > 0 ? Math.min(100, Math.max(0, (shown / duration) * 100)) : 0);
  let segs = $derived(visibleSegments(player.analysis, player.mediaDuration));
  let boxes = $derived(markerBoxes(segs, duration));
  let states = $derived(cutStates(segs, {
    skipped: player.skippedIds,
    disarmed: player.disarmed,
    restoredAt: player.restoredAt,
    prefs: effectivePrefs(player.analysis?.podcast_id),
  }));
  let disabled = $derived(player.loading || duration <= 0);
  let summaryText = $derived(summary(segs));

  function cls(i: number): string {
    const st = states[i];
    if (st === 'skipped') return 'cut';
    if (st === 'kept') return 'kept';
    return segs[i].kind === 'ad' ? 'ad' : 'jingle';
  }

  const clamp01 = (v: number) => Math.min(1, Math.max(0, v));

  function timeAt(clientX: number): number {
    if (!hit) return 0;
    const r = hit.getBoundingClientRect();
    return r.width > 0 ? clamp01((clientX - r.left) / r.width) * duration : 0;
  }

  // The skipped cut under the pointer, by pixels: the last one in DOM order wins. A cut's box is
  // widened vertically to the whole hit area, so a thin gap is easy to hit.
  function cutAt(clientX: number, clientY: number): number | null {
    if (!hit) return null;
    const area = hit.getBoundingClientRect();
    if (clientY < area.top || clientY > area.bottom) return null;
    let found: number | null = null;
    for (const el of hit.querySelectorAll<HTMLElement>('.mark.cut')) {
      const r = el.getBoundingClientRect();
      if (clientX >= r.left && clientX <= r.right) found = Number(el.dataset.index);
    }
    return found;
  }

  function onPointerDown(e: PointerEvent) {
    if (disabled || e.button !== 0 || !hit) return;
    hit.setPointerCapture(e.pointerId);
    dragging = true;
    downX = e.clientX;
    dragValue = timeAt(e.clientX);
    hoverX = e.clientX;
    hoverT = dragValue;
  }

  function onPointerMove(e: PointerEvent) {
    if (disabled) return;
    if (dragging) {
      dragValue = timeAt(e.clientX);
      hoverX = e.clientX;
      hoverT = dragValue;
    } else if (e.pointerType === 'mouse' || e.pointerType === 'pen') {
      hoverX = e.clientX;
      hoverT = timeAt(e.clientX);
    }
  }

  function onPointerUp(e: PointerEvent) {
    if (!dragging) return;
    const v = dragValue;
    dragging = false;
    if (Math.abs(e.clientX - downX) <= 4) {
      const i = cutAt(e.clientX, e.clientY);
      if (i !== null) {
        player.playAnyway(segs[i]);
        return;
      }
    }
    player.seek(v);
  }

  function onPointerCancel() {
    dragging = false;
  }

  function onPointerLeave() {
    if (!dragging) hoverX = null;
  }

  function onKeyDown(e: KeyboardEvent) {
    if (disabled) return;
    if (e.key === 'Escape' && dragging) {
      e.preventDefault();
      e.stopPropagation();
      dragging = false;
      return;
    }
    const t = keyTarget(e.key, player.position, duration);
    if (t !== null) {
      e.preventDefault();
      player.seek(t);
    }
  }

  // The label's cut: the one under the pointer, else whatever segment covers that time.
  let labelText = $derived.by(() => {
    if (hoverX === null) return '';
    const h = hit?.getBoundingClientRect();
    const i = h ? cutAt(hoverX, h.top + h.height / 2) : null;
    const idx = i ?? (() => { const s = segmentAt(segs, hoverT); return s ? segs.indexOf(s) : -1; })();
    return idx >= 0 ? hoverLabel(hoverT, segs[idx], states[idx]) : hoverLabel(hoverT, null, null);
  });

  // The label sits above the pointer, kept 8 px inside the viewport.
  let labelLeft = $derived.by(() => {
    if (hoverX === null || !hit) return 0;
    const r = hit.getBoundingClientRect();
    const half = labelWidth / 2;
    const lo = 8 + half;
    const hi = (browser ? window.innerWidth : 1024) - 8 - half;
    return Math.min(Math.max(hoverX, lo), Math.max(lo, hi)) - r.left;
  });
</script>

{#snippet track()}
  <div class="track">
    <div class="fill" style="width: {pct}%"></div>
    {#each boxes as b, i}
      <div class="mark {cls(i)}" data-index={i}
        style="left: min({b.left}%, calc(100% - 6px)); width: {b.width}%"></div>
    {/each}
    <div class="knob" style="left: {pct}%"></div>
  </div>
{/snippet}

{#if interactive}
  <div bind:this={hit} role="slider" tabindex="0"
    aria-label="Seek" aria-valuemin={0} aria-valuemax={Math.floor(duration)} aria-valuenow={Math.floor(shown)}
    aria-valuetext={valueText(shown, duration, segmentAt(segs, shown))}
    aria-disabled={disabled}
    aria-describedby={summaryText ? `seg-summary-${variant}` : undefined}
    class="hit {variant}" class:dragging class:hovering={hoverX !== null} class:disabled
    style="touch-action: none"
    onpointerdown={onPointerDown} onpointermove={onPointerMove} onpointerup={onPointerUp}
    onpointercancel={onPointerCancel} onpointerleave={onPointerLeave} onkeydown={onKeyDown}>
    {@render track()}
    {#if hoverX !== null && !disabled}
      <div bind:clientWidth={labelWidth} class="label data" style="left: {labelLeft}px">{labelText}</div>
    {/if}
  </div>
  {#if summaryText}<span id="seg-summary-{variant}" class="sr-only">{summaryText}</span>{/if}
{:else}
  <div class="display" aria-hidden="true">{@render track()}</div>
{/if}

<style>
  .hit {
    position: relative;
    cursor: pointer;
    outline-offset: 2px;
  }
  .hit.bar {
    position: absolute;
    inset-inline: 0;
    top: -6px;
    height: 1rem;
    z-index: 0;
  }
  /* A finger gets 44 px, all of it above the row's buttons (they start 12 px below the bar's top edge). */
  @media (pointer: coarse) {
    .hit.bar {
      top: -32px;
      height: 2.75rem;
    }
    .hit.bar .track {
      top: 34px;
    }
  }
  .hit.sheet {
    height: 2.75rem;
    width: 100%;
  }
  .hit.disabled {
    cursor: default;
  }
  .display {
    position: absolute;
    inset-inline: 0;
    top: 0;
    height: 4px;
    pointer-events: none;
  }

  .track {
    position: absolute;
    inset-inline: 0;
    top: 50%;
    height: 4px;
    transform: translateY(-50%);
    background: var(--rule);
  }
  .hit.sheet .track {
    height: 8px;
  }
  .hit.bar:hover .track,
  .hit.bar:focus-visible .track,
  .hit.bar.dragging .track {
    height: 8px;
  }
  @media (prefers-reduced-motion: no-preference) {
    .track {
      transition: height 120ms ease-out;
    }
  }

  .fill {
    height: 100%;
    background: var(--red);
  }

  .mark {
    position: absolute;
    top: 0;
    bottom: 0;
    min-width: 6px;
  }
  /* Skipped: a gap in the red line, kept after the toast goes. */
  .mark.cut {
    top: -3px;
    bottom: -3px;
    background: var(--panel);
    border-inline: 2px solid var(--ink);
  }
  .mark.ad {
    background: repeating-linear-gradient(135deg, var(--seg-ad) 0 3px, transparent 3px 6px);
  }
  .mark.jingle {
    background: var(--seg-jingle);
  }
  .mark.kept {
    outline: 1px solid var(--ink-2);
  }

  .knob {
    position: absolute;
    top: 50%;
    width: 20px;
    height: 20px;
    border-radius: 9999px;
    background: var(--panel);
    border: 2px solid var(--red);
    box-shadow: 0 1px 3px rgb(20 30 25 / 0.3);
    transform: translate(-50%, -50%);
    pointer-events: none;
  }
  .display .knob {
    display: none;
  }
  .hit.bar .knob {
    width: 16px;
    height: 16px;
    opacity: 0;
  }
  .hit.bar:hover .knob,
  .hit.bar:focus-visible .knob,
  .hit.bar.dragging .knob {
    opacity: 1;
  }

  .label {
    position: absolute;
    bottom: calc(100% + 4px);
    transform: translateX(-50%);
    white-space: nowrap;
    padding: 0.25rem 0.5rem;
    border-radius: 4px;
    background: var(--ink);
    color: var(--panel);
    pointer-events: none;
  }
</style>
