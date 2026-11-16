<script lang="ts">
  // The amber strip under the top bar (§2.1, §2.12): the snapshot's errors and the reads that failed, one line each,
  // never as dialogs.
  import { readErrors, status } from '../lib/stores/app';

  const lines = $derived([...($status?.errors ?? []), ...$readErrors]);
</script>

{#if lines.length > 0}
  <div class="strip" role="status" data-testid="error-strip">
    {#each lines as line, i (i)}
      <div>{line}</div>
    {/each}
  </div>
{/if}

<style>
  .strip {
    background: var(--amber-bg);
    color: var(--amber);
    border-bottom: 1px solid var(--line);
    padding: 4px 12px;
    font-size: 13px;
  }
</style>
