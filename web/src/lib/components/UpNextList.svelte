<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { GripVertical } from '@lucide/svelte';
  import type { UpNextItem } from '#lib/api.js';
  import { player } from '#lib/player.svelte.js';
  import { normalizeUrl } from '#lib/playerLogic.js';
  import { readAll } from '#lib/positions.js';
  import { formatClock, plural } from '#lib/format.js';
  import { episodeLink } from '#lib/episodeLink.js';
  import { clearAllUpNext, moveUpNext, reloadUpNext, removeUpNext, upNext } from '#lib/upNext.svelte.js';
  import {
    dropIndex, itemLabel, labelText, movedMessage, resumeInfo, toPlayerEpisode, totalSeconds,
  } from '#lib/upNextLogic.js';
  import Cover from './Cover.svelte';
  import EpisodeMenu from './EpisodeMenu.svelte';

  // `idPrefix` is the tablist's, so focus can go back to the Up next tab.
  // `onOpen` runs when a title link is followed: the phone sheet closes itself with it.
  let { username, idPrefix, onOpen }: { username: string; idPrefix: string; onOpen?: () => void } = $props();

  const hintId = $props.id();

  let items = $derived(upNext.items);
  let n = $derived(items.length);
  let total = $derived(totalSeconds(items));
  let anyAnalysis = $derived(items.some((item) => item.analysis));
  // Read once per render of the list (and again after each reload), not once per item.
  let positions = $derived.by(() => {
    void upNext.items;
    return readAll(username);
  });
  let playingKey = $derived(player.episode ? normalizeUrl(player.episode.url) : null);

  // A refresh point: the tab became visible, so the analysis labels are read again. Skipped while the
  // first load runs, and when this copy is hidden (the docked panel below 1024 px, or the sheet above).
  let root = $state<HTMLDivElement | null>(null);
  $effect(() => {
    if (!root) return;
    const visible = root.checkVisibility?.() ?? true;
    untrack(() => {
      if (visible && upNext.state === 'ready') void reloadUpNext();
    });
  });

  // --- live region ---
  let message = $state('');
  function announce(text: string) {
    message = '';
    void tick().then(() => { message = text; });
  }

  // --- focus ---
  let listEl = $state<HTMLOListElement | null>(null);
  function gripAt(index: number): HTMLButtonElement | null {
    return listEl?.querySelectorAll<HTMLButtonElement>('[data-grip]')[index] ?? null;
  }
  function gripFor(id: string): HTMLButtonElement | null {
    return listEl?.querySelector<HTMLButtonElement>(`[data-grip="${CSS.escape(id)}"]`) ?? null;
  }
  function focusTab() {
    document.getElementById(`${idPrefix}-tab-upnext`)?.focus();
  }

  // --- drag (pointer and keyboard) ---
  interface Drag {
    mode: 'pointer' | 'keyboard';
    id: string;
    from: number;
    to: number;
    heights: number[];
    startY: number;
    dy: number;
  }
  let drag = $state<Drag | null>(null);
  // Vertical midpoints of the items other than the lifted one, measured once at lift.
  let mids: number[] = [];

  function lift(index: number, mode: Drag['mode'], startY = 0): void {
    const rows = listEl ? [...listEl.querySelectorAll<HTMLLIElement>(':scope > li')] : [];
    const rects = rows.map((row) => row.getBoundingClientRect());
    if (rects.length !== n) return;
    mids = rects.filter((_, j) => j !== index).map((r) => r.top + r.height / 2);
    drag = { mode, id: items[index].episode_id, from: index, to: index, heights: rects.map((r) => r.height), startY, dy: 0 };
    announce(`Lifted ${items[index].title}, position ${index + 1} of ${n}`);
  }

  function finish(commit: boolean): void {
    const d = drag;
    drag = null;
    mids = [];
    if (!d) return;
    // The list can change under a drag (an auto-advance, a reload): `from` and `to` then point at
    // other items, so nothing moves.
    const now = items.findIndex((item) => item.episode_id === d.id);
    const unchanged = now === d.from && n === d.heights.length;
    if (commit && unchanged && d.to !== d.from) {
      void moveUpNext(d.from, d.to);
      announce(movedMessage(d.to + 1, n));
      // A keyed item keeps its node, but moving the node can drop the focus.
      void tick().then(() => gripFor(d.id)?.focus());
    } else if (now >= 0) {
      announce(`Back at position ${now + 1} of ${n}`);
    } else {
      announce('Up next changed, nothing moved');
    }
  }

  function sum(from: number, to: number, heights: number[]): number {
    let s = 0;
    for (let j = from; j <= to; j++) s += heights[j] ?? 0;
    return s;
  }

  // Where each item is drawn while one is lifted: the lifted one follows the pointer (or its preview
  // place), the ones between `from` and `to` make room for it.
  function offset(index: number, d: Drag | null): number {
    if (!d) return 0;
    const { from, to, heights } = d;
    if (index === from) {
      if (d.mode === 'pointer') return d.dy;
      return to > from ? sum(from + 1, to, heights) : -sum(to, from - 1, heights);
    }
    if (from < index && index <= to) return -heights[from];
    if (to <= index && index < from) return heights[from];
    return 0;
  }

  function onPointerDown(e: PointerEvent, index: number) {
    if (e.button !== 0 || drag) return;
    const grip = e.currentTarget as HTMLButtonElement;
    grip.setPointerCapture(e.pointerId);
    // No text selection or mouse events while dragging; focus the grip so Escape reaches it.
    e.preventDefault();
    grip.focus();
    lift(index, 'pointer', e.clientY);
  }

  function onPointerMove(e: PointerEvent) {
    if (drag?.mode !== 'pointer') return;
    drag.dy = e.clientY - drag.startY;
    drag.to = dropIndex(mids, e.clientY);
  }

  function onPointerEnd(commit: boolean) {
    if (drag?.mode === 'pointer') finish(commit);
  }

  function onGripKey(e: KeyboardEvent, index: number) {
    if (e.key === ' ' || e.key === 'Enter') {
      e.preventDefault();
      if (!drag) lift(index, 'keyboard');
      else if (drag.mode === 'keyboard') finish(true);
      return;
    }
    if (!drag) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      finish(false);
      return;
    }
    if (drag.mode !== 'keyboard' || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return;
    e.preventDefault();
    const to = Math.max(0, Math.min(n - 1, drag.to + (e.key === 'ArrowUp' ? -1 : 1)));
    if (to === drag.to) return;
    drag.to = to;
    announce(`Position ${to + 1} of ${n}`);
  }

  function onGripBlur() {
    if (drag?.mode === 'keyboard') finish(false);
  }

  // --- menu actions ---
  function move(from: number, to: number) {
    void moveUpNext(from, to);
    announce(movedMessage(to + 1, n));
  }

  async function remove(item: UpNextItem, index: number) {
    void removeUpNext(item.episode_id);
    announce(`Removed ${item.title}`);
    await tick();
    const next = gripAt(index) ?? gripAt(upNext.items.length - 1);
    if (next) next.focus();
    else focusTab();
  }

  function clear() {
    if (!confirm(`Clear all ${plural(n, 'episode')} from Up next?`)) return;
    void clearAllUpNext();
    announce('Up next cleared');
    focusTab();
  }

  function menuFor(item: UpNextItem, index: number) {
    const ep = toPlayerEpisode(item);
    return [
      { label: 'Play now', disabled: !ep, onSelect: () => { if (ep) void player.play(username, ep); } },
      { label: 'Play next', disabled: index === 0, onSelect: () => move(index, 0) },
      { label: 'Move up', disabled: index === 0, onSelect: () => move(index, index - 1) },
      { label: 'Move down', disabled: index === n - 1, onSelect: () => move(index, index + 1) },
      { label: 'Remove', onSelect: () => void remove(item, index) },
    ];
  }
