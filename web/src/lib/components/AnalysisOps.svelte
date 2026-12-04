<!-- The audio analysis card's operations on the Status page: job and segment counts, today's
     downloads, recent errors and reports, and re-analyse / purge by feed URL. Moved from the old
     admin page; its limits live in Server settings. -->
<script lang="ts">
  import { reanalyse, purgeAnalysis, type AnalysisAdmin } from '#lib/api.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { formatClock } from '#lib/format.js';

  let { analysis, onchange }: { analysis: AnalysisAdmin; onchange: () => void } = $props();

  let analysisUrl = $state('');
  let analysisBusy = $state(false);

  const mb = (bytes: number) => Math.round(bytes / (1024 * 1024)).toLocaleString();

  async function analysisAction(kind: 'reanalyse' | 'purge', all: boolean) {
    const url = analysisUrl.trim();
    if (!all && !url) { notifyError('Enter the podcast feed URL first.'); return; }
    const target = all ? 'all podcasts' : 'this podcast';
    if (kind === 'purge' && !confirm(`Purge the audio analysis of ${target}? Fingerprints and segments are deleted.`)) return;
    analysisBusy = true;
    try {
      const n = kind === 'reanalyse' ? await reanalyse(all ? undefined : url) : await purgeAnalysis(all ? undefined : url);
      if (n === null) notifyError(kind === 'reanalyse' ? "Couldn't queue the re-analysis. Check the feed URL." : "Couldn't purge the analysis. Check the feed URL.");
      else notify(kind === 'reanalyse' ? `Queued ${n} episodes for re-analysis` : `Purged the analysis of ${n} episodes`);
    } finally {
      analysisBusy = false;
      onchange();
    }
  }
</script>

<div class="mt-1 pt-3 border-t border-card-rule space-y-3">
  <dl aria-label="Analysis jobs and segments" class="flex flex-wrap gap-x-5 gap-y-1 text-sm">
    {#each [
      ['queued', analysis.queued], ['running', analysis.running], ['done', analysis.done],
      ['failed', analysis.failed], ['unsupported', analysis.unsupported],
      ['intros', analysis.intro], ['outros', analysis.outro], ['ads', analysis.ad], ['other segments', analysis.unknown],
    ] as [name, value] (name)}
      <div class="flex items-baseline gap-1.5">
        <dt class="order-2 text-ink-2">{name}</dt>
        <dd class="order-1 data font-semibold text-brass">{Number(value).toLocaleString()}</dd>
      </div>
    {/each}
  </dl>
  <p class="text-sm text-ink-2">
    Downloaded today: <span class="data">{mb(analysis.bytes_today)} MB</span>
    {#if analysis.daily_cap_bytes !== null}of <span class="data">{mb(analysis.daily_cap_bytes)} MB</span>{:else}(no daily cap){/if}
    · {analysis.workers} {analysis.workers === 1 ? 'worker' : 'workers'}
  </p>

  {#if analysis.recent_errors.length > 0}
    <div>
      <h4 class="text-sm font-semibold mb-1">Recent errors</h4>
      <ul class="text-sm divide-y divide-rule border border-rule rounded-[6px]">
        {#each analysis.recent_errors as e}
          <li class="px-3 py-2 flex flex-wrap items-baseline gap-x-3 gap-y-0.5">
            <span class="font-medium min-w-0 truncate">{e.episode_title}</span>
            <span class="text-ink-2 min-w-0 truncate">{e.podcast_title}</span>
            <span class="data text-danger">{e.reason}</span>
            <span class="data text-ink-3 text-xs">{new Date(e.updated_at).toLocaleString()}</span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  {#if analysis.recent_reports?.length > 0}
    <div>
      <h4 class="text-sm font-semibold mb-1">Recent reports</h4>
      <ul class="text-sm divide-y divide-rule border border-rule rounded-[6px]">
        {#each analysis.recent_reports as r}
          <li class="px-3 py-2 flex flex-wrap items-baseline gap-x-3 gap-y-0.5">
            <span class="font-medium min-w-0 truncate">{r.episode_title}</span>
            <span class="text-ink-2 min-w-0 truncate">{r.podcast_title}</span>
            <span class="data">{r.kind} {formatClock(r.start_ms / 1000)}–{formatClock(r.end_ms / 1000)}</span>
            <span class="data">{r.reports} {r.reports === 1 ? 'report' : 'reports'}</span>
            {#if r.suppressed}<span class="data text-danger">suppressed</span>{/if}
            <span class="data text-ink-3 text-xs">{new Date(r.last_report_at).toLocaleString()}</span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  <div class="space-y-2 max-w-xl">
    <label class="block text-[0.8125rem] font-semibold text-ink-2" for="analysis-url">Podcast feed URL</label>
    <input id="analysis-url" type="url" class="field w-full" placeholder="https://example.com/feed.xml" bind:value={analysisUrl} />
    <div class="flex flex-wrap gap-2">
      <button onclick={() => analysisAction('reanalyse', false)} disabled={analysisBusy} class="btn btn-secondary btn-sm">Re-analyse podcast</button>
      <button onclick={() => analysisAction('reanalyse', true)} disabled={analysisBusy} class="btn btn-secondary btn-sm">Re-analyse all</button>
      <button onclick={() => analysisAction('purge', false)} disabled={analysisBusy} class="btn btn-quiet btn-sm text-danger hover:!bg-danger-soft">Purge podcast</button>
      <button onclick={() => analysisAction('purge', true)} disabled={analysisBusy} class="btn btn-quiet btn-sm text-danger hover:!bg-danger-soft">Purge all</button>
    </div>
  </div>
</div>
