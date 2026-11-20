<script lang="ts">
  // The top bar of §2.1 and §11.4: the open project's name, its integration branch, the hold, the orchestrator
  // session's state, the time of the last snapshot, refresh (F5) and Close project (Ctrl+Shift+W).
  import { aheadBehind, clock, sha7 } from '../lib/format';
  import { closeProject, refresh, status, view } from '../lib/stores/app';

  const entry = $derived($view?.projects.find((p) => p.id === $view?.focused) ?? null);
  const card = $derived($status?.card ?? entry?.card ?? null);
</script>

<header class="top" data-testid="top-bar">
  <span class="brand">caster</span>
  <span class="project" data-testid="project-name">{entry ? entry.name : '…'}</span>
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
  <button
    class="close"
    type="button"
    data-testid="close-project"
    title="Close project and show the launcher (Ctrl+Shift+W)"
    onclick={() => closeProject()}
  >
    Close project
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
    font-weight: 600;
    color: var(--bright);
  }
  .close {
    background: none;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 2px 10px;
    cursor: pointer;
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
