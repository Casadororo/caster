// The demo project's engine (brief E4): its steps, their streams and the card's summary, for the default fixture,
// `waiting` (the build waits on Q1: Send answers…) and `interrupted` (the engine ended without a stop: Resume
// engine…). Kept apart from demo.ts, which adds it to every project fixture.

import type { EngineStatus, EngineSummary, SessionFeed, StatusSnapshot, StepRecord } from '../src/lib/gen/contracts';
import type { Dump } from '../src/lib/ipc';

export type EngineFixture = 'running' | 'waiting' | 'interrupted';

const PROJECT = 'acme-api';
const BUILD = '20261120-0007-build-B1-PRO';
const REVIEW = '20261120-0006-review-P1-LOG';
const MERGE = '20261120-0005-merge-W1-SIG';
const BRIEF = '20261120-0004-brief-B1-TAX';
const REASON_INTERRUPTED = 'the engine (pid 4242) ended without a stop; start it again to resume its steps';

function record(step: string, over: Partial<StepRecord>): StepRecord {
  return {
    v: 1, step, kind: 'build', slice: null, attempt: 1, state: 'done', started_at: null, ended_at: null, action: '',
    agent: null, questions: [], result: '', cost: null, error: null, recoveries: 0, resumable: false, ...over,
  };
}

function steps(name: EngineFixture): StepRecord[] {
  const build = record(BUILD, {
    kind: 'build', slice: 'B1-PRO', state: name === 'waiting' ? 'waiting_owner' : 'running', started_at: '2026-11-20T14:52:00Z',
    action: 'build B1-PRO in its lane', agent: { role: 'lane', model: 'claude-sonnet-5', session_id: '5d2e8a14-77c1-4f0e-9a3b-2c6f1e0d9b41', pid: 7312, pid_started: null, cwd: 'D:/demo/acme-api-lanes/B1-PRO' },
    cost: { usd_estimate: 0.84, input: 18200, output: 2400, cache_read: 412000 },
    questions: name === 'waiting' ? ['Q1'] : [], waiting_since: name === 'waiting' ? '2026-11-20T15:01:00Z' : null,
    result: name === 'waiting' ? 'waiting on the owner: Q1' : '',
  });
  const review = record(REVIEW, {
    kind: 'review', slice: 'P1-LOG', state: name === 'running' ? 'running' : 'done', started_at: '2026-11-20T15:00:00Z',
    ended_at: name === 'running' ? null : '2026-11-20T15:03:00Z', action: 'review P1-LOG at 4be1c07',
    agent: { role: 'reviewer', model: 'claude-opus-5-5', session_id: '0b7c3f52-1e9d-4a6b-8c2f-7d4e9a1b3c60', pid: null, pid_started: null, cwd: 'D:/demo/acme-api' },
    cost: { usd_estimate: 0.31, input: 9100, output: 1300, cache_read: 88000 }, result: name === 'running' ? '' : 'review recorded: clean',
  });
  const merge = record(MERGE, { kind: 'merge', slice: 'W1-SIG', started_at: '2026-11-20T14:48:00Z', ended_at: '2026-11-20T14:48:40Z', action: 'merge W1-SIG', result: 'merged at dd66232' });
  const brief = record(BRIEF, {
    kind: 'brief', slice: 'B1-TAX', started_at: '2026-11-20T14:40:00Z', ended_at: '2026-11-20T14:44:00Z', action: 'brief B1-TAX',
    agent: { role: 'brief_writer', model: 'claude-sonnet-5', session_id: '9e1a4c27-3b5d-4f8e-a2c1-6d0b8f3e5a79', pid: null, pid_started: null, cwd: 'D:/demo/acme-api' },
    cost: { usd_estimate: 0.12, input: 6400, output: 900, cache_read: 31000 }, result: 'brief committed at a1f4c2e',
  });
  return [build, review, merge, brief];
}

