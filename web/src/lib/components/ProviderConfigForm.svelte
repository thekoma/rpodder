<!-- A provider plugin's settings, drawn from its schema: one control per field kind. It owns no
     state and makes no call; the admin card keeps the values and saves them. -->
<script lang="ts">
  import type { ProviderConfigField } from '#lib/api.js';
  import { helpParts, type ProviderForm } from '#lib/providers.js';

  let {
    fields,
    form = $bindable(),
    errors,
    secretsSet,
    disabled,
  }: {
    fields: ProviderConfigField[];
    form: ProviderForm;
    errors: Record<string, string>;
    secretsSet: string[];
    disabled: boolean;
  } = $props();

  const uid = $props.id();

  const text = (key: string): string => {
    const v = form[key];
    return typeof v === 'string' ? v : '';
  };

  function set(key: string, value: string | boolean) {
    form[key] = value;
  }

  function describedBy(id: string, field: ProviderConfigField): string | undefined {
    const ids = [errors[field.key] ? `${id}-err` : '', field.help ? `${id}-hint` : ''].filter(Boolean);
    return ids.length > 0 ? ids.join(' ') : undefined;
  }
</script>

<div class="grid gap-x-6 gap-y-5 sm:grid-cols-2">
  {#each fields as field (field.key)}
    {@const id = `${uid}-${field.key}`}
    {@const error = errors[field.key]}
    {@const wide = field.kind === 'text_list' || field.kind === 'bool' || (field.kind === 'secret' && field.multiline === true)}
    <div class={wide ? 'sm:col-span-2' : ''}>
      {#if field.kind === 'bool'}
        <label class="inline-flex items-center gap-2.5 text-sm font-semibold">
          <input {id} type="checkbox" checked={form[field.key] === true} {disabled}
            onchange={(e) => set(field.key, e.currentTarget.checked)}
            aria-invalid={error ? 'true' : undefined} aria-describedby={describedBy(id, field)} />
          {field.label}{#if field.required}<span aria-hidden="true">&nbsp;*</span>{/if}
        </label>
      {:else}
        <label for={id} class="label">
          {field.label}{#if field.required}<span aria-hidden="true">&nbsp;*</span>{/if}
        </label>
        {#if field.kind === 'text_list'}
          <textarea {id} rows="4" value={text(field.key)} {disabled}
            oninput={(e) => set(field.key, e.currentTarget.value)}
            aria-required={field.required ? 'true' : undefined} aria-invalid={error ? 'true' : undefined}
            aria-describedby={describedBy(id, field)}
            class="field data h-auto py-2 text-sm resize-y"></textarea>
        {:else if field.kind === 'select'}
          <select {id} value={text(field.key)} {disabled}
            onchange={(e) => set(field.key, e.currentTarget.value)}
            aria-required={field.required ? 'true' : undefined} aria-invalid={error ? 'true' : undefined}
            aria-describedby={describedBy(id, field)}
            class="field max-w-[16rem]">
            {#if !field.required || text(field.key) === ''}<option value="">—</option>{/if}
            {#each field.options ?? [] as option (option.value)}
              <option value={option.value}>{option.label}</option>
            {/each}
          </select>
        {:else if field.kind === 'number'}
          <input {id} type="number" inputmode="decimal" step="any" value={text(field.key)} {disabled}
            oninput={(e) => set(field.key, e.currentTarget.value)}
            aria-required={field.required ? 'true' : undefined} aria-invalid={error ? 'true' : undefined}
            aria-describedby={describedBy(id, field)}
            class="field data max-w-40" />
        {:else if field.kind === 'secret' && field.multiline}
          <!-- A multi-line secret (a cookies.txt) shows while it is typed; once saved it never comes back. -->
          <textarea {id} rows="6" autocomplete="off" spellcheck="false" value={text(field.key)} {disabled}
            placeholder={secretsSet.includes(field.key) ? 'Saved, leave empty to keep' : undefined}
            oninput={(e) => set(field.key, e.currentTarget.value)}
            aria-required={field.required && !secretsSet.includes(field.key) ? 'true' : undefined}
            aria-invalid={error ? 'true' : undefined} aria-describedby={describedBy(id, field)}
            class="field data h-auto py-2 text-sm resize-y placeholder:font-sans"></textarea>
        {:else if field.kind === 'secret'}
          <!-- new-password: the browser must not fill in the admin's own rpodder password. -->
          <input {id} type="password" autocomplete="new-password" value={text(field.key)} {disabled}
            placeholder={secretsSet.includes(field.key) ? 'Saved, leave empty to keep' : undefined}
            oninput={(e) => set(field.key, e.currentTarget.value)}
            aria-required={field.required && !secretsSet.includes(field.key) ? 'true' : undefined}
            aria-invalid={error ? 'true' : undefined} aria-describedby={describedBy(id, field)}
            class="field" />
        {:else}
          <input {id} type="text" autocomplete="off" value={text(field.key)} {disabled}
            oninput={(e) => set(field.key, e.currentTarget.value)}
            aria-required={field.required ? 'true' : undefined} aria-invalid={error ? 'true' : undefined}
            aria-describedby={describedBy(id, field)}
            class="field" />
        {/if}
      {/if}
      {#if error}<p id="{id}-err" class="text-sm text-danger mt-1 {field.kind === 'bool' ? 'ml-[1.625rem]' : ''}">{error}</p>{/if}
      {#if field.help}
        <p id="{id}-hint" class="hint mt-1 {field.kind === 'bool' ? 'ml-[1.625rem]' : ''}">
          {#each helpParts(field.help) as part, i (i)}{#if part.href}<a href={part.href} target="_blank" rel="noopener noreferrer"
            class="font-semibold text-ink-2 underline underline-offset-[3px] [overflow-wrap:anywhere] hover:text-ink">{part.text}</a>{:else}{part.text}{/if}{/each}
        </p>
      {/if}
    </div>
  {/each}
</div>
