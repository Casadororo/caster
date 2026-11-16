<script lang="ts">
  // Needs you (§2.2): everything that waits on the owner in the focused project, in the design's order: the hold,
  // the questions (blocking ones first), the gates, the protected requests, the sessions waiting for input, the
  // budget verdict when it is `slow` or `hold`, and rejected slices without a diagnosis. Read-only until owner
  // acts arrive (D5a): the items show, no act button does.
  import type { Question } from '../lib/gen/contracts';
  import { clock, count } from '../lib/format';
  import { info, refreshTick, status, view } from '../lib/stores/app';
  import { ownerState, questions } from '../lib/stores/reads';

  const owner = ownerState.value;
  const asked = questions.value;

  $effect(() => {
    void $status;
    void $refreshTick;
    void ownerState.sync();
    void questions.sync();
  });

  const project = $derived($view?.focused ?? '');
  const hold = $derived($owner?.hold ?? $status?.card.hold ?? null);
  /** Blocking questions first, then by number. */
  const open: Question[] = $derived(
    [...($asked?.questions ?? [])]
      .filter((q) => q.answer === null)
      .sort((a, b) => Number(b.blocks.length > 0) - Number(a.blocks.length > 0) || a.n - b.n),
  );
  const gates = $derived(($owner?.gates ?? []).filter((g) => !g.signed_off));
  const protectedReqs = $derived($owner?.protected ?? []);
  const waiting = $derived(($status?.sessions ?? []).filter((s) => s.needs !== ''));
  const verdict = $derived($status?.card.budget.verdict ?? 'go');
  const rejected = $derived(
    ($status?.slices ?? []).filter((r) => r.flags.includes('rejected') && !r.flags.includes('diagnose')),
  );
  /** What waits on the owner: a gate counts once it is ready for sign-off; a gate still waiting only shows. */
  const total = $derived(
    (hold?.active ? 1 : 0) +
      open.length +
      gates.filter((g) => g.waiting_on.length === 0).length +
      protectedReqs.length +
      waiting.length +
      (verdict === 'go' ? 0 : 1) +
      rejected.length,
  );
  const ready = $derived($owner !== null && $asked !== null);
  const acts = $derived($info?.owner ?? null);
</script>

