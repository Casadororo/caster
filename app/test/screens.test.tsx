import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom } from '@testing-library/react';
import { App } from '../src/App';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, useAppStore } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { buildChart, burnRate, series } from '../src/lib/chart';
import type { QuotaPoint, StatusSnapshot } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
async function open(id: 'needs' | 'work' | 'budget' | 'decisions' | 'settings', over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(<App/>);
  await settle();
  useAppStore.setState({ screen: id });
  await settle();
}
function calls(cmd: string): number { return ipc.calls.filter((c) => c.cmd === cmd).length; }
beforeEach(() => { reset(); resetReads(); });
afterEach(() => cleanup());

describe('Needs you', () => {
  it('lists the open question with its options and default, and the gate it waits on', async () => {
    await open('needs');
    expect(dom.getByTestId('screen-needs').dataset.ready).toBe('true');
    const q = dom.getByTestId('needs-question');
    expect(q.textContent).toContain('Q1');
    expect(q.textContent).toContain('Retry policy');
    expect(q.textContent).toContain('blocksG1-S2');
    expect(q.textContent).toContain('The provider times out under load.');
    expect(dom.getAllByTestId('needs-option')).toHaveLength(2);
    expect(dom.getByTestId('needs-default').parentElement?.parentElement?.textContent).toContain('Fixed delay, 3 tries');
    expect(dom.getByTestId('needs-gate').textContent).toContain('release-1');
    expect(dom.getByTestId('needs-gate').textContent).toContain('waiting on G1-S2, G1-S3');
    expect(dom.getByTestId('needs-hold').textContent).toContain('off');
    expect(dom.getByTestId('needs-count').textContent).toContain('1 open');
  });
  it('shows no act button while owner acts are off and keeps one reason banner', async () => {
    const info = snapshot<{ owner: { acts: boolean; reasons: string[] } }>('app_info');
    const reason = 'started outside `caster app` and the Start menu';
    info.owner.acts = false;
    info.owner.reasons = [reason];
    await open('needs', { app_info: info });
    expect(dom.getByTestId('screen-needs').querySelectorAll('button')).toHaveLength(0);
    expect(dom.getAllByTestId('acts-off')).toHaveLength(1);
    expect(dom.getByTestId('acts-off').textContent).toContain(reason);
    expect(document.body.textContent?.split(reason)).toHaveLength(2);
    expect(dom.queryByTestId('acts-hidden')).toBeNull();
  });
  it('uses the caster CLI gate for every Needs you act', async () => {
    const info = { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: null };
    await open('needs', { app_info: info });
    expect(dom.queryByTestId('act-answer')).toBeNull();
    expect(dom.queryByTestId('act-hold')).toBeNull();
    expect(dom.queryByTestId('queue-add')).toBeNull();
  });
  it('renders protected requests from owner_state, and the reason when owner acts are off', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state');
    owner.protected = [{ id: 'G1-S2', paths: ['caster.toml'], at: '2026-11-10T14:05:00Z', code: 'PROTECTED_PATH_TOUCHED' }];
    const info = snapshot<{ owner: { acts: boolean; reasons: string[] } }>('app_info');
    info.owner.acts = false;
    info.owner.reasons = ['an agent marker is set'];
    await open('needs', { owner_state: owner, app_info: info });
    expect(dom.getByTestId('needs-protected').textContent).toContain('G1-S2');
    expect(dom.getByTestId('needs-protected').textContent).toContain('caster.toml');
    expect(dom.getByTestId('needs-protected').textContent).toContain('PROTECTED_PATH_TOUCHED');
    expect(dom.getByTestId('acts-off').textContent).toContain('an agent marker is set');
  });
  it('reads again after a failed read, on the next round, without F5', async () => {
    let fail = true;
    await open('needs', { owner_state: () => { if (fail) throw { code: 'GIT_FAILED', category: 'git', message: 'index.lock exists', retryable: true }; return snapshot('owner_state'); } });
    expect(dom.getByTestId('screen-needs').dataset.ready).toBeUndefined();
    expect(document.body.textContent).toContain('owner_state: index.lock exists');
    fail = false;
    const s = snapshot<StatusSnapshot>('project_status_seeded');
    ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at: '2026-11-10T14:09:00Z' } } });
    await settle();
    expect(calls('owner_state')).toBe(2);
    expect(dom.getByTestId('screen-needs').dataset.ready).toBe('true');
    expect(document.body.textContent).not.toContain('index.lock exists');
  });
  it('re-reads only when its data changed in the snapshot (no read loops)', async () => {
    await open('needs');
    expect(calls('owner_state')).toBe(1);
    expect(calls('questions')).toBe(1);
    const s = snapshot<StatusSnapshot>('project_status_seeded');
    for (let i = 0; i < 3; i++) { ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at: `2026-11-10T14:0${i}:00Z` } } }); await settle(); }
    expect(calls('owner_state')).toBe(1);
    expect(calls('questions')).toBe(1);
    const held = structuredClone(s);
    held.card.hold = { active: true, since: '2026-11-10T14:05:00Z', reason: 'pause' };
    ipc.emit('status:changed', { project: 'demo', status: held });
    await settle();
    expect(calls('owner_state')).toBe(2);
    expect(calls('questions')).toBe(1);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F5', bubbles: true, cancelable: true }));
    await settle();
    expect(calls('owner_state')).toBe(3);
    expect(calls('questions')).toBe(2);
  });
});

