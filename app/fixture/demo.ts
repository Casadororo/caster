import type { AdoptView, AppInfo, AppMode, Diagnostics, LauncherView, ProjectsView, StatusSnapshot } from '../src/lib/gen/contracts';
import { fixtureIpc, setIpc, type Dump, type TestIpc } from '../src/lib/ipc';
import { withEngine } from './engine';

const info: AppInfo = {
  version: '0.1.0', caster_cli: '0.1.0',
  owner: { acts: true, reasons: [], launch: 'caster app' },
  settings: { theme: 'dark', notifications: false, close_to_tray: true, owner_language: 'en', devtools: false },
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
  lanes: [], sessions: [],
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
    { step: 'commit', state: 'todo', note: "one commit of init's files on main, through the gate", result: null },
    { step: 'origin', state: 'todo', note: 'optional: the private remote, then Attest…', result: null },
  ],
  plan: {
    step: 'init', preset: 'rust', chained: [], lfs: false, hidden_lines: 0,
    summary: 'creates 2 files, changes 2 files, sets 1 git config value',
    verify: 'cargo test --workspace', bootstrap: false,
    files: [
      { path: 'caster.toml', action: 'create', hidden_lines: 0, lines: [{ kind: 'add', text: '+schema = 1' }, { kind: 'add', text: '+[gate]' }, { kind: 'add', text: '+verify = "cargo test --workspace"' }] },
      { path: 'docs/process/plan.toml', action: 'create', hidden_lines: 0, lines: [{ kind: 'add', text: '+schema = 1' }] },
      { path: '.gitignore', action: 'merge', hidden_lines: 0, lines: [{ kind: 'add', text: '+build/' }] },
      { path: 'CLAUDE.md', action: 'merge', hidden_lines: 0, lines: [{ kind: 'add', text: '+<!-- >>> caster -->' }] },
      { path: 'core.hooksPath', action: 'gitconfig', hidden_lines: 0, lines: [{ kind: 'add', text: '+.caster/hooks' }] },
    ],
  },
  checks: null, busy: null, current: 'init', lang: 'en', ready: false,
  listed: false, commit: null, origin: null,
};

/** Init's plan read again with the owner's gate command (E5a): caster.toml carries it. */
function withVerify(verify: string): AdoptView {
  const plan = structuredClone(setup.plan!);
  plan.verify = verify;
  plan.bootstrap = false;
  for (const line of plan.files[0]!.lines) if (line.text.startsWith('+verify = ')) line.text = `+verify = ${JSON.stringify(verify)}`;
  return { ...setup, plan };
}

/** The checks passed and the project is listed: Commit's plan names init's files (E5a). */
const commitStep: AdoptView = {
  ...setup,
  current: 'commit', plan: null, listed: true,
  checks: { at: '2026-11-20T15:04:00Z', checks: [] } as unknown as AdoptView['checks'],
  steps: setup.steps.map((s) => s.step === 'commit' ? { ...s, note: '5 files to commit' } : s.step === 'origin' ? s : { ...s, state: 'done' }),
  commit: { branch: 'main', subject: 'Adopt caster (rust preset)', paths: ['caster.toml', 'docs/process/plan.toml', '.gitignore', 'CLAUDE.md', '.caster/hooks/pre-commit'], sha: null },
};

/** Committed: Private origin, with no remote yet; Open project is offered. */
const originStep: AdoptView = {
  ...commitStep,
  current: 'origin', ready: true,
  steps: commitStep.steps.map((s) => s.step === 'commit' ? { ...s, state: 'done', note: 'committed 3c1d9e2 on main' } : s),
  commit: { ...commitStep.commit!, sha: '3c1d9e2' },
  origin: { remote: 'origin', url: null },
};

/** The fixture's answers to the setup flow's writes: no file is written; each answer is the next step's view. */
function setupAnswers(a: Record<string, unknown>, cmd: string): AdoptView {
  if (cmd === 'adopt_plan' && a.step === 'init') return typeof a.verify === 'string' ? withVerify(a.verify) : setup;
  if (cmd === 'adopt_plan' && a.step === 'commit') return commitStep;
  if (cmd === 'adopt_apply' && a.step === 'commit') return originStep;
  if (cmd === 'adopt_apply' && a.step === 'origin' && typeof a.origin === 'string') {
    return { ...originStep, origin: { remote: 'origin', url: a.origin }, steps: originStep.steps.map((s) => s.step === 'origin' ? { ...s, state: 'done', note: 'added and attested private' } : s) };
  }
  throw { code: 'USAGE', category: 'usage', message: `the demo fixture does not run ${cmd} ${String(a.step)}`, retryable: false };
}