<section class="needs" data-testid="screen-needs" data-ready={ready ? 'true' : undefined} aria-labelledby="needs-title">
  <h1 id="needs-title">
    Needs you <span class="dim">· {project}</span>
    <span class="open" data-testid="needs-count">{total} open</span>
  </h1>
  {#if acts && !acts.acts}
    <p class="banner" data-testid="acts-off">Owner acts are off: {acts.reasons.join('; ')}</p>
  {/if}
  <p class="note dim">Read-only in this version: answer, sign off, hold and go from the cockpit or the CLI.</p>

  <div class="row" data-testid="needs-hold">
    <span class="kind">HOLD</span>
    {#if hold?.active}
      <span class="red">since {clock(hold.since)}{hold.reason ? ` (${hold.reason})` : ''}</span>
    {:else}
      <span>off</span>
    {/if}
  </div>

  {#if !ready}
    <p class="dim">Loading…</p>
  {:else}
    {#if open.length > 0}
      <h2>Questions <span class="dim">({open.length})</span></h2>
      {#each open as q (q.n)}
        <article class="question" data-testid="needs-question" aria-label={`Question ${q.n}`}>
          <header>
            <span class="kind mono">Q{q.n}</span>
            <span class="title">{q.title}</span>
            <span class="meta dim">
              {#if q.blocks.length > 0}<span class="amber">blocks {q.blocks.join(', ')}</span>{/if}
              {#if q.group} · {q.group}{/if}
            </span>
          </header>
          <p class="ask">{q.question}</p>
          {#if q.context}<p class="dim">Context: {q.context}</p>{/if}
          {#if q.options.length > 0}
            <ol class="options" role="list">
              {#each q.options as o, i (o.key)}
                <li data-testid="needs-option">
                  {#if o.key !== String(i + 1)}<span class="dim mono">{i + 1}</span>{/if}
                  <span class="mono key">{o.key}</span>
                  <span>{o.text}</span>
                  {#if o.recommended}<span class="dim">(recommended)</span>{/if}
                  {#if q.default === o.key}<span class="default" data-testid="needs-default">← default</span>{/if}
                </li>
              {/each}
            </ol>
          {/if}
        </article>
      {/each}
    {/if}

    {#if gates.length > 0}
      <h2>Gates</h2>
      {#each gates as g (g.name)}
        <div class="row" data-testid="needs-gate">
          <span class="kind">Gate</span>
          <span class="mono">{g.name}</span>
          <span class="dim">covers {g.covers.join(', ')}</span>
          {#if g.waiting_on.length === 0}
            <span class="green">ready: every covered slice is merged</span>
          {:else}
            <span>waiting on <span class="mono">{g.waiting_on.join(', ')}</span> (not merged yet)</span>
          {/if}
        </div>
      {/each}
    {/if}

    {#if protectedReqs.length > 0}
      <h2>Protected paths</h2>
      {#each protectedReqs as p (p.id)}
        <div class="row" data-testid="needs-protected">
          <span class="kind">Protected</span>
          <span class="mono">{p.id}</span>
          <span>changes <span class="mono">{p.paths.join(', ')}</span></span>
          <span class="dim">merge stage refused at {clock(p.at)} ({p.code})</span>
        </div>
      {/each}
    {/if}

    {#if waiting.length > 0 || verdict !== 'go' || rejected.length > 0}
      <h2>Also</h2>
      {#each waiting as s (s.session_id)}
        <div class="row" data-testid="needs-session">
          <span class="kind">Session</span>
          <span class="mono">{s.name} ({s.short_id})</span>
          <span>waits for input in its terminal: {s.needs}</span>
        </div>
      {/each}
      {#if verdict !== 'go'}
        <div class="row" data-testid="needs-budget">
          <span class="kind">Budget</span>
          <span class="amber">{verdict}</span>
          {#if $status?.card.budget.window_used_pct !== null}<span class="dim">{$status?.card.budget.window_used_pct} % of the window used</span>{/if}
        </div>
      {/if}
      {#each rejected as r (r.id)}
        <div class="row" data-testid="needs-rejected">
          <span class="kind">Rejected</span>
          <span class="mono">{r.id}</span>
          <span>accepted: no; no diagnosis planned</span>
        </div>
      {/each}
    {/if}

    {#if total === 0}
      <p class="dim" data-testid="needs-empty">Nothing needs you in {project}.</p>
    {:else}
      <p class="dim foot">{count(total, 'item')} {total === 1 ? 'waits' : 'wait'} on you.</p>
    {/if}
  {/if}
</section>

<style>
  .needs {
    padding: 12px 16px;
    max-width: 1100px;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 6px;
    color: var(--bright);
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  h1 .open {
    margin-left: auto;
    font-size: 13px;
    color: var(--amber);
  }
  h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--dim);
    margin: 14px 0 4px;
  }
  .note {
    margin: 0 0 8px;
    font-size: 13px;
  }
  .banner {
    margin: 0 0 8px;
    padding: 6px 10px;
    color: var(--amber);
    background: var(--amber-bg);
    border-radius: var(--radius);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }
  .kind {
    min-width: 72px;
    font-weight: 600;
    color: var(--bright);
  }
  .question {
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--raise);
    padding: 8px 12px;
    margin-bottom: 8px;
  }
  .question header {
    display: flex;
    gap: 10px;
    align-items: baseline;
  }
  .question .title {
    font-weight: 600;
    color: var(--bright);
  }
  .question .meta {
    margin-left: auto;
    font-size: 13px;
  }
  .ask {
    margin: 4px 0;
  }
  p {
    margin: 2px 0;
  }
  .options {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
  }
  .options li {
    display: flex;
    gap: 8px;
    align-items: baseline;
    padding: 2px 0;
  }
  .key {
    color: var(--you);
  }
  .default {
    color: var(--you);
    margin-left: auto;
  }
  .dim {
    color: var(--dim);
  }
  .amber {
    color: var(--amber);
  }
  .red {
    color: var(--red);
  }
  .green {
    color: var(--green);
  }
  .foot {
    margin-top: 10px;
  }
</style>
