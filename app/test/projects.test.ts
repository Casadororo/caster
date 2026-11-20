// The frame and the Projects screen over the Rust snapshots: a card per project, the overview, the states of
// §2.12, focusing, refresh, events and both themes.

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

describe('Projects', () => {
  it('shows a card per project and the focused project overview', async () => {
    await mount();
    const cards = screen.getAllByTestId('project-card');
    expect(cards).toHaveLength(1);
    const card = cards[0]!;
    expect(card.textContent).toContain('Demo');
    expect(card.textContent).toContain('→ first light');
    expect(card.textContent).toMatch(/main\s+7038bc5\s+\+2 -0/);
    expect(card.textContent).toContain('budget go');
    expect(card.textContent).toContain('orch: none found');
    const overview = screen.getByTestId('project-overview');
    expect(overview.textContent).toContain('2 commits on main not on origin/main');
    // The `do` payload is shown as text, never run.
    expect(overview.textContent).toContain('cmd: caster push');
    expect(screen.getByTestId('owner-acts').textContent).toContain('owner acts: on');
    expect(screen.getByTestId('top-bar').textContent).toContain('HOLD off');
  });

  it('shows the protected paths waiting for the owner in the owner summary', async () => {
    const status = snapshot<{ card: { owner: Record<string, unknown> } }>('project_status');
    status.card.owner.protected_waiting = ['G1-S2'];
    await mount({ project_status: status });
    expect(screen.getByTestId('protected-waiting').textContent).toContain('allow-protected: G1-S2');
  });

  it('shows the error code of a project whose config did not load', async () => {
    await mount({ projects_list: snapshot('projects_list_states') });
    const cards = screen.getAllByTestId('project-card');
    expect(cards).toHaveLength(3);
    const text = cards.map((c) => c.textContent ?? '');
    expect(text[0]).toContain('CONFIG_INVALID');
    expect(text[0]).toContain('universal rules only');
    expect(text[2]).toContain('CONFIG_MISSING');
  });

  it('says where the user config is when no project is configured', async () => {
    await mount({ projects_list: snapshot('projects_list_empty') });
    const empty = screen.getByTestId('projects-empty');
    expect(empty.textContent).toContain('[scratch]/userconf/config.toml');
    expect(empty.textContent).toContain('caster setup');
    expect(empty.textContent).toContain('Pick its folder');
    expect(screen.queryAllByTestId('project-card')).toHaveLength(0);
  });

  it('adds a picked folder without sending its path over IPC', async () => {
    const empty = { folder: null, steps: [], plan: null, checks: null, busy: null };
    const step = (kind: string) => ({ step: kind, state: 'todo', note: '', result: null });
    await mount({
      app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
      projects_list: snapshot('projects_list_empty'),
      adopt_pick: {
        folder: { name: 'scratch', shown: 'C:/scratch', project: null },
        steps: [step('git'), step('init'), step('setup'), step('checks')],
        plan: null,
        checks: null,
        busy: null,
      },
      adopt_close: empty,
    });
    await fireEvent.click(screen.getByTestId('projects-add'));
    await settle();
    expect(screen.getByTestId('adopt-panel').textContent).toContain('C:/scratch');
    expect(ipc.calls.find((c) => c.cmd === 'adopt_pick')?.args).toEqual({});
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'adopt_close')?.args).toEqual({});
    expect(screen.queryByTestId('adopt-panel')).toBeNull();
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

  it('sends only the focused project and closed-table check ID to a fix', async () => {
    const checks = {
      at: '2026-11-19T20:00:00Z',
      checks: [{
        check: { id: 'CFG003', family: 'CFG', status: 'fail', message: 'The gate is empty.', evidence: [], fix: 'caster gate install' },
        button: 'Install gate…',
      }],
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

  it('focuses a project on a click and refreshes on F5 without reloading', async () => {
    await mount();
    await fireEvent.click(screen.getAllByTestId('project-card')[0]!);
    await settle();
    expect(ipc.calls.some((c) => c.cmd === 'focus_project' && c.args.project === 'demo')).toBe(true);

    const f5 = new KeyboardEvent('keydown', { key: 'F5', bubbles: true, cancelable: true });
    window.dispatchEvent(f5);
    await settle();
    expect(f5.defaultPrevented).toBe(true);
    expect(ipc.calls.some((c) => c.cmd === 'project_refresh' && c.args.project === 'demo')).toBe(true);
  });

  it('follows projects:changed and shows notices', async () => {
    await mount();
    ipc.emit('projects:changed', snapshot('projects_list_states'));
    ipc.emit('app:notice', { level: 'warn', text: 'demo: git: a read failed' });
    await settle();
    expect(screen.getAllByTestId('project-card')).toHaveLength(3);
    expect(document.body.textContent).toContain('demo: git: a read failed');
  });

  it('keeps a projects:changed that arrives while the first reads are in flight', async () => {
    // The worker's first round ends while the page still waits for projects_list, whose answer predates the round.
    await mount({
      projects_list: () => {
        ipc.emit('projects:changed', snapshot('projects_list'));
        return snapshot('projects_list_before_a_round');
      },
    });
    const card = screen.getAllByTestId('project-card')[0]!;
    expect(card.textContent).toContain('budget go');
    expect(card.textContent).toMatch(/main\s+7038bc5/);
  });

  it('shows a failed read in the amber strip and keeps the last data', async () => {
    await mount({
      project_status: () => {
        throw { code: 'GIT_FAILED', message: 'git log failed' };
      },
    });
    expect(screen.getByTestId('error-strip').textContent).toContain('project_status: git log failed');
    expect(screen.getAllByTestId('project-card')).toHaveLength(1);
  });

  it('renders both themes and cycles them with Ctrl+Shift+L', async () => {
    await mount();
    expect(document.documentElement.dataset.theme).toBe('system');
    for (const expected of ['dark', 'light', 'system']) {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'L', ctrlKey: true, shiftKey: true, bubbles: true }));
      await settle();
      expect(document.documentElement.dataset.theme).toBe(expected);
      expect(screen.getByTestId('screen-projects')).toBeTruthy();
    }
    const sets = ipc.calls.filter((c) => c.cmd === 'settings_set').map((c) => (c.args.patch as { theme: string }).theme);
    expect(sets).toEqual(['dark', 'light', 'system']);
  });

  it('opens the switcher with Ctrl+K and the help with ?', async () => {
    await mount();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true }));
    await settle();
    expect(screen.getByTestId('switcher')).toBeTruthy();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
    expect(screen.queryByTestId('switcher')).toBeNull();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true }));
    await settle();
    expect(screen.getByTestId('help').textContent).toContain('Ctrl+K');
  });
});