describe('Settings', () => {
  it('changes theme and close to tray, and wires close and quit keys', async () => {
    await open('settings', { window_close: null, app_quit: null });
    expect(dom.getByTestId('screen-settings').dataset.ready).toBe('true');
    await fireEvent.click(dom.getByRole('button', { name: 'Dark' }));
    await settle();
    const close = dom.getByRole('switch', { name: 'Keep caster running in the tray when the window closes' });
    expect(close.getAttribute('aria-checked')).toBe('true');
    await fireEvent.click(close);
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'settings_set').map((c) => c.args.patch)).toEqual([{ theme: 'dark' }, { close_to_tray: false }]);
    await fireEvent.keyDown(window, { key: 'w', ctrlKey: true });
    await fireEvent.keyDown(window, { key: 'q', ctrlKey: true });
    expect(calls('window_close')).toBe(1);
    expect(calls('app_quit')).toBe(1);
  });
});

describe('Work map', () => {
  it('shows a stage kanban without executor panels', async () => {
    await open('work');
    expect(dom.getByTestId('screen-work').dataset.ready).toBe('true');
    expect(dom.getAllByTestId('work-tile')).toHaveLength(4);
    expect(dom.getByTestId('work-counts').textContent).toContain('pushed1');
    expect(dom.queryByTestId('work-runs')).toBeNull();
    expect(document.body.textContent).not.toContain('Executor runs');
  });
  it('opens a read-only sheet with evidence, and explains the stage on demand', async () => {
    await open('work');
    expect(calls('slice_show')).toBe(0);
    await fireEvent.click(dom.getAllByTestId('work-tile').find((tile) => tile.textContent?.includes('G1-S1'))!);
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'slice_show')?.args).toEqual({ project: 'demo', id: 'G1-S1' });
    expect(dom.getByTestId('work-drawer').textContent).toContain('G1-S1');
    expect(dom.getByTestId('drawer-evidence').textContent).toContain('merge commit');
    expect(calls('slice_explain')).toBe(0);
    await fireEvent.click(dom.getByText('Explain the stage'));
    await settle();
    expect(calls('slice_explain')).toBe(1);
    expect(dom.getByTestId('drawer-explain').textContent).toContain('57eb605 is on origin/main');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(dom.queryByTestId('work-drawer')).toBeNull();
  });
});

const NOW = Date.parse('2026-11-10T14:00:00Z');
function point(minutesAgo: number, used: number): QuotaPoint { return { source: 'claude', at: new Date(NOW - minutesAgo * 60_000).toISOString(), windows: [['5h', used]] }; }

