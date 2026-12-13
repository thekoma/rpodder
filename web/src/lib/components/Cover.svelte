<script lang="ts">
  import { fileLetter } from '#lib/format.js';

  // Covers come in three fixed scales so rows share one baseline.
  let { src = null, title = '', size = 'md', class: extra = '' }: {
    src?: string | null;
    title?: string;
    size?: 'xs' | 'list' | 'sm' | 'md' | 'panel' | 'lg' | 'fill';
    class?: string;
  } = $props();

  // A cover that fails to load shows the letter, then tries again after each of these delays: a
  // one-off network error must not hide it until the page reloads. A new src starts over.
  const RETRY_DELAYS_MS = [2000, 8000];
  let failed = $state(false);
  // Plain values, not $state: the effect below resets them and must not re-run on its own writes.
  let failures = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    src;
    failed = false;
    failures = 0;
    return () => clearTimeout(retryTimer);
  });

  function onError() {
    failed = true;
    const delay = RETRY_DELAYS_MS[failures++];
    if (delay !== undefined) retryTimer = setTimeout(() => (failed = false), delay);
  }

  const sizes = {
    xs: 'w-9 h-9 text-sm',
    list: 'w-10 h-10 text-sm',
    sm: 'w-12 h-12 text-base',
    md: 'w-14 h-14 text-lg',
    panel: 'w-24 h-24 text-2xl',
    lg: 'w-36 h-36 sm:w-40 sm:h-40 text-5xl',
    fill: 'w-full aspect-square text-4xl',
  };
</script>

{#if src && !failed}
  <img src={src} alt="" loading="lazy" decoding="async" onerror={onError}
    class="{sizes[size]} shrink-0 rounded-[4px] object-cover bg-panel-2 border border-rule {extra}" />
{:else}
  <div aria-hidden="true"
    class="{sizes[size]} shrink-0 rounded-[4px] bg-brass-soft text-brass border border-rule flex items-center justify-center font-bold select-none {extra}">
    {fileLetter(title || '#')}
  </div>
{/if}
