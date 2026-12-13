<script lang="ts">
  import '../app.css';
  import {
    LibraryBig, Compass, History, MonitorSmartphone, Activity, Settings, UserRound, BookOpen, LogOut, ChevronDown, CircleUserRound,
    Plug,
  } from '@lucide/svelte';
  import { attentionLabel } from '#lib/features.js';
  import { auth, isAuthError, sessionExpired } from '#lib/auth.svelte.js';
  import { logout as apiLogout, getBuildInfo, getMe, type BuildInfo } from '#lib/api.js';
  import { goto } from '$app/navigation';
  import { browser } from '$app/env';
  import { page } from '$app/state';
  import MiniPlayer from '#lib/components/MiniPlayer.svelte';
  import SkipToast from '#lib/components/SkipToast.svelte';
  import NowPlayingPanel from '#lib/components/NowPlayingPanel.svelte';
  import Toasts from '#lib/components/Toasts.svelte';
  import ThemeSwitch from '#lib/components/ThemeSwitch.svelte';
  import { untrack } from 'svelte';
  import { player } from '#lib/player.svelte.js';
  import { nowPlaying } from '#lib/nowPlaying.svelte.js';
  import { adoptUpNext, upNext } from '#lib/upNext.svelte.js';
  import { cueTarget } from '#lib/upNextLogic.js';
  import { localClear } from '#lib/positions.js';
  import { getWebSettings, peekWebSettings } from '#lib/webDevice.js';

  let { children } = $props();
  let buildInfo = $state<BuildInfo | null>(null);
  let accountMenu = $state<HTMLElement | null>(null);

  const DOCS_URL = 'https://thekoma.github.io/rpodder/';

  // Providers, after Library, once the user can read a provider that has podcasts.
  let nav = $derived([
    { href: '/subscriptions', label: 'Library', icon: LibraryBig, match: (p: string) => p === '/' || p.startsWith('/subscriptions') },
    ...(auth.providers
      ? [{ href: '/providers', label: 'Providers', icon: Plug, match: (p: string) => p.startsWith('/providers') }]
      : []),
    { href: '/discover', label: 'Discover', icon: Compass, match: (p: string) => p.startsWith('/discover') },
    { href: '/history', label: 'History', icon: History, match: (p: string) => p.startsWith('/history') },
    { href: '/devices', label: 'Devices', icon: MonitorSmartphone, match: (p: string) => p.startsWith('/devices') },
  ]);

  let path = $derived(page.url.pathname);
  let authPage = $derived(['/login', '/register', '/reset-password'].includes(path));
  let hasPlayer = $derived(auth.loggedIn && !!player.episode);

  // Bring back the episode of the last session after a page reload (paused; once per page load).
  $effect(() => {
    if (browser && auth.loggedIn && auth.username) player.restore(auth.username);
  });

  // Up next follows the logged-in account.
  $effect(() => {
    if (browser) adoptUpNext(auth.loggedIn ? auth.username : null);
  });

  // With nothing to restore, the head of Up next waits in the bar, paused. The restore above sets
  // player.episode first, so a restored episode wins. Each head is cued at most once per page and user.
  let cued: string | null = null; // plain: writing it must not re-run the effect
  $effect(() => {
    if (!browser) return;
    const username = auth.loggedIn ? auth.username : null;
    const target = cueTarget({
      username, list: upNext, playerBusy: !!player.episode || player.loading,
      closed: player.closedThisPage, cued,
    });
    if (!username || !target) return;
    cued = target.key;
    untrack(() => player.cue(username, target.item));
  });

  // Close the account menu on navigation.
  $effect(() => {
    path;
    accountMenu?.hidePopover?.();
  });

  $effect(() => {
    if (!browser) return;
    if (auth.loggedIn) {
      const username = auth.username;
      getMe().then(me => {
        if (!me) return;
        auth.setAdmin(me.is_admin);
        auth.setEpisodeCache(me.episode_cache === true);
        auth.setAttention(me.attention ?? 0);
        auth.setProviders(me.providers === true);
      }).catch((e) => {
        // Pages that swallow a 401 (the directory, when private) would otherwise show empty lists.
        if (isAuthError(e)) sessionExpired(username);
      });
      getBuildInfo().then(h => { buildInfo = h; });
    } else {
      buildInfo = null;
    }
  });

  async function syncSetting(username: string): Promise<boolean | null> {
    const cached = peekWebSettings(username);
    if (cached) return cached.syncPositions;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const timeout = new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('timeout')), 2000); });
      return (await Promise.race([getWebSettings(username), timeout])).syncPositions;
    } catch {
      return null;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  async function handleLogout() {
    accountMenu?.hidePopover?.();
    const username = auth.username;
    if (username) {
      const sync = await syncSetting(username);
      await player.close({ timeoutMs: 3000 });
      // D7: with sync off the local positions are the only copy, keep them.
      if (sync === true) localClear(username);
      await apiLogout(username);
    }
    auth.logout();
    goto('/login');
  }
</script>

<div class="min-h-dvh flex flex-col bg-ground text-ink">
  <!-- Shell bar -->
  <header class="sticky top-0 z-50 bg-shell text-shell-ink">
    <div class="max-w-6xl mx-auto h-14 px-4 flex items-center gap-6">
      <a href={auth.loggedIn ? '/subscriptions' : '/'} class="flex items-center gap-2 shrink-0 hover:opacity-90 transition-opacity">
        <img src="/logo.svg" alt="" class="h-7 w-auto invert" />
        <span class="text-[1.0625rem] font-bold tracking-[-0.01em]">rpodder</span>
      </a>

      {#if auth.loggedIn}
        <nav aria-label="Main" class="hidden md:flex items-stretch h-full gap-1">
          {#each nav as item (item.href)}
            {@const active = item.match(path)}
            <a href={item.href} aria-current={active ? 'page' : undefined}
              class="relative flex items-center px-3 text-sm font-semibold transition-colors
                {active ? 'text-shell-ink' : 'text-shell-ink-2 hover:text-shell-ink'}">
              {item.label}
              {#if active}<span class="absolute left-3 right-3 bottom-0 h-[3px] bg-red rounded-t-[2px]"></span>{/if}
            </a>
          {/each}
          {#if auth.isAdmin}
            {@const active = path.startsWith('/status')}
            <a href="/status" aria-current={active ? 'page' : undefined}
              aria-label={auth.attention > 0 ? `Status, ${attentionLabel(auth.attention)}` : undefined}
              class="relative flex items-center gap-1.5 px-3 text-sm font-semibold transition-colors
                {active ? 'text-shell-ink' : 'text-shell-ink-2 hover:text-shell-ink'}">
              Status
              {#if auth.attention > 0}<span aria-hidden="true" class="count-badge">{auth.attention}</span>{/if}
              {#if active}<span class="absolute left-3 right-3 bottom-0 h-[3px] bg-red rounded-t-[2px]"></span>{/if}
            </a>
          {/if}
        </nav>

        <div class="ml-auto self-stretch flex items-center gap-1">
          {#if auth.isAdmin}
            {@const active = path.startsWith('/settings')}
            <a href="/settings" aria-label="Server settings" title="Server settings" aria-current={active ? 'page' : undefined}
              class="relative self-stretch flex items-center transition-colors {active ? 'text-shell-ink' : 'text-shell-ink-2 hover:text-shell-ink'}">
              <span class="w-9 h-9 flex items-center justify-center rounded-[6px] hover:bg-shell-2 transition-colors">
                <Settings class="w-5 h-5" aria-hidden="true" />
              </span>
              {#if active}<span class="absolute left-1.5 right-1.5 bottom-0 h-[3px] bg-red rounded-t-[2px]"></span>{/if}
            </a>
          {/if}
          <button popovertarget="account-menu"
            aria-label={auth.isAdmin && auth.attention > 0 ? `${auth.username}, ${attentionLabel(auth.attention)}` : undefined}
            class="flex items-center gap-2 h-9 pl-2 pr-2.5 rounded-[6px] text-sm font-semibold text-shell-ink hover:bg-shell-2 transition-colors cursor-pointer">
            <CircleUserRound class="w-5 h-5 text-shell-ink-2" />
            <span class="max-w-[10rem] truncate">{auth.username}</span>
            {#if auth.isAdmin && auth.attention > 0}<span aria-hidden="true" class="count-badge md:hidden">{auth.attention}</span>{/if}
            <ChevronDown class="w-4 h-4 text-shell-ink-2" />
          </button>
        </div>
      {:else if !authPage}
        <a href="/login" class="ml-auto btn btn-sm bg-shell-ink text-shell hover:opacity-90">Sign in</a>
      {/if}
    </div>
  </header>

  {#if auth.loggedIn}
    <div id="account-menu" popover bind:this={accountMenu}
      class="m-0 fixed inset-auto top-14 right-3 sm:right-[max(0.75rem,calc((100vw-72rem)/2+0.75rem))] w-72 p-0 rounded-[6px] border border-rule bg-panel text-ink shadow-[var(--shadow-lift)]">
      <div class="px-4 pt-3 pb-3 border-b border-rule">
        <p class="font-bold truncate">{auth.username}</p>
        <p class="text-xs text-ink-3">{auth.isAdmin ? 'Administrator' : 'Member'}</p>
      </div>
      <div class="p-1.5">
        <a href="/account" class="flex items-center gap-2.5 px-2.5 h-9 rounded-[4px] text-sm hover:bg-panel-2">
          <UserRound class="w-4 h-4 text-ink-2" /> Account
        </a>
        {#if auth.isAdmin}
          <a href="/status" class="md:hidden flex items-center gap-2.5 px-2.5 h-9 rounded-[4px] text-sm hover:bg-panel-2">
            <Activity class="w-4 h-4 text-ink-2" /> Status
            {#if auth.attention > 0}<span class="data font-semibold text-brass">· {auth.attention}</span>{/if}
          </a>
        {/if}
        <a href={DOCS_URL} target="_blank" rel="noopener noreferrer" class="flex items-center gap-2.5 px-2.5 h-9 rounded-[4px] text-sm hover:bg-panel-2">
          <BookOpen class="w-4 h-4 text-ink-2" /> Documentation
        </a>
      </div>
      <div class="px-3 py-3 border-t border-rule">
        <ThemeSwitch />
      </div>
      <div class="p-1.5 border-t border-rule">
        <button onclick={handleLogout} class="w-full flex items-center gap-2.5 px-2.5 h-9 rounded-[4px] text-sm text-danger hover:bg-danger-soft cursor-pointer">
          <LogOut class="w-4 h-4" /> Log out
        </button>
      </div>
    </div>
  {/if}

  <Toasts />

  <!-- The docked Now playing panel (from 1024 px) pushes the page content instead of covering it. -->
  <div class="flex-1 flex flex-col {nowPlaying.open && player.episode ? 'lg:pr-[25rem]' : ''}">
    <main class="flex-1 w-full max-w-6xl mx-auto px-4 pt-6 sm:pt-8
      {auth.loggedIn ? (hasPlayer ? 'pb-44 md:pb-28' : 'pb-24 md:pb-10') : 'pb-10'}">
      {@render children()}

      {#if buildInfo}
        <footer class="mt-16 pt-4 border-t border-rule text-xs text-ink-3 data flex flex-wrap gap-x-3 gap-y-1">
          <span>rpodder {buildInfo.version}</span>
          {#if buildInfo.build_tag !== 'dev'}<span>{buildInfo.build_tag}</span>{/if}
          {#if buildInfo.build_sha !== 'local' && buildInfo.build_sha !== 'unknown'}<span>{buildInfo.build_sha.substring(0, 7)}</span>{/if}
          <span>{buildInfo.database}</span>
        </footer>
      {/if}
    </main>
  </div>

  <MiniPlayer />
  <NowPlayingPanel />
  <SkipToast />

  <!-- Phone tab bar -->
  {#if auth.loggedIn}
    <nav aria-label="Main" class="md:hidden fixed inset-x-0 bottom-0 z-40 bg-panel border-t border-rule pb-[env(safe-area-inset-bottom)]">
      <div class="grid {nav.length > 4 ? 'grid-cols-5' : 'grid-cols-4'} h-14">
        {#each nav as item (item.href)}
          {@const active = item.match(path)}
          {@const Icon = item.icon}
          <a href={item.href} aria-current={active ? 'page' : undefined}
            class="relative flex flex-col items-center justify-center gap-0.5 text-[0.6875rem] font-semibold
              {active ? 'text-ink' : 'text-ink-3'}">
            {#if active}<span class="absolute top-0 inset-x-6 h-[3px] bg-red rounded-b-[2px]"></span>{/if}
            <Icon class="w-5 h-5" />
            {item.label}
          </a>
        {/each}
      </div>
    </nav>
  {/if}
</div>
