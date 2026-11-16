<script lang="ts">
  // The project overview under the cards (§2.3): the focused project's whole StatusCard. The `do` payloads of
  // `next` are shown as text for the owner's information; the app never runs them.
  import type { StatusCard } from '../lib/gen/contracts';
  import { aheadBehind, clock, minutes, pct, sha7 } from '../lib/format';

  let { card }: { card: StatusCard } = $props();

  const ready = $derived(
    (
      [
        ['brief', card.ready.brief],
        ['launch', card.ready.launch],
        ['review', card.ready.review],
        ['decide', card.ready.decide],
        ['merge', card.ready.merge],
      ] as [string, string[]][]
    ).filter(([, ids]) => ids.length > 0),
  );

  function doText(d: object): string {
    return Object.entries(d)
      .filter(([, v]) => v !== null && v !== undefined && v !== '')
      .map(([k, v]) => `${k}: ${typeof v === 'string' ? v : JSON.stringify(v)}`)
      .join('\n');
  }

  function holdText(): string {
    if (!card.hold.active) return 'off';
    const reason = card.hold.reason ? `: ${card.hold.reason}` : '';
    return `active since ${clock(card.hold.since)}${reason}`;
  }
</script>

<section class="overview" aria-label="Project overview" data-testid="project-overview">
  <h2>{card.project} <span class="dim mono">at {clock(card.at)}</span></h2>
  <div class="grid">
    <div>
      <h3>Integration</h3>
      <p class="mono">
        {card.integration.branch}
        {sha7(card.integration.head)}
        {aheadBehind(card.integration.ahead, card.integration.behind)}
        {#if card.integration.dirty > 0}· dirty {card.integration.dirty}{/if}
        {#if card.ready.push > 0}· {card.ready.push} to push{/if}
      </p>
      <h3>Hold</h3>
      <p>{holdText()}</p>
      <h3>Owner</h3>
      <p>
        {card.owner.open_questions}
        {card.owner.open_questions === 1 ? 'open question' : 'open questions'}
        {#if card.owner.gates_waiting.length > 0}· gates waiting: {card.owner.gates_waiting.join(', ')}{/if}
        {#if (card.owner.protected_waiting ?? []).length > 0}
          · <span data-testid="protected-waiting"
            >protected paths wait for allow-protected: {(card.owner.protected_waiting ?? []).join(', ')}</span
          >
        {/if}
        {#if card.owner.needs_owner}· <strong>needs the owner</strong>{/if}
      </p>
      <h3>Budget</h3>
      <p>
        {card.budget.verdict}
        {#if card.budget.window_used_pct !== null}· {pct(card.budget.window_used_pct)} used{/if}
        {#if card.budget.pace}· pace {card.budget.pace}{/if}
        {#if card.budget.resets_in_min !== null}· resets in {minutes(card.budget.resets_in_min)}{/if}
      </p>
    </div>
    <div>
      <h3>Running</h3>
      {#if card.running.length === 0}
        <p class="dim">nothing</p>
      {:else}
        <ul role="list">
          {#each card.running as r, i (i)}
            <li class="mono">
              {r.id} · {r.kind} · {r.state} · {minutes(r.age_min)}
              {#if r.stalled}· <span class="warn">stalled</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      <h3>Ready</h3>
      {#if ready.length === 0}
        <p class="dim">nothing</p>
      {:else}
        <ul role="list">
          {#each ready as [step, ids] (step)}
            <li><span class="dim">{step}</span> <span class="mono">{ids.join(', ')}</span></li>
          {/each}
        </ul>
      {/if}
      {#if card.executors.length > 0}
        <h3>Executors</h3>
        <ul role="list">
          {#each card.executors as x (x.name)}
            <li>
              {x.name}
              {#if x.running}· running <span class="mono">{x.running}</span>{/if}
              {#if x.window_used_pct !== null}· {pct(x.window_used_pct)}{/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </div>
  <h3>Next</h3>
  {#if card.next.length === 0}
    <p class="dim">no action ranked</p>
  {:else}
    <ol class="next">
      {#each card.next as a (a.rank)}
        <li>
          <span class="kind">{a.kind}</span>
          {#if a.id}<span class="mono">{a.id}</span>{/if}: {a.why}
          <pre class="do mono" aria-label="what the orchestrator would run">{doText(a.do)}</pre>
        </li>
      {/each}
    </ol>
  {/if}
  {#if card.warnings.length > 0}
    <h3>Warnings</h3>
    <ul role="list">
      {#each card.warnings as w, i (i)}<li class="warn">{w}</li>{/each}
    </ul>
  {/if}
</section>

<style>
  .overview {
    border-top: 1px solid var(--line);
    margin-top: var(--gap);
    padding-top: var(--gap);
  }
  h2 {
    font-size: 16px;
    margin: 0 0 8px;
    color: var(--bright);
  }
  h3 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--dim);
    margin: 10px 0 2px;
  }
  p,
  ul,
  ol {
    margin: 0;
  }
  ul {
    list-style: none;
    padding: 0;
  }
  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 24px;
  }
  .dim {
    color: var(--dim);
  }
  .warn {
    color: var(--amber);
  }
  .kind {
    font-weight: 600;
  }
  .next li {
    margin-bottom: 6px;
  }
  .do {
    margin: 2px 0 0;
    white-space: pre-wrap;
    color: var(--code);
    background: var(--sel);
    border-radius: var(--radius);
    padding: 4px 8px;
  }
</style>
