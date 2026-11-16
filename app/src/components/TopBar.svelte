<script lang="ts">
  // The top bar of §2.1: the focused project (opens the switcher), its integration branch, the hold, the
  // orchestrator session's state, the time of the last snapshot and refresh (F5).
  import { aheadBehind, clock, sha7 } from '../lib/format';
  import { refresh, status, switcherOpen, view } from '../lib/stores/app';

  const entry = $derived($view?.projects.find((p) => p.id === $view?.focused) ?? null);
  const card = $derived($status?.card ?? entry?.card ?? null);
</script>

<header class="top" data-testid="top-bar">
  <span class="brand">caster</span>
  <button
    class="project"
    type="button"
    aria-haspopup="dialog"
    title="Switch project (Ctrl+K)"
    onclick={() => switcherOpen.set(true)}
  >
    {entry ? entry.name : 'no project'} <span aria-hidden="true">▾</span>
  </button>
  {#if card}
    <span class="fact mono" title="integration branch, head, ahead and behind">
      {card.integration.branch}
      {sha7(card.integration.head)}
      {aheadBehind(card.integration.ahead, card.integration.behind)}
    </span>
    {#if card.hold.active}
      <span class="hold" data-testid="hold-pill">HOLD since {clock(card.hold.since)}{card.hold.reason ? ` (${card.hold.reason})` : ''}</span>
    {:else}
      <span class="fact">HOLD off</span>
    {/if}
    <span class="fact">orch: {entry?.badges.session ?? 'none found'}</span>
    <span class="fact mono" title="time of the last snapshot">{clock(card.at)}</span>
  {/if}
  <button class="refresh" type="button" title="Refresh now (F5)" aria-label="Refresh now" onclick={() => refresh()}>
    ⟳
  </button>
</header>

<style>
  .top {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 6px 12px;
    border-bottom: 1px solid var(--line);
    background: var(--raise);
    min-height: 40px;
    white-space: nowrap;
    overflow: hidden;
  }
  .brand {
    font-weight: 600;
    color: var(--bright);
  }
  .project {
    background: var(--sel);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 2px 10px;
    cursor: pointer;
    font-weight: 600;
  }
  .fact {
    color: var(--dim);
  }
  .hold {
    color: var(--bright);
    background: var(--red-bg);
    border: 1px solid var(--red);
    border-radius: 999px;
    padding: 1px 10px;
    font-weight: 600;
  }
  .refresh {
    margin-left: auto;
    background: none;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 2px 8px;
    cursor: pointer;
  }
</style>