</script>

<div bind:this={root}>
<div role="status" aria-live="polite" class="sr-only">{message}</div>

{#if upNext.state === 'error'}
  <div class="p-5 text-sm text-ink-2 space-y-3">
    <p>Couldn't load Up next.</p>
    <button type="button" onclick={() => void reloadUpNext()} class="btn btn-quiet btn-sm">Retry</button>
  </div>
{:else if upNext.state !== 'ready'}
  <p class="p-5 text-sm text-ink-2">Loading Up next…</p>
{:else}
  {#if n === 0}
    <p class="p-5 text-sm text-ink-2">Nothing in Up next yet.</p>
  {:else}
    <div class="flex items-center justify-between px-5 pt-3 pb-1.5">
      <span class="data text-xs font-semibold text-brass">
        {plural(n, 'episode')}{#if total > 0}&nbsp;· {formatClock(total)}{/if}
      </span>
      <button type="button" onclick={clear}
        class="text-[0.8125rem] text-ink-2 underline underline-offset-2 hover:text-ink cursor-pointer">Clear</button>
    </div>

    <span id="{hintId}-drag" class="sr-only">Space to lift, arrows to move, Space to drop, Escape to cancel</span>
    <ol aria-label="Up next" bind:this={listEl} class="list-none m-0 pl-1 pr-2 pb-2">
      {#each items as item, i (item.episode_id)}
        {@const lifted = drag?.id === item.episode_id}
        {@const label = itemLabel(item, i)}
        {@const resume = resumeInfo(positions[normalizeUrl(item.episode_url)] ?? null, item.duration)}
        {@const inPlayer = playingKey === normalizeUrl(item.episode_url)}
        {@const href = episodeLink(item.podcast_url, item.episode_url)}
        <li style:transform={drag ? `translateY(${offset(i, drag)}px)` : undefined}
          class="relative flex items-center gap-2 px-1 py-2 border-b border-rule
            {lifted ? 'z-10 bg-sunk shadow-[var(--shadow)] rounded-md' : ''}
            {lifted && drag?.mode === 'pointer' ? '' : 'transition-transform duration-150 ease-out motion-reduce:transition-none'}">
          <button type="button" data-grip={item.episode_id}
            aria-label="Move: {item.title}, position {i + 1} of {n}" aria-describedby="{hintId}-drag"
            onpointerdown={(e) => onPointerDown(e, i)} onpointermove={onPointerMove}
            onpointerup={() => onPointerEnd(true)} onpointercancel={() => onPointerEnd(false)}
            onlostpointercapture={() => onPointerEnd(false)}
            onkeydown={(e) => onGripKey(e, i)} onblur={onGripBlur}
            class="w-6 h-11 shrink-0 flex items-center justify-center rounded-[4px] touch-none
              {lifted ? 'cursor-grabbing text-ink' : 'cursor-grab text-ink-3 hover:text-ink-2'}">
            <GripVertical class="w-4 h-4" aria-hidden="true" />
          </button>
          <Cover src={item.podcast_logo_url} title={item.podcast_title} size="list" />
          <div class="flex-1 min-w-0">
            {#if href}
              <a {href} title={item.title} onclick={() => onOpen?.()}
                class="block text-sm font-semibold leading-[1.3] line-clamp-2 hover:underline underline-offset-[3px]">{item.title}</a>
            {:else}
              <p class="text-sm font-semibold leading-[1.3] line-clamp-2" title={item.title}>{item.title}</p>
            {/if}
            <p class="mt-[3px] flex items-center gap-x-2 flex-wrap text-xs text-ink-3">
              {#if inPlayer}<span class="font-semibold text-ink-2">in the player</span>{/if}
              <span class="truncate min-w-0">{item.podcast_title}</span>
              {#if resume}
                <span class="data whitespace-nowrap">resume {formatClock(resume.at)}</span>
              {:else if item.duration}
                <span class="data whitespace-nowrap">{formatClock(item.duration)}</span>
              {/if}
              {#if label?.kind === 'cuts'}
                <span class="inline-flex items-center gap-[5px] text-success whitespace-nowrap">
                  <span class="w-[7px] h-[7px] rounded-full bg-success" aria-hidden="true"></span>{labelText(label)}
                </span>
              {:else if label?.kind === 'analysing'}
                <span class="inline-flex items-center gap-[5px] text-ink-2 whitespace-nowrap">
                  <span class="w-[7px] h-[7px] rounded-full border-[1.5px] border-ink-2" aria-hidden="true"></span>{labelText(label)}
                </span>
              {:else if label}
                <span class="whitespace-nowrap">{labelText(label)}</span>
              {/if}
            </p>
            {#if resume?.fraction != null}
              <div class="h-[3px] mt-1.5 bg-rule" aria-hidden="true">
                <div class="h-full bg-red" style:width="{resume.fraction * 100}%"></div>
              </div>
            {/if}
          </div>
          <EpisodeMenu label="More for {item.title}" items={menuFor(item, i)} up={i >= Math.max(2, n - 2)} />
        </li>
      {/each}
    </ol>
  {/if}

  <p class="mx-5 mt-3 mb-5 px-3.5 py-3 border border-rule rounded-md bg-sunk text-[0.8125rem] leading-normal text-ink-2">
    When this episode ends, the first one starts and leaves the list.{#if anyAnalysis}{' '}The first three are analysed
      ahead, so their cuts are ready.{/if}
    Add episodes from any episode menu: <strong class="text-ink">Play next</strong> or
    <strong class="text-ink">Add to Up next</strong>.
  </p>
{/if}
</div>
