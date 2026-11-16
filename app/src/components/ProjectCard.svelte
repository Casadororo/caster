<script lang="ts">
  // One project card (§2.3): name and milestone, what needs the owner, the integration branch, the work in
  // flight, the budget, the orchestrator session and the snapshot time. A project whose config did not load shows
  // the error code and is read-only.
  import type { ProjectEntry } from '../lib/gen/contracts';
  import { aheadBehind, clock, minutes, pct, sha7 } from '../lib/format';

  let { entry, focused = false, onopen }: { entry: ProjectEntry; focused?: boolean; onopen: (id: string) => void } =
    $props();

  const card = $derived(entry.card ?? null);
  const b = $derived(entry.badges);
</script>

<button
  type="button"
  class="card"
  class:focused
  data-testid="project-card"
  aria-current={focused ? 'true' : undefined}
  onclick={() => onopen(entry.id)}
>
  <span class="title">
    <span class="name">{entry.name}</span>
    {#if entry.milestone}<span class="milestone">→ {entry.milestone}</span>{/if}
  </span>
  {#if entry.config !== 'ok'}
    <span class="bad">config {entry.config}</span>
    {#if entry.error}
      <span class="mono code">{entry.error.code}</span>
      <span class="dim">{entry.error.message}</span>
    {/if}
    <span class="dim">universal rules only</span>
  {:else if !card}
    <span class="dim">reading…</span>
  {:else}
    <span class="line">
      {#if b.needs_you > 0}<span class="needs">(!) {b.needs_you} need you</span>{:else}<span class="ok">ok</span>{/if}
      {#if b.hold}<span class="hold">HOLD</span>{/if}
    </span>
    <span class="line mono">
      {card.integration.branch}
      {sha7(card.integration.head)}
      {aheadBehind(card.integration.ahead, card.integration.behind)}
      {#if card.integration.dirty > 0}<span class="dim">dirty {card.integration.dirty}</span>{/if}
    </span>
    <span class="line">
      running {b.running}
      {#if b.merge > 0}· merge {b.merge}{/if}
      {#if b.review > 0}· review {b.review}{/if}
      {#if b.decide > 0}· decide {b.decide}{/if}
      {#if card.ready.brief.length > 0}· brief {card.ready.brief.length}{/if}
    </span>
    <span class="line">
      budget {card.budget.verdict}
      {#if card.budget.window_used_pct !== null}· {pct(card.budget.window_used_pct)}{/if}
      {#if card.budget.resets_in_min !== null}· resets {minutes(card.budget.resets_in_min)}{/if}
    </span>
    <span class="line">orch: {b.session ?? 'none found'}</span>
    {#if b.errors > 0}
      <span class="line warn">{b.errors} read {b.errors === 1 ? 'error' : 'errors'}</span>
    {/if}
    <span class="line dim mono">updated {clock(card.at)}</span>
  {/if}
</button>

<style>
  .card {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 2px;
    text-align: left;
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 10px 12px;
    min-width: 260px;
    cursor: pointer;
  }
  .card.focused {
    border-color: var(--you);
    background: var(--you-bg);
  }
  .title {
    display: flex;
    gap: 6px;
    align-items: baseline;
    margin-bottom: 2px;
  }
  .name {
    font-weight: 600;
    color: var(--bright);
  }
  .milestone,
  .dim {
    color: var(--dim);
  }
  .needs {
    color: var(--amber);
    font-weight: 600;
  }
  .ok {
    color: var(--green);
  }
  .hold {
    color: var(--red);
    font-weight: 600;
    margin-left: 12px;
  }
  .bad,
  .warn {
    color: var(--amber);
  }
  .code {
    color: var(--red);
  }
</style>
