<!-- The Providers section of Server settings (docs/specs/provider-plugins.md, "UX flow"): one card per
     provider row, opened with Settings into its schema form, Enabled and Access; then Install from
     GitHub and the GitHub token. Check for updates sits beside the heading when a plugin comes from
     GitHub. -->
<script lang="ts">
  import {
    RefreshCw, ChevronDown, ChevronUp, Users, TriangleAlert, CircleAlert, CircleArrowUp, Trash2, Download, Check, Info,
  } from '@lucide/svelte';
  import { tick } from 'svelte';
  import { browser } from '$app/env';
  import {
    ApiError, getAdminProviders, getAdminUsers, putAdminProvider, syncAdminProvider, installAdminProvider,
    updateAdminProvider, deleteAdminProvider, putGithubToken, checkProviderUpdates,
    type AdminProvider, type AdminProviders, type AdminProviderPatch, type ProviderAccess,
  } from '#lib/api.js';
  import { auth, sessionExpired } from '#lib/auth.svelte.js';
  import { notify } from '#lib/toast.svelte.js';
  import {
    configToForm, formToConfig, fieldErrors, healthText, skippedLines, timeAgo, replacedBuiltinName, type ProviderForm,
    updateCheckLines, lastChecked, tokenSourceText, type UpdateCheckLines,
  } from '#lib/providers.js';
  import ProviderConfigForm from './ProviderConfigForm.svelte';

  /** `onsaved`: after a call that changes a plugin, so the Status badge follows. */
  let { onsaved }: { onsaved?: () => void } = $props();

  const POLL_MS = 3000;
  const POLL_MAX_MS = 2 * 60_000;
  const BUSY_TEXT = 'The plugin is syncing; try again in a few minutes.';
  const REMOVE_QUESTION = 'Delete the plugin file? Its podcasts and feeds stay, but stop updating.';
  const NOT_LOADED_TEXT = 'Plugin not loaded. Its podcasts and feeds stay, but stop updating until it is installed again.';
  const RISK_TEXT = "I install this plugin at my own risk. A plugin runs with rpodder's permissions, and I am responsible for the terms of the service it connects to.";

  /** What one card edits; `form` and `original` come from `configToForm` of the card's config. */
  interface Card {
    form: ProviderForm;
    original: ProviderForm;
    enabled: boolean;
    access: ProviderAccess;
    users: string[];
    errors: Record<string, string>;
    saving: boolean;
    open: boolean;
    /** The error of a Save that names no field, shown above Save. */
    formError: string;
    /** The error of Sync now, Update or Remove, shown under the card's head. */
    actionError: string;
  }

  let data = $state<AdminProviders | null>(null);
  let cards = $state<Record<string, Card>>({});
  let acting = $state<Record<string, boolean>>({});
  let allUsers = $state<string[]>([]);
  let loadFailed = $state(false);
  let pollExpired = $state(false);
  let now = $state(Date.now());
  // A plain flag, not $state: the effect below sets it and must not re-run on its own write.
  let loaded = false;
  // Bumped by every read and every local change: an older read that lands late is dropped.
  let generation = 0;

  let repo = $state('');
  let accepted = $state(false);
  let installing = $state(false);
  let installError = $state('');
  let replaceName = $state<string | null>(null);
  let replaceButton = $state<HTMLButtonElement | null>(null);

  let token = $state('');
  let tokenBusy = $state(false);
  let tokenError = $state('');

  let checking = $state(false);
  let checkLines = $state<UpdateCheckLines | null>(null);
  let checkNote = $state('');
  let checkError = $state('');
  // The server checks only plugins installed from GitHub, the ones with a repository.
  let fromGithub = $derived(data?.providers.some(p => p.repo) ?? false);
  let checkedAt = $derived(data ? lastChecked(data.providers) : null);
  let tokenLine = $derived(data ? tokenSourceText(data.github_token_source, data.github_token_env) : null);

  $effect(() => {
    if (!browser || loaded) return;
    loaded = true;
    void load();
  });

  // While a card syncs, the list is read again every 3 s, for at most 2 min.
  let anySyncing = $derived(data?.providers.some(p => p.syncing) ?? false);
  $effect(() => {
    if (!browser || !anySyncing || pollExpired) return;
    const started = Date.now();
    const timer = setInterval(() => {
      if (Date.now() - started >= POLL_MAX_MS) pollExpired = true;
      else void refresh();
    }, POLL_MS);
    return () => clearInterval(timer);
  });

  // A sync's health and error land when it ends, after `onsaved` ran for its start.
  let wasSyncing = false;
  $effect(() => {
    if (wasSyncing && !anySyncing) onsaved?.();
    wasSyncing = anySyncing;
  });

  // Keeps "Last sync: N min ago" current.
  $effect(() => {
    if (!browser) return;
    const timer = setInterval(() => { now = Date.now(); }, 30_000);
    return () => clearInterval(timer);
  });

  async function load() {
    const mine = ++generation;
    const [list, users] = await Promise.all([
      getAdminProviders().catch((e: unknown) => { handleAuth(e); return null; }),
      getAdminUsers().catch(() => []),
    ]);
    allUsers = users.map(u => u.username).sort((a, b) => a.localeCompare(b, undefined, { sensitivity: 'base' }));
    if (!list) { loadFailed = true; return; }
    if (mine === generation) apply(list);
  }

  async function refresh() {
    const mine = ++generation;
    try {
      const list = await getAdminProviders();
      if (mine === generation) apply(list);
    } catch (e) {
      handleAuth(e);
    }
  }

  function fresh(p: AdminProvider, prev?: Card): Card {
    return {
      form: configToForm(p.config_fields, p.config),
      original: configToForm(p.config_fields, p.config),
      enabled: p.enabled,
      access: p.access,
      users: [...p.users],
      errors: {},
      saving: false,
      open: prev?.open ?? false,
      formError: '',
      actionError: prev?.actionError ?? '',
    };
  }

  const sameNames = (a: string[], b: string[]) =>
    a.length === b.length && a.every(n => b.some(m => m.toLowerCase() === n.toLowerCase()));

  /** The admin changed something in this card that is not saved yet. */
  function edited(c: Card, p: AdminProvider): boolean {
    return c.enabled !== p.enabled || c.access !== p.access || !sameNames(c.users, p.users)
      || Object.keys(formToConfig(p.config_fields, c.form, c.original)).length > 0;
  }

  const sameSchema = (a: AdminProvider, b: AdminProvider) =>
    a.origin === b.origin && a.version === b.version && JSON.stringify(a.config_fields) === JSON.stringify(b.config_fields);

  /** A card keeps what the admin is editing, unless the plugin's origin, version or settings changed. */
  const keepsEdits = (card: Card | undefined, old: AdminProvider | undefined, p: AdminProvider): card is Card =>
    !!card && !!old && sameSchema(old, p) && (card.saving || edited(card, old));

  /** A new list: a card keeps what the admin is editing, every other card follows the server. */
  function apply(list: AdminProviders) {
    const before = data?.providers ?? [];
    const next: Record<string, Card> = {};
    for (const p of list.providers) {
      const card = cards[p.id];
      const old = before.find(o => o.id === p.id);
      next[p.id] = keepsEdits(card, old, p) ? card : fresh(p, card);
    }
    cards = next;
    data = list;
    now = Date.now();
  }

  /**
   * One plugin from the server. After Save the form starts again; Sync now and Update keep unsaved
   * edits unless the plugin changed (`keepsEdits`: a new version starts the card again).
   */
  function replaceCard(p: AdminProvider, keepEditing = false) {
    generation++;
    if (!data) return;
    const card = cards[p.id];
    const old = data.providers.find(o => o.id === p.id);
    if (!(keepEditing && keepsEdits(card, old, p))) cards[p.id] = fresh(p, card);
    data.providers = data.providers.map(o => (o.id === p.id ? p : o));
  }

  /** A 401 ends the session; true when it did. */
  function handleAuth(e: unknown): boolean {
    if (e instanceof ApiError && e.status === 401) {
      sessionExpired(auth.username);
      return true;
    }
    return false;
  }

  function messageOf(e: unknown): string {
    if (e instanceof ApiError) return e.status === 0 ? "Couldn't reach the server." : e.message;
    return 'Something went wrong.';
  }

  async function save(e: SubmitEvent, p: AdminProvider) {
    e.preventDefault();
    const id = p.id;
    const c = cards[id];
    if (!c || c.saving) return;
    c.saving = true;
    c.errors = {};
    c.formError = '';
    // A missing plugin takes no config, and no `enabled: true` (409 not_loaded): only turning it off.
    const patch: AdminProviderPatch = p.origin === 'missing'
      ? { access: c.access, users: [...c.users], ...(c.enabled ? {} : { enabled: false }) }
      : { enabled: c.enabled, access: c.access, users: [...c.users], config: formToConfig(p.config_fields, c.form, c.original) };
    try {
      const next = await putAdminProvider(id, patch);
      replaceCard(next);
      if (next.syncing) pollExpired = false;
      notify(`${next.name}: settings saved`);
      onsaved?.();
    } catch (err) {
      const cur = cards[id];
      if (!cur) return;
      cur.saving = false;
      if (handleAuth(err)) return;
      if (err instanceof ApiError && err.fields && err.fields.length > 0) {
        const known = err.fields.filter(k => p.config_fields.some(f => f.key === k));
        cur.errors = fieldErrors(err.code, known, err.message);
        if (known.length < err.fields.length) cur.formError = err.message;
        await tick();
        document.querySelector<HTMLElement>(`#prov-${id}-settings [aria-invalid="true"]`)?.focus();
      } else {
        cur.formError = messageOf(err);
      }
    }
  }

  function setActionError(id: string, text: string) {
    const c = cards[id];
    if (c) c.actionError = text;
  }

  async function act(p: AdminProvider, kind: 'sync' | 'update' | 'remove') {
    if (kind === 'remove' && !confirm(REMOVE_QUESTION)) return;
    const id = p.id;
    acting[id] = true;
    setActionError(id, '');
    try {
      if (kind === 'sync') {
        replaceCard(await syncAdminProvider(id), true);
        pollExpired = false;
      } else if (kind === 'update') {
        const next = await updateAdminProvider(id);
        replaceCard(next, true);
        notify(`${next.name} updated`);
      } else {
        await deleteAdminProvider(id);
        notify(`${p.name} removed`);
      }
      onsaved?.();
    } catch (err) {
      if (!handleAuth(err)) {
        const busy = kind !== 'sync' && err instanceof ApiError && err.code === 'busy';
        setActionError(id, busy ? BUSY_TEXT : messageOf(err));
      }
    } finally {
      acting[id] = false;
      await refresh();
    }
  }

  function toggleUser(id: string, name: string, on: boolean) {
    const c = cards[id];
    const others = c.users.filter(u => u.toLowerCase() !== name.toLowerCase());
    c.users = on ? [...others, name] : others;
  }

  async function install(replaceBuiltin: boolean) {
    const name = repo.trim();
    if (!name || !accepted || installing) return;
    installing = true;
    installError = '';
    replaceName = null;
    try {
      const p = await installAdminProvider(name, replaceBuiltin);
      notify(`Installed ${p.name}`);
      repo = '';
      accepted = false;
      onsaved?.();
    } catch (err) {
      if (handleAuth(err)) return;
      if (err instanceof ApiError && err.code === 'replaces_builtin') {
        replaceName = replacedBuiltinName(err.message) ?? 'provider';
        await tick();
        replaceButton?.focus();
      } else {
        installError = messageOf(err);
      }
    } finally {
      installing = false;
      await refresh();
    }
  }

  async function checkUpdates() {
    checking = true;
    checkLines = null;
    checkNote = '';
    checkError = '';
    const mine = ++generation;
    try {
      const res = await checkProviderUpdates();
      if (mine === generation) apply(res.list);
      checkLines = updateCheckLines(res.check, Object.fromEntries(res.list.providers.map(p => [p.id, p.name])));
    } catch (err) {
      if (err instanceof ApiError && err.code === 'busy') checkNote = err.message;
      else if (!handleAuth(err)) checkError = "Couldn't check for updates. Try again.";
    } finally {
      checking = false;
    }
  }

  async function saveToken(value: string | null) {
    tokenBusy = true;
    tokenError = '';
    try {
      await putGithubToken(value);
      token = '';
      notify(value === null ? 'GitHub token cleared' : 'GitHub token saved');
    } catch (err) {
      if (!handleAuth(err)) tokenError = messageOf(err);
    } finally {
      tokenBusy = false;
      await refresh();
    }
  }

  const accessText = (p: AdminProvider) =>
    p.access === 'all' ? 'All users' : `Only these users: ${p.users.length > 0 ? p.users.join(', ') : 'none'}`;

  const attentionText = (p: AdminProvider) =>
    `Disabled after the update to ${p.version ?? 'a new version'}${p.attention?.detail ? `: ${p.attention.detail}` : ''}. Fill it in and enable the plugin again.`;
