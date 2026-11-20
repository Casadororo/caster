import type { QuotaPoint } from '../lib/gen/contracts';
import { buildChart } from '../lib/chart';

const W = 760;
const H = 180;

export function QuotaChart({ history, spanHours, now, burnPerHour = null, resetsInMin = null }: {
  history: QuotaPoint[];
  spanHours: number;
  now: number;
  burnPerHour?: number | null;
  resetsInMin?: number | null;
}) {
  const chart = buildChart(history, { width: W, height: H, spanHours, now, burnPerHour, resetsInMin });
  return <svg className="chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`Quota used over the last ${spanHours} h`} data-testid="budget-chart">
    {[0, 50, 100].map((y) => <g key={y}><line className="rule" x1={chart.left} x2={W - 8} y1={chart.y(y)} y2={chart.y(y)}/><text className="axis" x={chart.left - 6} y={chart.y(y) + 4} textAnchor="end">{y}</text></g>)}
    <line className="threshold" data-testid="budget-threshold" x1={chart.left} x2={W - 8} y1={chart.y(80)} y2={chart.y(80)}/><text className="threshold-label" x={W - 12} y={chart.y(80) - 6} textAnchor="end">80% · the verdict turns slow</text>
    {chart.lines.map((line, i) => <g key={line.source}><polyline className={`line l${i % 3}`} points={line.points} data-testid="budget-line"/><text className={`label l${i % 3}`} x={chart.left + 6} y={14 + i * 14}>{line.source} {line.window}</text></g>)}
    {chart.projection && <polyline className="projection" points={chart.projection} data-testid="budget-projection"/>}
    {chart.lines.length === 0 && <text className="axis" x={W / 2} y={H / 2} textAnchor="middle">no reading in this span</text>}
    <line className="rule" x1={chart.nowX} x2={chart.nowX} y1={chart.y(100)} y2={chart.y(0)}/>
    <text className="axis" x={chart.nowX} y={H - 2} textAnchor={chart.projection ? 'middle' : 'end'}>now</text>
    {chart.projection && <text className="axis" x={W - 8} y={H - 2} textAnchor="end">{chart.toReset ? 'reset' : 'projection'}</text>}
    <text className="axis" x={chart.left} y={H - 2}>−{spanHours} h</text>
  </svg>;
}
