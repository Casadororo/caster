import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { App } from '../src/App';
import * as acts from '../src/lib/acts';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import type { StatusSnapshot } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';
import { readFileSync } from 'node:fs';

const tokens = readFileSync('src/styles/tokens.css', 'utf8');

let ipc: TestIpc;
async function mount(over = {}) {
  ipc = snapshotIpc(over);
  setIpc(ipc);
  render(<App/>);
  await settle();
}

beforeEach(() => { reset(); resetReads(); acts.resetActs(); document.documentElement.dataset.theme = 'system'; });
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('Overview', () => {
  it('shows the open project, its summary and its overview', async () => {
    await mount();
    const project = screen.getByTestId('screen-project');
    expect(project.textContent).toContain('Overview');
    expect(screen.getByTestId('project-summary').textContent).toContain('first light');
    expect(screen.getByTestId('project-summary').textContent).toContain('budget go');
    const overview = screen.getByTestId('project-overview');
    expect(overview.textContent).toContain('2 commits on main not on origin/main');
    fireEvent.click(screen.getAllByTitle('Show the command')[0]!);
    expect(overview.textContent).toContain('cmd: caster push');
    expect(screen.getByTestId('owner-acts').textContent).toContain('Owner acts on');
    expect(screen.getByTestId('top-bar').textContent).toContain('HOLD');
    expect(screen.getByTestId('project-name').textContent).toContain('Demo');
    expect(project.textContent).toContain('Engine');
    expect(project.textContent).not.toContain('Executors');
  });

  it('project_view_has_one_project: no switcher, no project list, Close project', async () => {
    await mount({ project_close: { mode: 'launcher', project: null, setup: null, note: '' } });
    expect(screen.queryByTestId('switcher')).toBeNull();
    expect(screen.queryAllByTestId('project-card')).toHaveLength(0);
    expect(screen.getByRole('navigation', { name: 'Screens' }).textContent).toContain('Overview');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true }));
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', altKey: true, bubbles: true }));
    await settle();
    expect(screen.queryByTestId('switcher')).toBeNull();
    expect(ipc.calls.some((c) => c.cmd === 'focus_project')).toBe(false);
    const close = new KeyboardEvent('keydown', { key: 'W', ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(close);
    await settle();
    expect(close.defaultPrevented).toBe(true);
    expect(ipc.calls.filter((c) => c.cmd === 'project_close')).toHaveLength(1);
    expect(screen.getByTestId('launcher')).toBeTruthy();
    expect(screen.queryByTestId('top-bar')).toBeNull();
  });

  it('closes the project from the top bar', async () => {
    await mount({ project_close: { mode: 'launcher', project: null, setup: null, note: '' } });
    await fireEvent.click(screen.getByTestId('close-project'));
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'project_close')?.args).toEqual({});
    expect(screen.getByTestId('launcher')).toBeTruthy();
  });

  it('follows mode:changed when a second launch opens another project', async () => {
    await mount();
    ipc.emit('mode:changed', { mode: 'launcher', project: null, setup: null, note: 'gone is missing' });
    await settle();
    expect(screen.getByTestId('launcher-note').textContent).toContain('gone is missing');
    ipc.emit('mode:changed', { mode: 'project', project: 'demo', setup: null, note: '' });
    await settle();
    expect(screen.getByTestId('screen-project')).toBeTruthy();
  });

  it('shows the protected paths waiting for the owner in the owner summary', async () => {
    const status = snapshot<{ card: { owner: Record<string, unknown> } }>('project_status');
    status.card.owner.protected_waiting = ['G1-S2'];
    await mount({ project_status: status });
    expect(screen.getByTestId('protected-waiting').textContent).toContain('allow-protected: G1-S2');
  });

  it('sends only the open project and closed-table check ID to a fix', async () => {
    const checks = { at: '2026-11-19T20:00:00Z', checks: [{ check: { id: 'CFG003', family: 'CFG', status: 'fail', message: 'The gate is empty.', evidence: [], fix: 'caster gate install' }, button: 'Install gate…' }] };
    await mount({ app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' }, checks_run: checks, checks_fix: checks });
    await fireEvent.click(screen.getByTestId('checks-run'));
    await settle();
    await fireEvent.click(screen.getByTestId('checks-fix'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'checks_fix').map((c) => c.args)).toEqual([{ project: 'demo', check: 'CFG003' }]);
  });

  it('refreshes on F5 without reloading', async () => {
    await mount();
    const f5 = new KeyboardEvent('keydown', { key: 'F5', bubbles: true, cancelable: true });
    window.dispatchEvent(f5);
    await settle();
    expect(f5.defaultPrevented).toBe(true);
    expect(ipc.calls.some((c) => c.cmd === 'project_refresh' && c.args.project === 'demo')).toBe(true);
  });

  it('follows projects:changed and shows notices', async () => {
    await mount();
    ipc.emit('projects:changed', snapshot('projects_list'));
    ipc.emit('app:notice', { level: 'warn', text: 'demo: git: a read failed' });
    await settle();
    expect(screen.getByTestId('project-summary').textContent).toContain('budget go');
    expect(document.body.textContent).toContain('demo: git: a read failed');
  });

  it('keeps a projects:changed that arrives while the first reads are in flight', async () => {
    await mount({ projects_list: () => { ipc.emit('projects:changed', snapshot('projects_list')); return snapshot('projects_list_before_a_round'); }, project_status: () => { throw { code: 'GIT_FAILED', message: 'not yet' }; } });
    expect(screen.getByTestId('project-summary').textContent).toContain('budget go');
  });

  it('shows a failed read in the amber strip and keeps the last data', async () => {
    await mount({ project_status: () => { throw { code: 'GIT_FAILED', message: 'git log failed' }; } });
    expect(screen.getByTestId('error-strip').textContent).toContain('project_status: git log failed');
    expect(screen.getByTestId('project-summary')).toBeTruthy();
  });

  it('theme_cycles_with_ctrl_shift_l', async () => {
    expect(tokens).toContain('[data-theme=dark]');
    expect(tokens).toContain('[data-theme=light]');
    expect(tokens).toContain('--bg0:#08090a');
    expect(tokens).toContain('--bg0:#f1f1f3');
    await mount();
    expect(document.documentElement.dataset.theme).toBe('system');
    for (const expected of ['dark', 'light', 'system']) {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'L', ctrlKey: true, shiftKey: true, bubbles: true }));
      await settle();
      expect(document.documentElement.dataset.theme).toBe(expected);
      expect(screen.getByTestId('screen-project')).toBeTruthy();
    }
    const sets = ipc.calls.filter((c) => c.cmd === 'settings_set').map((c) => (c.args.patch as { theme: string }).theme);
    expect(sets).toEqual(['dark', 'light', 'system']);
  });

  it('opens the help with ?', async () => {
    await mount();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true }));
    await settle();
    expect(screen.getByTestId('help').textContent).toContain('Ctrl+Shift+W');
    expect(screen.getByTestId('help').textContent).toContain('Ctrl+K');
  });

  it('routes both top-bar Hold and Go through the act wrappers and shows rejections', async () => {
    await mount({ act_hold: () => { throw { message: 'Hold was refused' }; }, act_go: () => { throw { message: 'Go was refused' }; } });
    const hold = vi.spyOn(acts, 'hold');
    const go = vi.spyOn(acts, 'go');
    const unhandled = vi.fn();
    const onUnhandled = (event: PromiseRejectionEvent) => { unhandled(event.reason); event.preventDefault(); };
    window.addEventListener('unhandledrejection', onUnhandled);
    await fireEvent.click(screen.getByTestId('top-hold'));
    await settle();
    expect(hold).toHaveBeenCalledWith('demo', '');
    expect(screen.getByTestId('act-result').textContent).toContain('Hold: Hold was refused');
    const status = snapshot<StatusSnapshot>('project_status_seeded');
    status.card.hold = { active: true, since: '2026-11-10T14:05:00Z', reason: 'test' };
    ipc.emit('status:changed', { project: 'demo', status, marks: null });
    await settle();
    await fireEvent.click(screen.getByTestId('hold-pill'));
    await settle();
    expect(go).toHaveBeenCalledWith('demo');
    expect(screen.getByTestId('act-result').textContent).toContain('Go: Go was refused');
    expect(unhandled).not.toHaveBeenCalled();
    window.removeEventListener('unhandledrejection', onUnhandled);
  });

  it('routes both Overview Hold and Go through the act wrappers and shows rejections', async () => {
    await mount({ act_hold: () => { throw { message: 'Overview hold failed' }; }, act_go: () => { throw { message: 'Overview go failed' }; } });
    const hold = vi.spyOn(acts, 'hold');
    const go = vi.spyOn(acts, 'go');
    const unhandled = vi.fn();
    const onUnhandled = (event: PromiseRejectionEvent) => { unhandled(event.reason); event.preventDefault(); };
    window.addEventListener('unhandledrejection', onUnhandled);
    await fireEvent.click(screen.getByRole('button', { name: 'Hold…' }));
    await settle();
    expect(hold).toHaveBeenCalledWith('demo', '');
    expect(screen.getByTestId('act-result').textContent).toContain('Hold: Overview hold failed');
    const status = snapshot<StatusSnapshot>('project_status_seeded');
    status.card.hold = { active: true, since: '2026-11-10T14:05:00Z', reason: 'test' };
    ipc.emit('status:changed', { project: 'demo', status, marks: null });
    await settle();
    await fireEvent.click(screen.getByRole('button', { name: 'Release…' }));
    await settle();
    expect(go).toHaveBeenCalledWith('demo');
    expect(screen.getByTestId('act-result').textContent).toContain('Go: Overview go failed');
    expect(unhandled).not.toHaveBeenCalled();
    window.removeEventListener('unhandledrejection', onUnhandled);
  });

  it('shows check errors as readable messages', async () => {
    await mount({ checks_run: () => { throw { message: 'The check could not start' }; } });
    await fireEvent.click(screen.getByTestId('checks-run'));
    await settle();
    expect(screen.getByRole('alert').textContent).toBe('The check could not start');
    expect(screen.getByRole('alert').textContent).not.toContain('[object Object]');
  });

  it('shows the owner-off reason exactly once on Overview', async () => {
    const reason = 'an agent launched this window';
    const info = snapshot<Record<string, unknown>>('app_info');
    info.owner = { acts: false, reasons: [reason], launch: 'other' };
    await mount({ app_info: info });
    expect(document.body.textContent?.split(reason)).toHaveLength(2);
    expect(screen.getByTestId('top-hold')).toHaveProperty('disabled', true);
  });
});
