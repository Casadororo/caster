// The read screens of D2 over the Rust snapshots (docs/design/app.md §2.2, §2.5 to §2.7, §6.3): Needs you (its act
// buttons hidden while owner acts are off; the acts are in acts.test.ts), the Work map and its drawer, Budget with
// gauges and the SVG chart, Decisions and queue, and the rule of §3.8 that a screen re-reads only when its own data
// changed.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom } from '@testing-library/svelte';
import App from '../src/App.svelte';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, screen } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { buildChart, burnRate, series } from '../src/lib/chart';
import type { QuotaPoint, StatusSnapshot } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;

async function open(id: 'needs' | 'work' | 'budget' | 'decisions' | 'settings', over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(App);
  await settle();
  screen.set(id);
  await settle();
}

function calls(cmd: string): number {
  return ipc.calls.filter((c) => c.cmd === cmd).length;
}

beforeEach(() => {
  reset();
  resetReads();
});
afterEach(() => cleanup());

describe('Needs you', () => {
  it('lists the open question with its options and default, and the gate it waits on', async () => {
    await open('needs');
    const el = dom.getByTestId('screen-needs');
    expect(el.dataset.ready).toBe('true');
    const q = dom.getByTestId('needs-question');
    expect(q.textContent).toContain('Q1');
    expect(q.textContent).toContain('Retry policy');
    expect(q.textContent).toContain('blocks G1-S2');
    expect(q.textContent).toContain('The provider times out under load.');
    expect(dom.getAllByTestId('needs-option')).toHaveLength(2);
    expect(dom.getByTestId('needs-default').closest('li')?.textContent).toContain('Fixed delay, 3 tries');
    const gate = dom.getByTestId('needs-gate');
    expect(gate.textContent).toContain('release-1');
    expect(gate.textContent).toContain('waiting on G1-S2, G1-S3');
    expect(dom.getByTestId('needs-hold').textContent).toContain('off');
    expect(dom.getByTestId('needs-count').textContent, 'a gate still waiting is shown, not counted').toContain('1 open');
  });

  it('shows no act button while owner acts are off', async () => {
    const info = snapshot<{ owner: { acts: boolean; reasons: string[] } }>('app_info');
    info.owner.acts = false;
    info.owner.reasons = ['started outside `caster app` and the Start menu'];
    await open('needs', { app_info: info });
    const el = dom.getByTestId('screen-needs');
    const labels = [...el.querySelectorAll('button')].map((b) => b.textContent ?? '');
    expect(labels).toEqual([]);
    for (const word of ['Answer…', 'Take default', 'Sign off', 'Hold…', 'Go…', 'Allow']) {
      expect(el.textContent).not.toContain(word);
    }
    expect(dom.getByTestId('acts-off').textContent).toContain('started outside');
  });

  it('renders protected requests from owner_state, and the reason when owner acts are off', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state');
    owner.protected = [{ id: 'G1-S2', paths: ['caster.toml'], at: '2026-11-10T14:05:00Z', code: 'PROTECTED_PATH_TOUCHED' }];
    const info = snapshot<{ owner: { acts: boolean; reasons: string[] } }>('app_info');
    info.owner.acts = false;
    info.owner.reasons = ['an agent marker is set'];
    await open('needs', { owner_state: owner, app_info: info });
    const p = dom.getByTestId('needs-protected');
    expect(p.textContent).toContain('G1-S2');
    expect(p.textContent).toContain('caster.toml');
    expect(p.textContent).toContain('PROTECTED_PATH_TOUCHED');
    expect(dom.getByTestId('acts-off').textContent).toContain('an agent marker is set');
  });

  it('reads again after a failed read, on the next round, without F5', async () => {
    let fail = true;
    await open('needs', {
      owner_state: () => {
        if (fail) throw { code: 'GIT_FAILED', category: 'git', message: 'index.lock exists', retryable: true };
        return snapshot('owner_state');
      },
    });
    expect(dom.getByTestId('screen-needs').dataset.ready).toBeUndefined();
    expect(document.body.textContent).toContain('owner_state: index.lock exists');
    fail = false;
    // A round whose snapshot differs only in its time: the key is the same, but the failed read is due again.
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
    // A round whose snapshot differs only in its time: nothing the screen shows changed.
    for (let i = 0; i < 3; i++) {
      ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at: `2026-11-10T14:0${i}:00Z` } } });
      await settle();
    }
    expect(calls('owner_state')).toBe(1);
    expect(calls('questions')).toBe(1);
    // The hold changed: one more read of owner_state, not of the questions.
    const held = structuredClone(s);
    held.card.hold = { active: true, since: '2026-11-10T14:05:00Z', reason: 'pause' };
    ipc.emit('status:changed', { project: 'demo', status: held });
    await settle();
    expect(calls('owner_state')).toBe(2);
    expect(calls('questions')).toBe(1);
    // F5 reads again.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F5', bubbles: true, cancelable: true }));
    await settle();
    expect(calls('owner_state')).toBe(3);
    expect(calls('questions')).toBe(2);
  });
});

