// Shared mock data for the three caster UI prototypes. Based on the real demo dump (acme-api) of the app,
// enriched a little so every screen has something to show. Plain script: sets window.CASTER.
// "Now" in the mock is 2026-11-20 15:04 local time.
window.CASTER = {
  app: { name: 'caster', version: '0.1.0', ownerActs: true, cli: '0.1.0', theme: 'dark' },

  // ---- Launcher: the projects listed on this machine (one project opens per window) ----
  launcher: {
    projects: [
      { id: 'acme-api', name: 'acme-api', path: 'D:/demo/acme-api', state: 'ok', lastOpened: 'today 14:52',
        summary: '1 needs you · 1 running · budget go', milestone: 'M1 Billing beta', progress: 0.3, color: '#f0b54a' },
      { id: 'website', name: 'website', path: 'D:/demo/website', state: 'needs_setup', lastOpened: '3 days ago',
        summary: 'listed on this machine, but it has no caster.toml: continue its setup', milestone: '', progress: 0, color: '#7fd3e0' },
      { id: 'billing', name: 'billing', path: 'D:/demo/billing-api', state: 'missing', lastOpened: 'Nov 02',
        summary: 'the folder is missing', milestone: '', progress: 0, color: '#ec7a62' },
      { id: 'hexbore', name: 'hexbore', path: '~/Documents/Github/hexbore', state: 'fresh', lastOpened: 'today 09:06',
        summary: 'adopted; no plan yet. The orchestrator plans from PROMPT.md', milestone: '', progress: 0, color: '#93c47d' },
    ],
    languages: ['English', 'Português (Brasil)', 'Español'],
  },

  // ---- Setup flow (opening a folder that is not a caster project yet) ----
  setup: {
    project: 'website',
    path: '~/projects/website',
    current: 3,
    steps: [
      { n: 1, name: 'Folder', state: 'done', note: 'D:/demo/website exists and is empty of caster files' },
      { n: 2, name: 'Git', state: 'done', note: 'a git repository on main, 14 commits' },
      { n: 3, name: 'Adopt', state: 'current', note: 'caster init writes the project files' },
      { n: 4, name: 'Set up on this machine', state: 'todo', note: 'plugin, hooks and the project entry' },
      { n: 5, name: 'Check', state: 'todo', note: 'doctor runs every check' },
    ],
    adoptPlan: {
      summary: 'caster init creates 2 files, changes 2 files, sets 1 git config value, with the rust preset; one transaction, all or nothing.',
      preset: 'rust',
      changes: [
        { op: 'create', path: 'caster.toml', lines: 24 },
        { op: 'create', path: 'docs/process/plan.toml', lines: 6 },
        { op: 'change', path: '.gitignore', lines: 3 },
        { op: 'change', path: 'CLAUDE.md', lines: 18 },
        { op: 'config', path: 'core.hooksPath = .caster/hooks', lines: 0 },
      ],
    },
  },

  // ---- The open project ----
  project: {
    id: 'acme-api',
    name: 'acme-api',
    path: 'D:/demo/acme-api',
    milestone: { id: 'M1', title: 'Billing beta', done: 3, total: 10 },
    snapshotAt: '15:04:00',
    integration: { branch: 'main', head: 'dd66232', ahead: 3, behind: 0, dirty: 0, toPush: 3 },
    hold: { active: false, since: null, reason: null },
    orchestrator: { state: 'running', session: 'a3f9c2', name: 'main', model: 'claude-opus-5-5', context: 51504,
      contextMax: 200000, since: '13:40', busy: true },
    owner: { openQuestions: 1, gatesWaiting: ['billing-beta'], protectedWaiting: [], needsOwner: true },
    budget: { verdict: 'go', usedPct: 62, pace: 'steady', resetsIn: '1h 40m', burnPerHour: 11.5,
      reason: 'claude 5h window at 62%; at this pace it reaches 80% in 1h 35m' },
    running: [
      { id: 'B1-PRO', kind: 'agent', executor: 'claude', state: 'working', age: '12m', stalled: false },
      { id: 'P1-LOG', kind: 'executor', executor: 'codex', state: 'gate running', age: '4m', stalled: false },
    ],
    ready: { brief: ['B1-TAX', 'P1-OBS'], launch: ['W1-DLQ'], review: [], decide: [], merge: ['W1-SIG'] },
    next: [
      { rank: 1, kind: 'push', id: null, why: '3 commits on main not on origin/main', do: 'caster push' },
      { rank: 2, kind: 'merge', id: 'W1-SIG', why: 'reviewed at cd8b71a, 2/2 findings decided', do: 'caster:merger · Merge W1-SIG: stage, apply FIX items, finish' },
      { rank: 3, kind: 'launch', id: 'W1-DLQ', why: 'briefed, dependencies merged', do: 'caster:lane · lane_plan {"id":"W1-DLQ"}' },
      { rank: 4, kind: 'brief', id: 'B1-TAX', why: 'planned: Tax lines on invoices', do: 'caster:brief-writer · Brief B1-TAX.' },
      { rank: 5, kind: 'brief', id: 'P1-OBS', why: 'planned: Request tracing', do: 'caster:brief-writer · Brief P1-OBS.' },
      { rank: 6, kind: 'ask_owner', id: 'Q1', why: 'question 1 open: Billing beta audience (default 1)', do: 'questions --open' },
    ],
    warnings: ['1 merged worktree not cleaned (worktree-agent-a1f4c2e9b07d44a51)'],
    checks: [
      { id: 'CFG', name: 'caster.toml loads', state: 'pass', note: 'schema 1, preset rust' },
      { id: 'GATE', name: 'Gate verify command', state: 'pass', note: 'cargo test --workspace' },
      { id: 'HOOK', name: 'Git hooks installed', state: 'pass', note: '.caster/hooks, pre-commit and commit-msg' },
      { id: 'PLG', name: 'Claude plugin enabled', state: 'pass', note: 'caster@caster-local 0.1.0, local scope' },
      { id: 'WT', name: 'Worktrees clean', state: 'warn', note: '1 merged worktree not cleaned', fix: 'Clean worktree…' },
      { id: 'EXE', name: 'Executors ready', state: 'warn', note: 'codex: login expires in 2 days', fix: 'Executors' },
    ],
    executors: [
      { name: 'claude', kind: 'session', state: 'ready', usedPct: 62, running: 'B1-PRO', note: 'Claude Code 2.4, Opus 5.5' },
      { name: 'codex', kind: 'cli', state: 'ready', usedPct: 23, running: 'P1-LOG', note: 'logged in; expires in 2 days' },
      { name: 'kimi', kind: 'cli', state: 'not installed', usedPct: null, running: null, note: 'install plan available' },
    ],
  },

  // ---- Work map: tracks (rows) of slices, each slice at one stage ----
  stages: ['planned', 'briefed', 'building', 'built', 'reviewed', 'merged', 'pushed', 'signed_off'],
  tracks: [
    { id: 'B1', title: 'Billing' },
    { id: 'P1', title: 'Platform' },
    { id: 'W1', title: 'Webhooks' },
  ],
  slices: [
    { id: 'B1-INV', title: 'Invoice numbering', track: 'B1', stage: 'pushed', executor: 'claude', depends: [], updated: '18:04' },
    { id: 'B1-PRO', title: 'Prorate plan changes', track: 'B1', stage: 'building', executor: 'claude', depends: ['B1-INV'], updated: '14:52', running: true },
    { id: 'B1-TAX', title: 'Tax lines on invoices', track: 'B1', stage: 'planned', executor: 'claude', depends: ['B1-PRO'], updated: '16:16' },
    { id: 'B1-CUR', title: 'Multi-currency totals', track: 'B1', stage: 'planned', executor: 'codex', depends: ['B1-TAX'], updated: '16:16' },
    { id: 'P1-LOG', title: 'Structured request logs', track: 'P1', stage: 'built', executor: 'codex', depends: [], updated: '14:59', running: true },
    { id: 'P1-OBS', title: 'Request tracing', track: 'P1', stage: 'planned', executor: 'claude', depends: ['P1-LOG'], updated: '16:09' },
    { id: 'P1-CFG', title: 'Config hot reload', track: 'P1', stage: 'merged', executor: 'claude', depends: [], updated: '11:20' },
    { id: 'W1-SIG', title: 'Signed webhook payloads', track: 'W1', stage: 'reviewed', executor: 'claude', depends: [], updated: '14:30' },
    { id: 'W1-DLQ', title: 'Dead-letter queue for webhooks', track: 'W1', stage: 'briefed', executor: 'claude', depends: ['W1-SIG'], updated: '16:51' },
    { id: 'W1-RTY', title: 'Retry with backoff', track: 'W1', stage: 'pushed', executor: 'claude', depends: [], updated: 'Nov 18' },
  ],
  sliceDetail: {
    'W1-SIG': {
      id: 'W1-SIG', title: 'Signed webhook payloads', stage: 'reviewed', next: 'merge with fixes',
      brief: 'docs/process/briefs/W1-SIG.md @ fb40582', lane: 'worktree-agent-c3d8e1f2a9b04c6d7 @ aead633', executor: 'claude',
      report: { accepted: 'yes', numbers: ['41 tests', 'p95 38 ms (bar 50)'], gate: 'passed full 2m41s', changed: ['src/webhooks.rs', 'src/sign.rs', 'tests/api.rs'] },
      review: {
        reviewer: 'sonnet', verdict: 'merge with fixes',
        lenses: [{ name: 'correctness', score: 7 }, { name: 'security', score: 6 }, { name: 'tests', score: 8 }],
        confirmed: 'Every outgoing webhook carries an HMAC-SHA256 signature header.',
        findings: [
          { n: 1, severity: 'MUST', lens: 'security', at: 'src/webhooks.rs:42', summary: 'The signature is compared with ==, not in constant time.', fix: 'compare with a constant-time equality', decision: 'fix' },
          { n: 2, severity: 'SHOULD', lens: 'tests', at: 'tests/api.rs:88', summary: 'No test covers a stale timestamp.', fix: 'add a test with a 6-minute-old timestamp', decision: 'later' },
        ],
      },
      evidence: [
        { stage: 'planned', detail: 'plan commit e75937e', ok: true },
        { stage: 'briefed', detail: 'brief commit fb40582 on main', ok: true },
        { stage: 'building', detail: 'lane commit aead633 on worktree-agent-c3d8e1f2a9b04c6d7', ok: true },
        { stage: 'built', detail: 'lane.reported accepted yes; gate pass full 2m41s', ok: true },
        { stage: 'reviewed', detail: 'reviews/w1-sig.json at aead633', ok: true },
        { stage: 'merged', detail: 'no merge commit on main', ok: false },
        { stage: 'pushed', detail: 'not on origin/main', ok: false },
        { stage: 'signed_off', detail: 'no owner signoff for gate billing-beta', ok: false },
      ],
    },
  },

  // ---- Needs you ----
  questions: [
    { n: 1, title: 'Billing beta audience', question: 'Who gets the billing beta first?',
      context: 'Invoice numbering is pushed and proration is building. The beta opens once both are merged.',
      options: [{ key: '1', text: 'Internal accounts only, for one week' }, { key: '2', text: 'Ten pilot customers' }],
      default: '1', blocks: ['B1-TAX'], asked: '13:12', askedBy: 'orchestrator' },
  ],
  gates: [
    { name: 'billing-beta', covers: 'B1-*', waitingOn: ['B1-PRO', 'B1-TAX'], state: 'waiting', note: 'not merged yet' },
  ],
  answered: [
    { n: 0, title: 'Webhook signature algorithm', answer: 'HMAC-SHA256 (default)', when: 'yesterday 17:40' },
  ],

  // ---- Session: the orchestrator's conversation ----
  feed: [
    { kind: 'you', when: '13:40:05', text: 'Where does acme-api stand? Keep it short.' },
    { kind: 'said', when: '13:40:12', text: 'Checking the status first.' },
    { kind: 'tool', when: '13:40:12', text: 'Bash: Read the project status' },
    { kind: 'said', when: '13:40:30', text: '**acme-api** is in the build stage.\n\n- `G1-S3` merged: retry policy and its tests\n- `G1-S4` built, review pending\n- `G2-S1` waits on G1-S4\n\nNothing needs you right now.' },
    { kind: 'turn_end', when: '13:40:31', text: '26s' },
    { kind: 'you', when: '13:58:00', text: 'Merge G1-S4 when the review is decided, then start G2-S1.' },
    { kind: 'tool', when: '13:58:20', text: 'Read: docs/process/reviews/G1-S4.md' },
    { kind: 'said', when: '13:59:10', text: 'G1-S4 review: **3 findings**, 2 fixed, 1 later.\n\n1. `src/retry.rs:42` backoff cap is applied after the jitter (fixed)\n2. the fixture clock drifts in one test (fixed)\n3. a flaky timeout on slow disks (later)\n\nMerging now.' },
    { kind: 'tool', when: '13:59:10', text: 'Bash: Stage the merge of G1-S4' },
    { kind: 'tool', when: '13:59:10', text: 'Bash: Finish the merge' },
    { kind: 'said', when: '14:00:02', text: 'Merged as `9c1e2d4`. Starting the lane for G2-S1:' },
    { kind: 'tool', when: '14:00:02', text: 'Agent: Lane G2-S1 request parser' },
    { kind: 'turn_end', when: '14:00:14', text: '2m' },
    { kind: 'notice', when: '14:21:00', text: 'Lane G2-S1 reported: accepted yes' },
    { kind: 'said', when: '14:21:20', text: 'G2-S1 is **accepted**. It goes to review next; I will tell you when a decision needs you.' },
    { kind: 'turn_end', when: '14:21:21', text: '21s' },
    { kind: 'you', when: '15:02:00', text: 'Review G2-S1 now.' },
    { kind: 'error', when: '15:02:01', text: 'API overloaded (529); the session retries in 30 s' },
  ],

  // ---- Budget ----
  budget: {
    verdict: 'go', usedPct: 62, resetsIn: '1h 40m', resetsAt: '16:44', pace: 'steady', burnPerHour: 11.5,
    calibration: { n: 14, r2: 0.91, calibrated: true },
    // 5h-window usage, % used, one point every 15 minutes for the last 24h (oldest first); the drops are window resets
    usage24h: [0,0,9,18,26,33,39,44,49,53,56,60,62,65,67,69,71,72,74,4,11,16,21,25,28,31,33,35,37,38,39,40,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,3,12,20,27,33,38,43,47,51,54,57,60,62,64,66,68,69,70,4,14,22,29,35,41,45,49,52,55,57,59,62],
    weekly: { usedPct: 38, resetsIn: '3d 6h' },
    executors: [
      { name: 'claude', usedPct: 62, resetsIn: '1h 40m' },
      { name: 'codex', usedPct: 23, resetsIn: '4h 10m' },
    ],
  },

  // ---- Decisions: the ledger of what was decided and by whom ----
  decisions: [
    { when: 'today 14:31', who: 'orchestrator', kind: 'review', subject: 'W1-SIG finding 1', decision: 'fix', reason: 'a real timing leak' },
    { when: 'today 14:31', who: 'orchestrator', kind: 'review', subject: 'W1-SIG finding 2', decision: 'later', reason: 'the replay tests land with W1-DLQ' },
    { when: 'today 11:20', who: 'orchestrator', kind: 'merge', subject: 'P1-CFG', decision: 'merged as 3be91c0', reason: 'review: merge, 0 findings' },
    { when: 'yesterday 17:40', who: 'you', kind: 'answer', subject: 'Q0 Webhook signature algorithm', decision: 'HMAC-SHA256 (default)', reason: '' },
    { when: 'yesterday 16:02', who: 'you', kind: 'hold', subject: 'HOLD released', decision: 'go', reason: 'quota reset' },
    { when: 'yesterday 12:15', who: 'you', kind: 'hold', subject: 'HOLD', decision: 'hold', reason: 'quota near the limit' },
    { when: 'Nov 18 10:05', who: 'orchestrator', kind: 'plan', subject: 'M1 Billing beta', decision: '10 slices planned', reason: 'from PROMPT.md' },
  ],

  settings: { theme: 'dark', notifications: false, closeToTray: true, ownerLanguage: 'English' },
};
