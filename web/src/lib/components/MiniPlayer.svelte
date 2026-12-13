<script lang="ts">
  import { tick } from 'svelte';
  import { browser } from '$app/env';
  import {
    Play, Pause, RotateCcw, RotateCw, X, ChevronDown, Download, CircleAlert, Volume1, Volume2, VolumeX, PanelRight,
    ListOrdered,
  } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import { player } from '#lib/player.svelte.js';
  import { isSafeMediaUrl } from '#lib/playerLogic.js';
  import { formatClock } from '#lib/format.js';
  import { episodeLink } from '#lib/episodeLink.js';
  import { segmentsApply, statusLabel, statusLed } from '#lib/segments.js';
  import { cacheErrorText, progressPercent, progressText } from '#lib/cacheLogic.js';
  import { spaceToggles } from '#lib/seekBar.js';
  import { nowPlaying, setNowPlayingOpen } from '#lib/nowPlaying.svelte.js';
  import Cover from './Cover.svelte';
  import SeekBar from './SeekBar.svelte';
  import CutsList from './CutsList.svelte';
  import EpisodeDetails from './EpisodeDetails.svelte';
  import SkipPopover from './SkipPopover.svelte';
  import UpNextTabs from './UpNextTabs.svelte';
  import UpNextList from './UpNextList.svelte';
  import { upNext } from '#lib/upNext.svelte.js';
  import { sameUser } from '#lib/playerLogic.js';
  import { effectivePrefs } from '#lib/skipPrefs.svelte.js';
  import { eligible } from '#lib/skipScheduler.js';

  const RATES = [1, 1.25, 1.5, 2];

  let expanded = $state(false);
  let remaining = $derived(Math.max(0, player.duration - player.position));

  let durOk = $derived(segmentsApply(player.analysis, player.mediaDuration));
  // The server is downloading the episode into its cache: a ring replaces the play button.
  let prepPct = $derived(player.preparing ? progressPercent(player.preparing) : null);
  let prepText = $derived(player.preparing ? progressText(player.preparing) : '');
  const PREP_FAILED = "Couldn't prepare the episode";
  let label = $derived(statusLabel(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered));
  let led = $derived(statusLed(player.analysis, durOk, player.analysisPollingStopped, player.copyUnanswered));
  // A stale offer disappears as soon as the preferences make it ineligible.
  let offer = $derived(
    player.skipOffer && eligible(player.skipOffer, effectivePrefs(player.analysis?.podcast_id)) ? player.skipOffer : null,
  );
  let offerLabel = $derived(offer ? `Skip ${offer.kind === 'unknown' ? 'segment' : offer.kind}` : '');

  // Collapse the sheet whenever the player goes away.
  $effect(() => {
    if (!player.episode) expanded = false;
  });

  // From 1024 px the docked panel takes over from the sheet, so growing past it closes the sheet.
  let large = $state(false);
  $effect(() => {
    if (!browser) return;
    const mq = matchMedia('(min-width: 1024px)');
    large = mq.matches;
    const on = () => {
      large = mq.matches;
      if (large) expanded = false;
    };
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  });

  // From lg the toggle opens the side panel; between md and lg it opens the sheet.
  function togglePanel() {
    if (large) setNowPlayingOpen(!nowPlaying.open);
    else expanded = true;
  }

  // The Up next button: the panel (wide) or the sheet (narrow) on the Up next tab, or closed again.
  let sheetTabs = $state<HTMLElement | null>(null);
  async function showUpNext() {
    const onTab = nowPlaying.tab === 'upnext';
    nowPlaying.tab = 'upnext';
    if (large) {
      setNowPlayingOpen(!(nowPlaying.open && onTab));
      return;
    }
    expanded = !(expanded && onTab);
    // The sheet's tabs sit below the controls: bring the list into view.
    if (expanded) {
      await tick();
      sheetTabs?.scrollIntoView({ block: 'start' });
    }
  }
  let upNextShown = $derived(upNext.state === 'ready' && sameUser(upNext.owner, auth.username));
  let upNextOpen = $derived(nowPlaying.tab === 'upnext' && (large ? nowPlaying.open : expanded));
  let upNextCount = $derived(upNext.items.length);

  let silent = $derived(player.muted || player.volume === 0);
  let volumeLabel = $derived(silent ? 'Unmute' : 'Mute');

  function onVolume(e: Event) {
    player.setVolume(Number((e.currentTarget as HTMLInputElement).value));
  }

  function nextRate() {
    const i = RATES.indexOf(player.rate);
    player.setRate(RATES[(i + 1) % RATES.length]);
  }

  function onKey(e: KeyboardEvent) {
    if (!e.defaultPrevented && expanded && e.key === 'Escape') expanded = false;
    // Space resumes or pauses only when nothing has focus: a focused control keeps its own Space.
    if (player.episode && !player.error && spaceToggles({
      key: e.key, repeat: e.repeat, isComposing: e.isComposing, ctrlKey: e.ctrlKey, metaKey: e.metaKey,
      altKey: e.altKey, shiftKey: e.shiftKey,
      targetIsPage: e.target === document.body || e.target === document.documentElement,
    })) {
      e.preventDefault();
      player.toggle();
    }
  }

  function errorText(code: string): string {
    return code === 'secure-version-failed'
      ? "Couldn't load a secure (https) copy of this episode; it may only exist over plain HTTP."
      : "This episode can't be played here.";
  }
