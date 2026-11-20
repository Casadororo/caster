import type { AdoptView, AppInfo, AppMode, LauncherView, ProjectsView, StatusSnapshot } from '../src/lib/gen/contracts';
import { fixtureIpc, setIpc, type Dump, type TestIpc } from '../src/lib/ipc';

const info: AppInfo = {
  version: '0.1.0', caster_cli: '0.1.0',
  owner: { acts: true, reasons: [], launch: 'caster app' },
  settings: { theme: 'dark', notifications: false, close_to_tray: true, drafts: {}, owner_language: 'en' },
  smoke: false, open_needs: false, user_config: 'D:/demo/userconf/config.toml',
};

const launcher: LauncherView = {
  version: '0.1.0', caster_cli: '0.1.0', acts: true, note: '', lang: 'en', error: null,
  projects: [
    { key: 'acme-api', name: 'acme-api', shown: 'D:/demo/acme-api', state: 'ready', detail: '1 needs you · 1 running · budget go', listed: true },
    { key: 'website', name: 'website', shown: 'D:/demo/website', state: 'needs_setup', detail: 'listed on this machine, but it has no caster.toml: continue its setup', listed: true },
    { key: 'billing', name: 'billing', shown: 'D:/demo/billing-api', state: 'folder_missing', detail: 'the folder is missing', listed: true },
    { key: 'hexbore', name: 'hexbore', shown: 'D:/demo/hexbore', state: 'needs_setup', detail: 'adopted; no plan yet. The engine plans from PROMPT.md', listed: true },
  ],
};

const status: StatusSnapshot = {
  card: {
    project: 'acme-api', at: '2026-11-20T15:04:00Z',
    integration: { branch: 'main', head: 'dd66232', ahead: 3, behind: 0, dirty: 0 },
    hold: { active: false, since: null, reason: null },
    running: [
      { id: 'B1-PRO', kind: 'agent', agent_id: 'main', age_min: 12, state: 'working', stalled: false },
      { id: 'P1-LOG', kind: 'agent', agent_id: 'main', age_min: 4, state: 'gate running', stalled: false },
    ],
    ready: { brief: ['B1-TAX', 'P1-OBS'], launch: ['W1-DLQ'], review: [], decide: [], merge: ['W1-SIG'], push: 3 },
    owner: { open_questions: 1, gates_waiting: ['billing-beta'], needs_owner: true, protected_waiting: [] },
    budget: { verdict: 'go', window_used_pct: 62, pace: 'steady', resets_in_min: 100 },
    executors: [],
    next: [
      { rank: 1, kind: 'push', why: '3 commits on main not on origin/main', do: { cmd: 'caster push' } },
      { rank: 2, kind: 'merge', id: 'W1-SIG', why: 'reviewed at cd8b71a, 2/2 findings decided', do: { agent: 'caster:lane', prompt: 'Merge W1-SIG: stage, apply FIX items, finish' } },
      { rank: 3, kind: 'launch', id: 'W1-DLQ', why: 'briefed, dependencies merged', do: { agent: 'caster:lane', tool: 'lane_plan', args: { id: 'W1-DLQ' } } },
      { rank: 4, kind: 'brief', id: 'B1-TAX', why: 'planned: Tax lines on invoices', do: { agent: 'caster:brief-writer', prompt: 'Brief B1-TAX.' } },
      { rank: 6, kind: 'ask_owner', id: 'Q1', why: 'question 1 open: Billing beta audience (default 1)', do: { cmd: 'questions --open' } },
    ],
    warnings: ['1 merged worktree not cleaned (worktree-agent-a1f4c2e9b07d44a51)'],
  },
  slices: [
    { id: 'B1-PRO', title: 'Prorate plan changes', track: 'B1', stage: 'building', flags: [], executor: 'claude', lane: null, updated: '2026-11-20T14:52:00Z' },
    { id: 'P1-LOG', title: 'Structured request logs', track: 'P1', stage: 'built', flags: [], executor: 'claude', lane: null, updated: '2026-11-20T14:59:00Z' },
    { id: 'W1-SIG', title: 'Signed webhook payloads', track: 'W1', stage: 'reviewed', flags: [], executor: 'claude', lane: null, updated: '2026-11-20T14:30:00Z' },
  ],
  lanes: [], sessions: [], runs: [],
  questions: [{ n: 1, group: 'Milestone', title: 'Billing beta audience', question: 'Who gets the billing beta first?', context: 'The beta opens once both slices are merged.', options: [{ key: '1', text: 'Internal accounts only, for one week', recommended: true }, { key: '2', text: 'Ten pilot customers', recommended: false }], default: '1', blocks: ['B1-TAX'], source: 'engine', answer: null }],
  usage: [], stamp: 'dd66232', errors: [],
};

