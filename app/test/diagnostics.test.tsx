import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { App } from '../src/App';
import { ErrorPanel } from '../src/components/ds/ErrorPanel';
import type { Diagnostics } from '../src/lib/gen/contracts';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, useAppStore, type ScreenId } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { settle, snapshot, snapshotIpc } from './fixtures';

const diagnostics: Diagnostics = {
  versions: { app: '0.1.0', cli: '0.1.0', plugin_tree: 'plugin-tree-hash' },
  paths: { data_dir: 'D:/demo/app-data', user_config: 'D:/demo/caster.toml', ops_dir: 'D:/demo/project/@ops' },
  owner: { acts: false, reasons: ['an agent marker is set'], launch: 'other' },
  owner_facts: [
    { name: 'agent_markers', ok: false, detail: 'CASTER_ENGINE' },
    { name: 'launch', ok: false, detail: 'started by another program' },
  ],
  trace: [
    { at: '2026-11-20T15:03:58Z', command: 'project_status', args: { project: 'demo' }, duration_ms: 18, ok: false, error: 'GIT_FAILED', event: false },
    { at: '2026-11-20T15:03:57Z', command: 'app_info', args: {}, duration_ms: 2, ok: true, error: null, event: false },
  ],
  app_log: ['WARN retry scheduled', 'ERROR GIT_FAILED git log failed'],
};

let ipc: TestIpc;
async function open(id: ScreenId, over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), diagnostics_get: diagnostics, diagnostics_copy: null, devtools_open: null, ...over });
  setIpc(ipc);
  render(<App/>);
  await settle();
  useAppStore.setState({ screen: id });
  await settle();
}
function calls(cmd: string) { return ipc.calls.filter((c) => c.cmd === cmd); }

beforeEach(() => { reset(); resetReads(); });
afterEach(() => cleanup());

describe('Diagnostics and DevTools', () => {
  it('diagnostics_screen_shows_versions_paths_owner_facts_trace_and_log', async () => {
    await open('diagnostics');
    expect(screen.getByTestId('screen-diagnostics').dataset.ready).toBe('true');
    expect(screen.getByTestId('diagnostics-versions').textContent).toContain('plugin-tree-hash');
    expect(screen.getByTestId('diagnostics-paths').textContent).toContain('D:/demo/project/@ops');
    expect(screen.getByTestId('diagnostics-owner').textContent).toContain('an agent marker is set');
    expect(screen.getByTestId('diagnostics-launch').textContent).toBe('other');
    expect(screen.getAllByTestId('diagnostics-owner-fact')).toHaveLength(2);
    expect(screen.getAllByTestId('diagnostics-owner-fact')[0]?.textContent).toContain('CASTER_ENGINE');
    const trace = screen.getAllByTestId('diagnostics-trace-entry');
    expect(trace[0]?.textContent).toContain('project_status');
    expect(trace[0]?.textContent).toContain('18 ms');
    expect(trace[0]?.textContent).toContain('GIT_FAILED');
    expect(trace[0]?.textContent).toContain('{"project":"demo"}');
    expect(trace[1]?.textContent).toContain('app_info');
    expect(screen.getByTestId('diagnostics-log').textContent).toContain('ERROR GIT_FAILED git log failed');
    await fireEvent.click(screen.getByTestId('diagnostics-refresh'));
    await settle();
    expect(calls('diagnostics_get')).toHaveLength(2);
  });

  it('copy_diagnostics_goes_through_the_command', async () => {
    await open('diagnostics');
    await fireEvent.click(screen.getByTestId('copy-diagnostics'));
    await settle();
    expect(calls('diagnostics_copy')).toHaveLength(1);
    expect(screen.getByTestId('copy-diagnostics').textContent).toBe('Copied');
    cleanup();
    render(<ErrorPanel error={new Error('render failed')}/>);
    await fireEvent.click(screen.getByTestId('copy-diagnostics'));
    await settle();
    expect(calls('diagnostics_copy')).toHaveLength(2);
  });

  it('diagnostics_screen_shows_an_error_line_when_the_read_fails', async () => {
    await open('diagnostics', { diagnostics_get: () => { throw { code: 'IO', message: 'boom' }; } });
    expect(screen.getByTestId('diagnostics-error').textContent).toContain('Could not read diagnostics');
    expect(screen.queryByText('Loading…')).toBeNull();
  });

  it('devtools_notice_auto_dismisses_and_closes_on_click_or_escape', async () => {
    await open('settings');
    vi.useFakeTimers();
    try {
      await fireEvent.keyDown(window, { key: 'F12' });
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      expect(screen.getByTestId('devtools-status')).toBeTruthy();
      await act(async () => { await vi.advanceTimersByTimeAsync(5900); });
      expect(screen.getByTestId('devtools-status')).toBeTruthy();
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      expect(screen.queryByTestId('devtools-status')).toBeNull();
      await fireEvent.keyDown(window, { key: 'F12' });
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      await fireEvent.click(screen.getByTestId('devtools-status'));
      expect(screen.queryByTestId('devtools-status')).toBeNull();
      await fireEvent.keyDown(window, { key: 'F12' });
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      await fireEvent.keyDown(window, { key: 'Escape' });
      expect(screen.queryByTestId('devtools-status')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('devtools_setting_and_f12_follow_the_setting', async () => {
    let oldWindow = false;
    await open('settings', {
      devtools_open: () => {
        if (oldWindow) throw { code: 'USAGE', message: 'this window was built without DevTools; reopen the window after enabling them' };
        return null;
      },
    });
    const toggle = screen.getByRole('switch', { name: 'Allow DevTools (F12)' });
    expect(toggle.getAttribute('aria-checked')).toBe('false');
    await fireEvent.keyDown(window, { key: 'F12' });
    await settle();
    expect(screen.getByTestId('devtools-status').textContent).toContain('DevTools are off');
    expect(calls('devtools_open')).toHaveLength(0);
    await fireEvent.click(toggle);
    await settle();
    expect(calls('settings_set').at(-1)?.args).toEqual({ patch: { devtools: true } });
    expect(toggle.getAttribute('aria-checked')).toBe('true');
    await fireEvent.keyDown(window, { key: 'F12' });
    await settle();
    expect(calls('devtools_open')).toHaveLength(1);
    expect(screen.queryByTestId('devtools-status')).toBeNull();
    oldWindow = true;
    await fireEvent.keyDown(window, { key: 'F12' });
    await settle();
    expect(screen.getByTestId('devtools-status').textContent).toContain('reopen the window');
    await fireEvent.click(screen.getByTestId('settings-diagnostics-link'));
    await settle();
    expect(screen.getByTestId('screen-diagnostics').dataset.ready).toBe('true');
  });
});
