// The Executors section of Projects (docs/design/app.md §10.8) over the Rust snapshots of `tests/executors.rs`:
// each step's button sends the focused project, the executor's name and a fixed step, nothing else.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import App from '../src/App.svelte';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;

async function mount(over = {}) {
  ipc = snapshotIpc({
    app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
    ...over,
  });
  setIpc(ipc);
  render(App);
  await settle();
}

const argsOf = (cmd: string) => ipc.calls.filter((c) => c.cmd === cmd).map((c) => c.args);

beforeEach(() => {
  reset();
  resetReads();
});
afterEach(() => cleanup());

describe('Executors', () => {
  it('lists an installed executor with its state and offers the login and the smoke', async () => {
    const installed = snapshot('list_installed', 'executors');
    await mount({ executors_list: installed, executor_login: installed, executor_smoke: installed });
    const row = screen.getByTestId('executor-kimi');
    expect(row.textContent).toContain('allowed: yes');
    expect(row.textContent).toContain('cloned: yes');
    expect(row.textContent).toContain('installed: yes');
    expect(row.textContent).toContain('logged in: not checked');
    expect(argsOf('executors_list')).toEqual([{ project: 'demo' }]);
    await fireEvent.click(screen.getByTestId('executor-login'));
    await settle();
    await fireEvent.click(screen.getByTestId('executor-smoke'));
    await settle();
    expect(argsOf('executor_login')).toEqual([{ project: 'demo', name: 'kimi' }]);
    expect(argsOf('executor_smoke')).toEqual([{ project: 'demo', name: 'kimi' }]);
    // "Add an executor…" offers the preset kinds not listed yet.
    expect(screen.getByTestId('executor-add-codex')).toBeTruthy();
    expect(screen.queryByTestId('executor-add-kimi')).toBeNull();
  });

  it('shows an unsafe smoke in red', async () => {
    await mount({ executors_list: snapshot('smoke_unsafe', 'executors') });
    const last = screen.getByTestId('executor-last');
    expect(last.textContent).toBe('the guard let a write through: stop and fix the install');
    expect(last.className).toContain('error');
    expect(last.getAttribute('role')).toBe('alert');
  });

  it('reads a plan, shows it as text and applies the step it shows', async () => {
    const plan = snapshot('plan_configure', 'executors');
    await mount({ executors_list: plan, executor_apply: plan });
    const shown = screen.getByTestId('executor-plan');
    expect(shown.textContent).toContain('configure plan');
    expect(shown.textContent).toContain('+[[executors]]');
    expect(shown.textContent).not.toContain('Git LFS');
    await fireEvent.click(screen.getByTestId('executor-apply'));
    await settle();
    expect(argsOf('executor_apply')).toEqual([{ project: 'demo', name: 'kimi', step: 'configure' }]);
  });

  it('adds a preset kind through its allow plan', async () => {
    const empty = { list: { executors: [] }, add: ['kimi', 'codex'], steps: {} };
    await mount({ executors_list: empty, executor_plan: empty });
    expect(screen.getByTestId('executors').textContent).toContain('No secondary executor');
    await fireEvent.click(screen.getByTestId('executor-add-kimi'));
    await settle();
    expect(argsOf('executor_plan')).toEqual([{ project: 'demo', name: 'kimi', step: 'allow' }]);
  });

  it('hides every step while owner acts are off', async () => {
    await mount({ app_info: snapshot('app_info'), executors_list: snapshot('list_installed', 'executors') });
    expect(screen.getByTestId('executor-kimi')).toBeTruthy();
    expect(screen.queryByTestId('executor-login')).toBeNull();
    expect(screen.queryByTestId('executor-smoke')).toBeNull();
    expect(screen.queryByTestId('executor-add-codex')).toBeNull();
  });

  it('follows executors:changed for the focused project only', async () => {
    const installed = snapshot<{ steps: Record<string, Record<string, unknown>> }>('list_installed', 'executors');
    await mount({ executors_list: installed });
    const later = structuredClone(installed);
    later.steps.kimi!.logged_in = true;
    ipc.emit('executors:changed', { project: 'other', view: later });
    await settle();
    expect(screen.getByTestId('executor-kimi').textContent).toContain('logged in: not checked');
    ipc.emit('executors:changed', { project: 'demo', view: later });
    await settle();
    expect(screen.getByTestId('executor-kimi').textContent).toContain('logged in: yes');
  });

  it('runs the Executors fix through checks_fix, then shows the executor section', async () => {
    const checks = {
      at: '2026-11-19T20:00:00Z',
      checks: [
        {
          check: { id: 'EXE004', family: 'EXE', status: 'warn', message: 'no clone yet', evidence: [], fix: 'caster executor clone kimi' },
          button: 'Executors',
        },
      ],
    };
    await mount({ checks_run: checks, checks_fix: checks, executors_list: snapshot('list_installed', 'executors') });
    await fireEvent.click(screen.getByTestId('checks-run'));
    await settle();
    await fireEvent.click(screen.getByTestId('checks-fix'));
    await settle();
    expect(argsOf('checks_fix')).toEqual([{ project: 'demo', check: 'EXE004' }]);
    expect(argsOf('executors_list').length).toBeGreaterThanOrEqual(2);
  });
});