describe('Budget', () => {
  it('says why there is no reading when quotas are off', async () => {
    await open('budget');
    expect(dom.getByTestId('screen-budget').dataset.ready).toBe('true');
    expect(dom.getByTestId('budget-verdict').textContent).toContain('go');
    expect(dom.getByTestId('budget-verdict').textContent).toContain('no claude quota reading');
    expect(dom.getByTestId('budget-no-reading').textContent).not.toContain('no claude quota reading');
    expect(dom.getByTestId('budget-chart').textContent).toContain('no reading in this span');
    expect(ipc.calls.find((c) => c.cmd === 'quota')?.args).toEqual({ project: 'demo', history: '24h' });
  });
  it('draws the Claude gauges, verdict and history line with its projection', async () => {
    const usage = [{ provider: 'claude', windows: [{ label: '5h', used: 41, resets: '2026-11-10T16:12:00Z' }, { label: '7d', used: 22, resets: null }], read_at: '2026-11-10T13:58:00Z', note: null, stale: false }];
    const status = snapshot<StatusSnapshot>('project_status_seeded');
    status.card.at = '2026-11-10T14:00:00Z';
    await open('budget', { project_status: status, budget: { ...snapshot<object>('budget'), verdict: 'slow', reason: 'projected 79 % at reset', window_used_pct: 41, resets_in_min: 132, pace: { window: '5h', burn_per_hour: 14, projected_at_reset: 79, label: 'ahead' }, usage }, quota: { usage, history: [point(200, 5), point(90, 20), point(30, 34), point(2, 41)] } });
    expect(dom.getByTestId('budget-verdict').textContent).toContain('slow');
    const gauges = dom.getAllByTestId('budget-gauge').map((g) => g.textContent ?? '');
    expect(gauges[0]).toMatch(/claude · 5h.*41 %.*resets in 2h12m.*pace ahead/);
    expect(gauges[1]).toContain('22 %');
    expect(document.body.textContent).toContain('14% per hour');
    expect(dom.getAllByTestId('budget-line')).toHaveLength(1);
    expect(dom.getByTestId('budget-projection')).toBeTruthy();
    expect(dom.getByTestId('budget-threshold')).toBeTruthy();
    expect(dom.getByTestId('budget-readings').textContent).toContain('fresh');
    await fireEvent.click(dom.getByRole('button', { name: 'Table' }));
    expect(dom.getByTestId('budget-table')).toBeTruthy();
    expect(dom.getByTestId('budget-table').textContent).toContain('41 %');
    expect(dom.queryByTestId('budget-chart')).toBeNull();
    await fireEvent.click(dom.getByRole('button', { name: 'Chart' }));
    expect(dom.getByTestId('budget-chart')).toBeTruthy();
    await fireEvent.click(dom.getByRole('button', { name: '7d' }));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'quota').map((c) => c.args.history)).toEqual(['24h', '7d']);
  });
  it('drops a late reply for a span the owner has left', async () => {
    const status = snapshot<StatusSnapshot>('project_status_seeded');
    status.card.at = '2026-11-10T14:00:00Z';
    const other = (p: QuotaPoint): QuotaPoint => ({ ...p, source: 'other' });
    let release: () => void = () => {};
    const late = new Promise<void>((r) => (release = r));
    await open('budget', { project_status: status, quota: async (a: Record<string, unknown>) => { if (a.history === '7d') { await late; return { usage: [], history: [point(30, 34), point(2, 41), other(point(30, 10)), other(point(2, 12))] }; } return { usage: [], history: [point(30, 34), point(2, 41)] }; } });
    expect(dom.getAllByTestId('budget-line')).toHaveLength(1);
    await fireEvent.click(dom.getByRole('button', { name: '7d' }));
    await settle();
    await fireEvent.click(dom.getByRole('button', { name: '24h' }));
    await settle();
    release();
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'quota').map((c) => c.args.history)).toEqual(['24h', '7d', '24h']);
    expect(dom.getByRole('button', { name: '24h' }).getAttribute('aria-pressed')).toBe('true');
    expect(dom.getAllByTestId('budget-line')).toHaveLength(1);
  });
});

