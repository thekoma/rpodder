<!-- A feature's state as a stamp led by a glyph. Shape, label and colour all say the state, so colour
     is never the only signal; a dashed border means "not held" (not in this build). -->
<script lang="ts">
  import { Circle, CircleCheck, TriangleAlert, OctagonX, CircleDashed } from '@lucide/svelte';

  type LampState = 'off' | 'on' | 'attention' | 'failing' | 'not_in_build';
  let { state, size = 'md' }: { state: LampState; size?: 'sm' | 'md' } = $props();

  const LOOK = {
    off: { icon: Circle, label: 'Off', cls: 'text-ink-3' },
    on: { icon: CircleCheck, label: 'On', cls: 'text-success' },
    attention: { icon: TriangleAlert, label: 'Attention', cls: 'text-warning bg-warning-soft' },
    failing: { icon: OctagonX, label: 'Failing', cls: 'text-danger bg-danger-soft' },
    not_in_build: { icon: CircleDashed, label: 'Not in this build', cls: 'text-ink-3 border-dashed' },
  } as const;

  let look = $derived(LOOK[state]);
  let Icon = $derived(look.icon);
</script>

<span class="stamp gap-1 {look.cls} {size === 'md' ? 'lamp-md' : ''}">
  <Icon class={size === 'md' ? 'w-3.5 h-3.5' : 'w-3 h-3'} aria-hidden="true" />{look.label}
</span>

<style>
  .lamp-md {
    height: 1.375rem;
    padding: 0 0.45rem;
    gap: 0.3rem;
  }
</style>
