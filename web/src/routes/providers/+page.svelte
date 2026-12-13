<!-- The providers the user can read, one card each (docs/specs/providers-tessere.md): followed
     podcasts on top, the catalogue behind a toggle, and a filter across every card. -->
<script lang="ts">
  import { tick } from 'svelte';
  import { KeyRound, Search } from '@lucide/svelte';
  import { goto } from '$app/navigation';
  import { browser } from '$app/env';
  import { getMyProviders, rotateFeedToken, type MyProvider } from '#lib/api.js';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { COPY_HINT, matchSummary, type CardMatch } from '#lib/providers.js';
  import ProviderCard from '#lib/components/ProviderCard.svelte';

  const RESET_QUESTION = 'Your current links stop working. In your podcast apps, add each feed again with its new link, then remove the old one; syncing does not update them. To stop following a feed, unsubscribe here: removing only the old link in an app keeps you subscribed.';
  /** A non-empty filter waits this long after the last keystroke; clearing applies at once. */
  const FILTER_DELAY_MS = 300;

  let providers = $state<MyProvider[] | null>(null);
  let loadFailed = $state(false);
  let resetting = $state(false);
  let input = $state('');
  let query = $state('');
  let results = $state<Record<string, CardMatch>>({});
  // A plain flag, not $state: the effect below sets it and must not re-run on its own write.
  let loaded = false;
  let loadSeq = 0;
  let filterTimer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => {
    if (browser && !auth.username) goto('/login');
  });

  $effect(() => {
    if (!browser || loaded || !auth.username) return;
    loaded = true;
    void load().then(scrollToHash);
  });

  $effect(() => () => clearTimeout(filterTimer));

  async function load() {
    const username = auth.username;
    // A later load (a reset, or another card's subscribe) wins over an earlier one still in flight.
    const seq = ++loadSeq;
    try {
      const fresh = await getMyProviders();
      if (seq !== loadSeq) return;
      providers = fresh;
      loadFailed = false;
    } catch (e) {
      if (seq !== loadSeq) return;
      if (isAuthError(e)) { sessionExpired(username); return; }
      // A reload after a subscribe or an add keeps the cards it would only have refreshed.
      if (providers === null) loadFailed = true;
      else notifyError("Couldn't refresh your providers. Reload the page to see the latest.");
    }
  }

  // "From {name}" on a podcast page links to #provider-{id}; ids are [a-z0-9-].
  async function scrollToHash() {
    if (!location.hash.startsWith('#provider-')) return;
    await tick();
    document.getElementById(location.hash.slice(1))?.scrollIntoView();
  }

  // `results` is cleared where `query` changes: typing and erasing back to the current query
  // within the delay must not leave the status line empty, since no card reports again.
  function onInput() {
    const q = input.trim();
    clearTimeout(filterTimer);
    if (q === query) return;
    const apply = () => { results = {}; query = q; };
    if (!q) apply();
    else filterTimer = setTimeout(apply, FILTER_DELAY_MS);
  }

  function onMatched(id: string, result: CardMatch) {
    results = { ...results, [id]: result };
  }

  async function resetLink() {
    const username = auth.username;
    if (resetting || !confirm(RESET_QUESTION)) return;
    resetting = true;
    try {
      await rotateFeedToken();
      // The old links stopped working here, whatever the reload below does.
      notify('Your feed links are new');
      // Drop every card first: no row may keep a link with the old token, even if the reload fails.
      providers = null;
      await load();
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
      notifyError("Couldn't reset your feed link, try again.");
    } finally {
      resetting = false;
    }
  }

  let cards = $derived((providers ?? []).filter(p => p.total > 0));
  let summary = $derived(matchSummary(query, cards.map(p => p.id), results));
  let summaryParts = $derived(summary ? (/^(\d+)(.*)$/s.exec(summary) ?? ['', '', summary]) : null);
</script>

<svelte:head><title>Providers · rpodder</title></svelte:head>

<div class="space-y-6">
  <header class="space-y-1.5">
    <h1 class="text-[1.625rem] sm:text-[1.75rem] font-bold tracking-[-0.02em] leading-tight">Providers</h1>
    <p class="text-sm text-ink-2"><b class="font-semibold text-ink">Copy feed link</b> · {COPY_HINT}</p>
  </header>

  {#if loadFailed}
    <p role="alert" class="text-sm text-danger">Couldn't load your providers. Reload the page to try again.</p>
  {:else if providers === null}
    <div class="space-y-3" aria-busy="true">
      <div class="skeleton h-9 w-full sm:w-[22.5rem]"></div>
      <div class="catalog-card divide-y divide-rule">
        {#each [0, 1, 2] as i (i)}
          <div class="flex gap-4 px-5 py-3"><div class="skeleton w-14 h-14"></div><div class="flex-1 space-y-2 pt-1"><div class="skeleton h-4 w-1/3"></div><div class="skeleton h-3 w-2/3"></div></div></div>
        {/each}
      </div>
    </div>
  {:else if cards.length === 0}
    <p class="text-sm text-ink-2">No provider podcasts are available to you yet.</p>
  {:else}
    <div class="space-y-3">
      <div class="relative w-full sm:w-[22.5rem]">
        <Search class="w-4 h-4 text-ink-3 absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" aria-hidden="true" />
        <label for="provider-filter" class="sr-only">Filter podcasts</label>
        <input id="provider-filter" type="search" autocomplete="off" spellcheck="false"
          bind:value={input} oninput={onInput} placeholder="Filter by title or author"
          class="field pl-9 text-sm" />
      </div>
      <p role="status" class="text-sm text-ink-2 empty:hidden">{#if summaryParts}<span class="data font-semibold text-brass">{summaryParts[1]}</span>{summaryParts[2]}{/if}</p>
    </div>

    {#each cards as provider (provider.id)}
      {#key provider.total}
        <ProviderCard {provider} {query} onmatched={onMatched} onchanged={load} />
      {/key}
    {/each}
  {/if}

  <!-- Kept while a reset reloads the list, so the focused button is not destroyed under the keyboard. -->
  {#if (providers !== null || resetting) && !loadFailed}
    <section aria-label="Feed link" class="pt-6 border-t border-rule">
      <!-- aria-disabled, not disabled: a disabled button drops the keyboard focus; resetLink ignores a second press. -->
      <button type="button" onclick={resetLink} aria-disabled={resetting ? 'true' : undefined} class="btn btn-danger">
        <KeyRound class="w-4 h-4" aria-hidden="true" /> Reset my feed link
      </button>
    </section>
  {/if}
</div>
