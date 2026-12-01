<script lang="ts">
  import { tick } from 'svelte';
  import { Scissors } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import { player } from '#lib/player.svelte.js';
  import { skipPrefs, setSkipPref, effectivePrefs, loadSkipPrefs } from '#lib/skipPrefs.svelte.js';
  import { eligible } from '#lib/skipScheduler.js';
  import { durationMatches, skipNote, statusLabel, statusLed, visibleSegments } from '#lib/segments.js';
  import { reportSegment, unreportSegment, type Segment } from '#lib/api.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { formatClock } from '#lib/format.js';

  // `suffix` keeps ids unique when the popover exists twice (docked bar and phone sheet).
  let { suffix, align = 'right' }: { suffix: string; align?: 'left' | 'right' } = $props();

  let open = $state(false);
  let root = $state<HTMLElement | null>(null);
  let button = $state<HTMLButtonElement | null>(null);
  let firstToggle = $state<HTMLInputElement | null>(null);
  let panel = $state<HTMLElement | null>(null);

  let segs = $derived(visibleSegments(player.analysis, player.mediaDuration));
  let durOk = $derived(durationMatches(player.mediaDuration, player.analysis?.analysed_duration_ms ?? null));
  let label = $derived(statusLabel(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered));
  let led = $derived(statusLed(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered));
  // The button names the state too, since the LED itself has no words.
  let buttonName = $derived(label ? `Skip settings, ${label.text}` : 'Skip settings');

  const KIND_LABEL: Record<string, string> = { intro: 'Intro', outro: 'Outro', ad: 'Ad', unknown: 'Other' };

  let reporting = $state<string | null>(null);

  function noteFor(s: Segment): string {
    const n = skipNote(s, eligible(s, effectivePrefs()));
    return n ? ` · ${n}` : '';
  }

  async function report(seg: Segment) {
    if (reporting) return;
    reporting = seg.id;
    const undo = !!seg.reported_by_me;
    const ok = undo ? await unreportSegment(seg.id) : await reportSegment(seg.id);
    if (ok) {
      notify(undo ? 'Report withdrawn' : "Thanks, this segment won't be skipped for you");
      await player.refreshAnalysisNow();
    } else {
      notifyError("Couldn't send the report, try again.");
    }
    reporting = null;
  }

  async function toggle() {
    open = !open;
    if (open) {
      // Retries a failed or stale read of the preferences (cached for 60 s once it succeeded).
      if (auth.username) void loadSkipPrefs(auth.username);
      await tick();
      // Disabled toggles cannot take focus, so the panel itself does until they are enabled.
      if (skipPrefs.loaded) firstToggle?.focus(); else panel?.focus();
    }
  }

  function close(returnFocus: boolean) {
    if (!open) return;
    open = false;
    if (returnFocus) button?.focus();
  }

  // Handled on the popover itself, so one Esc closes only the popover, not the sheet or the toast.
  function onKey(e: KeyboardEvent) {
    if (open && e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close(true);
    }
  }

  function onWindowClick(e: MouseEvent) {
    if (open && root && !root.contains(e.target as Node)) close(false);
  }

  function setPref(kind: 'jingles' | 'ads', e: Event) {
    const u = auth.username;
    if (!u) return;
    void setSkipPref(u, kind, (e.currentTarget as HTMLInputElement).checked);
  }
</script>

<svelte:window onclick={onWindowClick} />

<div class="relative inline-flex" bind:this={root} onkeydown={onKey} role="presentation">
  <button bind:this={button} onclick={toggle} aria-label={buttonName} title={label ? `${buttonName}: ${label.title}` : buttonName}
    aria-expanded={open} aria-controls="skip-popover-{suffix}"
    class="btn btn-quiet btn-icon min-w-6 min-h-6 relative">
    <Scissors class="w-5 h-5" />
    {#if led}<span class="status-led status-led-{led}" aria-hidden="true"></span>{/if}
  </button>
  <!-- Always in the DOM, so aria-controls has a target. -->
    <div id="skip-popover-{suffix}" role="group" aria-label="Skip settings" hidden={!open} tabindex="-1" bind:this={panel}
      class="absolute bottom-full mb-2 {align === 'right' ? 'right-0' : 'left-0'} z-[66] w-80 max-w-[calc(100vw-2rem)] p-3 space-y-3 text-left rounded-[6px] border border-rule bg-panel text-ink shadow-[var(--shadow-lift)]">
      <div class="space-y-2">
        <label class="flex items-center gap-2 text-sm cursor-pointer min-h-6">
          <input bind:this={firstToggle} type="checkbox" checked={skipPrefs.jingles} disabled={!skipPrefs.loaded} onchange={e => setPref('jingles', e)} class="w-4 h-4 cursor-pointer" />
          Skip jingles
        </label>
        <label class="flex items-center gap-2 text-sm cursor-pointer min-h-6">
          <input type="checkbox" checked={skipPrefs.ads} disabled={!skipPrefs.loaded} onchange={e => setPref('ads', e)} class="w-4 h-4 cursor-pointer" />
          Skip ads
        </label>
      </div>

      {#if !skipPrefs.loaded}
        <p class="text-xs text-ink-2">{skipPrefs.failed ? "Couldn't load skip settings." : 'Loading skip settings…'}</p>
      {/if}

      {#if label}
        <p class="text-xs text-ink-2 flex items-center gap-1.5" title={label.title}>
          {#if led}<span class="status-led status-led-inline status-led-{led}" aria-hidden="true"></span>{/if}
          <span>{label.text}</span>
        </p>
      {/if}

      {#if player.lastSkip}
        {@const last = player.lastSkip}
        {@const len = last.chain.reduce((n, s) => n + (s.end_ms - s.start_ms) / 1000, 0)}
        <p class="text-sm flex items-center gap-2 flex-wrap">
          <span>Last skip: {KIND_LABEL[last.chain[0].kind]} {formatClock(len)}</span>
          <button onclick={() => player.undoSkip()} class="btn btn-secondary btn-sm min-w-6 min-h-6">Undo</button>
        </p>
      {/if}

      {#if segs.length > 0}
        <ul class="text-sm divide-y divide-rule border border-rule rounded-[6px]" aria-label="Segments in this episode">
          {#each segs as s (s.id)}
            <li class="px-2 py-1.5 flex items-center gap-2 flex-wrap">
              <span class="data text-xs">{formatClock(s.start_ms / 1000)}–{formatClock(s.end_ms / 1000)}</span>
              <span class="flex-1 min-w-0">{KIND_LABEL[s.kind]}{noteFor(s)}</span>
              <button onclick={() => player.playAnyway(s)} class="btn btn-quiet btn-sm min-w-6 min-h-6">Play anyway</button>
              {#if s.kind !== 'unknown' && s.reportable !== false}
                <button onclick={() => report(s)} disabled={reporting !== null} class="btn btn-quiet btn-sm min-w-6 min-h-6">
                  {s.reported_by_me ? 'Undo report' : "Don't skip this"}
                </button>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
</div>