function status(name: EngineFixture): EngineStatus {
  const all = steps(name);
  const build = all[0]!;
  return {
    project: PROJECT,
    state: name === 'running' ? 'running' : name === 'waiting' ? 'waiting' : 'stopped',
    reason: name === 'waiting' ? 'every step left waits on your answers' : name === 'interrupted' ? REASON_INTERRUPTED : '',
    live: name !== 'interrupted', interrupted: name === 'interrupted', pid: name === 'interrupted' ? null : 4242,
    started_at: '2026-11-20T14:30:00Z', last_tick: '2026-11-20T15:04:00Z',
    waiting: name === 'waiting' ? [{ step: build.step, kind: build.kind, slice: build.slice, questions: build.questions, since: build.waiting_since ?? null }] : [],
    steps: all, more: 3, specialists: [],
  };
}

function summary(s: EngineStatus): EngineSummary {
  return {
    state: s.state, reason: s.reason, live: s.live,
    running: s.steps.filter((r) => r.state === 'running').map((r) => ({ step: r.step, kind: r.kind, slice: r.slice, role: r.agent?.role ?? null, age_min: r.kind === 'build' ? 12 : 4 })),
  };
}

function feed(step: StepRecord, items: SessionFeed['items']): SessionFeed {
  return {
    session: { short_id: step.agent?.session_id.slice(0, 8) ?? '', name: step.step, state: step.state, live: step.state === 'running', busy: false, needs: step.questions.length ? `waiting on ${step.questions.join(', ')}` : '', model: '', context: null },
    items, recap: null, truncated: false,
  };
}

function feeds(name: EngineFixture): Record<string, SessionFeed> {
  const [build, review, merge, brief] = steps(name) as [StepRecord, StepRecord, StepRecord, StepRecord];
  const buildItems: SessionFeed['items'] = [
    { seq: 1, when: null, kind: 'said', text: 'Reading the brief of **B1-PRO**: prorate plan changes mid-cycle.' },
    { seq: 2, when: null, kind: 'tool', text: 'Read: src/billing/proration.ts' },
    { seq: 3, when: null, kind: 'tool', text: 'Edit: src/billing/proration.ts' },
    { seq: 4, when: null, kind: 'tool', text: 'Bash: Run the billing tests' },
    { seq: 5, when: null, kind: 'said', text: name === 'waiting' ? 'Whether the beta gets prorated credits is the owner\'s call: I asked Q1.\n\nStatus: waiting on Q1' : 'Proration is in; 14 billing tests pass. Running the gate next.' },
  ];
  return {
    [build.step]: feed(build, buildItems),
    [review.step]: feed(review, [
      { seq: 1, when: null, kind: 'said', text: 'Reviewing **P1-LOG** at `4be1c07` against its brief.' },
      { seq: 2, when: null, kind: 'tool', text: 'Bash: Show the lane diff stat' },
      { seq: 3, when: null, kind: 'said', text: name === 'running' ? 'Checking that every request log line is JSON.' : 'Clean: no finding.' },
    ]),
    [merge.step]: feed(merge, []),
    [brief.step]: feed(brief, [{ seq: 1, when: null, kind: 'said', text: 'The brief of **B1-TAX** is written and committed.' }]),
  };
}

/** Adds the engine of `name` to a dump: `engine_status`, `step_feed` and the card's `engine`. */
export function withEngine(dump: Dump, name: EngineFixture): Dump {
  const s = status(name);
  dump.engine_status = { [PROJECT]: s };
  dump.step_feed = { [PROJECT]: feeds(name) };
  const card = summary(s);
  const snapshot = (dump.project_status as Record<string, StatusSnapshot>)[PROJECT];
  if (snapshot?.card) snapshot.card.engine = card;
  const list = dump.projects_list as { projects: { card: StatusSnapshot['card'] | null }[] };
  for (const p of list.projects) if (p.card) p.card.engine = card;
  return dump;
}
