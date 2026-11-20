<script lang="ts">
  import type { ChecksView } from '../lib/gen/contracts';

  // `later`: a failing check with no fix button here shows as a warning (the setup flow's Check step once the project
  // can open: the orchestrator or a terminal handles it, §11.3).
  let {
    checks,
    busy = false,
    onfix,
    later = false,
  }: {
    checks: ChecksView | null;
    busy?: boolean;
    onfix?: (check: string, button: string) => void;
    later?: boolean;
  } = $props();
  const visible = $derived((checks?.checks ?? []).filter((c) => c.check.status === 'fail' || c.check.status === 'warn'));
  const folded = $derived((checks?.checks ?? []).filter((c) => c.check.status === 'pass' || c.check.status === 'skip'));
</script>

<div class="checks" data-testid="checks">
  {#if checks === null}
    <p class="dim">Checks not run.</p>
  {:else}
    <p class="dim">Last run {checks.at}</p>
    {#each visible as item (item.check.id)}
      <article class={later && item.check.status === 'fail' && !(item.button && onfix) ? 'warn' : item.check.status}>
        <strong>{item.check.status.toUpperCase()} {item.check.id}</strong>
        <p>{item.check.message}</p>
        {#if item.check.evidence.length}
          <ul>
            {#each item.check.evidence as line, i (i)}<li>{line}</li>{/each}
          </ul>
        {/if}
        {#if item.check.fix}<p>Fix: <code>{item.check.fix}</code></p>{/if}
        {#if item.button && onfix}
          <button type="button" data-testid="checks-fix" disabled={busy} onclick={() => onfix(item.check.id, item.button!)}>
            {item.button}
          </button>
        {/if}
      </article>
    {/each}
    {#if folded.length}<p class="dim">{folded.length} checks passed or skipped.</p>{/if}
  {/if}
</div>

<style>
  .checks {
    border-top: 1px solid var(--line);
    margin-top: 12px;
    padding-top: 8px;
  }
  article {
    border-left: 3px solid var(--amber);
    padding: 4px 9px;
    margin: 7px 0;
  }
  article.fail {
    border-color: var(--red);
  }
  p {
    margin: 4px 0;
  }
  ul {
    margin: 4px 0;
    padding-left: 20px;
  }
  .dim {
    color: var(--dim);
  }
</style>