describe('Settings', () => {
  it('shows theme and close to tray, hides notifications, and wires close and quit keys', async () => {
    await open('settings', { window_close: null, app_quit: null });
    expect(dom.getByTestId('screen-settings').dataset.ready).toBe('true');
    expect(document.body.textContent).not.toContain('Notifications');
    await fireEvent.change(dom.getByLabelText('Theme'), { target: { value: 'dark' } });
    const close = dom.getByLabelText('Keep caster running in the tray when the window closes');
    expect((close as HTMLInputElement).checked).toBe(true);
    await fireEvent.click(close);
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'settings_set').map((c) => c.args.patch)).toEqual([
      { theme: 'dark' },
      { close_to_tray: false },
    ]);
    await fireEvent.keyDown(window, { key: 'w', ctrlKey: true });
    await fireEvent.keyDown(window, { key: 'q', ctrlKey: true });
    expect(calls('window_close')).toBe(1);
    expect(calls('app_quit')).toBe(1);
  });
});

describe('Work map', () => {
  it('shows the slices by track with their stages, and the panels', async () => {
    await open('work');
    expect(dom.getByTestId('screen-work').dataset.ready).toBe('true');
    const tracks = dom.getAllByTestId('work-track').map((t) => t.textContent ?? '');
    expect(tracks).toHaveLength(2);
    expect(tracks[0]).toMatch(/G1\s+S1 pushed\s+S2 briefed\s+S3 planned/);
    expect(tracks[1]).toContain('S1 briefed');
    expect(dom.getByTestId('work-counts').textContent).toMatch(/pushed\s*1/);
    expect(dom.getByTestId('work-lanes').textContent).toContain('Lanes (0)');
    expect(dom.getByTestId('work-runs').textContent).toContain('none running');
  });

  it('opens a read-only drawer with the evidence, and explains the stage on demand', async () => {
    await open('work');
    expect(calls('slice_show')).toBe(0);
    const tile = dom.getAllByTestId('work-tile').find((t) => t.textContent?.includes('S1 pushed'))!;
    await fireEvent.click(tile);
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'slice_show')?.args).toEqual({ project: 'demo', id: 'G1-S1' });
    const drawer = dom.getByTestId('work-drawer');
    expect(drawer.textContent).toContain('G1-S1');
    expect(dom.getByTestId('drawer-evidence').textContent).toContain('merge commit');
    expect(calls('slice_explain')).toBe(0);
    await fireEvent.click(dom.getByText('Explain the stage'));
    await settle();
    expect(calls('slice_explain')).toBe(1);
    expect(dom.getByTestId('drawer-explain').textContent).toContain('cbc514e is on origin/main');
    // No review recorded: no review button, so no failing read.
    expect(dom.queryByText('Review')).toBeNull();
    expect(dom.queryByTestId('error-strip')?.textContent ?? '').not.toContain('review_show');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(dom.queryByTestId('work-drawer')).toBeNull();
  });
});

const NOW = Date.parse('2026-11-10T14:00:00Z');

