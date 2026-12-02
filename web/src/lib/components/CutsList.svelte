<script lang="ts">
  import { Flag } from '@lucide/svelte';
  import { player } from '#lib/player.svelte.js';
  import { effectivePrefs } from '#lib/skipPrefs.svelte.js';
  import { durationMatches, statusLabel, statusLed, visibleSegments } from '#lib/segments.js';
  import { cutLength, cutStates, kindName } from '#lib/seekBar.js';
  import { formatClock } from '#lib/format.js';
  import { reportSegment, unreportSegment, type Segment } from '#lib/api.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';

  let segs = $derived(visibleSegments(player.analysis, player.mediaDuration));
  let durOk = $derived(durationMatches(player.mediaDuration, player.analysis?.analysed_duration_ms ?? null));
  let label = $derived(statusLabel(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered));
  let led = $derived(statusLed(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered));
  let done = $derived(player.analysis?.status === 'done');
  let states = $derived(cutStates(segs, {
    skipped: player.skippedIds,
    disarmed: player.disarmed,
    restoredAt: player.restoredAt,
    prefs: effectivePrefs(),
  }));
  // Every cut that shows as skipped counts, whether the player skipped it or it was derived after a reload.
  let skippedCuts = $derived(segs.filter((_, i) => states[i] === 'skipped'));
  let saved = $derived(skippedCuts.reduce((n, s) => n + (s.end_ms - s.start_ms) / 1000, 0));

  // Unique per instance: the panel and the sheet can both exist.
  const headingId = `cuts-heading-${Math.random().toString(36).slice(2, 8)}`;

  let reporting = $state<string | null>(null);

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
</script>

<section aria-labelledby={headingId} class="space-y-2">
  <div class="flex items-baseline justify-between gap-3">
    <h3 id={headingId} class="text-base font-bold">Cuts</h3>
    {#if skippedCuts.length > 0}
      <span class="text-sm text-brass data">{skippedCuts.length} skipped · {formatClock(saved)} saved</span>
    {:else if !done && label}
      <span class="text-xs text-ink-2 flex items-center gap-1.5" title={label.title}>
        {#if led}<span class="status-led status-led-inline status-led-{led}" aria-hidden="true"></span>{/if}
        <span>{label.text}</span>
      </span>
    {:else if done && segs.length === 0}
      <span class="text-sm text-ink-2">No cuts found</span>
    {/if}
  </div>

  {#if segs.length > 0}
    <ol class="divide-y divide-rule border border-rule rounded-[6px]">
      {#each segs as s, i (s.id)}
        {@const st = states[i]}
        <!-- One line per cut: time, kind and length, state, then the actions. -->
        <li class="pl-3 pr-1 min-h-11 grid grid-cols-[3.5rem_minmax(0,1fr)_auto_auto] items-center gap-x-2">
          <span class="data text-xs">{formatClock(s.start_ms / 1000)}</span>
          <span class="flex items-baseline gap-1.5 min-w-0 text-sm">
            <span class="truncate">{kindName(s.kind)}</span>
            <span class="data text-xs text-ink-2 whitespace-nowrap shrink-0">{cutLength(s)}</span>
          </span>
          {#if st === 'skipped'}
            <span class="stamp text-success whitespace-nowrap">Skipped</span>
          {:else}
            <span class="text-xs text-ink-2 whitespace-nowrap">{st === 'will-skip' ? 'will skip' : s.suppressed || s.reported_by_me ? 'kept (reported)' : 'kept'}</span>
          {/if}
          <span class="flex items-center">
            <button onclick={() => player.playAnyway(s)} class="btn btn-quiet btn-sm min-w-6 min-h-6">{st === 'skipped' ? 'Replay' : 'Play'}</button>
            {#if s.kind !== 'unknown' && s.reportable !== false}
              {@const reported = !!s.reported_by_me}
              {@const action = reported ? 'Undo report' : "Don't skip this"}
              <button onclick={() => report(s)} disabled={reporting !== null} aria-label={action} title={action}
                aria-pressed={reported} class="btn btn-quiet btn-icon w-11 h-11 {reported ? 'text-danger' : ''}">
                <Flag class="w-4 h-4" fill={reported ? 'currentColor' : 'none'} />
              </button>
            {:else}
              <span class="w-11 h-11" aria-hidden="true"></span>
            {/if}
          </span>
        </li>
      {/each}
    </ol>
  {/if}
</section>
