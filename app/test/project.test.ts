// The frame around the one open project and its Project screen over the Rust snapshots (docs/design/app.md §11.4):
// the summary and overview, no switcher, Close project, the states of §2.12, refresh, events and both themes.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import App from '../src/App.svelte';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;

async function mount(over = {}) {
  ipc = snapshotIpc(over);
  setIpc(ipc);
  render(App);
  await settle();
}

beforeEach(() => {
  reset();
  resetReads();
  document.documentElement.dataset.theme = 'system';
});
afterEach(() => cleanup());

describe('Project', () => {
  it('shows the open project, its summary and its overview', async () => {
    await mount();
    const project = screen.getByTestId('screen-project');
    expect(project.textContent).toContain('Demo');
    expect(project.textContent).toContain('→ first light');
    const summary = screen.getByTestId('project-summary');
    expect(summary.textContent).toContain('budget go');
    expect(summary.textContent).toContain('orch: none found');
    const overview = screen.getByTestId('project-overview');
    expect(overview.textContent).toContain('2 commits on main not on origin/main');
    // The `do` payload is shown as text, never run.
    expect(overview.textContent).toContain('cmd: caster push');
    expect(screen.getByTestId('owner-acts').textContent).toContain('owner acts: on');
    expect(screen.getByTestId('top-bar').textContent).toContain('HOLD off');
    expect(screen.getByTestId('project-name').textContent).toContain('Demo');
  });

  it('project_view_has_one_project: no switcher, no project list, Close project', async () => {
    await mount({ project_close: { mode: 'launcher', project: null, setup: null, note: '' } });
    expect(screen.queryByTestId('switcher')).toBeNull();
    expect(screen.queryAllByTestId('project-card')).toHaveLength(0);
    expect(screen.getByRole('navigation', { name: 'Screens' }).textContent).toContain('Project');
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

  it('starts the orchestrator and hides the button when the start state is running', async () => {
    await mount({
      app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
      session_start: snapshot('starting', 'start'),
    });
    await fireEvent.click(screen.getByTestId('session-start'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'session_start').map((c) => c.args)).toEqual([{ project: 'demo' }]);
    expect(screen.queryByTestId('session-start')).toBeNull();
    ipc.emit('start:changed', {
      project: 'demo',
      state: { state: 'running', session: 'main (a3f9c2)', since: null, exit: null, note: 'Orchestrator main is live.' },
    });
    await settle();
    expect(screen.queryByTestId('session-start')).toBeNull();
    expect(screen.getByTestId('session-start-state').textContent).toContain('main is live');
  });

  it('says why Start orchestrator is hidden while owner acts are off', async () => {
    const info = snapshot<Record<string, unknown>>('app_info');
    await mount({
      app_info: {
        ...info,
        caster_cli: '0.1.0',
        owner: { acts: false, reasons: ['started outside `caster app` and the Start menu'], launch: 'other' },
      },
    });
    expect(screen.queryByTestId('session-start')).toBeNull();
    const why = screen.getByTestId('acts-hidden').textContent ?? '';
    expect(why).toContain('Owner acts are off, so Start orchestrator');
    expect(why).toContain('started outside `caster app` and the Start menu');
    expect(why).toContain('open it from the Start menu');
  });

  it('gives no reopen hint when only the CLI version is off', async () => {
    const info = snapshot<Record<string, unknown>>('app_info');
    await mount({
      app_info: {
        ...info,
        caster_cli: '0.2.0',
        owner: {
          acts: false,
          reasons: ['the caster CLI is 0.2.0 and the app is 0.1.0: their major.minor must match'],
          launch: 'explorer',
        },
      },
    });
    const why = screen.getByTestId('acts-hidden').textContent ?? '';
    expect(why).toContain('0.2.0');
    expect(why).not.toContain('Start menu');
  });

  it('shows a failed read of the start state instead of hiding Start orchestrator silently', async () => {
    await mount({
      app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
      session_start_state: () => {
        throw { code: 'PROVIDER_UNAVAILABLE', category: 'env', message: 'claude sessions did not answer', retryable: true };
      },
    });
    expect(screen.queryByTestId('session-start')).toBeNull();
    expect(screen.queryByTestId('acts-hidden')).toBeNull();
    expect(screen.getByTestId('session-start-error').textContent).toContain('claude sessions did not answer');
  });

  it('sends only the open project and closed-table check ID to a fix', async () => {
    const checks = {
      at: '2026-11-19T20:00:00Z',
      checks: [
        {
          check: { id: 'CFG003', family: 'CFG', status: 'fail', message: 'The gate is empty.', evidence: [], fix: 'caster gate install' },
          button: 'Install gate…',
        },
      ],
    };
    await mount({
      app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
      checks_run: checks,
      checks_fix: checks,
    });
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
    // The worker's first round ends while the page still waits for projects_list, whose answer predates the round.
    await mount({
      projects_list: () => {
        ipc.emit('projects:changed', snapshot('projects_list'));
        return snapshot('projects_list_before_a_round');
      },
      project_status: () => {
        throw { code: 'GIT_FAILED', message: 'not yet' };
      },
    });
    expect(screen.getByTestId('project-summary').textContent).toContain('budget go');
  });

  it('shows a failed read in the amber strip and keeps the last data', async () => {
    await mount({
      project_status: () => {
        throw { code: 'GIT_FAILED', message: 'git log failed' };
      },
    });
    expect(screen.getByTestId('error-strip').textContent).toContain('project_status: git log failed');
    expect(screen.getByTestId('project-summary')).toBeTruthy();
  });

  it('renders both themes and cycles them with Ctrl+Shift+L', async () => {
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
    expect(screen.getByTestId('help').textContent).not.toContain('Ctrl+K');
  });
});
