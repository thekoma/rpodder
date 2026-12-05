<!-- One provider on /providers (docs/specs/providers-tessere.md): the podcasts the user follows, the
     whole catalogue behind a toggle, paged and filed by letter, the page filter's matches, and
     "Add from {name}" for plugins that resolve pages. The page remounts it after a token reset (the
     list reloads from empty) and when its total changes, so it never resets itself. -->
<script lang="ts">
  import { untrack } from 'svelte';
  import { browser } from '$app/env';
  import { Plus, BookmarkCheck, Copy, Check, ChevronRight, ChevronDown } from '@lucide/svelte';
  import {
    getProviderPodcasts, resolveProviderUrl,
    type MyProvider, type ProviderCatalogRow,
  } from '#lib/api.js';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import { subscribe } from '#lib/webDevice.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { feedUrlFromText, plainText } from '#lib/format.js';
  import {
    COPY_HINT, COPIED_MS, appendPage, drawerTags, footerText, highlight, markSubscribed, moreCount,
    type CardMatch,
  } from '#lib/providers.js';
  import Cover from '#lib/components/Cover.svelte';
  import ProviderMark from '#lib/components/ProviderMark.svelte';

  let { provider, query, onmatched, onchanged }: {
    provider: MyProvider;
    /** The page filter, trimmed; empty shows the card without a filter. */
    query: string;
    onmatched: (id: string, result: CardMatch) => void;
    /** After an add or a subscribe: the page reloads the list. */
    onchanged: () => void;
  } = $props();

  const PAGE = 20;
  const LETTERS = ['#', ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'];

  type Busy = 'replace' | 'more' | null;
  type Failed = { offset: number; more: boolean } | null;

  // The catalogue: fetched on the first open, kept while closed or filtered.
  let open = $state(false);
  let catalog = $state<{ rows: ProviderCatalogRow[]; start: number; matched: number; letters: { letter: string; offset: number }[] } | null>(null);
  let catalogBusy = $state<Busy>(null);
  let catalogFailed = $state<Failed>(null);
  // Request counters: an answer applies only while its counter has not moved. Two, so a filter
  // request never drops a catalogue answer the user returns to.
  let catalogSeq = 0;

  let filtered = $state<{ q: string; rows: ProviderCatalogRow[]; matched: number } | null>(null);
  let filterBusy = $state<Busy>(null);
  let filterFailed = $state<(NonNullable<Failed> & { q: string }) | null>(null);
  let filterSeq = 0;

  let subscribing = $state<string | null>(null);
  let copied = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  let addUrl = $state('');
  let adding = $state(false);
  let addError = $state('');

  const uid = $props.id();
  let catalogTags = $derived(catalog ? drawerTags(catalog.rows, null) : []);
  let filterTags = $derived(filtered ? drawerTags(filtered.rows, null) : []);
  let present = $derived(new Map((catalog?.letters ?? []).map(l => [l.letter, l.offset])));
  let followed = $derived(provider.followed.length);
  let unit = $derived(provider.total === 1 ? 'podcast' : 'podcasts');
  let answered = $derived(query !== '' && filtered?.q === query && filterBusy !== 'replace');

  // On unmount (the page remounts cards), answers still in flight must not report or expire the session.
  $effect(() => () => {
    clearTimeout(copyTimer);
    catalogSeq++;
    filterSeq++;
  });

  // Each settled query fetches its first page; clearing it drops the filter rows.
  $effect(() => {
    const q = query;
    if (!browser) return;
    untrack(() => {
      if (!q) {
        filterSeq++;
        filtered = null;
        filterBusy = null;
        filterFailed = null;
        return;
      }
      void loadFilter(q, 0);
    });
  });

  async function loadCatalog(offset: number, more: boolean) {
    const username = auth.username;
    const seq = ++catalogSeq;
    catalogBusy = more ? 'more' : 'replace';
    catalogFailed = null;
    try {
      const page = await getProviderPodcasts(provider.id, { offset, limit: PAGE });
      if (seq !== catalogSeq) return;
      catalog = more && catalog
        ? { ...catalog, rows: appendPage(catalog.rows, page.podcasts), matched: page.matched, letters: page.letters }
        : { rows: page.podcasts, start: offset, matched: page.matched, letters: page.letters };
    } catch (e) {
      if (seq !== catalogSeq) return;
      if (isAuthError(e)) { sessionExpired(username); return; }
      catalogFailed = { offset, more };
    } finally {
      if (seq === catalogSeq) catalogBusy = null;
    }
  }

  async function loadFilter(q: string, offset: number) {
    const username = auth.username;
    const seq = ++filterSeq;
    const more = offset > 0;
    filterBusy = more ? 'more' : 'replace';
    filterFailed = null;
    if (!more) onmatched(provider.id, 'pending');
    try {
      const page = await getProviderPodcasts(provider.id, { q, offset, limit: PAGE });
      if (seq !== filterSeq) return;
      filtered = more && filtered
        ? { ...filtered, rows: appendPage(filtered.rows, page.podcasts), matched: page.matched }
        : { q, rows: page.podcasts, matched: page.matched };
      if (!more) onmatched(provider.id, page.matched);
    } catch (e) {
      if (seq !== filterSeq) return;
      if (isAuthError(e)) { sessionExpired(username); return; }
      filterFailed = { q, offset, more };
      if (!more) onmatched(provider.id, 'failed');
    } finally {
      if (seq === filterSeq) filterBusy = null;
    }
  }

  function toggle() {
    open = !open;
    if (open && !catalog && !catalogBusy) void loadCatalog(0, false);
  }

  async function subscribeTo(row: { url: string; title: string }) {
    const username = auth.username;
    if (!username || subscribing) return;
    subscribing = row.url;
    try {
      await subscribe(username, row.url);
      if (catalog) catalog = { ...catalog, rows: markSubscribed(catalog.rows, row.url) };
      if (filtered) filtered = { ...filtered, rows: markSubscribed(filtered.rows, row.url) };
      notify(`Subscribed to ${row.title}`);
      onchanged();
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
      notifyError(`Couldn't subscribe to ${row.title}, try again.`);
    } finally {
      subscribing = null;
    }
  }

  async function copyLink(row: { url: string; feed_url: string }) {
    try {
      await navigator.clipboard.writeText(row.feed_url);
    } catch {
      notifyError("Couldn't copy the feed link.");
      return;
    }
    copied = row.url;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copied = null; }, COPIED_MS);
  }

  async function add(e: Event) {
    e.preventDefault();
    const username = auth.username;
    if (!username || adding) return;
    const url = feedUrlFromText(addUrl);
    if (!url) {
      addError = 'Enter the full page address, starting with https:// or http://';
      return;
    }
    addUrl = url;
    adding = true;
    addError = '';
    try {
      // Resolve is global: the server picks the plugin by the page's host, so the toast names it.
      const outcome = await resolveProviderUrl(url);
      if (outcome.kind === 'not_mine') { addError = 'No plugin here can add this address.'; return; }
      if (outcome.kind === 'error') { addError = outcome.message; return; }
      try {
        await subscribe(username, outcome.feedUrl);
      } catch (err) {
        if (isAuthError(err)) { sessionExpired(username); return; }
        addError = "Couldn't subscribe, try again.";
        return;
      }
      // A page already in this catalogue leaves the total alone, so the card stays: mark its row.
      if (catalog) catalog = { ...catalog, rows: markSubscribed(catalog.rows, outcome.feedUrl) };
      if (filtered) filtered = { ...filtered, rows: markSubscribed(filtered.rows, outcome.feedUrl) };
      notify(`Added to your library from ${outcome.provider}`);
      addUrl = '';
      onchanged();
    } catch (err) {
      if (isAuthError(err)) { sessionExpired(username); return; }
      addError = "Couldn't add the address, try again.";
    } finally {
      adding = false;
    }
  }

  const hideImage = (e: Event) => { (e.currentTarget as HTMLImageElement).hidden = true; };
  const podcastHref = (url: string) => `/discover/podcast?url=${encodeURIComponent(url)}`;
  // Numbers in a count line, set apart so they take the brass data style.
  const numberParts = (text: string) => text.split(/(\d+)/);