function point(minutesAgo: number, used: number): QuotaPoint {
  return { source: 'claude', at: new Date(NOW - minutesAgo * 60_000).toISOString(), windows: [['5h', used]] };
}

describe('Budget', () => {
  it('says why there is no reading when quotas are off', async () => {
    await open('budget');
    expect(dom.getByTestId('screen-budget').dataset.ready).toBe('true');
    expect(dom.getByTestId('budget-verdict').textContent).toContain('GO');
    expect(dom.getByTestId('budget-verdict').textContent).toContain('no claude quota reading');
    expect(dom.getByTestId('budget-no-reading').textContent, 'the reason is said once').not.toContain('no claude quota reading');
    expect(dom.getByTestId('budget-chart').textContent).toContain('no reading in this span');
    expect(ipc.calls.find((c) => c.cmd === 'quota')?.args).toEqual({ project: 'demo', history: '24h' });
  });

  it('draws the gauges, the verdict and the history line with its projection', async () => {
    const usage = [
      {
        provider: 'claude',
        windows: [
          { label: '5h', used: 41, resets: '2026-11-10T16:12:00Z' },
          { label: '7d', used: 22, resets: null },
        ],
        read_at: '2026-11-10T13:58:00Z',
        note: null,
        stale: false,
      },
    ];
    const status = snapshot<StatusSnapshot>('project_status_seeded');
    status.card.at = '2026-11-10T14:00:00Z';
    await open('budget', {
      project_status: status,
      budget: {
        ...snapshot<object>('budget'),
        verdict: 'slow',
        reason: 'projected 79 % at reset',
        window_used_pct: 41,
        resets_in_min: 132,
        pace: { window: '5h', burn_per_hour: 14, projected_at_reset: 79, label: 'ahead' },
        usage,
      },
      quota: { usage, history: [point(200, 5), point(90, 20), point(30, 34), point(2, 41)] },
    });
    expect(dom.getByTestId('budget-verdict').textContent).toContain('SLOW');
    const gauges = dom.getAllByTestId('budget-gauge').map((g) => g.textContent ?? '');
    expect(gauges[0]).toMatch(/claude\s*5h.*41 %.*resets in 2h12m.*pace ahead/);
    expect(gauges[1]).toContain('22 %');
    expect(document.body.textContent).toContain('burn rate 14 %/h');
    expect(dom.getAllByTestId('budget-line')).toHaveLength(1);
    expect(dom.getByTestId('budget-projection')).toBeTruthy();
    expect(dom.getByTestId('budget-readings').textContent).toContain('fresh');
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
    await open('budget', {
      project_status: status,
      quota: async (a: Record<string, unknown>) => {
        if (a.history === '7d') {
          await late;
          // Two sources: two lines, so the test sees which reply the chart drew.
          return { usage: [], history: [point(30, 34), point(2, 41), other(point(30, 10)), other(point(2, 12))] };
        }
        return { usage: [], history: [point(30, 34), point(2, 41)] };
      },
    });
    expect(dom.getAllByTestId('budget-line')).toHaveLength(1);
    await fireEvent.click(dom.getByRole('button', { name: '7d' }));
    await settle();
    await fireEvent.click(dom.getByRole('button', { name: '24h' }));
    await settle();
    release();
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'quota').map((c) => c.args.history)).toEqual(['24h', '7d', '24h']);
    expect(dom.getByRole('button', { name: '24h' }).getAttribute('aria-pressed')).toBe('true');
    expect(dom.getAllByTestId('budget-line'), 'the 7d reply came last and was dropped').toHaveLength(1);
  });
});

