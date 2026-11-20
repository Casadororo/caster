// The launcher and the setup flow over the Rust snapshots (docs/design/app.md §11): the list with each row's state
// and menu, Create and Open, the owner language, and the setup flow's one primary button per step.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import App from '../src/App.svelte';
import SetupFlow from '../src/components/SetupFlow.svelte';
import { fixtureIpc, setIpc, type TestIpc } from '../src/lib/ipc';
import { get } from 'svelte/store';
import { notices, readErrors, reset, showMode } from '../src/lib/stores/app';
import Mark from '../src/components/Mark.svelte';
import icon from '../../crates/caster-app/icons/icon.svg?raw';
import { resetReads } from '../src/lib/stores/reads';
import type { AdoptStep, AdoptView } from '../src/lib/gen/contracts';
import { launcherList, settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
const LAUNCHER = { mode: 'launcher', project: null, setup: null, note: '' };

async function mount(over = {}) {
  ipc = snapshotIpc({ app_mode: LAUNCHER, ...over });
  setIpc(ipc);
  render(App);
  await settle();
}

beforeEach(() => {
  reset();
  resetReads();
});
afterEach(() => cleanup());

describe('launcher', () => {
  it('renders the list with each state and the actions', async () => {
    await mount({ launcher_open: { mode: 'project', project: 'demo', setup: null, note: '' } });
    const rows = screen.getAllByTestId('launcher-row');
    expect(rows).toHaveLength(5);
    expect(rows.map((r) => r.getAttribute('data-state'))).toEqual([
      'needs_setup',
      'config_error',
      'ready',
      'folder_missing',
      'needs_setup',
    ]);
    expect(rows[0]!.textContent).toContain('unfinished');
    expect(rows[1]!.textContent).toContain('config error');
    expect(rows[1]!.textContent).toContain('unclosed table');
    expect(rows[3]!.textContent).toContain('folder missing');
    expect(document.body.textContent).not.toContain('\\\\?\\');
    expect(screen.getByTestId('launcher-version').textContent).toBe('Version [version]');
    expect(screen.getByTestId('app-mark')).toBeTruthy();
    expect(screen.getByTestId('launcher-create')).toBeTruthy();
    expect(screen.getByTestId('launcher-open')).toBeTruthy();
    expect(screen.getByLabelText('Owner language')).toBeTruthy();

    // The row menu: Open, Show in Explorer, Remove from list…, Delete….
    await fireEvent.click(within(rows[2]!).getByRole('button', { name: 'Actions for Demo' }));
    const menu = screen.getByTestId('row-menu');
    expect(within(menu).getAllByRole('menuitem').map((b) => b.textContent)).toEqual([
      'Open',
      'Show in Explorer',
      'Remove from list…',
      'Delete…',
    ]);
    await fireEvent.click(within(menu).getByRole('menuitem', { name: 'Open' }));
    await settle();
    // A row is named by its opaque key, never by its path.
    expect(ipc.calls.find((c) => c.cmd === 'launcher_open')?.args).toEqual({ key: 'p2' });
    expect(screen.getByTestId('screen-project')).toBeTruthy();
  });

  it('sends only the typed name to Create and nothing to Open', async () => {
    await mount({
      launcher_create: { mode: 'launcher', project: null, setup: null, note: '' },
      launcher_open_folder: { mode: 'launcher', project: null, setup: null, note: '' },
    });
    const create = screen.getByTestId('launcher-create') as HTMLButtonElement;
    expect(create.disabled).toBe(true);
    const input = screen.getByLabelText('Name') as HTMLInputElement;
    await fireEvent.input(input, { target: { value: 'a/b' } });
    expect(create.disabled).toBe(true);
    await fireEvent.input(input, { target: { value: 'acme-api' } });
    expect(create.disabled).toBe(false);
    await fireEvent.click(create);
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'launcher_create').map((c) => c.args)).toEqual([{ name: 'acme-api' }]);
    await fireEvent.click(screen.getByTestId('launcher-open'));
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'launcher_open_folder')?.args).toEqual({});
  });

  it('shows Rust refusing a name', async () => {
    await mount({
      launcher_create: () => {
        throw { code: 'USAGE', message: '"con" is a name Windows reserves for a device' };
      },
    });
    await fireEvent.input(screen.getByLabelText('Name'), { target: { value: 'con' } });
    await fireEvent.click(screen.getByTestId('launcher-create'));
    await settle();
    expect(screen.getByTestId('launcher-error').textContent).toContain('reserves for a device');
  });

  it('says why Create, Open, Remove and Delete are not offered', async () => {
    const list = launcherList();
    await mount({ launcher_list: { ...list, acts: false, note: 'Owner acts are off: CLAUDECODE is set.' } });
    expect(screen.getByTestId('launcher-off').textContent).toContain('Owner acts are off');
    expect(screen.queryByTestId('launcher-create')).toBeNull();
    expect(screen.queryByTestId('launcher-open')).toBeNull();
    const row = screen.getAllByTestId('launcher-row')[2]!;
    await fireEvent.click(within(row).getByRole('button', { name: 'Actions for Demo' }));
    expect(within(screen.getByTestId('row-menu')).getAllByRole('menuitem').map((b) => b.textContent)).toEqual([
      'Open',
      'Show in Explorer',
    ]);
  });

  it('an empty start shows Create and Open, and no error', async () => {
    const list = launcherList();
    await mount({ launcher_list: { ...list, projects: [] } });
    expect(screen.getByTestId('launcher-empty')).toBeTruthy();
    expect(screen.getByTestId('launcher-create')).toBeTruthy();
    expect(screen.getByTestId('launcher-open')).toBeTruthy();
    expect(screen.queryByTestId('launcher-error')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('removes and deletes by key and shows the list Rust returns', async () => {
    const list = launcherList();
    const fewer = { ...list, projects: list.projects.slice(1) };
    await mount({ launcher_remove: fewer, launcher_delete: fewer });
    const row = screen.getAllByTestId('launcher-row')[0]!;
    await fireEvent.click(within(row).getByRole('button', { name: 'Actions for unfinished' }));
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Remove from list…' }));
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'launcher_remove')?.args).toEqual({ key: 'p0' });
    expect(screen.getAllByTestId('launcher-row')).toHaveLength(4);
  });

  it('reads the list from a screenshot dump, whose error field is null', async () => {
    const base = { app_info: {}, projects_list: {}, settings_get: {}, project_status: {} };
    const list = { ...launcherList(), error: null };
    await expect(fixtureIpc({ ...base, launcher_list: list }).invoke('launcher_list')).resolves.toEqual(list);
    const failed = fixtureIpc({ ...base, launcher_list: { error: { code: 'IO', message: 'unreadable' } } });
    await expect(failed.invoke('launcher_list')).rejects.toMatchObject({ code: 'IO' });
  });

  it('draws the mark with the shapes of the app icon', () => {
    const { container } = render(Mark);
    const shapes = (svg: Element) =>
      [...svg.querySelectorAll('rect, path, circle')].map((e) =>
        [...e.attributes].map((a) => `${a.name}=${a.value}`).sort().join(' '),
      );
    const file = new DOMParser().parseFromString(icon, 'image/svg+xml').documentElement;
    expect(shapes(container.querySelector('svg')!)).toEqual(shapes(file));
  });

  it('clears read errors and notices when the window switches', async () => {
    setIpc(snapshotIpc());
    readErrors.set(['project_status: git log failed']);
    notices.set([{ level: 'warn', text: 'demo: a read failed' }]);
    await showMode({ mode: 'launcher', project: null, setup: null, note: '' });
    expect(get(readErrors)).toEqual([]);
    expect(get(notices)).toEqual([]);
  });

  it('saves the owner language', async () => {
    await mount();
    await fireEvent.change(screen.getByLabelText('Owner language'), { target: { value: 'pt-BR' } });
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'settings_set').map((c) => c.args)).toEqual([
      { patch: { owner_language: 'pt-BR' } },
    ]);
  });
});

