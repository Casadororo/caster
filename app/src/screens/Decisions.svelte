<script lang="ts">
  // Decisions and queue (§2.7), read-only: the decisions from `decisions`, newest first, and a day's queue from
  // `queue_show` with the previous and next day. Adding a queue note arrives with owner acts (D5a).
  import { marks, refreshTick, status, view } from '../lib/stores/app';
  import { decisions, queue, queueDate } from '../lib/stores/reads';

  const d = decisions.value;
  const qs = queue.value;

  $effect(() => {
    void $status;
    void $marks;
    void $refreshTick;
    void $queueDate;
    void decisions.sync();
    void queue.sync();
  });

  /** Newest first: by date, then later entries of one day first (the file is append-only). */
  const entries = $derived(
    [...($d?.entries ?? [])].map((e, i) => ({ e, i })).sort((a, b) => b.e.date.localeCompare(a.e.date) || b.i - a.i),
  );
  const day = $derived($qs?.date ?? $queueDate ?? '');
  const ready = $derived($d !== null && $qs !== null);

  /** The day `by` days from `date` (`YYYY-MM-DD`, UTC). */
  function shift(date: string, by: number): string | null {
    const t = Date.parse(`${date}T00:00:00Z`);
    if (!Number.isFinite(t)) return null;
    return new Date(t + by * 86_400_000).toISOString().slice(0, 10);
  }

  /** From the day asked for last, not the last reply's: two quick clicks move two days. */
  function step(by: number) {
    const next = shift($queueDate ?? day, by);
    if (next) queueDate.set(next);
  }
</script>

<section class="decisions" data-testid="screen-decisions" data-ready={ready ? 'true' : undefined} aria-label="Decisions and queue">
  <div class="col" data-testid="decisions-list">
    <h1>Decisions <span class="dim">· {$view?.focused ?? ''}</span></h1>
    {#if $d === null}
      <p class="dim">Loading…</p>
    {:else}
      {#each entries as { e, i } (i)}
        <article class="entry" data-testid="decision">
          <header>
            <span class="mono dim">{e.date}</span>
            {#if e.question !== null}<span class="mono">Q{e.question}</span>{/if}
            <span class="title">{e.title}</span>
          </header>
          {#if e.choice}<p>Decision: {e.choice}</p>{/if}
          {#if e.text && e.text !== e.title}<p>{e.text}</p>{/if}
          <p class="dim">
            Source: {e.source}{#if e.affects.length > 0}. Affects <span class="mono">{e.affects.join(', ')}</span>{/if}.
          </p>
        </article>
      {:else}
        <p class="dim">No decision is recorded yet.</p>
      {/each}
    {/if}
  </div>
  <div class="col queue" data-testid="queue">
    <h1>
      Queue <span class="dim mono">· {day}</span>
      <span class="nav">
        <button type="button" aria-label="Previous day" onclick={() => step(-1)}>‹</button>
        <button type="button" aria-label="Next day" onclick={() => step(1)}>›</button>
      </span>
    </h1>
    {#if $qs === null}
      <p class="dim">Loading…</p>
    {:else}
      <ul role="list">
        {#each $qs.notes as n, i (i)}
          <li class="mono" data-testid="queue-note">{n.replace(/^- /, '')}</li>
        {:else}
          <li class="dim">Nothing queued for this day.</li>
        {/each}
      </ul>
    {/if}
  </div>
</section>

<style>
  .decisions {
    padding: 12px 16px;
    display: grid;
    grid-template-columns: 3fr 2fr;
    gap: 24px;
    align-items: start;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 10px;
    color: var(--bright);
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  .nav {
    margin-left: auto;
    display: flex;
    gap: 4px;
  }
  .nav button {
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 0 10px;
    cursor: pointer;
  }
  .entry {
    border-bottom: 1px solid var(--line);
    padding: 6px 0;
  }
  .entry header {
    display: flex;
    gap: 10px;
    align-items: baseline;
  }
  .title {
    font-weight: 600;
    color: var(--bright);
  }
  p {
    margin: 2px 0;
  }
  .queue {
    border-left: 1px solid var(--line);
    padding-left: 16px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    padding: 3px 0;
  }
  .dim {
    color: var(--dim);
  }
</style>