describe('Decisions and queue', () => {
  it('lists the decisions, read-only, and the day queue, and moves between days', async () => {
    await open('decisions');
    expect(dom.getByTestId('screen-decisions').dataset.ready).toBe('true');
    expect(dom.getByTestId('decision').textContent).toContain('Logs are JSON lines');
    expect(dom.getByTestId('queue-note').textContent).toBe('14:05 rerun the bench after G1-S2');
    expect(dom.getByTestId('decisions-list').querySelectorAll('button, input, textarea')).toHaveLength(0);
    // The only field is the queue note box of owner acts (acts.test.ts).
    const fields = dom.getByTestId('screen-decisions').querySelectorAll('input, textarea');
    expect([...fields].map((f) => f.getAttribute('data-testid'))).toEqual(['queue-input']);
  });

  it('asks for the previous day', async () => {
    await open('decisions', {
      queue_show: (a: Record<string, unknown>) => ({ date: (a.date as string | undefined) ?? '2026-11-10', notes: [] }),
    });
    await fireEvent.click(dom.getByLabelText('Previous day'));
    await settle();
    const dates = ipc.calls.filter((c) => c.cmd === 'queue_show').map((c) => c.args.date);
    expect(dates).toEqual([undefined, '2026-11-09']);
    expect(document.body.textContent).toContain('Nothing queued for this day.');
  });

  it('moves two days on two quick clicks', async () => {
    await open('decisions', {
      queue_show: (a: Record<string, unknown>) => ({ date: (a.date as string | undefined) ?? '2026-11-10', notes: [] }),
    });
    const prev = dom.getByLabelText('Previous day');
    await fireEvent.click(prev);
    await fireEvent.click(prev);
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'queue_show').at(-1)?.args.date).toBe('2026-11-08');
    expect(dom.getByTestId('queue').textContent).toContain('2026-11-08');
  });

  it('re-reads the decisions and the queue when their marks move, and only then', async () => {
    await open('decisions');
    const s = snapshot<StatusSnapshot>('project_status_seeded');
    const changed = (decisions: string, queue: string, at = '2026-11-10T14:00:00Z') =>
      ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at } }, marks: { decisions, queue } });
    changed('d1', 'q1');
    await settle();
    const before = [calls('decisions'), calls('queue_show')];
    // A round whose snapshot and marks are the same: no read.
    changed('d1', 'q1', '2026-11-10T14:01:00Z');
    await settle();
    expect([calls('decisions'), calls('queue_show')]).toEqual(before);
    // A queue note (only the queue's mark moved): the queue alone is read again.
    changed('d1', 'q2');
    await settle();
    expect([calls('decisions'), calls('queue_show')]).toEqual([before[0], before[1]! + 1]);
    // A decision: the decisions alone.
    changed('d2', 'q2');
    await settle();
    expect([calls('decisions'), calls('queue_show')]).toEqual([before[0]! + 1, before[1]! + 1]);
  });
});

describe('chart', () => {
  it('computes the burn rate over the last 90 minutes', () => {
    const pts = series([point(200, 5), point(90, 20), point(30, 34), point(0, 41)], 'claude', NOW - 300 * 60_000);
    expect(burnRate(pts, NOW)).toBeCloseTo(14, 5);
    expect(burnRate(pts.slice(0, 1), NOW)).toBeNull();
    expect(burnRate([...pts.slice(0, 2), { t: NOW, used: 1 }], NOW), 'a reset in between').toBeNull();
  });

  it('draws a line per source inside the plot and projects to the reset', () => {
    const c = buildChart([point(200, 5), point(30, 34), point(2, 41)], {
      width: 760,
      height: 180,
      spanHours: 5,
      now: NOW,
      burnPerHour: 14,
      resetsInMin: 60,
    });
    expect(c.lines).toHaveLength(1);
    for (const xy of c.lines[0]!.points.split(' ')) {
      const [x, y] = xy.split(',').map(Number);
      expect(x).toBeGreaterThanOrEqual(c.left);
      expect(x).toBeLessThanOrEqual(c.nowX);
      expect(y).toBeGreaterThanOrEqual(c.y(100));
      expect(y).toBeLessThanOrEqual(c.y(0));
    }
    expect(c.projection).not.toBeNull();
    expect(c.toReset).toBe(true);
    expect(buildChart([], { width: 760, height: 180, spanHours: 5, now: NOW, burnPerHour: null, resetsInMin: null }).lines).toEqual([]);
  });
});