/** A setup flow view at `current`, the other steps as given. */
function flow(current: AdoptView['current'], states: Record<string, AdoptStep['state']>, more: Partial<AdoptView> = {}): AdoptView {
  const base = snapshot<AdoptView>('setup_adopt', 'launcher');
  return {
    ...base,
    current,
    plan: current === 'init' || current === 'setup' ? (base.plan ? { ...base.plan, step: current } : null) : null,
    steps: base.steps.map((s) => ({ ...s, state: states[s.step] ?? s.state })),
    ...more,
  };
}

describe('setup flow', () => {
  const fail = { id: 'GIT001', family: 'GIT', status: 'fail', message: 'hooks missing', evidence: [], fix: 'caster gate install' };
  const cases: [string, AdoptView][] = [
    ['git', flow('git', { git: 'todo' })],
    ['init', flow('init', { git: 'done' })],
    ['setup', flow('setup', { git: 'done', init: 'done' })],
    ['failed setup', flow('setup', { git: 'done', init: 'done', setup: 'failed' })],
    [
      'failing checks',
      flow(
        'checks',
        { git: 'done', init: 'done', setup: 'done', checks: 'failed' },
        { checks: { at: '2026-11-20T00:00:00Z', checks: [{ check: fail, button: 'Install the hooks…' }] } as AdoptView['checks'] },
      ),
    ],
    [
      'failing checks, the project is listed',
      flow(
        'checks',
        { git: 'done', init: 'done', setup: 'done', checks: 'failed' },
        {
          checks: {
            at: '2026-11-20T00:00:00Z',
            checks: [
              { check: fail, button: 'Install the hooks…' },
              { check: { ...fail, id: 'CFG003', message: 'the gate is empty', fix: 'caster gate install' }, button: null },
            ],
          } as AdoptView['checks'],
          ready: true,
        },
      ),
    ],
    [
      'checks pass',
      flow('checks', { git: 'done', init: 'done', setup: 'done', checks: 'done' }, {
        checks: { at: '2026-11-20T00:00:00Z', checks: [] } as unknown as AdoptView['checks'],
        ready: true,
      }),
    ],
  ];

  it('setup_flow_one_primary_button_per_step', () => {
    for (const [name, view] of cases) {
      setIpc(snapshotIpc());
      const { container, unmount } = render(SetupFlow, { view });
      expect(container.querySelectorAll('[data-testid="setup-primary"]'), name).toHaveLength(1);
      expect(within(container as HTMLElement).getByTestId('setup-back').textContent).toBe('Back to projects');
      unmount();
    }
  });

  it('labels each primary button for its step', () => {
    const labels = cases.map(([, view]) => {
      setIpc(snapshotIpc());
      const { container, unmount } = render(SetupFlow, { view });
      const text = container.querySelector('[data-testid="setup-primary"]')?.textContent?.trim();
      unmount();
      return text;
    });
    expect(labels).toEqual([
      'Initialise git…',
      'Apply…',
      'Run setup…',
      'Try again',
      'Run checks again',
      'Open project',
      'Open project',
    ]);
  });

  it('shows the plan summary and the diff behind "Show what changes"', async () => {
    setIpc(snapshotIpc());
    render(SetupFlow, { view: flow('init', { git: 'done' }) });
    expect(screen.getByTestId('setup-summary').textContent).toContain('creates 2 files, changes 2 files');
    expect(screen.queryByTestId('adopt-plan')).toBeNull();
    await fireEvent.click(screen.getByTestId('setup-diff'));
    expect(screen.getByTestId('setup-diff').textContent).toContain('Hide what changes (5 files)');
    expect(screen.getByTestId('adopt-plan').textContent).toContain('caster.toml');
  });

  it('offers Open project once the project is listed, with the failures it leaves as warnings', () => {
    setIpc(snapshotIpc());
    render(SetupFlow, { view: cases[5]![1] });
    expect(screen.getByTestId('setup-primary').textContent?.trim()).toBe('Open project');
    expect(screen.getByTestId('setup-checks-again')).toBeTruthy();
    expect(screen.getByTestId('setup-later').textContent).toContain('the orchestrator or a terminal handles it');
    // The check with a fix button keeps it; the one without shows as a warning.
    expect(screen.getAllByTestId('checks-fix')).toHaveLength(1);
    expect(screen.getByTestId('checks').querySelectorAll('article.warn')).toHaveLength(1);
  });

  it('says when the folder is inside another repository', () => {
    setIpc(snapshotIpc());
    const view = flow('git', { git: 'todo' });
    view.steps = view.steps.map((s) =>
      s.step === 'git' ? { ...s, note: 'this folder is inside the repository at D:/work/mono; caster needs its own repository here' } : s,
    );
    render(SetupFlow, { view });
    expect(screen.getByTestId('setup-git-note').textContent).toContain('inside the repository at D:/work/mono');
    expect(screen.getByTestId('setup-primary').textContent?.trim()).toBe('Initialise git…');
  });

  it('runs the failing check fix on the folder and opens the project', async () => {
    const ready = cases[6]![1];
    ipc = snapshotIpc({
      setup_fix: ready,
      setup_open: { mode: 'project', project: 'demo', setup: null, note: '' },
    });
    setIpc(ipc);
    render(SetupFlow, { view: cases[4]![1] });
    await fireEvent.click(screen.getByTestId('checks-fix'));
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'setup_fix')?.args).toEqual({ check: 'GIT001' });
    expect(screen.getByTestId('setup-primary').textContent?.trim()).toBe('Open project');
    await fireEvent.click(screen.getByTestId('setup-primary'));
    await settle();
    expect(ipc.calls.find((c) => c.cmd === 'setup_open')?.args).toEqual({});
  });

  it('goes back to the launcher and changes nothing', async () => {
    await mount({
      app_mode: { mode: 'setup', project: null, setup: flow('init', { git: 'done' }), note: '' },
      adopt_close: { folder: null, steps: [], plan: null, checks: null, busy: null, current: null, lang: 'en', ready: false },
    });
    expect(screen.getByTestId('setup-flow')).toBeTruthy();
    ipc.calls.length = 0;
    await fireEvent.click(screen.getByTestId('setup-back'));
    await settle();
    const cmds = ipc.calls.map((c) => c.cmd);
    expect(cmds[0]).toBe('adopt_close');
    expect(cmds.some((c) => c.startsWith('adopt_apply') || c === 'setup_checks')).toBe(false);
  });
});