describe('Decisions and queue', () => {
  it('lists decisions and the day queue, and moves between days', async () => {
    await open('decisions');
    expect(dom.getByTestId('screen-decisions').dataset.ready).toBe('true');
    expect(dom.getByTestId('decision').textContent).toContain('Logs are JSON lines');
    expect(dom.getByTestId('queue-note').textContent).toBe('14:05 rerun the bench after G1-S2');
  });
  it('asks for the previous day', async () => {
    await open('decisions', { queue_show: (a: Record<string, unknown>) => ({ date: (a.date as string | undefined) ?? '2026-11-10', notes: [] }) });
    await fireEvent.click(dom.getByLabelText('Previous day'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'queue_show').map((c) => c.args.date)).toEqual([undefined, '2026-11-09']);
    expect(document.body.textContent).toContain('Nothing queued for this day.');
  });
  it('moves two days on two quick clicks', async () => {
    await open('decisions', { queue_show: (a: Record<string, unknown>) => ({ date: (a.date as string | undefined) ?? '2026-11-10', notes: [] }) });
    const prev = dom.getByLabelText('Previous day');
    await fireEvent.click(prev);
    await fireEvent.click(prev);
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'queue_show').at(-1)?.args.date).toBe('2026-11-08');
    expect(dom.getByTestId('queue').textContent).toContain('2026-11-08');
  });
  it('re-reads decisions and queue only when their marks move', async () => {
    await open('decisions');
    const s = snapshot<StatusSnapshot>('project_status_seeded');
    const changed = (decisionMark: string, queueMark: string, at = '2026-11-10T14:00:00Z') => ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at } }, marks: { decisions: decisionMark, queue: queueMark } });
    changed('d1', 'q1'); await settle();
    const before = [calls('decisions'), calls('queue_show')];
    changed('d1', 'q1', '2026-11-10T14:01:00Z'); await settle();
    expect([calls('decisions'), calls('queue_show')]).toEqual(before);
    changed('d1', 'q2'); await settle();
    expect([calls('decisions'), calls('queue_show')]).toEqual([before[0], before[1]! + 1]);
    changed('d2', 'q2'); await settle();
    expect([calls('decisions'), calls('queue_show')]).toEqual([before[0]! + 1, before[1]! + 1]);
  });
});

describe('chart', () => {
  it('computes the burn rate over the last 90 minutes', () => {
    const pts = series([point(200, 5), point(90, 20), point(30, 34), point(0, 41)], 'claude', NOW - 300 * 60_000);
    expect(burnRate(pts, NOW)).toBeCloseTo(14, 5);
    expect(burnRate(pts.slice(0, 1), NOW)).toBeNull();
    expect(burnRate([...pts.slice(0, 2), { t: NOW, used: 1 }], NOW)).toBeNull();
  });
  it('draws a line per source inside the plot and projects to the reset', () => {
    const c = buildChart([point(200, 5), point(30, 34), point(2, 41)], { width: 760, height: 180, spanHours: 5, now: NOW, burnPerHour: 14, resetsInMin: 60 });
    expect(c.lines).toHaveLength(1);
    for (const xy of c.lines[0]!.points.split(' ')) { const [x, y] = xy.split(',').map(Number); expect(x).toBeGreaterThanOrEqual(c.left); expect(x).toBeLessThanOrEqual(c.nowX); expect(y).toBeGreaterThanOrEqual(c.y(100)); expect(y).toBeLessThanOrEqual(c.y(0)); }
    expect(c.projection).not.toBeNull();
    expect(c.toReset).toBe(true);
    expect(buildChart([], { width: 760, height: 180, spanHours: 5, now: NOW, burnPerHour: null, resetsInMin: null }).lines).toEqual([]);
  });
});