</script>

{#snippet errorLine(text: string)}
  <p role="alert" class="flex gap-2 items-start text-sm text-danger">
    <CircleAlert class="w-4 h-4 mt-0.5 shrink-0" aria-hidden="true" />{text}
  </p>
{/snippet}

<!-- The environment variable's name in a sentence, set as data. -->
{#snippet envText(text: string)}
  {#each text.split(/(RPODDER_GITHUB_TOKEN)/) as part, i (i)}{#if part === 'RPODDER_GITHUB_TOKEN'}<span class="data">{part}</span>{:else}{part}{/if}{/each}
{/snippet}

<section id="providers" aria-labelledby="providers-heading" class="flex scroll-mt-20 flex-col gap-3">
  <div class="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
    <h2 id="providers-heading" class="text-base font-bold">Providers</h2>
    {#if data && fromGithub}
      <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[0.8125rem] text-ink-3">
        {#if checkedAt}<span>Last checked <span class="data">{timeAgo(checkedAt, now)}</span></span>{/if}
        <button type="button" onclick={checkUpdates} disabled={checking} class="btn btn-quiet btn-sm">
          <RefreshCw class="w-4 h-4 {checking ? 'animate-spin' : ''}" aria-hidden="true" /> Check for updates
        </button>
      </div>
    {/if}
  </div>
  {#if data && fromGithub}
    <!-- Present before a check, so the result is announced when it fills in. Empty, it takes back
         the section's gap instead of hiding, which could keep the result from being announced. -->
    <div role="status" class="flex flex-col gap-1.5 {checkLines || checkNote ? '' : '-mt-3'}">
      {#if checkLines?.head}
        <p class="flex gap-2 items-start text-sm text-ink-2">
          {#if checkLines.tone === 'update'}
            <CircleArrowUp class="w-4 h-4 mt-0.5 shrink-0 text-brass" aria-hidden="true" />
          {:else if checkLines.tone === 'ok'}
            <Check class="w-4 h-4 mt-0.5 shrink-0 text-success" aria-hidden="true" />
          {:else}
            <Info class="w-4 h-4 mt-0.5 shrink-0 text-ink-3" aria-hidden="true" />
          {/if}
          {checkLines.head}
        </p>
      {/if}
      {#if checkLines && checkLines.warnings.length > 0}
        <div class="flex gap-2 items-start text-sm text-ink-2">
          <TriangleAlert class="w-4 h-4 mt-0.5 shrink-0 text-warning" aria-hidden="true" />
          <ul class="flex flex-col gap-1">
            {#each checkLines.warnings as line, i (i)}<li>{@render envText(line)}</li>{/each}
          </ul>
        </div>
      {/if}
      {#if checkNote}
        <p class="flex gap-2 items-start text-sm text-ink-2"><Info class="w-4 h-4 mt-0.5 shrink-0 text-ink-3" aria-hidden="true" />{checkNote}</p>
      {/if}
    </div>
    {#if checkError}{@render errorLine(checkError)}{/if}
  {/if}

  {#if loadFailed}
    {@render errorLine("Couldn't load the providers. Reload the page to try again.")}
  {:else if !data}
    <div class="space-y-3" aria-busy="true"><div class="skeleton h-20 w-full"></div><div class="skeleton h-20 w-full"></div></div>
  {:else}
    {#if !data.feeds_enabled}
      <div role="status" class="notice border-warning/40">
        <TriangleAlert class="w-5 h-5 text-warning shrink-0" aria-hidden="true" />
        <p>Set <span class="data">RPODDER_BASE_URL</span> to serve provider feeds. <a href="/status#plugins" class="font-semibold text-ink underline underline-offset-[3px]">How to set it</a></p>
      </div>
    {/if}

    {#each data.providers as p (p.id)}
      {@const c = cards[p.id]}
      {@const open = c?.open ?? false}
      {@const missing = p.origin === 'missing'}
      {@const busy = acting[p.id] === true}
      {@const skipped = skippedLines(p.last_sync_report)}
      {@const syncError = p.last_sync_error && (!p.health || p.health.status === 'ok') ? p.last_sync_error : null}
      <article aria-labelledby="prov-{p.id}-name"
        class="flex flex-col {open ? 'catalog-card px-4 sm:px-6 pt-5 pb-6 gap-4' : 'panel px-4 sm:px-5 py-4 gap-2.5'}">
        <div class="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
          <div class="min-w-0">
            {#if missing}
              <h3 id="prov-{p.id}-name" class="data text-base font-semibold">{p.id}</h3>
            {:else}
              <h3 id="prov-{p.id}-name" class="text-base font-bold flex flex-wrap items-center gap-2">
                {p.name}
                {#if !p.enabled}<span class="stamp text-ink-3">Disabled</span>{/if}
                {#if p.update_available && p.latest_tag}
                  <span class="tag bg-brass-soft text-brass">Update available: <span class="data">{p.latest_tag}</span></span>
                {/if}
              </h3>
              <p class="text-xs text-ink-3 mt-0.5">
                <!-- Svelte trims spaces at the edges of a block, so the separators are expressions. -->
                <span class="data">{p.id}{#if p.version}{' · '}{p.version}{/if}</span>{' · '}
                {#if p.origin === 'github'}
                  From <span class="data">{p.repo}</span>{#if p.installed_tag}{' @ '}<span class="data">{p.installed_tag}</span>{/if}
                {:else if p.origin === 'builtin'}
                  Built in
                {:else}
                  Local file
                {/if}
              </p>
            {/if}
          </div>
          <div class="flex flex-wrap gap-1">
            <!-- A plugin that stopped loading after an install is repaired by Update too. -->
            {#if p.update_available || (missing && p.repo)}
              <button type="button" onclick={() => act(p, 'update')} disabled={busy} class="btn btn-secondary btn-sm">
                <CircleArrowUp class="w-4 h-4" aria-hidden="true" /> Update
              </button>
            {/if}
            {#if p.origin === 'github'}
              <button type="button" onclick={() => act(p, 'remove')} disabled={busy} class="btn btn-quiet btn-sm text-danger hover:!bg-danger-soft">
                <Trash2 class="w-4 h-4" aria-hidden="true" /> Remove
              </button>
            {/if}
            {#if !missing}
              <button type="button" onclick={() => act(p, 'sync')} disabled={busy || p.syncing || !p.enabled || !data.feeds_enabled}
                class="btn btn-quiet btn-sm">
                <RefreshCw class="w-4 h-4 {p.syncing ? 'animate-spin' : ''}" aria-hidden="true" /> Sync now
              </button>
            {/if}
            <button type="button" onclick={() => { if (c) c.open = !c.open; }} aria-expanded={open} aria-controls="prov-{p.id}-settings"
              class="btn btn-quiet btn-sm {open ? '!bg-panel-2 !text-ink' : ''}">
              Settings
              {#if open}<ChevronUp class="w-4 h-4" aria-hidden="true" />{:else}<ChevronDown class="w-4 h-4" aria-hidden="true" />{/if}
            </button>
          </div>
        </div>

        {#if c?.actionError}{@render errorLine(c.actionError)}{/if}

        {#if missing}
          <div class="flex gap-2.5 items-start px-3.5 py-2.5 rounded-[6px] text-sm bg-warning-soft border border-warning/35">
            <TriangleAlert class="w-[18px] h-[18px] text-warning shrink-0 mt-0.5" aria-hidden="true" />
            <p>{NOT_LOADED_TEXT}</p>
          </div>
        {:else if p.attention}
          <div role="status" class="flex gap-2.5 items-start px-3.5 py-2.5 rounded-[6px] text-sm bg-danger-soft border border-danger/35">
            <TriangleAlert class="w-[18px] h-[18px] text-danger shrink-0 mt-0.5" aria-hidden="true" />
            <p>{attentionText(p)}</p>
          </div>
        {/if}

        <div class="flex flex-wrap items-center gap-x-5 gap-y-1.5 text-sm text-ink-2">
          {#if !missing}
            {#if p.syncing}
              <span class="inline-flex items-center gap-2 font-semibold text-ink">
                <!-- The skip-button LED's breathing brass: working. Still under reduced motion. -->
                <span class="w-[9px] h-[9px] rounded-full bg-brass shrink-0
                  {pollExpired ? '' : 'motion-safe:animate-[led-breathe_1.4s_ease-in-out_infinite]'}" aria-hidden="true"></span>
                {pollExpired ? 'Still syncing; reload later' : 'Syncing…'}
              </span>
            {:else if !p.health}
              <span role="img" aria-label="Not checked yet" title="Not checked yet"
                class="w-[9px] h-[9px] rounded-full shrink-0 shadow-[inset_0_0_0_2px_var(--ink-3)]"></span>
            {:else if p.health.status === 'ok'}
              <span class="inline-flex items-center gap-2 font-semibold text-ink">
                <span class="w-[9px] h-[9px] rounded-full bg-success shrink-0" aria-hidden="true"></span>{healthText('ok', p.health.message)}
              </span>
            {:else}
              <!-- A failed check: a chip led by a square mark, so shape tells it from OK as well as colour. -->
              <span class="tag h-auto min-h-6 py-0.5 whitespace-normal text-[0.8125rem] bg-danger-soft text-danger">
                <span class="w-2 h-2 rounded-[2px] bg-danger shrink-0" aria-hidden="true"></span>{healthText(p.health.status, p.health.message)}
              </span>
            {/if}
          {/if}
          {#if p.podcasts > 0 || p.last_sync_at}
            <span><b class="data font-semibold text-brass">{p.podcasts.toLocaleString()}</b> {p.podcasts === 1 ? 'podcast' : 'podcasts'}</span>
          {/if}
          {#if p.last_sync_at}
            <span>Last sync: <span class="data">{timeAgo(p.last_sync_at, now)}</span></span>
          {/if}
          {#if !open}
            <span class="inline-flex items-center gap-1.5"><Users class="w-4 h-4 shrink-0" aria-hidden="true" />{accessText(p)}</span>
          {/if}
        </div>

        {#if skipped.length > 0 || syncError || p.process === 'down'}
          <ul class="pt-2.5 border-t border-card-rule text-[0.8125rem] text-ink-2 flex flex-col gap-0.5">
            {#each skipped as line (line.text)}
              <li><span class="data">{line.count.toLocaleString()}</span> {line.text}</li>
            {/each}
            {#if syncError}<li class="text-danger">Sync error: {syncError}</li>{/if}
            {#if p.process === 'down'}
              <li class="flex flex-wrap gap-x-2 items-baseline">
                <span class="whitespace-nowrap">Process <span class="stamp text-danger">Down</span></span>
                {#if p.process_message}<span>{p.process_message}</span>{/if}
              </li>
            {/if}
          </ul>
        {/if}

        {#if open && c}
          <form id="prov-{p.id}-settings" onsubmit={(e) => save(e, p)} aria-label="Settings of {p.name}"
            class="border-t border-card-rule pt-5 flex flex-col gap-6">
            <!-- A missing plugin can only be turned off. -->
            <label class="inline-flex items-center gap-2.5 text-[0.9375rem] font-semibold self-start">
              <input type="checkbox" bind:checked={cards[p.id].enabled} disabled={c.saving || (missing && !p.enabled)} />
              Enabled
            </label>

            {#if !missing && p.config_fields.length > 0}
              <ProviderConfigForm fields={p.config_fields} bind:form={cards[p.id].form} errors={c.errors}
                secretsSet={p.secrets_set} disabled={c.saving} />
            {/if}

            <div class="border-t border-card-rule pt-5">
              <fieldset class="min-w-0">
                <legend class="text-[0.9375rem] font-bold mb-2.5">Access</legend>
                <div class="flex flex-col gap-2.5">
                  <label class="inline-flex items-center gap-2.5 text-sm self-start">
                    <input type="radio" name="prov-{p.id}-access" value="all" bind:group={cards[p.id].access} disabled={c.saving} />
                    All users
                  </label>
                  <label class="inline-flex items-center gap-2.5 text-sm self-start">
                    <input type="radio" name="prov-{p.id}-access" value="users" bind:group={cards[p.id].access} disabled={c.saving} />
                    Only these users
                  </label>
                  {#if c.access === 'users'}
                    {#if allUsers.length > 0}
                      <div role="group" aria-label="Users with access"
                        class="ml-[1.625rem] max-w-xl bg-sunk border border-rule rounded-[6px] px-4 py-3 grid grid-cols-2 sm:grid-cols-3 gap-x-4 gap-y-2 text-sm">
                        {#each allUsers as name (name)}
                          <label class="flex items-center gap-2 min-w-0">
                            <input type="checkbox" checked={c.users.some(u => u.toLowerCase() === name.toLowerCase())} disabled={c.saving}
                              onchange={(e) => toggleUser(p.id, name, e.currentTarget.checked)} />
                            <span class="truncate">{name}</span>
                          </label>
                        {/each}
                      </div>
                    {:else}
                      <p class="hint ml-[1.625rem]">No users to choose from.</p>
                    {/if}
                  {/if}
                </div>
              </fieldset>
            </div>

            <div class="border-t border-card-rule pt-5 flex flex-col gap-3 items-start">
              {#if c.formError}{@render errorLine(c.formError)}{/if}
              <button type="submit" disabled={c.saving} class="btn btn-primary">{c.saving ? 'Saving…' : 'Save'}</button>
            </div>
          </form>
        {/if}
      </article>
    {:else}
      <p class="text-sm text-ink-2">No provider plugins yet.</p>
    {/each}

    <section aria-labelledby="install-heading" class="catalog-card p-4 sm:p-5 mt-3 flex flex-col gap-4">
      <h3 id="install-heading" class="text-base font-bold">Install from GitHub</h3>
      <form onsubmit={(e) => { e.preventDefault(); void install(false); }} class="flex flex-col gap-3 max-w-[40rem]">
        <div>
          <label for="install-repo" class="label">Repository</label>
          <input id="install-repo" bind:value={repo} oninput={() => { replaceName = null; }} required disabled={installing}
            placeholder="owner/repo" autocomplete="off" autocapitalize="off" spellcheck="false" class="field data" />
        </div>
        <label class="flex gap-2.5 items-start text-sm text-ink-2">
          <input type="checkbox" bind:checked={accepted} required disabled={installing} class="mt-[3px] shrink-0" />
          {RISK_TEXT}
        </label>
        {#if replaceName}
          <div role="alertdialog" aria-labelledby="install-replace-q"
            class="bg-sunk border border-rule-strong rounded-[6px] px-4 py-3.5 flex flex-col gap-3">
            <p id="install-replace-q" class="text-sm text-ink">This plugin replaces the built-in {replaceName}. Settings it does not declare are deleted. Replace it?</p>
            <div class="flex gap-2">
              <button type="button" bind:this={replaceButton} onclick={() => install(true)} disabled={installing} class="btn btn-danger btn-sm">Replace</button>
              <button type="button" onclick={() => { replaceName = null; }} disabled={installing} class="btn btn-quiet btn-sm">Cancel</button>
            </div>
          </div>
        {:else}
          <div>
            <button type="submit" disabled={installing} class="btn btn-primary">
              {#if installing}Installing…{:else}<Download class="w-4 h-4" aria-hidden="true" /> Install{/if}
            </button>
          </div>
        {/if}
        {#if installError}{@render errorLine(installError)}{/if}
      </form>

      <form onsubmit={(e) => { e.preventDefault(); if (token.trim()) void saveToken(token.trim()); }}
        class="border-t border-card-rule pt-4 max-w-[40rem] flex flex-col gap-1.5">
        <label for="github-token" class="label !mb-0">GitHub token (optional, raises the API rate limit)</label>
        <div class="flex flex-wrap sm:flex-nowrap gap-2 items-center">
          <input id="github-token" type="password" bind:value={token} disabled={tokenBusy} autocomplete="new-password"
            class="field flex-1 min-w-0 basis-full sm:basis-auto" />
          <button type="submit" disabled={tokenBusy || !token.trim()} class="btn btn-secondary">Save</button>
          <button type="button" onclick={() => saveToken(null)} disabled={tokenBusy || data.github_token_source !== 'saved'} class="btn btn-quiet">Clear</button>
        </div>
        {#if tokenLine}
          <p class="flex items-start gap-1.5 text-[0.8125rem] font-semibold text-success">
            <Check class="w-4 h-4 mt-0.5 shrink-0" aria-hidden="true" /><span>{@render envText(tokenLine)}</span>
          </p>
        {/if}
        {#if tokenError}{@render errorLine(tokenError)}{/if}
      </form>
    </section>
  {/if}
</section>
