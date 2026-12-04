<!-- The provider podcasts the user can read, one group per provider: subscribe in rpodder, or copy
     the personal feed link for a podcast app. -->
<script lang="ts">
  import { Plus, BookmarkCheck, Copy, Check, KeyRound } from '@lucide/svelte';
  import { goto } from '$app/navigation';
  import { browser } from '$app/env';
  import { getMyProviders, rotateFeedToken, type MyProvider, type MyProviderPodcast } from '#lib/api.js';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import { subscribe } from '#lib/webDevice.js';
  import { notify, notifyError } from '#lib/toast.svelte.js';
  import { plainText } from '#lib/format.js';
  import Cover from '#lib/components/Cover.svelte';

  const COPY_HINT = 'Paste this in AntennaPod, Kasts or any podcast app. It contains your personal key.';
  const RESET_QUESTION = 'Your current links stop working. In your podcast apps, add each feed again with its new link, then remove the old one; syncing does not update them. To stop following a feed, unsubscribe here: removing only the old link in an app keeps you subscribed.';
  const COPIED_MS = 2000;

  let providers = $state<MyProvider[] | null>(null);
  let loadFailed = $state(false);
  let subscribing = $state<string | null>(null);
  let copied = $state<string | null>(null);
  let resetting = $state(false);
  // A plain flag, not $state: the effect below sets it and must not re-run on its own write.
  let loaded = false;
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => {
    if (browser && !auth.username) goto('/login');
  });

  $effect(() => {
    if (!browser || loaded || !auth.username) return;
    loaded = true;
    void load();
  });

  $effect(() => () => clearTimeout(copyTimer));

  async function load() {
    const username = auth.username;
    try {
      providers = await getMyProviders();
      loadFailed = false;
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
      loadFailed = true;
    }
  }

  async function subscribeTo(podcast: MyProviderPodcast) {
    const username = auth.username;
    if (!username || subscribing) return;
    subscribing = podcast.url;
    try {
      await subscribe(username, podcast.url);
      podcast.subscribed = true;
      notify(`Subscribed to ${podcast.title}`);
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
      notifyError(`Couldn't subscribe to ${podcast.title}, try again.`);
    } finally {
      subscribing = null;
    }
  }

  async function copyLink(podcast: MyProviderPodcast) {
    try {
      await navigator.clipboard.writeText(podcast.feed_url);
    } catch {
      notifyError("Couldn't copy the feed link.");
      return;
    }
    copied = podcast.url;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copied = null; }, COPIED_MS);
  }

  async function resetLink() {
    const username = auth.username;
    if (resetting || !confirm(RESET_QUESTION)) return;
    resetting = true;
    try {
      await rotateFeedToken();
      copied = null;
      await load();
      notify('Your feed links are new');
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return; }
      notifyError("Couldn't reset your feed link, try again.");
    } finally {
      resetting = false;
    }
  }

  let groups = $derived((providers ?? []).filter(p => p.podcasts.length > 0));
</script>

<svelte:head><title>Providers · rpodder</title></svelte:head>

<div class="space-y-8">
  <header class="space-y-1.5">
    <h1 class="text-[1.625rem] sm:text-[1.75rem] font-bold tracking-[-0.02em] leading-tight">Providers</h1>
    <p class="text-sm text-ink-2"><b class="font-semibold text-ink">Copy feed link</b> · {COPY_HINT}</p>
  </header>

  {#if loadFailed}
    <p role="alert" class="text-sm text-danger">Couldn't load your providers. Reload the page to try again.</p>
  {:else if providers === null}
    <div class="space-y-3" aria-busy="true">
      <div class="skeleton h-5 w-40"></div>
      <div class="panel divide-y divide-rule">
        {#each [0, 1, 2] as i (i)}
          <div class="flex gap-4 px-4 py-3"><div class="skeleton w-14 h-14"></div><div class="flex-1 space-y-2 pt-1"><div class="skeleton h-4 w-1/3"></div><div class="skeleton h-3 w-2/3"></div></div></div>
        {/each}
      </div>
    </div>
  {:else if groups.length === 0}
    <p class="text-sm text-ink-2">No provider podcasts are available to you yet.</p>
  {:else}
    {#each groups as group (group.id)}
      <section aria-labelledby="provider-{group.id}" class="space-y-3">
        <h2 id="provider-{group.id}" class="text-base font-bold">{group.name}</h2>
        <ul class="panel divide-y divide-rule">
          {#each group.podcasts as podcast (podcast.url)}
            {@const description = plainText(podcast.description)}
            {@const href = `/discover/podcast?url=${encodeURIComponent(podcast.url)}`}
            <li class="grid grid-cols-[minmax(0,1fr)] sm:grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-2 items-center px-3 sm:px-4 py-3 hover:bg-panel-2 transition-colors">
              <a {href} class="group flex gap-3 sm:gap-4 items-start sm:items-center min-w-0">
                <Cover src={podcast.logo_url} title={podcast.title} size="md" />
                <span class="block min-w-0">
                  <span class="block font-semibold leading-snug group-hover:underline">{podcast.title}</span>
                  {#if description}<span class="text-sm text-ink-2 mt-0.5 line-clamp-2">{description}</span>{/if}
                </span>
              </a>
              <div class="pl-[4.25rem] sm:pl-0 flex flex-wrap items-center gap-2">
                {#if podcast.subscribed}
                  <a {href} class="btn btn-secondary btn-sm sm:min-w-[7.375rem]">
                    <BookmarkCheck class="w-4 h-4 text-primary" aria-hidden="true" /> Subscribed
                  </a>
                {:else}
                  <button type="button" onclick={() => subscribeTo(podcast)} disabled={subscribing !== null}
                    class="btn btn-secondary btn-sm sm:min-w-[7.375rem]">
                    <Plus class="w-4 h-4" aria-hidden="true" /> Subscribe
                  </button>
                {/if}
                <button type="button" onclick={() => copyLink(podcast)} title={COPY_HINT} aria-live="polite"
                  class="btn btn-quiet btn-sm sm:min-w-[8.25rem] {copied === podcast.url ? '!text-success' : ''}">
                  {#if copied === podcast.url}
                    <Check class="w-4 h-4" aria-hidden="true" /> Copied
                  {:else}
                    <Copy class="w-4 h-4" aria-hidden="true" /> Copy feed link
                  {/if}
                </button>
              </div>
            </li>
          {/each}
        </ul>
      </section>
    {/each}
  {/if}

  {#if providers !== null && !loadFailed}
    <section aria-label="Feed link" class="pt-6 border-t border-rule">
      <button type="button" onclick={resetLink} disabled={resetting} class="btn btn-danger">
        <KeyRound class="w-4 h-4" aria-hidden="true" /> Reset my feed link
      </button>
    </section>
  {/if}
</div>