</script>

{#snippet n(value: number | string)}<span class="data font-semibold text-brass">{value}</span>{/snippet}

<!-- In compact rows a phone keeps only the icon, so titles are not cut to a few letters. -->
{#snippet subscribeButton(row: { url: string; title: string; subscribed: boolean }, wide: boolean)}
  {#if row.subscribed}
    <a href={podcastHref(row.url)} class="btn btn-secondary btn-sm {wide ? 'min-w-[7.375rem]' : ''}">
      <BookmarkCheck class="w-4 h-4 text-primary" aria-hidden="true" /> <span class={wide ? '' : 'max-sm:sr-only'}>Subscribed</span>
    </a>
  {:else}
    <button type="button" onclick={() => subscribeTo(row)} disabled={subscribing !== null}
      class="btn btn-secondary btn-sm {wide ? 'min-w-[7.375rem]' : ''}">
      <Plus class="w-4 h-4" aria-hidden="true" /> <span class={wide ? '' : 'max-sm:sr-only'}>Subscribe</span>
    </button>
  {/if}
{/snippet}

{#snippet marked(text: string, q: string)}
  {#each highlight(text, q) as part, i (i)}{#if part.hit}<mark class="bg-brass-soft text-inherit rounded-[2px] px-px">{part.text}</mark>{:else}{part.text}{/if}{/each}
{/snippet}

<!-- Compact rows, shared by the catalogue and the filter. -->
{#snippet rowList(rows: ProviderCatalogRow[], tags: boolean[], q: string, busy: boolean, rule: boolean)}
  <ul aria-busy={busy} class="transition-opacity {busy ? 'opacity-60' : ''} {rule ? 'border-t border-rule-strong' : ''}">
    {#each rows as row, i (row.url)}
      <li class="flex items-center gap-3 py-2 pr-3 sm:pr-5 {i === 0 ? '' : tags[i] ? 'border-t border-rule-strong' : 'border-t border-card-rule'}">
        <span class="w-9 sm:w-11 self-stretch flex justify-center pt-0.5 shrink-0" aria-hidden="true">
          {#if tags[i]}<span class="tag h-5 px-1.5 bg-brass-soft text-brass data">{row.letter}</span>{/if}
        </span>
        <a href={podcastHref(row.url)} class="group flex items-center gap-3 flex-1 min-w-0">
          <Cover src={row.logo_url} title={row.title} size="list" />
          <span class="min-w-0">
            <span class="block font-semibold leading-[1.3] truncate group-hover:underline">{@render marked(row.title, q)}</span>
            {#if row.author}<span class="block text-[0.8125rem] text-ink-2 truncate">{@render marked(row.author, q)}</span>{/if}
          </span>
        </a>
        <div class="flex items-center gap-2 shrink-0">
          {@render subscribeButton(row, false)}
          <button type="button" onclick={() => copyLink(row)} title={COPY_HINT} aria-label="Copy feed link for {row.title}"
            class="btn btn-quiet btn-sm btn-icon {copied === row.url ? '!text-success' : ''}">
            {#if copied === row.url}<Check class="w-4 h-4" aria-hidden="true" />{:else}<Copy class="w-4 h-4" aria-hidden="true" />{/if}
          </button>
        </div>
      </li>
    {/each}
  </ul>
{/snippet}

{#snippet footer(start: number, shown: number, matched: number, busy: Busy, more: () => void)}
  <div class="flex items-center gap-3 px-4 sm:px-5 pt-3 pb-4 border-t border-rule-strong text-sm text-ink-2">
    <span>{#each numberParts(footerText(start, shown, matched)) as part, i (i)}{#if i % 2}{@render n(part)}{:else}{part}{/if}{/each}</span>
    {#if start + shown < matched}
      <button type="button" onclick={more} disabled={busy !== null} class="btn btn-secondary btn-sm ml-auto">
        {busy === 'more' ? 'Loading…' : `Show ${PAGE} more`}
      </button>
    {/if}
  </div>
{/snippet}

{#snippet problem(text: string, retry: () => void)}
  <p role="alert" class="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 sm:px-5 py-3 text-sm text-danger">
    {text}
    <button type="button" onclick={retry} class="btn btn-secondary btn-sm">Try again</button>
  </p>
{/snippet}

<section id="provider-{provider.id}" aria-labelledby="{uid}-name" class="catalog-card scroll-mt-6">
  <div class="flex items-center gap-3 px-4 pt-3.5 pb-2.5 sm:px-5 sm:pt-4 sm:pb-3">
    <ProviderMark {provider} size="card" />
    <h2 id="{uid}-name" class="min-w-0 text-lg font-bold tracking-[-0.01em] leading-[1.3]">{provider.name}</h2>
    <span class="ml-auto whitespace-nowrap text-[0.8125rem] sm:text-sm text-ink-2">
      {#if answered && filtered}
        {@render n(filtered.matched)} of {@render n(provider.total)} <span class="max-sm:hidden">{unit}</span>
      {:else}
        {@render n(provider.total)}<span class="max-sm:hidden">&nbsp;{unit}</span>{#if !query && followed > 0}&nbsp;· {@render n(followed)} followed{/if}
      {/if}
    </span>
  </div>

  {#if query}
    {#if filterFailed && !filterFailed.more}
      {@render problem(`Couldn't filter ${provider.name}.`, () => loadFilter(filterFailed!.q, filterFailed!.offset))}
    {:else if filtered && filtered.rows.length > 0}
      {@render rowList(filtered.rows, filterTags, filtered.q, filterBusy === 'replace', true)}
      {#if filterFailed}
        {@render problem(`Couldn't filter ${provider.name}.`, () => loadFilter(filterFailed!.q, filterFailed!.offset))}
      {/if}
      {@render footer(0, filtered.rows.length, filtered.matched, filterBusy, () => loadFilter(filtered!.q, filtered!.rows.length))}
    {:else if filtered && filterBusy === null}
      <p class="px-4 sm:px-5 pb-3.5 text-sm text-ink-2">No {provider.name} podcast matches “{filtered.q}”.</p>
    {:else}
      <p class="px-4 sm:px-5 pb-3.5 text-sm text-ink-2">Filtering…</p>
    {/if}
  {:else}
    {#if followed > 0}
      <h3 class="px-4 sm:px-5 pt-0 sm:pt-1 pb-0.5 text-sm font-semibold text-ink-2">Following</h3>
      <ul>
        {#each provider.followed as row, i (row.url)}
          {@const description = plainText(row.description)}
          <li class="grid grid-cols-[56px_minmax(0,1fr)] sm:grid-cols-[56px_minmax(0,1fr)_auto] gap-x-3 sm:gap-x-4 gap-y-2 items-center px-4 sm:px-5 py-3 {i > 0 ? 'border-t border-card-rule' : ''}">
            <Cover src={row.logo_url} title={row.title} size="md" />
            <a href={podcastHref(row.url)} class="group min-w-0">
              <span class="block font-semibold leading-[1.35] group-hover:underline">{row.title}</span>
              {#if description}<span class="block mt-0.5 text-sm text-ink-2 line-clamp-2">{description}</span>{/if}
            </a>
            <div class="col-start-2 sm:col-start-auto flex flex-wrap items-center gap-2">
              {@render subscribeButton(row, true)}
              <button type="button" onclick={() => copyLink(row)} title={COPY_HINT} aria-live="polite"
                class="btn btn-quiet btn-sm min-w-[8.25rem] {copied === row.url ? '!text-success' : ''}">
                {#if copied === row.url}<Check class="w-4 h-4" aria-hidden="true" /> Copied{:else}<Copy class="w-4 h-4" aria-hidden="true" /> Copy feed link{/if}
              </button>
            </div>
          </li>
        {/each}
      </ul>
    {/if}

    <button type="button" onclick={toggle} aria-expanded={open} aria-controls="{uid}-catalog"
      class="group flex items-center gap-3 w-full px-4 sm:px-5 py-3.5 border-t border-rule-strong text-left text-[0.9375rem] font-semibold leading-[1.3]">
      {#if open}<ChevronDown class="w-[18px] h-[18px] text-ink-2 group-hover:text-ink shrink-0" aria-hidden="true" />{:else}<ChevronRight class="w-[18px] h-[18px] text-ink-2 group-hover:text-ink shrink-0" aria-hidden="true" />{/if}
      <span class="group-hover:underline underline-offset-[3px]">All {provider.total} {unit}</span>
      {#if open}
        <span class="ml-auto text-[0.8125rem] font-normal text-ink-3">A to Z</span>
      {:else if provider.strip.length > 0}
        <span class="ml-auto flex items-center gap-1" aria-hidden="true">
          {#each provider.strip as src, i (`${i}:${src}`)}
            <img {src} alt="" loading="lazy" decoding="async" onerror={hideImage}
              class="w-7 h-7 rounded-[3px] border border-rule object-cover bg-panel-2 {i >= 3 ? 'max-sm:hidden' : ''}" />
          {/each}
          {#if moreCount(provider.total, provider.strip.length) > 0}
            <span class="pl-1 data text-xs font-semibold text-brass max-sm:hidden">+{moreCount(provider.total, provider.strip.length)}</span>
          {/if}
          {#if moreCount(provider.total, Math.min(3, provider.strip.length)) > 0}
            <span class="pl-1 data text-xs font-semibold text-brass sm:hidden">+{moreCount(provider.total, Math.min(3, provider.strip.length))}</span>
          {/if}
        </span>
      {/if}
    </button>

    <div id="{uid}-catalog" hidden={!open}>
      {#if catalog}
        <nav aria-label="Jump to a letter" class="flex flex-wrap gap-0.5 px-4 sm:pl-[52px] sm:pr-5 pb-3">
          {#each LETTERS as letter (letter)}
            {#if present.has(letter)}
              <button type="button" onclick={() => loadCatalog(present.get(letter)!, false)}
                class="min-w-8 h-8 sm:min-w-6 sm:h-6 px-1 inline-flex items-center justify-center rounded-[3px] data text-[0.8125rem] font-semibold text-brass hover:bg-brass-soft">{letter}</button>
            {:else}
              <span aria-hidden="true" class="min-w-8 h-8 sm:min-w-6 sm:h-6 px-1 inline-flex items-center justify-center data text-[0.8125rem] font-semibold text-ink-3 opacity-45">{letter}</span>
            {/if}
          {/each}
        </nav>
        {@render rowList(catalog.rows, catalogTags, '', catalogBusy === 'replace', false)}
        {#if catalogFailed}
          {@render problem(`Couldn't load the ${provider.name} podcasts.`, () => loadCatalog(catalogFailed!.offset, catalogFailed!.more))}
        {/if}
        {@render footer(catalog.start, catalog.rows.length, catalog.matched, catalogBusy, () => loadCatalog(catalog!.start + catalog!.rows.length, true))}
      {:else if catalogFailed}
        {@render problem(`Couldn't load the ${provider.name} podcasts.`, () => loadCatalog(catalogFailed!.offset, catalogFailed!.more))}
      {:else}
        <p class="px-4 sm:px-5 pb-4 text-sm text-ink-2">Loading…</p>
      {/if}
    </div>
  {/if}

  {#if provider.adds_pages}
    <form onsubmit={add} novalidate class="flex flex-col gap-2 px-4 sm:px-5 pt-3.5 pb-[18px] border-t border-rule-strong">
      <h3 class="text-sm font-semibold text-ink-2">Add from {provider.name}</h3>
      <div class="flex gap-2 max-w-[40rem]">
        <label for="{uid}-add" class="sr-only">{provider.name} page address</label>
        <input id="{uid}-add" type="url" inputmode="url" autocomplete="off" spellcheck="false"
          bind:value={addUrl} placeholder="https://" aria-invalid={!!addError} aria-describedby="{uid}-add-help"
          class="field data text-sm flex-1 min-w-0" />
        <button type="submit" class="btn btn-primary" disabled={adding || !addUrl.trim()}>
          <Plus class="w-4 h-4" aria-hidden="true" /> {adding ? 'Adding…' : 'Add feed'}
        </button>
      </div>
      {#if addError}
        <p id="{uid}-add-help" class="text-sm text-danger">{addError}</p>
      {:else}
        <p id="{uid}-add-help" class="hint">Paste a page address from {provider.name}. Everyone who can use {provider.name} here can then follow it.</p>
      {/if}
    </form>
  {/if}
</section>
