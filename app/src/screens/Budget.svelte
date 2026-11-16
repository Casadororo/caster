<script lang="ts">
  // Budget (§2.6): the verdict and the gauges from `budget`, the burn rate and the calibration, and the history
  // chart from `quota` over 90 min, 24 h or 7 days. Quota readings are machine-wide; a stale reading says why.
  import QuotaChart from '../components/QuotaChart.svelte';
  import { burnRate, series } from '../lib/chart';
  import { clock, minutes, pct } from '../lib/format';
  import { refreshTick, status, view } from '../lib/stores/app';
  import { budget, quota, span } from '../lib/stores/reads';

  const b = budget.value;
  const q = quota.value;

  $effect(() => {
    void $status;
    void $refreshTick;
    void $span;
    void budget.sync();
    void quota.sync();
  });

  const SPANS = [
    ['90m', 1.5],
    ['24h', 24],
    ['7d', 168],
  ] as const;
  const spanHours = $derived(SPANS.find(([s]) => s === $span)?.[1] ?? 24);
  /** The data's own now: the snapshot's time, so a fixture draws the same chart on any day. */
  const now = $derived(Date.parse($status?.card.at ?? '') || Date.now());
  const usage = $derived($b?.usage ?? $q?.usage ?? []);
  const primary = $derived(usage[0]?.provider ?? 'claude');
  const burn = $derived(
    $b?.pace?.burn_per_hour ?? burnRate(series($q?.history ?? [], primary, now - 90 * 60_000), now),
  );
  const ready = $derived($b !== null && $q !== null);

  function resetsIn(iso: string | null): string {
    if (!iso) return '';
    const m = (Date.parse(iso) - now) / 60_000;
    return Number.isFinite(m) && m > 0 ? `resets in ${minutes(m)}` : '';
  }
</script>

<section class="budget" data-testid="screen-budget" data-ready={ready ? 'true' : undefined} aria-labelledby="budget-title">
  <h1 id="budget-title">Budget <span class="dim">· {$view?.focused ?? ''}</span></h1>
  {#if !ready}
    <p class="dim">Loading…</p>
  {:else if $b}
    <p class="verdict" data-testid="budget-verdict">
      <span class={`word ${$b.verdict}`}>{$b.verdict.toUpperCase()}</span>
      <span>{$b.reason}</span>
    </p>

    <div class="gauges" role="list" aria-label="Quota windows">
      {#each usage as u (u.provider)}
        {#each u.windows as w (w.label)}
          <div class="gauge" role="listitem" data-testid="budget-gauge">
            <span class="who">{u.provider}</span>
            <span class="win mono">{w.label}</span>
            <span class="bar" aria-hidden="true"><span class="fill" class:hot={w.used >= 80} style:width={`${Math.min(100, Math.max(0, w.used))}%`}></span></span>
            <span class="pct mono">{pct(w.used)}</span>
            <span class="dim">{resetsIn(w.resets)}</span>
            {#if $b.pace && $b.pace.window === w.label && u.provider === primary}<span class="dim">pace {$b.pace.label}</span>{/if}
          </div>
        {/each}
      {:else}
        <p class="dim" data-testid="budget-no-reading">No quota window to show.</p>
      {/each}
    </div>

    <p class="facts">
      <span>burn rate {burn !== null ? `${Math.round(burn)} %/h` : 'unknown'} over the last 90 min</span>
      {#if $b.pace?.projected_at_reset !== null && $b.pace?.projected_at_reset !== undefined}
        <span>projected {pct($b.pace.projected_at_reset)} at reset</span>
      {/if}
      <span class="dim">
        calibration n={$b.calibration.n} r2={$b.calibration.r2.toFixed(2)} ({$b.calibration.calibrated ? 'calibrated' : 'not calibrated'})
      </span>
    </p>

    <div class="spans" role="group" aria-label="History span">
      {#each SPANS as [s] (s)}
        <button type="button" class:on={$span === s} aria-pressed={$span === s} onclick={() => span.set(s)}>{s}</button>
      {/each}
    </div>
    <QuotaChart history={$q?.history ?? []} {spanHours} {now} burnPerHour={burn} resetsInMin={$b.resets_in_min} />

    <p class="dim readings" data-testid="budget-readings">
      readings:
      {#each usage as u, i (u.provider)}
        {i > 0 ? ', ' : ''}{u.provider} {clock(u.read_at)} ({u.stale ? `cached: ${u.note ?? 'stale'}` : 'fresh'})
      {:else}
        none
      {/each}
    </p>
  {/if}
</section>

<style>
  .budget {
    padding: 12px 16px;
    max-width: 1100px;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 10px;
    color: var(--bright);
  }
  .verdict {
    display: flex;
    gap: 12px;
    align-items: baseline;
    margin: 0 0 12px;
  }
  .word {
    font-weight: 700;
    padding: 1px 8px;
    border-radius: var(--radius);
  }
  .word.go {
    color: var(--green);
  }
  .word.slow {
    color: var(--amber);
    background: var(--amber-bg);
  }
  .word.hold {
    color: var(--red);
    background: var(--red-bg);
  }
  .gauges {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 12px;
  }
  .gauge {
    display: grid;
    grid-template-columns: 70px 48px minmax(200px, 360px) 56px auto auto;
    gap: 10px;
    align-items: center;
  }
  .bar {
    height: 10px;
    background: var(--sel);
    border-radius: 5px;
    overflow: hidden;
    display: block;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--you);
  }
  .fill.hot {
    background: var(--amber);
  }
  .pct {
    text-align: right;
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 16px;
    margin: 0 0 8px;
  }
  .spans {
    display: flex;
    gap: 6px;
    margin-bottom: 4px;
  }
  .spans button {
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 1px 10px;
    cursor: pointer;
  }
  .spans button.on {
    background: var(--sel);
    color: var(--bright);
    font-weight: 600;
  }
  .readings {
    margin-top: 6px;
  }
  .dim {
    color: var(--dim);
  }
</style>
