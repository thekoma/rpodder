<script lang="ts">
  import { ArrowLeft, Download, ExternalLink } from '@lucide/svelte';
  import { browser } from '$app/env';
  import { page } from '$app/state';
  import { ApiError, fetchEpisode, getPodcastInfo, type EpisodeData, type PodcastInfo } from '#lib/api.js';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import Cover from '#lib/components/Cover.svelte';
  import EpisodeMenu from '#lib/components/EpisodeMenu.svelte';
  import PlayButton from '#lib/components/PlayButton.svelte';
  import ShowNotes from '#lib/components/ShowNotes.svelte';
  import UpNextButton from '#lib/components/UpNextButton.svelte';
  import { formatDate, formatDuration, minutesLeft } from '#lib/format.js';
  import { player } from '#lib/player.svelte.js';
  import { isPlayable, isSafeMediaUrl, normalizeUrl, type KnownPosition } from '#lib/playerLogic.js';
  import { podcastPositions } from '#lib/positions.js';
  import { shownProgress } from '#lib/progress.svelte.js';
  import { queueEpisode, queuedIndex } from '#lib/queue.js';
  import { showNotes } from '#lib/showNotes.js';
  import { fetchHoldings, getWebSettingsCached } from '#lib/webDevice.js';

  // One episode's page: its card, its actions and its full notes, opened without playing it
  // (docs/specs/episode-details.md).
  type Status = 'loading' | 'ready' | 'missing' | 'error';

  let podcastParam = $derived(page.url.searchParams.get('podcast')?.trim() ?? '');
  let urlParam = $derived(page.url.searchParams.get('url')?.trim() ?? '');

  let status = $state<Status>('loading');
  let episode = $state.raw<EpisodeData | null>(null);
  let info = $state.raw<PodcastInfo | null>(null);
  let followed = $state(false);
  // The reason line waits for the answer, so it never flashes for a podcast the user follows.
  let followedKnown = $state(false);
  let positions = $state.raw(new Map<string, KnownPosition>());
  let retry = $state(0);
  // Every load takes a number; only the one started last may apply its answers.
  let loadSeq = 0;

  $effect(() => {
    if (!browser) return;
    const podcast = podcastParam;
    const url = urlParam;
    const username = auth.username;
    void retry;
    const seq = ++loadSeq;
    episode = null;
    info = null;
    followed = false;
    followedKnown = false;
    positions = new Map();
    if (!podcast || !url) {
      status = 'missing';
      return;
    }
    status = 'loading';
    getPodcastInfo(podcast).then((p) => {
      if (seq === loadSeq) info = p;
    });
    fetchEpisode(podcast, url).then(
      (e) => {
        if (seq !== loadSeq) return;
        episode = e;
        status = 'ready';
        if (username) void loadPersonal(seq, username, podcast);
      },
      (e) => {
        if (seq !== loadSeq) return;
        if (e instanceof ApiError && e.status === 404) status = 'missing';
        else if (isAuthError(e) && username) sessionExpired(username);
        else status = 'error';
      },
    );
  });

  // Whether the user follows the podcast, and where they stopped: the podcast page's rules.
  async function loadPersonal(seq: number, username: string, podcast: string) {
    fetchHoldings(username, podcast).then(
      (h) => {
        if (seq !== loadSeq) return;
        followed = (h.held.get(normalizeUrl(podcast))?.size ?? 0) > 0;
        followedKnown = true;
      },
      () => {
        if (seq === loadSeq) followedKnown = true;
      },
    );
    let sync = false;
    try {
      sync = (await getWebSettingsCached(username)).syncPositions;
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
    }
    try {
      const result = await podcastPositions(username, podcast, sync);
      if (seq === loadSeq) positions = result.positions;
    } catch {
      // podcastPositions already handles an expired session
    }
  }

  // The canonical, token-free podcast URL the server echoes, for links and the player.
  let linkPodcast = $derived(episode?.podcast_url || podcastParam);
  let podcastHref = $derived(`/discover/podcast?url=${encodeURIComponent(linkPodcast)}`);
  let epUrl = $derived(episode?.url ?? '');
  let title = $derived(episode?.title || epUrl);
  let progress = $derived(
    epUrl ? shownProgress(epUrl, episode?.duration, positions.get(normalizeUrl(epUrl))) : { position: 0, total: 0, loaded: false },
  );
  let played = $derived(progress.position > 0 && progress.total > 0 && progress.position >= progress.total - 30);
  let started = $derived(!played && progress.position > 0 && progress.total > 0);
  let released = $derived.by(() => {
    const r = episode?.released;
    return r ? formatDate(r) || formatDate(r.slice(0, 10)) : '';
  });
  let playable = $derived(!!episode && isPlayable({ url: epUrl, media: episode.media, mimetype: episode.mimetype }));
  let inPlayer = $derived(!!player.episode && normalizeUrl(player.episode.url) === normalizeUrl(epUrl));
  // Parsed once per answer; the notes section renders these blocks.
  let notes = $derived(showNotes(episode?.description));
  let menu = $derived(
    auth.loggedIn && followed && playable && !inPlayer
      ? [{ label: 'Play next', onSelect: () => void queueEpisode(linkPodcast, epUrl, 'next') }]
      : [],
  );
  let pageTitle = $derived(
    status === 'ready' && episode
      ? `${title} · ${episode.podcast_title ?? ''} · rpodder`
      : status === 'missing' ? 'Episode not found · rpodder' : 'Episode · rpodder',
  );
