<script lang="ts">
  // The Budget screen's history chart (§2.6): plain SVG drawn here, no chart library. One line per provider (its
  // first window, the 5 h one for Claude) over the span, a dotted projection from the last point to the reset at
  // the burn rate, and 0/50/100 % rules. Only attributes, never a `style` attribute (the CSP, §4.4).
  import type { QuotaPoint } from '../lib/gen/contracts';
  import { buildChart } from '../lib/chart';

  let {
    history,
    spanHours,
    now,
    burnPerHour = null,
    resetsInMin = null,
  }: {
    history: QuotaPoint[];
    spanHours: number;
    now: number;
    burnPerHour?: number | null;
    resetsInMin?: number | null;
  } = $props();

  const W = 760;
  const H = 180;
  const chart = $derived(buildChart(history, { width: W, height: H, spanHours, now, burnPerHour, resetsInMin }));
</script>

<svg
  class="chart"
  viewBox={`0 0 ${W} ${H}`}
  role="img"
  aria-label={`Quota used over the last ${spanHours} h`}
  data-testid="budget-chart"
>
  {#each [0, 50, 100] as y (y)}
    <line class="rule" x1={chart.left} x2={W - 8} y1={chart.y(y)} y2={chart.y(y)} />
    <text class="axis" x={chart.left - 6} y={chart.y(y) + 4} text-anchor="end">{y}</text>
  {/each}
  {#each chart.lines as l, i (l.source)}
    <polyline class={`line l${i % 3}`} points={l.points} data-testid="budget-line" />
    <text class={`label l${i % 3}`} x={chart.left + 6} y={14 + i * 14}>{l.source} {l.window}</text>
  {/each}
  {#if chart.projection}
    <polyline class="projection" points={chart.projection} data-testid="budget-projection" />
  {/if}
  {#if chart.lines.length === 0}
    <text class="axis" x={W / 2} y={H / 2} text-anchor="middle">no reading in this span</text>
  {/if}
  <line class="rule" x1={chart.nowX} x2={chart.nowX} y1={chart.y(100)} y2={chart.y(0)} />
  <text class="axis" x={chart.nowX} y={H - 2} text-anchor={chart.projection ? 'middle' : 'end'}>now</text>
  {#if chart.projection}
    <text class="axis" x={W - 8} y={H - 2} text-anchor="end">{chart.toReset ? 'reset' : 'projection'}</text>
  {/if}
  <text class="axis" x={chart.left} y={H - 2}>−{spanHours} h</text>
</svg>

<style>
  .chart {
    width: 100%;
    max-width: 900px;
    height: auto;
    display: block;
  }
  .rule {
    stroke: var(--line);
    stroke-width: 1;
  }
  .axis {
    fill: var(--dim);
    font-size: 11px;
    font-family: var(--mono);
  }
  .line {
    fill: none;
    stroke-width: 2;
  }
  .l0 {
    stroke: var(--you);
    fill: var(--you);
  }
  .l1 {
    stroke: var(--amber);
    fill: var(--amber);
  }
  .l2 {
    stroke: var(--green);
    fill: var(--green);
  }
  polyline.l0,
  polyline.l1,
  polyline.l2 {
    fill: none;
  }
  .label {
    stroke: none;
    font-size: 11px;
    font-family: var(--mono);
  }
  .projection {
    fill: none;
    stroke: var(--dim);
    stroke-width: 1.5;
    stroke-dasharray: 3 4;
  }
</style>