const projects: ProjectsView = {
  at: '2026-11-20T15:04:00Z', focused: 'acme-api',
  projects: [{ id: 'acme-api', name: 'acme-api', repo: 'D:/demo/acme-api', config: 'ok', error: null, card: status.card, badges: { needs_you: 2, questions: 1, gates: 1, protected: 0, hold: false, running: 2, merge: 1, review: 0, decide: 0, verdict: 'go', session: 'main', errors: 0 }, milestone: 'M1 Billing beta' }],
};

const setup: AdoptView = {
  folder: { name: 'website', shown: 'D:/demo/website', project: null },
  steps: [
    { step: 'git', state: 'done', note: 'a git repository on main, 14 commits', result: null },
    { step: 'init', state: 'todo', note: 'caster init writes the project files', result: null },
    { step: 'setup', state: 'todo', note: 'plugin, hooks and the project entry', result: null },
    { step: 'checks', state: 'todo', note: 'doctor runs every check', result: null },
  ],
  plan: {
    step: 'init', preset: 'rust', chained: [], lfs: false, hidden_lines: 0,
    summary: 'creates 2 files, changes 2 files, sets 1 git config value',
    files: [
      { path: 'caster.toml', action: 'create', hidden_lines: 0, lines: [{ kind: 'add', text: '+schema = 1' }, { kind: 'add', text: '+[gate]' }, { kind: 'add', text: '+verify = "cargo test --workspace"' }] },
      { path: 'docs/process/plan.toml', action: 'create', hidden_lines: 0, lines: [{ kind: 'add', text: '+schema = 1' }] },
      { path: '.gitignore', action: 'merge', hidden_lines: 0, lines: [{ kind: 'add', text: '+build/' }] },
      { path: 'CLAUDE.md', action: 'merge', hidden_lines: 0, lines: [{ kind: 'add', text: '+<!-- >>> caster -->' }] },
      { path: 'core.hooksPath', action: 'gitconfig', hidden_lines: 0, lines: [{ kind: 'add', text: '+.caster/hooks' }] },
    ],
  },
  checks: null, busy: null, current: 'init', lang: 'en', ready: false,
};

const DEMO: Dump = {
  app_info: info,
  app_mode: { mode: 'project', project: 'acme-api', setup: null, note: '' },
  launcher_list: launcher,
  projects_list: projects,
  settings_get: info.settings,
  project_status: { 'acme-api': status },
};

export type DemoFixture = 'default' | 'hold' | 'acts-off' | 'empty' | 'read-errors' | 'setup';

export function demoIpc(name: DemoFixture = 'default'): TestIpc {
  const dump = structuredClone(DEMO);
  let mode: AppMode = { mode: 'launcher', project: null, setup: null, note: '' };
  if (name === 'hold' || name === 'acts-off' || name === 'read-errors') mode = { mode: 'project', project: 'acme-api', setup: null, note: '' };
  if (name === 'setup') mode = { mode: 'setup', project: null, setup, note: '' };
  if (name === 'empty') (dump.launcher_list as LauncherView).projects = [];
  if (name === 'hold') {
    const snapshot = (dump.project_status as Record<string, StatusSnapshot>)['acme-api']!;
    snapshot.card.hold = { active: true, since: '2026-11-20T15:04:00Z', reason: 'quota near the limit' };
    (dump.projects_list as ProjectsView).projects[0]!.card = snapshot.card;
  }
  if (name === 'acts-off') {
    const app = dump.app_info as AppInfo;
    app.owner = { acts: false, reasons: ['this window was not started by you (an agent launched it)', 'Reopen caster from the Start menu'], launch: 'other' };
    const list = dump.launcher_list as LauncherView;
    list.acts = false;
    list.note = 'Owner acts are off: this window was not started by you. Reopen caster from the Start menu.';
  }
  if (name === 'read-errors') {
    dump.project_status = { 'acme-api': { error: { code: 'GIT_FAILED', category: 'git', message: 'git log failed in the demo fixture', retryable: true, remediation: null, recovery: null } } };
  }
  return fixtureIpc(dump, mode);
}

export function installDemoFixture(): TestIpc {
  const requested = new URLSearchParams(window.location.search).get('fixture') ?? 'default';
  const names: DemoFixture[] = ['default', 'hold', 'acts-off', 'empty', 'read-errors', 'setup'];
  const ipc = demoIpc(names.includes(requested as DemoFixture) ? requested as DemoFixture : 'default');
  setIpc(ipc);
  return ipc;
}