</script>

<svelte:head><title>{pageTitle}</title></svelte:head>

{#if status === 'loading'}
  <div class="flex flex-col gap-5" aria-busy="true" aria-label="Loading episode">
    <div class="skeleton h-5 w-40"></div>
    <div class="skeleton h-40 w-full"></div>
    <div class="flex flex-col gap-3">
      <div class="skeleton h-4 w-full"></div><div class="skeleton h-4 w-full"></div><div class="skeleton h-4 w-2/3"></div>
    </div>
  </div>
{:else if status === 'missing'}
  <div class="catalog-card p-8 max-w-xl space-y-3">
    <h1 class="text-xl font-bold">Episode not found</h1>
    <p class="text-ink-2">This episode isn't in rpodder's catalog, or you can't read its podcast. It may have left the feed.</p>
    {#if podcastParam}
      <a href="/discover/podcast?url={encodeURIComponent(podcastParam)}" class="btn btn-secondary"><ArrowLeft class="w-4 h-4" /> Open the podcast</a>
    {/if}
  </div>
{:else if status === 'error'}
  <div class="catalog-card p-8 max-w-xl space-y-3">
    <h1 class="text-xl font-bold">Episode</h1>
    <p role="alert" class="text-ink-2">Couldn't load the episode. Check your connection, then try again.</p>
    <button type="button" class="btn btn-secondary btn-sm" onclick={() => { retry++; }}>Try again</button>
  </div>
{:else if episode}
  <div class="flex flex-col gap-5">
    <a href={podcastHref} class="self-start inline-flex items-center gap-1.5 text-sm font-semibold text-ink-2 hover:text-ink hover:underline underline-offset-[3px]">
      <ArrowLeft class="w-4 h-4" aria-hidden="true" />{episode.podcast_title || 'Podcast'}
    </a>

    <article class="catalog-card shadow-[var(--shadow)] p-5 sm:p-6 flex flex-wrap gap-x-6 gap-y-5">
      <Cover src={episode.cover_url ?? info?.cover_url ?? null} title={episode.podcast_title ?? ''} size="panel" class="max-sm:w-[72px] max-sm:h-[72px]" />
      <div class="flex-[999_1_420px] min-w-0 flex flex-col gap-1.5">
        <h1 class="text-[1.75rem] max-sm:text-xl font-bold leading-tight tracking-[-0.02em] [text-wrap:balance] [overflow-wrap:anywhere]">{title}</h1>
        <p class="text-[0.9375rem]">
          <a href={podcastHref} class="font-semibold text-ink-2 hover:text-ink hover:underline underline-offset-[3px]">{episode.podcast_title || linkPodcast}</a>
          {#if info?.author}<span class="text-ink-3"> · {info.author}</span>{/if}
        </p>
        {#if released || episode.duration || played || started}
          <p class="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[0.8125rem] text-ink-2">
            {#if released}<span class="data">{released}</span>{/if}
            {#if episode.duration}<span class="data">{formatDuration(episode.duration)}</span>{/if}
            {#if played}
              <span class="stamp text-success">Played</span>
            {:else if started}
              <span class="stamp text-red">{minutesLeft(progress.position, progress.total)} min left</span>
            {/if}
          </p>
        {/if}

        <div class="mt-3.5 flex flex-wrap items-center gap-2">
          <PlayButton label={started ? 'Resume' : 'Play'} playable={playable}
            episode={{ url: epUrl, title, podcastUrl: linkPodcast, podcastTitle: episode.podcast_title ?? '', imageUrl: episode.cover_url ?? info?.cover_url ?? null, duration: episode.duration }} />
          <UpNextButton labelled podcastUrl={linkPodcast} episodeUrl={epUrl} {title} {playable} {followed} />
          {#if menu.length}
            <EpisodeMenu large label="More actions for {title}" items={menu} />
          {/if}
          {#if isSafeMediaUrl(epUrl)}
            {#if episode.media}
              <a href={epUrl} download target="_blank" rel="noopener noreferrer" aria-label="Download {title}"
                class="btn btn-quiet max-sm:h-11 max-sm:w-11 max-sm:px-0">
                <Download class="w-4 h-4" aria-hidden="true" /><span class="max-sm:hidden">Download</span>
              </a>
            {:else}
              <a href={epUrl} target="_blank" rel="noopener noreferrer" aria-label="Open the web page of {title}"
                class="btn btn-quiet max-sm:h-11 max-sm:w-11 max-sm:px-0">
                <ExternalLink class="w-4 h-4" aria-hidden="true" /><span class="max-sm:hidden">Open episode page</span>
              </a>
            {/if}
          {/if}
        </div>
        {#if auth.loggedIn && playable && followedKnown && !followed && queuedIndex(epUrl) < 0}
          <p class="text-[0.8125rem] text-ink-2">Follow the podcast to queue its episodes.</p>
        {/if}
      </div>
    </article>

    <section class="panel p-6 max-sm:p-4" aria-labelledby="notes-h">
      <h2 id="notes-h" class="text-base font-bold mb-3.5">Episode notes</h2>
      {#if notes.length}
        <ShowNotes blocks={notes} />
      {:else}
        <p class="text-ink-2">This episode has no description.</p>
      {/if}
    </section>
  </div>
{/if}
