<script lang="ts">
  // The Work map's drawer (§2.5): one slice from `slice_show` (its row, the evidence chain, the lane's report and
  // the review's summary), and on demand `slice_explain` and `review_show`. Read-only.
  import { refreshTick, status } from '../lib/stores/app';
  import { reviewShow, sliceDetail, sliceExplain } from '../lib/stores/reads';
  import { sha7 } from '../lib/format';

  let { id, onclose }: { id: string; onclose: () => void } = $props();

  const detail = sliceDetail.value;
  const explained = sliceExplain.value;
  const review = reviewShow.value;
  let showExplain = $state(false);
  let showReview = $state(false);

  $effect(() => {
    void id;
    void $status;
    void $refreshTick;
    void sliceDetail.sync();
    if (showExplain) void sliceExplain.sync();
    if (showReview) void reviewShow.sync();
  });

  const d = $derived($detail && $detail.row.id === id ? $detail : null);
  const r = $derived(d?.review ?? null);
  const findings = $derived(r?.findings ?? []);
  const toFix = $derived(findings.filter((f) => f.decision?.value === 'fix').length);
  const later = $derived(findings.filter((f) => f.decision?.value === 'later').length);
  const reached = $derived((d?.evidence ?? []).filter((e) => e.matched));
</script>

<aside class="drawer" data-testid="work-drawer" aria-label={`Slice ${id}`}>
  <header>
    <span class="mono id">{id}</span>
    {#if d}
      <span>{d.row.title}</span>
      <span class="dim">· {d.row.stage.replace('_', ' ')}</span>
      {#if r}
        <span class="dim">· review {r.verdict.replaceAll('_', ' ')} · {findings.length} findings ({toFix} fix, {later} later)</span>
      {/if}
    {/if}
    <button type="button" class="close" onclick={onclose} title="Close (Esc)">close</button>
  </header>
  {#if !d}
    <p class="dim">Loading…</p>
  {:else}
    <p data-testid="drawer-evidence">
      <span class="dim">evidence:</span>
      {#each reached as e, i (i)}
        {#if i > 0}<span class="dim sep" aria-hidden="true">›</span>{/if}<span>{e.stage.replace('_', ' ')}</span>
        <span class="dim">({e.detail})</span>
      {:else}
        <span class="dim">none yet</span>
      {/each}
    </p>
    <p class="facts mono">
      {#if d.brief_commit}brief {sha7(d.brief_commit)}{/if}
      {#if d.lane_head} · lane {sha7(d.lane_head)}{/if}
      {#if d.merge_sha} · merge {sha7(d.merge_sha)}{/if}
      {#if d.row.executor} · {d.row.executor}{/if}
    </p>
    {#if d.report}
      <p data-testid="drawer-report">
        <span class="dim">report:</span> Accepted {d.report.accepted}{#if d.report.numbers.length > 0}; Numbers {d.report.numbers.join('; ')}{/if}{#if d.report.gate}; Gate {d.report.gate}{/if}
      </p>
    {/if}
    {#if r}
      <p><span class="dim">confirmed:</span> {r.confirmed}</p>
    {/if}
    <div class="more">
      <button type="button" aria-expanded={showExplain} onclick={() => (showExplain = !showExplain)}>Explain the stage</button>
      {#if r}
        <button type="button" aria-expanded={showReview} onclick={() => (showReview = !showReview)}>Review</button>
      {/if}
    </div>
    {#if showExplain && $explained && $explained.id === id}
      <ol class="chain" data-testid="drawer-explain">
        {#each $explained.chain as e, i (i)}
          <li class:miss={!e.matched}>
            <span class="mono">{e.matched ? '✓' : '·'}</span> {e.stage.replace('_', ' ')} <span class="dim">{e.source}: {e.detail}</span>
          </li>
        {/each}
      </ol>
    {/if}
    {#if showReview && $review && $review.review.id === id}
      <ol class="chain" data-testid="drawer-review">
        {#each $review.review.findings as f (f.n)}
          <li>
            <span class="mono">{f.n}</span> {f.severity} · {f.lens} · <span class="mono">{f.file}{f.line ? `:${f.line}` : ''}</span>
            {f.summary}
            <span class="dim">{f.decision ? `decided: ${f.decision.value}` : 'undecided'}</span>
          </li>
        {:else}
          <li class="dim">no findings</li>
        {/each}
      </ol>
    {/if}
  {/if}
</aside>

<style>
  .drawer {
    margin-top: auto;
    border-top: 2px solid var(--focus);
    background: var(--raise);
    padding: 8px 12px;
  }
  header {
    display: flex;
    gap: 8px;
    align-items: baseline;
    margin-bottom: 4px;
  }
  .id {
    color: var(--bright);
    font-weight: 600;
  }
  .close {
    margin-left: auto;
  }
  button {
    background: var(--sel);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 2px 10px;
    cursor: pointer;
  }
  p {
    margin: 3px 0;
  }
  .facts {
    color: var(--dim);
  }
  .more {
    display: flex;
    gap: 8px;
    margin-top: 6px;
  }
  .chain {
    list-style: none;
    padding: 0;
    margin: 6px 0 0;
  }
  .chain li {
    padding: 1px 0;
  }
  .miss {
    color: var(--dim);
  }
  .dim {
    color: var(--dim);
  }
  .sep {
    margin: 0 6px;
  }
</style>
