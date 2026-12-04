<!-- The accounts on this server, at the bottom of Server settings: create users, change roles,
     set or reset passwords, deactivate, delete. Moved unchanged from the old admin page. -->
<script lang="ts">
  import { UserPlus, X, KeyRound, Mail, ShieldCheck, ShieldOff, UserX, UserCheck, Trash2 } from '@lucide/svelte';
  import { auth } from '#lib/auth.svelte.js';
  import {
    getAdminUsers, createAdminUser, deactivateUser, activateUser, setUserRole, deleteUser,
    adminResetPassword, adminSetPassword, type AdminUser,
  } from '#lib/api.js';
  import { browser } from '$app/env';
  import { notify, notifyError } from '#lib/toast.svelte.js';

  let users = $state<AdminUser[]>([]);
  let loading = $state(true);
  let loaded = $state(false);
  let showCreateForm = $state(false);
  let newUsername = $state('');
  let newPassword = $state('');
  let newEmail = $state('');
  let creating = $state(false);
  let setPasswordUser = $state('');
  let setPasswordValue = $state('');

  $effect(() => {
    if (!browser || loaded) return;
    loaded = true;
    loadUsers();
  });

  function loadUsers() {
    getAdminUsers()
      .then((u) => { users = u; })
      .catch(() => notifyError("Couldn't load the users."))
      .finally(() => { loading = false; });
  }

  async function handleCreate(e: Event) {
    e.preventDefault();
    if (!newUsername.trim() || !newPassword.trim()) return;
    creating = true;
    const ok = await createAdminUser(newUsername.trim(), newPassword, newEmail.trim() || undefined);
    creating = false;
    if (ok) {
      notify(`Created ${newUsername.trim()}`);
      newUsername = ''; newPassword = ''; newEmail = '';
      showCreateForm = false;
      loadUsers();
    } else {
      notifyError("Couldn't create the user. The name may already be taken.");
    }
  }

  async function run(ok: Promise<boolean>, done: string, failed: string) {
    try {
      if (await ok) notify(done); else notifyError(failed);
    } catch {
      notifyError(failed);
    } finally {
      loadUsers();
    }
  }

  async function handleDeactivate(username: string) {
    if (!confirm(`Deactivate ${username}? They are signed out everywhere and can't log in until reactivated. Their data stays.`)) return;
    run(deactivateUser(username), `${username} deactivated`, `Couldn't deactivate ${username}.`);
  }

  function handleActivate(username: string) {
    run(activateUser(username), `${username} activated`, `Couldn't activate ${username}.`);
  }

  async function handleToggleAdmin(username: string, currentlyAdmin: boolean) {
    if (!confirm(currentlyAdmin ? `Remove administrator rights from ${username}?` : `Make ${username} an administrator?`)) return;
    run(setUserRole(username, !currentlyAdmin), currentlyAdmin ? `${username} is now a member` : `${username} is now an administrator`, `Couldn't change the role of ${username}.`);
  }

  async function handleDelete(username: string) {
    if (!confirm(`Delete ${username} and all their subscriptions, devices and history? This can't be undone.`)) return;
    run(deleteUser(username), `${username} deleted`, `Couldn't delete ${username}.`);
  }

  async function handleResetPassword(username: string) {
    const result = await adminResetPassword(username);
    if (result.ok && result.message !== 'SMTP not configured') notify(`Reset link sent to ${username}`);
    else notifyError(`Couldn't send a reset link: ${result.message || 'no email address or SMTP not configured'}.`);
  }

  async function confirmSetPassword(e: Event) {
    e.preventDefault();
    if (setPasswordValue.length < 4) {
      notifyError('The password needs at least 4 characters.');
      return;
    }
    const ok = await adminSetPassword(setPasswordUser, setPasswordValue);
    if (ok) notify(`Password set for ${setPasswordUser}. Their sessions were signed out.`);
    else notifyError("Couldn't set the password.");
    setPasswordUser = '';
    setPasswordValue = '';
  }
</script>

