import { useEffect, useState } from 'react';
import { useStore } from 'zustand';
import { QuotaChart } from '../components/QuotaChart';
import { Badge } from '../components/ds/Badge';
import { Icon } from '../components/ds/Icon';
import { Progress } from '../components/ds/Progress';
import { burnRate, series } from '../lib/chart';
import { clock, minutes, pct } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { budget, quota, span } from '../lib/stores/reads';

const SPANS = [['90m', 1.5], ['24h', 24], ['7d', 168]] as const;

function Gauge({ value }: { value: number }) {
  const cx = 108;
  const cy = 104;
  const r = 84;
  const point = (degrees: number, radius: number) => {
    const angle = (degrees - 90) * Math.PI / 180;
    return [cx + radius * Math.cos(angle), cy + radius * Math.sin(angle)] as const;
  };
  const arc = (from: number, to: number) => {
    const a = point(from, r);
    const b = point(to, r);
    return `M${a[0].toFixed(2)} ${a[1].toFixed(2)}A${r} ${r} 0 ${to - from > 180 ? 1 : 0} 1 ${b[0].toFixed(2)} ${b[1].toFixed(2)}`;
  };
  const threshold = point(81, r - 9);
  const thresholdOuter = point(81, r + 9);
  const thresholdLabel = point(81, r + 27);
  const zero = point(-135, r + 2);
  const hundred = point(135, r + 2);
  return <svg width="216" height="196" viewBox="0 0 216 196" aria-hidden="true">
    {Array.from({ length: 21 }, (_, i) => i * 5).map((tick) => { const a = point(-135 + 2.7 * tick, r + 11); const b = point(-135 + 2.7 * tick, r + (tick % 25 === 0 ? 17 : 14)); return <line key={tick} x1={a[0]} y1={a[1]} x2={b[0]} y2={b[1]} stroke={tick % 25 === 0 ? 'var(--t3)' : 'var(--t4)'} strokeWidth={tick % 25 === 0 ? 1.4 : 1}/>; })}
    <path d={arc(-135, 135)} fill="none" stroke="var(--bg4)" strokeWidth="12" strokeLinecap="round"/>
    <path d={arc(-135, -135 + 2.7 * Math.max(0, Math.min(100, value)))} fill="none" stroke="var(--acc)" strokeWidth="12" strokeLinecap="round"/>
    <line x1={threshold[0]} y1={threshold[1]} x2={thresholdOuter[0]} y2={thresholdOuter[1]} stroke="var(--t1)" strokeWidth="2" strokeLinecap="round"/>
    <text x={thresholdLabel[0]} y={thresholdLabel[1] + 3} textAnchor="middle" fontSize="10.5" fontWeight="600" fill="var(--t2)">80</text>
    <text x={zero[0] + 2} y={zero[1] + 18} textAnchor="middle" fontSize="10.5" fill="var(--t3)">0</text>
    <text x={hundred[0] - 2} y={hundred[1] + 18} textAnchor="middle" fontSize="10.5" fill="var(--t3)">100</text>
  </svg>;
}