</script>

<svelte:window onkeydown={onKey} />

<!-- The cache's download in place of the play button: determinate with a total, else spinning. -->
{#snippet prepRing(size: string)}
  <span role="progressbar" aria-label="Preparing the episode" aria-valuetext={prepText}
    aria-valuemin={prepPct !== null ? 0 : undefined} aria-valuemax={prepPct !== null ? 100 : undefined}
    aria-valuenow={prepPct ?? undefined}
    class="{size} shrink-0 rounded-full text-primary">
    <svg viewBox="0 0 40 40" class="w-full h-full -rotate-90 {prepPct === null ? 'animate-spin' : ''}" aria-hidden="true">
      <circle cx="20" cy="20" r="17" fill="none" stroke-width="3" class="stroke-rule-strong" />
      <circle cx="20" cy="20" r="17" fill="none" stroke-width="3" stroke-linecap="round" pathLength="100"
        stroke-dasharray="{prepPct ?? 25} 100" class="stroke-current transition-[stroke-dasharray] duration-200 ease-out" />
    </svg>
  </span>
{/snippet}

{#if auth.loggedIn && player.episode}
  {@const ep = player.episode}
  {@const epHref = episodeLink(ep.podcastUrl, ep.url)}

  <!-- Announces the manual skip button when it appears. -->
  <div role="status" aria-live="polite" class="sr-only">{offer ? `${offerLabel} available` : ''}</div>
  <!-- The cache's state, once when it starts preparing and once if it fails. -->
  <div role="status" aria-live="polite" class="sr-only">
    {player.cacheError ? `${PREP_FAILED}. ${cacheErrorText(player.cacheError)}` : (player.preparing ? 'Preparing the episode' : '')}
  </div>

  <!-- Docked bar: above the phone tab bar, at the bottom on desktop -->
  <section aria-label="Player"
    class="fixed inset-x-0 z-40 bottom-[calc(3.5rem+env(safe-area-inset-bottom))] md:bottom-0 bg-panel border-t border-rule shadow-[var(--shadow)]">
    <!-- The analysis state in words, for screen readers; sighted users get the LED on the skip button. -->
    <span class="sr-only" aria-live="polite">{label?.text ?? ''}</span>
    <SeekBar variant="bar" />

    <div class="max-w-6xl mx-auto px-3 md:px-4 h-16 md:h-[4.5rem] flex items-center gap-3 md:gap-4">
      <!-- Episode: tapping opens the full sheet on phones -->
      <button onclick={() => { expanded = true; }} aria-label="Open player"
        class="md:hidden flex items-center gap-3 min-w-0 flex-1 text-left cursor-pointer">
        <!-- Phones show no skip button in the docked bar, so the status LED sits on the cover. -->
        <span class="relative shrink-0">
          <Cover src={ep.imageUrl} title={ep.podcastTitle} size="xs" />
          {#if led}<span class="status-led status-led-corner status-led-{led}" aria-hidden="true"></span>{/if}
        </span>
        <span class="min-w-0">
          <span class="block text-sm font-semibold truncate">{ep.title}</span>
          {#if player.preparing}
            <span class="block text-xs text-ink-2 truncate" aria-hidden="true">{prepText}</span>
          {:else if player.cacheError}
            <span class="block text-xs text-danger truncate">{PREP_FAILED}</span>
          {:else}
            <span class="block text-xs text-ink-2 truncate">{ep.podcastTitle}</span>
          {/if}
        </span>
      </button>
      <div class="hidden md:flex items-center gap-3 min-w-0 flex-1">
        <Cover src={ep.imageUrl} title={ep.podcastTitle} size="sm" />
        <div class="min-w-0">
          {#if epHref}
            <a href={epHref} title={ep.title}
              class="block text-sm font-semibold truncate hover:underline underline-offset-[3px]">{ep.title}</a>
          {:else}
            <p class="text-sm font-semibold truncate" title={ep.title}>{ep.title}</p>
          {/if}
          {#if player.preparing}
            <p class="text-xs text-ink-2 truncate" aria-hidden="true">{prepText}</p>
          {:else if player.cacheError}
            <!-- Why it failed, so the choice between Try again and the publisher is an informed one. -->
            <p class="text-xs text-ink-2 truncate" title={cacheErrorText(player.cacheError)}>{cacheErrorText(player.cacheError)}</p>
          {:else}
            <a href="/discover/podcast?url={encodeURIComponent(ep.podcastUrl)}"
              class="block text-xs text-ink-2 hover:text-ink hover:underline truncate">{ep.podcastTitle}</a>
          {/if}
        </div>
      </div>

      {#if player.error}
        <div class="hidden md:flex flex-1 items-center gap-2 min-w-0 text-sm">
          <CircleAlert class="w-4 h-4 text-danger shrink-0" />
          <span class="text-danger truncate">{errorText(player.error)}</span>
          {#if isSafeMediaUrl(ep.url)}
            <a href={ep.url} target="_blank" rel="noopener noreferrer" class="btn btn-secondary btn-sm shrink-0">Open file</a>
          {/if}
        </div>
        <span class="md:hidden"><CircleAlert class="w-5 h-5 text-danger" /></span>
      {:else if player.cacheError}
        <div class="hidden md:flex flex-1 items-center gap-2 min-w-0 text-sm">
          <CircleAlert class="w-4 h-4 text-danger shrink-0" />
          <span class="text-danger truncate">{PREP_FAILED}</span>
          <button onclick={() => player.retryCache()} class="btn btn-secondary btn-sm shrink-0">Try again</button>
          <button onclick={() => player.playFromPublisher()} class="btn btn-quiet btn-sm shrink-0">Play from the publisher</button>
        </div>
        <span class="md:hidden"><CircleAlert class="w-5 h-5 text-danger" /></span>
      {:else}
        <div class="flex items-center gap-1 md:gap-2 shrink-0">
          <button onclick={() => player.skip(-15)} aria-label="Back 15 seconds" title="Back 15 seconds"
            disabled={player.preparing !== null}
            class="hidden md:inline-flex btn btn-quiet btn-icon relative">
            <RotateCcw class="w-5 h-5" /><span class="absolute text-[0.5rem] font-bold data mt-[1px]">15</span>
          </button>
          {#if player.preparing}
            {@render prepRing('w-10 h-10')}
          {:else}
            <button onclick={() => player.toggle()} aria-label={player.playing ? 'Pause' : 'Play'}
              class="w-10 h-10 rounded-full bg-primary text-primary-ink flex items-center justify-center hover:bg-primary-hover transition-colors cursor-pointer">
              {#if player.playing}<Pause class="w-5 h-5" fill="currentColor" />{:else}<Play class="w-5 h-5 ml-0.5" fill="currentColor" />{/if}
            </button>
          {/if}
          <button onclick={() => player.skip(30)} aria-label="Forward 30 seconds" title="Forward 30 seconds"
            disabled={player.preparing !== null}
            class="hidden md:inline-flex btn btn-quiet btn-icon relative">
            <RotateCw class="w-5 h-5" /><span class="absolute text-[0.5rem] font-bold data mt-[1px]">30</span>
          </button>
          {#if offer}
            <button onclick={() => player.skipOffered()} class="hidden md:inline-flex btn btn-primary btn-sm min-w-6 min-h-6">{offerLabel}</button>
          {/if}
          {#if player.preparing}
            <button onclick={() => player.playFromPublisher()} class="hidden md:inline-flex btn btn-quiet btn-sm">Play from the publisher</button>
          {:else}
            <span class="hidden md:inline text-xs text-ink-2 data whitespace-nowrap">
              {formatClock(player.position)}{player.duration > 0 ? ` / ${formatClock(player.duration)}` : ''}
            </span>
          {/if}
        </div>

        <div class="hidden md:flex items-center gap-2 shrink-0">
          <button onclick={nextRate} title="Playback speed" aria-label="Playback speed {player.rate}×"
            class="btn btn-secondary btn-sm data w-14">{player.rate}×</button>
          <SkipPopover suffix="desktop" />
          <button onclick={() => player.toggleMute()} aria-label={volumeLabel} title={volumeLabel}
            class="btn btn-quiet btn-icon">
            {#if silent}<VolumeX class="w-5 h-5" />{:else if player.volume < 0.5}<Volume1 class="w-5 h-5" />{:else}<Volume2 class="w-5 h-5" />{/if}
          </button>
          {#if player.volumeAdjustable}
            <input type="range" min="0" max="1" step="0.05" value={silent ? 0 : player.volume} oninput={onVolume}
              aria-label="Volume" class="hidden lg:block w-24 cursor-pointer" />
          {/if}
        </div>
      {/if}

      {#if upNextShown}
        <button onclick={showUpNext} title="Up next" aria-expanded={upNextOpen}
          aria-label={upNextCount ? `Up next, ${upNextCount} ${upNextCount === 1 ? 'episode' : 'episodes'}` : 'Up next, empty'}
          class="hidden md:inline-flex btn btn-quiet gap-1.5 px-2.5 {upNextOpen ? 'bg-panel-2 text-ink' : ''}">
          <ListOrdered class="w-5 h-5" /><span class="data text-sm">{upNextCount}</span>
        </button>
      {/if}
      <button onclick={togglePanel} aria-label="Now playing" title="Now playing" aria-controls="now-playing-panel"
        aria-expanded={large ? nowPlaying.open : expanded}
        class="hidden md:inline-flex btn btn-quiet btn-icon {large && nowPlaying.open ? 'bg-panel-2 text-ink' : ''}">
        <PanelRight class="w-5 h-5" />
      </button>
      {#if isSafeMediaUrl(ep.url)}
        <a href={ep.url} download target="_blank" rel="noopener noreferrer" title="Download episode" aria-label="Download episode"
          class="hidden lg:inline-flex btn btn-quiet btn-icon"><Download class="w-5 h-5" /></a>
      {/if}
      <button onclick={() => player.close()} aria-label="Close player" title="Close player"
        class="hidden md:inline-flex btn btn-quiet btn-icon"><X class="w-5 h-5" /></button>
    </div>
  </section>

  <!-- Narrow windows: full now-playing sheet -->
  {#if expanded}
    <div role="dialog" aria-modal="true" aria-label="Now playing"
      class="lg:hidden fixed inset-0 z-[60] bg-panel flex flex-col pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)] sheet-in">
      <div class="h-14 px-2 flex items-center justify-between border-b border-rule">
        <button onclick={() => { expanded = false; }} aria-label="Close sheet" class="btn btn-quiet btn-icon">
          <ChevronDown class="w-6 h-6" />
        </button>
        <span class="text-sm font-semibold text-ink-2">Now playing</span>
        <button onclick={() => { expanded = false; player.close(); }} class="btn btn-quiet btn-sm">Stop</button>
      </div>

      <div class="flex-1 overflow-y-auto">
      <div class="px-6 py-6 flex flex-col items-center gap-6">
        <Cover src={ep.imageUrl} title={ep.podcastTitle} size="fill" class="max-w-[18rem] shadow-[var(--shadow-lift)]" />
        <div class="w-full text-center">
          <h2 class="text-lg font-bold leading-snug">
            {#if epHref}<a href={epHref} onclick={() => { expanded = false; }}
              class="hover:underline underline-offset-[3px]">{ep.title}</a>{:else}{ep.title}{/if}
          </h2>
          <a href="/discover/podcast?url={encodeURIComponent(ep.podcastUrl)}" onclick={() => { expanded = false; }}
            class="inline-block mt-1 text-sm text-ink-2 underline">{ep.podcastTitle}</a>
        </div>

        {#if player.error}
          <div class="notice w-full border-danger/40">
            <CircleAlert class="w-5 h-5 text-danger shrink-0" />
            <div class="space-y-2">
              <p>{errorText(player.error)}</p>
              {#if isSafeMediaUrl(ep.url)}
                <a href={ep.url} target="_blank" rel="noopener noreferrer" class="btn btn-secondary btn-sm">Open file</a>
              {/if}
            </div>
          </div>
        {:else if player.cacheError}
          <div class="notice w-full border-danger/40">
            <CircleAlert class="w-5 h-5 text-danger shrink-0" />
            <div class="space-y-2">
              <p>{PREP_FAILED}</p>
              <p class="hint">{cacheErrorText(player.cacheError)}</p>
              <div class="flex flex-wrap gap-2">
                <button onclick={() => player.retryCache()} class="btn btn-secondary btn-sm">Try again</button>
                <button onclick={() => player.playFromPublisher()} class="btn btn-quiet btn-sm">Play from the publisher</button>
              </div>
            </div>
          </div>
        {:else}
          <div class="w-full">
            <SeekBar variant="sheet" />
            <div class="flex justify-between text-xs text-ink-2 data mt-1">
              <span>{formatClock(player.position)}</span><span>-{formatClock(remaining)}</span>
            </div>
            {#if offer}
              <div class="flex justify-center mt-2">
                <button onclick={() => player.skipOffered()} class="btn btn-primary btn-sm min-w-6 min-h-6">{offerLabel}</button>
              </div>
            {/if}
          </div>

          <div class="flex items-center justify-center gap-6">
            <button onclick={() => player.skip(-15)} aria-label="Back 15 seconds" disabled={player.preparing !== null}
              class="btn btn-quiet w-14 h-14 rounded-full relative">
              <RotateCcw class="w-7 h-7" /><span class="absolute text-[0.625rem] font-bold data mt-[2px]">15</span>
            </button>
            {#if player.preparing}
              {@render prepRing('w-[4.5rem] h-[4.5rem]')}
            {:else}
              <button onclick={() => player.toggle()} aria-label={player.playing ? 'Pause' : 'Play'}
                class="w-[4.5rem] h-[4.5rem] rounded-full bg-primary text-primary-ink flex items-center justify-center hover:bg-primary-hover transition-colors cursor-pointer shadow-[var(--shadow)]">
                {#if player.playing}<Pause class="w-8 h-8" fill="currentColor" />{:else}<Play class="w-8 h-8 ml-1" fill="currentColor" />{/if}
              </button>
            {/if}
            <button onclick={() => player.skip(30)} aria-label="Forward 30 seconds" disabled={player.preparing !== null}
              class="btn btn-quiet w-14 h-14 rounded-full relative">
              <RotateCw class="w-7 h-7" /><span class="absolute text-[0.625rem] font-bold data mt-[2px]">30</span>
            </button>
          </div>

          {#if player.preparing}
            <div class="flex flex-col items-center gap-2 text-center">
              <p class="text-sm text-ink-2" aria-hidden="true">{prepText}</p>
              <button onclick={() => player.playFromPublisher()} class="btn btn-secondary btn-sm">Play from the publisher</button>
            </div>
          {/if}

          <div class="flex items-center gap-3 w-full max-w-xs">
            <button onclick={() => player.toggleMute()} aria-label={volumeLabel} class="btn btn-quiet btn-icon">
              {#if silent}<VolumeX class="w-6 h-6" />{:else if player.volume < 0.5}<Volume1 class="w-6 h-6" />{:else}<Volume2 class="w-6 h-6" />{/if}
            </button>
            {#if player.volumeAdjustable}
              <input type="range" min="0" max="1" step="0.05" value={silent ? 0 : player.volume} oninput={onVolume}
                aria-label="Volume" class="flex-1 min-w-0 cursor-pointer" />
            {/if}
          </div>

          <div class="flex items-center gap-2">
            <button onclick={nextRate} aria-label="Playback speed {player.rate}×" class="btn btn-secondary data">{player.rate}×</button>
            <SkipPopover suffix="sheet" align="left" />
            {#if isSafeMediaUrl(ep.url)}
              <a href={ep.url} download target="_blank" rel="noopener noreferrer" class="btn btn-secondary">
                <Download class="w-4 h-4" /> Download
              </a>
            {/if}
          </div>
        {/if}

      </div>

      <div bind:this={sheetTabs}><UpNextTabs idPrefix="sheet" /></div>
      <div id="sheet-episode" role="tabpanel" aria-labelledby="sheet-tab-episode" hidden={nowPlaying.tab !== 'episode'}
        class="px-6 py-6 space-y-6">
        {#if nowPlaying.tab === 'episode'}
          <CutsList />
          <EpisodeDetails compact />
        {/if}
      </div>
      <div id="sheet-upnext" role="tabpanel" aria-labelledby="sheet-tab-upnext" hidden={nowPlaying.tab !== 'upnext'}>
        {#if nowPlaying.tab === 'upnext' && auth.username}
          <UpNextList username={auth.username} idPrefix="sheet" onOpen={() => { expanded = false; }} />
        {/if}
      </div>
      </div>
    </div>
  {/if}
{/if}

<style>
  .sheet-in {
    animation: sheet-in 220ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  @keyframes sheet-in {
    from {
      transform: translateY(24px);
      opacity: 0.6;
    }
  }
</style>
