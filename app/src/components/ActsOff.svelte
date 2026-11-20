<script lang="ts">
  // Why the owner's buttons are hidden (docs/design/app.md §4.1), where they would be: the owner check's reasons
  // and, unless the only reason is the CLI's version, how to open the app so that it acts.
  import { info } from '../lib/stores/app';

  let { what }: { what: string } = $props();

  const owner = $derived($info?.owner ?? null);
  const reopen = $derived((owner?.reasons ?? []).some((r) => !r.startsWith('the caster CLI is')));
</script>

{#if $info && !$info.caster_cli}
  <p class="banner" data-testid="acts-hidden">{what} need a caster CLI beside the app or on PATH.</p>
{:else if owner && !owner.acts}
  <p class="banner" data-testid="acts-hidden">
    Owner acts are off, so {what} are hidden: {owner.reasons.join('; ')}.
    {#if reopen}To turn them on, quit caster from its tray icon (Quit) and open it from the Start menu, or run
      <code>caster app</code> in a terminal that no agent started.{/if}
  </p>
{/if}

<style>
  .banner {
    margin: 0 0 8px;
    padding: 6px 10px;
    color: var(--amber);
    background: var(--amber-bg);
    border-radius: var(--radius);
  }
</style>