<section id="users" aria-labelledby="users-h" class="space-y-3 scroll-mt-20">
  <div class="flex items-center justify-between gap-3">
    <h2 id="users-h" class="text-base font-bold">Users {#if !loading}<span class="text-brass font-semibold data text-sm ml-1">{users.length}</span>{/if}</h2>
    <button onclick={() => { showCreateForm = !showCreateForm; }} class="btn {showCreateForm ? 'btn-quiet' : 'btn-primary'} btn-sm" aria-expanded={showCreateForm}>
      {#if showCreateForm}<X class="w-4 h-4" /> Cancel{:else}<UserPlus class="w-4 h-4" /> New user{/if}
    </button>
  </div>

  {#if showCreateForm}
    <form onsubmit={handleCreate} class="catalog-card p-4 sm:p-5 grid gap-4 sm:grid-cols-3 items-end">
      <div><label for="nu-name" class="label">Username</label><input id="nu-name" bind:value={newUsername} required autocomplete="off" class="field" /></div>
      <div><label for="nu-pass" class="label">Password</label><input id="nu-pass" bind:value={newPassword} type="password" required autocomplete="new-password" class="field" /></div>
      <div><label for="nu-mail" class="label">Email <span class="font-normal text-ink-3">(optional)</span></label><input id="nu-mail" bind:value={newEmail} type="email" class="field" /></div>
      <div class="sm:col-span-3"><button type="submit" disabled={creating} class="btn btn-primary">{creating ? 'Creating…' : 'Create user'}</button></div>
    </form>
  {/if}

  {#if setPasswordUser}
    <form onsubmit={confirmSetPassword} class="catalog-card p-4 sm:p-5 space-y-3">
      <label for="sp-pass" class="label">New password for {setPasswordUser}</label>
      <div class="flex gap-2 max-w-md">
        <!-- svelte-ignore a11y_autofocus -->
        <input id="sp-pass" bind:value={setPasswordValue} type="password" minlength="4" autocomplete="new-password" autofocus class="field flex-1" />
        <button type="submit" class="btn btn-primary">Set</button>
        <button type="button" onclick={() => { setPasswordUser = ''; }} class="btn btn-quiet">Cancel</button>
      </div>
      <p class="hint">Signs {setPasswordUser} out of every browser and app that uses a session.</p>
    </form>
  {/if}

  {#if loading}
    <div class="skeleton h-16 w-full"></div>
  {:else}
    <ul class="panel divide-y divide-rule">
      {#each users as user (user.username)}
        {@const self = user.username === auth.username}
        <li class="flex flex-col lg:flex-row lg:items-center gap-3 px-4 py-3.5">
          <div class="min-w-0 flex-1">
            <p class="flex flex-wrap items-center gap-2">
              <span class="font-semibold">{user.username}</span>
              {#if self}<span class="text-xs text-ink-3">(you)</span>{/if}
              {#if user.is_admin}<span class="tag bg-brass-soft text-brass">Admin</span>{/if}
              {#if !user.active}<span class="stamp text-danger">Inactive</span>{/if}
            </p>
            <p class="text-xs text-ink-3 mt-0.5 flex flex-wrap gap-x-3">
              {#if user.email}<span>{user.email}</span>{/if}
              <span class="data">{user.devices} dev · {user.subscriptions} subs</span>
            </p>
          </div>
          {#if !self}
            <div class="flex flex-wrap items-center gap-1 -ml-2 lg:ml-0">
              <button onclick={() => handleToggleAdmin(user.username, user.is_admin)} class="btn btn-quiet btn-sm">
                {#if user.is_admin}<ShieldOff class="w-4 h-4" /> Remove admin{:else}<ShieldCheck class="w-4 h-4" /> Make admin{/if}
              </button>
              <button onclick={() => { setPasswordUser = user.username; setPasswordValue = ''; }} class="btn btn-quiet btn-sm">
                <KeyRound class="w-4 h-4" /> Set password
              </button>
              {#if user.email}
                <button onclick={() => handleResetPassword(user.username)} class="btn btn-quiet btn-sm">
                  <Mail class="w-4 h-4" /> Send reset link
                </button>
              {/if}
              {#if user.active}
                <button onclick={() => handleDeactivate(user.username)} class="btn btn-quiet btn-sm hover:!text-warning">
                  <UserX class="w-4 h-4" /> Deactivate
                </button>
              {:else}
                <button onclick={() => handleActivate(user.username)} class="btn btn-quiet btn-sm hover:!text-success">
                  <UserCheck class="w-4 h-4" /> Activate
                </button>
              {/if}
              <button onclick={() => handleDelete(user.username)} class="btn btn-quiet btn-sm text-danger hover:!bg-danger-soft">
                <Trash2 class="w-4 h-4" /> Delete
              </button>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>