const DEMO: Dump = {
  app_info: info,
  app_mode: { mode: 'project', project: 'acme-api', setup: null, note: '' },
  launcher_list: launcher,
  projects_list: projects,
  settings_get: info.settings,
  diagnostics_get: {
    versions: { app: '0.1.0', cli: '0.1.0', plugin_tree: 'a3f9c2e1b07d44a51' },
    paths: { data_dir: 'D:/demo/home/AppData/Local/caster/app', user_config: 'D:/demo/userconf/config.toml', ops_dir: 'D:/demo/acme-api/@ops' },
    owner: info.owner,
    owner_facts: [
      { name: 'agent_markers', ok: true, detail: 'none' },
      { name: 'agent_ancestor', ok: true, detail: 'none' },
      { name: 'confined', ok: true, detail: 'not confined' },
      { name: 'cli_version', ok: true, detail: '0.1.0' },
      { name: 'launch', ok: true, detail: 'caster app' },
    ],
    trace: [
      { at: '2026-11-20T15:03:58Z', command: 'project_status', args: { project: 'acme-api' }, duration_ms: 18, ok: false, error: 'GIT_FAILED', event: false },
      { at: '2026-11-20T15:03:57Z', command: 'app_info', args: {}, duration_ms: 2, ok: true, error: null, event: false },
    ],
    app_log: ['2026-11-20T15:03:58Z WARN project_status retry scheduled', '2026-11-20T15:03:58Z ERROR GIT_FAILED git log failed in the demo fixture'],
  },
  project_status: { 'acme-api': status },
  owner_state: { 'acme-api': { hold: status.card.hold, open_questions: [1], gates: [{ name: 'billing-beta', covers: ['B1-TAX', 'P1-OBS'], signed_off: false, waiting_on: ['B1-TAX'] }], recent: [], protected: [] } },
  questions: { 'acme-api': { questions: status.questions, open: 1, next_cursor: null } },
  budget: { 'acme-api': { verdict: 'go', reason: 'the current pace leaves room before the reset', window_used_pct: 62, resets_in_min: 100, pace: { window: '5h', burn_per_hour: 14, projected_at_reset: 79, label: 'steady' }, calibration: { n: 12, r2: 0.91, slope: 1.2, intercept: 0, calibrated: true }, usage: [{ provider: 'claude', windows: [{ label: '5h', used: 62, resets: '2026-11-20T16:44:00Z' }, { label: '7d', used: 22, resets: null }], read_at: '2026-11-20T15:03:00Z', note: null, stale: false }] } },
  quota: { 'acme-api': { usage: [{ provider: 'claude', windows: [{ label: '5h', used: 62, resets: '2026-11-20T16:44:00Z' }], read_at: '2026-11-20T15:03:00Z', note: null, stale: false }], history: [{ source: 'claude', at: '2026-11-20T13:04:00Z', windows: [['5h', 20]] }, { source: 'claude', at: '2026-11-20T14:04:00Z', windows: [['5h', 40]] }, { source: 'claude', at: '2026-11-20T15:04:00Z', windows: [['5h', 62]] }] } },
  decisions: { 'acme-api': { entries: [{ date: '2026-11-20', question: 1, title: 'Billing beta starts internally', choice: '1', text: 'Internal accounts get the first week of the beta.', source: 'owner answer', affects: ['B1-PRO'] }, { date: '2026-11-19', question: null, title: 'Logs are JSON lines', choice: null, text: 'Structured logs stay machine-readable.', source: 'orchestrator', affects: ['P1-LOG'] }] } },
  queue_show: { 'acme-api': { date: '2026-11-20', notes: ['- 15:00 rerun the billing checks'] } },
  next_actions: { 'acme-api': { verdict: 'go', actions: status.card.next, waiting: [] } },
  slice_show: { 'acme-api': { 'B1-PRO': { row: status.slices[0], planned: { id: 'B1-PRO', title: 'Prorate plan changes', depends: [], executor: 'claude', gate: 'billing-beta', touches: ['src/billing.ts'] }, brief_path: 'docs/process/briefs/B1-PRO.md', brief_commit: 'a1f4c2e9b07d44a51', lane_head: 'b2f4c2e9b07d44a51', merge_sha: null, report: null, review: null, gate: null, evidence: [{ stage: 'planned', source: 'plan', detail: 'B1-PRO is in the plan', matched: true }, { stage: 'briefed', source: 'brief', detail: 'brief commit a1f4c2e', matched: true }, { stage: 'building', source: 'run', detail: 'lane is running', matched: true }] }, 'P1-LOG': { row: status.slices[1], planned: null, brief_path: null, brief_commit: null, lane_head: null, merge_sha: null, report: null, review: null, gate: null, evidence: [] }, 'W1-SIG': { row: status.slices[2], planned: null, brief_path: null, brief_commit: null, lane_head: null, merge_sha: null, report: null, review: null, gate: null, evidence: [] } } },
  slice_explain: { 'acme-api': { 'B1-PRO': { id: 'B1-PRO', stage: 'building', flags: [], chain: [{ stage: 'planned', source: 'plan', detail: 'B1-PRO is in the plan', matched: true }, { stage: 'briefed', source: 'brief', detail: 'brief commit a1f4c2e', matched: true }] } } },
  review_show: { 'acme-api': {} },
};