export function Budget() {
  const status = useAppStore((s) => s.status);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const b = useStore(budget.value);
  const q = useStore(quota.value);
  const historySpan = useStore(span);
  const [table, setTable] = useState(false);
  useEffect(() => { void budget.sync(); void quota.sync(); }, [status, refreshTick, historySpan]);
  const snapshotTime = Date.parse(status?.card.at ?? '');
  const now = Number.isFinite(snapshotTime) ? snapshotTime : 0;
  const usage = (b?.usage ?? q?.usage ?? []).filter((u) => u.provider === 'claude');
  const primary = usage[0]?.provider ?? 'claude';
  const burn = b?.pace?.burn_per_hour ?? burnRate(series(q?.history ?? [], primary, now - 90 * 60_000), now);
  const ready = b !== null && q !== null;
  const used = b?.window_used_pct ?? usage.find((u) => u.provider === 'claude')?.windows.find((w) => w.label === '5h')?.used ?? null;
  const tone = b?.verdict === 'go' ? 'ok' : b?.verdict === 'slow' ? 'warn' : 'bad';
  const fiveHour = usage.flatMap((u) => u.windows).find((w) => w.label === '5h');
  const readings = (q?.history ?? []).filter((p) => p.source === 'claude').flatMap((p) => p.windows.filter(([label]) => label === '5h').map(([, value]) => ({ at: p.at, used: value }))).reverse();
  function resetsIn(iso: string | null): string {
    if (!iso) return '';
    const m = (Date.parse(iso) - now) / 60_000;
    return Number.isFinite(m) && m > 0 ? `resets in ${minutes(m)}` : '';
  }
  return <div className="page" data-testid="screen-budget" data-ready={ready ? 'true' : undefined} aria-labelledby="budget-title">
    <div className="phead"><div><h1 id="budget-title">Budget</h1><div className="sub">Claude quota · the verdict decides whether new work starts</div></div></div>
    {!ready || !b ? <p className="t3">Loading…</p> : <>
      <div className="bud-top"><div className="box gcard"><div className="gwrap"><Gauge value={used ?? 0}/><div className="gcen"><div className="hero">{used === null ? '—' : Math.round(used)}<span>{used === null ? '' : '%'}</span></div><div className="cap">of the 5h window used</div></div></div><div className="gfoot"><Badge tone={tone} verdict><Icon name="check" size={11}/>{b.verdict}</Badge><span className="t3">{b.pace?.label ?? 'unknown'} pace · slows at 80%</span></div></div>
        <div><div className="box vline" data-testid="budget-verdict"><Badge tone={tone} verdict>{b.verdict}</Badge><div className="vt"><b>{b.verdict === 'go' ? 'New work may start' : b.verdict === 'slow' ? 'New work should slow down' : 'New work is held'}</b>{b.reason}</div></div><div className="tiles"><div className="tile"><div className="lbl"><Icon name="clock" size={12}/>Window resets in</div><div className="v">{minutes(b.resets_in_min) || '—'}</div><div className="s">5h rolling window</div></div><div className="tile"><div className="lbl"><Icon name="gauge" size={12}/>Burn rate</div><div className="v">{burn === null ? '—' : Math.round(burn)}<small>% per hour</small></div><div className="s">Pace: {b.pace?.label ?? 'unknown'} · last 90 min</div></div><div className="tile"><div className="lbl"><Icon name="timeline" size={12}/>Projected at reset</div><div className="v">{b.pace?.projected_at_reset === null || b.pace?.projected_at_reset === undefined ? '—' : pct(b.pace.projected_at_reset)}</div><div className="s">at the current pace</div></div><div className="tile"><div className="lbl"><Icon name="checkc" size={12}/>Calibration</div><div className="v">r² {b.calibration.r2.toFixed(2)}</div><div className="s">{b.calibration.n} readings · {b.calibration.calibrated ? 'calibrated' : 'not calibrated'}</div></div></div></div></div>
      <div className="box chart-card"><div className="cc-h"><div><h3>5h window usage</h3><div className="s">Claude only · drops are window resets</div></div><div className="r"><div className="seg" role="group" aria-label="Usage view"><button type="button" className={table ? '' : 'on'} aria-pressed={!table} onClick={() => setTable(false)}>Chart</button><button type="button" className={table ? 'on' : ''} aria-pressed={table} onClick={() => setTable(true)}>Table</button></div><div className="seg" role="group" aria-label="History span">{SPANS.map(([name]) => <button type="button" className={historySpan === name ? 'on' : ''} aria-pressed={historySpan === name} onClick={() => span.setState(name)} key={name}>{name}</button>)}</div></div></div>{table ? <div className="utable" data-testid="budget-table"><table><thead><tr><th>Reading</th><th>Used</th></tr></thead><tbody>{readings.map((r) => <tr key={r.at}><td>{clock(r.at) || r.at}</td><td>{pct(r.used)}</td></tr>)}</tbody></table>{readings.length === 0 && <p className="noresult">No reading in this span.</p>}</div> : <QuotaChart history={q?.history.filter((p) => p.source === 'claude') ?? []} spanHours={SPANS.find(([name]) => name === historySpan)?.[1] ?? 24} now={now} burnPerHour={burn} resetsInMin={b.resets_in_min}/>}</div>
      <div className="box"><div className="blk-h"><div className="lbl"><Icon name="gauge" size={12}/>Claude quota windows</div></div>{usage.length ? usage.flatMap((u) => u.windows.map((w) => <div className="qrow" data-testid="budget-gauge" key={`${u.provider}-${w.label}`}><span className="qn">{u.provider} · {w.label}</span><Progress value={w.used} tone={w.used >= 80 ? 'warn' : ''}/><span className="qp">{pct(w.used)}</span><span className="qr">{resetsIn(w.resets)}{b.pace?.window === w.label ? ` · pace ${b.pace.label}` : ''}</span></div>)) : <div className="noresult" data-testid="budget-no-reading">No Claude quota window to show.</div>}</div>
      <p className="readings" data-testid="budget-readings">readings: {usage.length ? usage.map((u) => `claude ${clock(u.read_at)} (${u.stale ? `cached: ${u.note ?? 'stale'}` : 'fresh'})`).join(', ') : 'none'}{fiveHour?.resets ? ` · window resets ${clock(fiveHour.resets)}` : ''}</p>
    </>}
  </div>;
}