export type DemoFixture = 'default' | 'hold' | 'acts-off' | 'empty' | 'read-errors' | 'setup' | 'setup-commit' | 'setup-origin' | 'waiting' | 'interrupted';

export function demoIpc(name: DemoFixture = 'default'): TestIpc {
  const dump = withEngine(structuredClone(DEMO), name === 'waiting' || name === 'interrupted' ? name : 'running');
  let mode: AppMode = { mode: 'launcher', project: null, setup: null, note: '' };
  if (name === 'hold' || name === 'acts-off' || name === 'read-errors' || name === 'waiting' || name === 'interrupted') mode = { mode: 'project', project: 'acme-api', setup: null, note: '' };
  if (name === 'setup') mode = { mode: 'setup', project: null, setup, note: '' };
  if (name === 'setup-commit') mode = { mode: 'setup', project: null, setup: commitStep, note: '' };
  if (name === 'setup-origin') mode = { mode: 'setup', project: null, setup: originStep, note: '' };
  if (name === 'empty') (dump.launcher_list as LauncherView).projects = [];
  if (name === 'hold') {
    const snapshot = (dump.project_status as Record<string, StatusSnapshot>)['acme-api']!;
    snapshot.card.hold = { active: true, since: '2026-11-20T15:04:00Z', reason: 'quota near the limit' };
    (dump.projects_list as ProjectsView).projects[0]!.card = snapshot.card;
    (dump.owner_state as Record<string, { hold: StatusSnapshot['card']['hold'] }>)['acme-api']!.hold = snapshot.card.hold;
  }
  if (name === 'acts-off') {
    const app = dump.app_info as AppInfo;
    app.owner = { acts: false, reasons: ['this window was not started by you (an agent launched it)', 'Reopen caster from the Start menu'], launch: 'other' };
    const list = dump.launcher_list as LauncherView;
    const diag = dump.diagnostics_get as Diagnostics;
    diag.owner = app.owner;
    for (const fact of diag.owner_facts) {
      if (fact.name === 'launch') { fact.ok = false; fact.detail = 'started by another program'; }
      if (fact.name === 'agent_ancestor') { fact.ok = false; fact.detail = 'started under an agent'; }
    }
    list.acts = false;
    list.note = 'Owner acts are off: this window was not started by you. Reopen caster from the Start menu.';
  }
  if (name === 'read-errors') {
    dump.project_status = { 'acme-api': { error: { code: 'GIT_FAILED', category: 'git', message: 'git log failed in the demo fixture', retryable: true, remediation: null, recovery: null } } };
  }
  const ipc = fixtureIpc(dump, mode);
  if (!name.startsWith('setup')) return ipc;
  // The setup fixtures answer the flow's plan and apply commands too.
  return {
    ...ipc,
    async invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
      if (cmd !== 'adopt_plan' && cmd !== 'adopt_apply') return ipc.invoke<T>(cmd, args);
      ipc.calls.push({ cmd, args });
      return setupAnswers(args, cmd) as T;
    },
  };
}

export function installDemoFixture(): TestIpc {
  const requested = new URLSearchParams(window.location.search).get('fixture') ?? 'default';
  const names: DemoFixture[] = ['default', 'hold', 'acts-off', 'empty', 'read-errors', 'setup', 'setup-commit', 'setup-origin', 'waiting', 'interrupted'];
  const ipc = demoIpc(names.includes(requested as DemoFixture) ? requested as DemoFixture : 'default');
  setIpc(ipc);
  return ipc;
}
