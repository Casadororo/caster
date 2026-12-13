import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom, within } from '@testing-library/react';
import { App } from '../src/App';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, useAppStore } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { answerText, defaultText, resetActs } from '../src/lib/acts';
import { action } from '../src/lib/keys';
import type { Question, StatusSnapshot } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
const recorded = () => snapshot('act_answer', 'acts');
const cancelled = () => snapshot('act_cancelled', 'acts');
async function open(id: 'needs' | 'decisions' | 'project', over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(<App/>);
  await settle();
  useAppStore.setState({ screen: id });
  await settle();
}
function sent(cmd: string): Record<string, unknown>[] { return ipc.calls.filter((c) => c.cmd === cmd).map((c) => c.args); }
function key(k: string, target: Window | Element = window) { fireEvent.keyDown(target, { key: k }); }
beforeEach(() => { reset(); resetReads(); resetActs(); });
afterEach(() => cleanup());

describe('the answer text', () => {
  const q = snapshot<{ questions: Question[] }>('questions').questions[0] as Question;
  it('spells out picked options, then the note, on one line', () => {
    expect(answerText(q, ['b'], '')).toBe('b (Exponential backoff, 5 tries)');
    expect(answerText(q, ['b', 'a'], ' only on 5xx\nand 429 ')).toBe('a (Fixed delay, 3 tries); b (Exponential backoff, 5 tries); only on 5xx and 429');
    expect(answerText(q, [], '  ')).toBe('');
    expect(defaultText(q)).toBe('a (Fixed delay, 3 tries)');
  });
  it('maps act keys outside text fields only', () => {
    const k = (key: string, inText = false) => ({ key, ctrl: false, alt: false, shift: false, meta: false, inText });
    expect(action(k('2'))).toEqual({ kind: 'act', key: '2' });
    for (const [typed, want] of [['d', 'D'], ['A', 'A'], ['s', 'S'], ['H', 'H'], ['g', 'G']]) expect(action(k(typed as string))).toEqual({ kind: 'act', key: want });
    for (const typed of ['1', 'a', 'D', 'h', 'G']) expect(action(k(typed, true))).toBeNull();
    expect(action(k('0'))).toBeNull();
    expect(action(k('x'))).toBeNull();
  });
});

describe('Needs you acts', () => {
  it('shows only record-answer and the other existing owner acts', async () => {
    await open('needs');
    expect(dom.getByTestId('act-hold').textContent).toContain('Hold…');
    expect(dom.getByTestId('act-default').textContent).toBe('Take default (a)');
    expect(dom.getByTestId('act-answer').textContent).toContain('Answer…');
    expect(dom.getAllByTestId('needs-pick')).toHaveLength(2);
    expect(dom.queryByTestId('act-signoff')).toBeNull();
    expect(dom.queryByTestId('acts-off')).toBeNull();
    expect(document.body.textContent).not.toContain('Answer and tell');
    expect(document.body.textContent).not.toContain('clipboard');
  });
  it('takes the default with one act_answer and records the answer', async () => {
    await open('needs', { act_answer: recorded });
    await fireEvent.click(dom.getByTestId('act-default'));
    await settle();
    expect(sent('act_answer')).toEqual([{ project: 'demo', n: 1, answer: 'a (Fixed delay, 3 tries)' }]);
    expect(dom.getByTestId('act-result').textContent).toContain('Q1: recorded.');
    expect(dom.getByTestId('act-result').textContent).not.toContain('Paste it');
    expect(sent('owner_state').length).toBeGreaterThan(1);
  });
  it('answers picked options and the note; Cancel says nothing was written', async () => {
    await open('needs', { act_answer: cancelled });
    await fireEvent.click(dom.getAllByTestId('needs-pick')[1] as HTMLElement);
    await fireEvent.input(dom.getByTestId('needs-note'), { target: { value: 'only on 5xx' } });
    await fireEvent.click(dom.getByTestId('act-answer'));
    await settle();
    expect(sent('act_answer')).toEqual([{ project: 'demo', n: 1, answer: 'b (Exponential backoff, 5 tries); only on 5xx' }]);
    expect(dom.getByTestId('act-result').textContent).toContain('cancelled, nothing was written');
  });
  it('answers from the keyboard; letters in a text field type', async () => {
    await open('needs', { act_answer: recorded, act_hold: cancelled });
    key('2'); await settle();
    expect(dom.getAllByTestId('needs-option')[1]?.getAttribute('aria-pressed')).toBe('true');
    key('A'); await settle();
    expect(sent('act_answer')).toEqual([{ project: 'demo', n: 1, answer: 'b (Exponential backoff, 5 tries)' }]);
    const reason = dom.getByTestId('hold-reason') as HTMLInputElement;
    key('H', reason); await settle();
    expect(sent('act_hold')).toEqual([]);
    await fireEvent.input(reason, { target: { value: 'waiting for CI' } });
    key('H'); await settle();
    expect(sent('act_hold')).toEqual([{ project: 'demo', reason: 'waiting for CI' }]);
    key('G'); await settle();
    expect(sent('act_go')).toEqual([]);
  });
  it('shows Go, sign-off and allow when they apply', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state', 'acts');
    owner.hold = { active: true, since: '2026-11-10T14:05:00Z', reason: 'ci red' };
    await open('needs', { owner_state: owner, act_go: () => snapshot('act_cancelled', 'acts'), act_signoff: recorded, act_allow_protected: recorded });
    expect(dom.queryByTestId('act-hold')).toBeNull();
    await fireEvent.click(dom.getByTestId('act-go'));
    await settle();
    await fireEvent.click(dom.getByTestId('act-signoff'));
    await settle();
    await fireEvent.click(dom.getByTestId('act-allow'));
    await settle();
    expect(sent('act_go')).toEqual([{ project: 'demo' }]);
    expect(sent('act_signoff')).toEqual([{ project: 'demo', gate: 'first' }]);
    expect(sent('act_allow_protected')).toEqual([{ project: 'demo', id: 'G1-S2', sha: '' }]);
    expect(dom.queryByTestId('needs-protected-sha')).toBeNull();
    key('S'); await settle();
    expect(sent('act_signoff')).toHaveLength(2);
  });
  it('needs_you_allow_sends_sha8_of_the_card', async () => {
    const full = '0123456789abcdef0123456789abcdef01234567';
    const owner = snapshot<{ protected: Record<string, unknown>[] }>('owner_state', 'acts');
    owner.protected = owner.protected.map((p) => ({ ...p, sha: full }));
    await open('needs', { owner_state: owner, act_allow_protected: recorded });
    expect(dom.getByTestId('needs-protected-sha').textContent).toBe('commit 01234567');
    await fireEvent.click(dom.getByTestId('act-allow'));
    await settle();
    expect(sent('act_allow_protected')).toEqual([{ project: 'demo', id: 'G1-S2', sha: full }]);
  });
  it('does not offer sign-off for a gate already signed off', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state', 'acts');
    owner.gates = (owner.gates as Record<string, unknown>[]).map((g) => g.name === 'first' ? { ...g, signed_off: true } : g);
    await open('needs', { owner_state: owner });
    expect(dom.queryByTestId('act-signoff')).toBeNull();
    key('S'); await settle();
    expect(sent('act_signoff')).toEqual([]);
  });
  it('shows the refusal and hides buttons when the owner check changes', async () => {
    await open('needs', { act_answer: () => { throw { code: 'SECRET_DETECTED', category: 'policy', message: 'the text matches the generic token pattern on line 1', retryable: false }; } });
    await fireEvent.click(dom.getByTestId('act-default'));
    await settle();
    expect(dom.getByTestId('act-result').textContent).toContain('Q1: the text matches the generic token pattern');
    ipc.emit('owner:changed', { acts: false, reasons: ['the caster CLI is 9.9.0'], launch: 'caster app' });
    await settle();
    expect(dom.queryByTestId('act-default')).toBeNull();
    expect(dom.getByTestId('acts-off').textContent).toContain('9.9.0');
    expect(dom.getByTestId('owner-acts').textContent).toContain('off');
  });
  it('keeps act buttons through a round', async () => {
    await open('needs');
    const s = snapshot<StatusSnapshot>('project_status_seeded');
    ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at: '2026-11-10T14:09:00Z' } } });
    await settle();
    expect(dom.getByTestId('act-answer')).toBeTruthy();
  });
});

describe('the queue note', () => {
  it('adds a note after the confirm, and only with owner acts on', async () => {
    await open('decisions', { queue_note: () => snapshot('queue_note', 'acts') });
    const input = dom.getByTestId('queue-input') as HTMLInputElement;
    expect((dom.getByTestId('act-note') as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.input(input, { target: { value: 'rerun the bench' } });
    await fireEvent.click(dom.getByTestId('act-note'));
    await settle();
    expect(sent('queue_note')).toEqual([{ project: 'demo', text: 'rerun the bench' }]);
    expect(dom.getByTestId('act-result').textContent).toContain('Queue note: recorded.');
    expect(input.value).toBe('');
    cleanup(); reset(); resetReads();
    const info = snapshot<{ owner: { acts: boolean } }>('app_info');
    info.owner.acts = false;
    await open('decisions', { app_info: info });
    expect(dom.queryByTestId('queue-add')).toBeNull();
  });
});

describe('the request box', () => {
  it('asks through the owner dialog act, and only with owner acts on', async () => {
    const made = { cancelled: false, recorded: { act: { act: 'request', request: 'R3', to: ['head'] }, recorded: true } };
    await open('project', { act_request: () => made });
    const ask = dom.getByTestId('act-request') as HTMLButtonElement;
    expect(ask.disabled).toBe(true);
    await fireEvent.input(dom.getByTestId('request-text'), { target: { value: 'a retry test' } });
    await fireEvent.click(ask);
    await settle();
    expect(sent('act_request')).toEqual([{ project: 'demo', to: 'head', text: 'a retry test' }]);
    expect((dom.getByTestId('request-text') as HTMLInputElement).value).toBe('');
    expect(dom.getByTestId('requests-none')).toBeTruthy();
    cleanup(); reset(); resetReads();
    const info = snapshot<{ owner: { acts: boolean } }>('app_info');
    info.owner.acts = false;
    await open('project', { app_info: info });
    expect(dom.queryByTestId('act-request')).toBeNull();
    expect(dom.getByTestId('request-off')).toBeTruthy();
  });
  it('lists the requests owner state reads, with Go on a held quote and Cancel on each', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state', 'acts');
    owner.requests = [
      { id: 'R1', to: ['head'], text: 'the hook, then the guide', at: '2026-11-10T14:05:00Z',
        quote: { tasks: 22, hold_over: 15, eta_min: 540, eta_sample: 20, go: true } },
      { id: 'R2', to: ['head'], text: 'a retry test', at: '2026-11-10T14:06:00Z' },
    ];
    const done = (act: string, request: string) => () => ({ cancelled: false, recorded: { act: { act, request }, recorded: true } });
    const seeded = snapshot<StatusSnapshot>('project_status_seeded');
    const waiting = structuredClone(seeded);
    waiting.card.owner.open_requests = 1;
    waiting.card.owner.quote_waiting = 'R1';
    await open('project', { owner_state: owner });
    expect(dom.getByTestId('requests-none')).toBeTruthy();
    expect(ipc.calls.filter((c) => c.cmd === 'owner_state')).toHaveLength(0);
    cleanup(); reset(); resetReads();
    await open('project', { project_status: waiting, owner_state: owner, act_go_request: done('go', 'R1'), act_cancel: done('cancel', 'R2') });
    const rows = dom.getAllByTestId('request-row');
    expect(rows).toHaveLength(2);
    expect(rows[0]?.textContent).toContain('R1');
    expect(dom.getByTestId('request-quote').textContent).toBe('22 tasks, ~9h (from 20 merged slices) · waits for your go');
    expect(dom.getByTestId('request-open').textContent).toBe('open');
    const go = dom.getAllByTestId('act-go-request');
    expect(go).toHaveLength(1);
    await fireEvent.click(go[0] as HTMLElement);
    await settle();
    expect(sent('act_go_request')).toEqual([{ project: 'demo', request: 'R1' }]);
    const cancel = dom.getAllByTestId('act-cancel-request');
    expect(cancel).toHaveLength(2);
    await fireEvent.click(cancel[1] as HTMLElement);
    await settle();
    expect(sent('act_cancel')).toEqual([{ project: 'demo', request: 'R2' }]);
    // A quote no go lets on (its intake line is missing) offers Cancel only; with owner acts off, no button.
    cleanup(); reset(); resetReads();
    owner.requests = [{ id: 'R1', to: ['head'], text: 'x', at: '2026-11-10T14:05:00Z',
      quote: { tasks: 22, hold_over: 15, eta_min: null, eta_sample: 0, go: false } }];
    await open('project', { project_status: waiting, owner_state: owner });
    expect(dom.getByTestId('request-quote').textContent).toBe('22 tasks, no estimate yet · waits for your go');
    expect(dom.queryByTestId('act-go-request')).toBeNull();
    expect(dom.getAllByTestId('act-cancel-request')).toHaveLength(1);
    cleanup(); reset(); resetReads();
    const info = snapshot<{ owner: { acts: boolean } }>('app_info');
    info.owner.acts = false;
    await open('project', { app_info: info, project_status: waiting, owner_state: owner });
    expect(dom.getAllByTestId('request-row')).toHaveLength(1);
    expect(dom.queryByTestId('act-cancel-request')).toBeNull();
    // Owner state not read (yet): the box says what the card counts.
    cleanup(); reset(); resetReads();
    await open('project', { project_status: waiting, owner_state: snapshot('owner_state', 'acts') });
    expect(dom.getByTestId('requests-none').textContent).toBe("1 open request. R1's quote waits for your go.");
  });
});

describe('the accept card', () => {
  const full = '0123456789abcdef0123456789abcdef01234567';
  const subject = 'ab'.repeat(20);
  const step = '20261101-0007-proof-G1-S1';
  const sha = (c: string) => c.repeat(64);
  const files = {
    'alpha.shot': [{ path: 'frame.png', sha256: sha('a'), bytes: 10 }, { path: 'notes.txt', sha256: sha('b'), bytes: 4 }],
    'alpha.look': [{ path: 'flip.png', sha256: sha('c'), bytes: 7 }],
  } as Record<string, { path: string; sha256: string; bytes: number }[]>;
  const receipt = {
    ts: '2026-11-10T14:00:00Z', step, lane_head: full, integration: 'cd'.repeat(20), subject, label: 'failed',
    items: [
      { item: 'alpha.shot', args: {}, result: 'pass', run: 'alpha.shot', files: files['alpha.shot'], report: true },
      { item: 'alpha.look', args: {}, result: 'fail', run: 'alpha.look', from: 'alpha.shot', files: files['alpha.look'] },
    ],
    goldens: [
      { item: 'alpha.check', question: 'Is it calm?', path: 'specialists/alpha/proof/golden/g1.txt' },
      { item: 'alpha.shot', question: '', path: 'specialists/alpha/proof/golden/alpha.shot/frame.png', baseline: true },
      { item: 'alpha.shot', question: '', path: 'specialists/alpha/proof/golden/alpha.shot/old.txt', baseline: true },
    ],
    variation: {}, fingerprint: { os: '', commands: [] },
  };
  // Another receipt first, so the card's reads name the receipt by its position (1).
  const shown = { id: 'G1-S1', receipts: [{ ...receipt, step: 'newer', subject: 'ef'.repeat(20), items: [], goldens: [] }, receipt] };
  function owner() {
    const o = snapshot<Record<string, unknown>>('owner_state', 'acts');
    o.rebaseline = [{ id: 'G1-S1', items: ['alpha.shot'], sha: full, step, subject, at: '2026-11-10T14:05:00Z' }];
    return o;
  }
  /** `evidence_file` answering by position, as Rust does from `proof show`. */
  function evidence(a: Record<string, unknown>) {
    const n = Number(a.entry);
    const f = a.run === 'golden' ? { path: receipt.goldens[n]!.path, sha256: sha('9'), bytes: 3 } : files[String(a.run)]![n]!;
    return { id: a.id, subject: a.subject, run: a.run, item: 'alpha.shot', path: f.path, sha256: f.sha256, bytes: f.bytes, content_base64: 'b2xkCg==' };
  }

  it('the card shows the candidate beside the golden and the sha8', async () => {
    await open('needs', { owner_state: owner(), proof_show: () => shown, evidence_file: evidence, act_baseline_accept: recorded });
    const card = dom.getByTestId('needs-rebaseline');
    expect(card.textContent).toContain('G1-S1');
    expect(card.textContent).toContain('alpha.shot');
    expect(within(card).getByTestId('accept-sha').textContent).toBe('commit 01234567');
    expect(card.textContent).not.toContain(full);
    // Side by side: the candidate's file (by its manifest hash) and the current golden it replaces, and the judge's map.
    const candidate = within(card).getByTestId('accept-candidate');
    const golden = within(card).getByTestId('accept-golden');
    expect(candidate.parentElement).toBe(golden.parentElement);
    expect(within(candidate).getByTestId('accept-candidate-hash').textContent).toBe(sha('a'));
    expect(golden.textContent).toContain('specialists/alpha/proof/golden/alpha.shot/frame.png');
    expect(within(card).getByTestId('accept-map').textContent).toContain('alpha.look/flip.png');
    // Every file of the item's golden directory with what the accept does to it.
    expect(within(card).getAllByTestId('accept-pair').map((b) => b.textContent)).toEqual(['frame.png', 'notes.txt', 'old.txt']);
    expect(card.textContent).toContain('replaces the golden');
    expect(card.textContent).toContain('new: no golden file');
    expect(card.textContent).toContain('removed: the candidate has none');
    // Read by position from the receipt the card names, never by a name.
    const reads = ipc.calls.filter((c) => c.cmd === 'evidence_file').map((c) => c.args);
    expect(reads).toEqual([
      { project: 'demo', id: 'G1-S1', receipt: 1, subject, run: 'alpha.shot', entry: 0 },
      { project: 'demo', id: 'G1-S1', receipt: 1, subject, run: 'golden', entry: 1 },
      { project: 'demo', id: 'G1-S1', receipt: 1, subject, run: 'alpha.look', entry: 0 },
    ]);
    // A text pair reads both sides when picked.
    await fireEvent.click(within(card).getAllByTestId('accept-pair')[1]!);
    await settle();
    expect(within(within(card).getByTestId('accept-candidate')).getByTestId('ev-text').textContent).toBe('old\n');
    expect(within(card).getByTestId('accept-golden').textContent).toContain('No current golden file');
    // Accept… sends the full commit and the proof step the card showed.
    await fireEvent.click(within(card).getByTestId('act-accept'));
    await settle();
    expect(sent('act_baseline_accept')).toEqual([{ project: 'demo', id: 'G1-S1', sha: full, step }]);
    expect(dom.getByTestId('act-result').textContent).toContain("Accept of G1-S1's rebaseline: recorded.");
  });

  it('says why when the receipt is gone, accepts nothing it does not show, and offers no button with owner acts off', async () => {
    await open('needs', { owner_state: owner(), proof_show: () => ({ id: 'G1-S1', receipts: [] }), act_baseline_accept: recorded });
    const card = dom.getByTestId('needs-rebaseline');
    expect(within(card).getByRole('alert').textContent).toContain(`The receipt of proof ${step} is no longer listed`);
    expect((within(card).getByTestId('act-accept') as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(within(card).getByTestId('act-accept'));
    await settle();
    expect(sent('act_baseline_accept')).toEqual([]);
    cleanup(); reset(); resetReads(); resetActs();
    // A receipt whose run of the item is not in report mode shows no candidate: no accept either.
    const unreported = { ...shown, receipts: [shown.receipts[0]!, { ...receipt, items: receipt.items.map((it) => ({ ...it, report: false })) }] };
    await open('needs', { owner_state: owner(), proof_show: () => unreported, evidence_file: evidence });
    expect(dom.getByTestId('needs-rebaseline').textContent).toContain('holds no run of alpha.shot in report mode');
    expect((dom.getByTestId('act-accept') as HTMLButtonElement).disabled).toBe(true);
    cleanup(); reset(); resetReads(); resetActs();
    const info = snapshot<{ owner: { acts: boolean; reasons: string[] } }>('app_info');
    info.owner.acts = false;
    info.owner.reasons = ['an agent marker is set'];
    await open('needs', { app_info: info, owner_state: owner(), proof_show: () => shown, evidence_file: evidence });
    expect(dom.queryByTestId('act-accept')).toBeNull();
    expect(dom.getByTestId('accept-off').textContent).toContain('Owner acts are off');
    expect(dom.getByTestId('needs-rebaseline')).toBeTruthy();
  });
});

describe('the re-measure card', () => {
  const head = '0123456789abcdef0123456789abcdef01234567';
  const step = '20261101-0008-proof-remeasure';
  const sha = (c: string) => c.repeat(64);
  const files = {
    'alpha.shot': [{ path: 'frame.png', sha256: sha('a'), bytes: 10 }, { path: 'extra.txt', sha256: sha('b'), bytes: 4 }],
  } as Record<string, { path: string; sha256: string; bytes: number }[]>;
  const receipt = {
    ts: '2026-11-10T14:00:00Z', step, lane_head: head, integration: head, subject: head, label: 'failed',
    items: [
      { item: 'alpha.shot', args: {}, result: 'pass', run: 'alpha.shot', files: files['alpha.shot'] },
      { item: 'alpha.look', args: {}, result: 'fail', run: 'alpha.look', from: 'alpha.shot', files: [] },
    ],
    goldens: [
      { item: 'alpha.shot', question: '', path: 'specialists/alpha/proof/golden/alpha.shot/frame.png', baseline: true },
      { item: 'alpha.shot', question: '', path: 'specialists/alpha/proof/golden/alpha.shot/kept.txt', baseline: true },
    ],
    variation: {}, fingerprint: { os: 'testos 1', commands: [] },
  };
  const shown = { id: 'remeasure', receipts: [receipt] };
  function owner() {
    const o = snapshot<Record<string, unknown>>('owner_state', 'acts');
    o.remeasure = [{
      sha: head, step, subject: head, specialists: ['alpha'], changes: ['alpha: OS testos 0 -> testos 1'],
      goldens: [
        { dir: 'specialists/alpha/proof/golden/alpha.look', item: 'alpha.look', kept: 'its run ended fail: the directory is kept as it is' },
        { dir: 'specialists/alpha/proof/golden/alpha.shot', item: 'alpha.shot' },
      ],
      at: '2026-11-10T14:05:00Z',
    }];
    return o;
  }
  function evidence(a: Record<string, unknown>) {
    const n = Number(a.entry);
    const f = a.run === 'golden' ? { path: receipt.goldens[n]!.path, sha256: sha('9'), bytes: 3 } : files[String(a.run)]![n]!;
    return { id: a.id, subject: a.subject, run: a.run, item: 'alpha.shot', path: f.path, sha256: f.sha256, bytes: f.bytes, content_base64: 'b2xkCg==' };
  }

  it('shows each directory it captures beside its golden, names what it keeps, and accepts the head it shows', async () => {
    await open('needs', { owner_state: owner(), proof_show: () => shown, evidence_file: evidence, act_remeasure_accept: recorded });
    const card = dom.getByTestId('needs-remeasure');
    expect(card.textContent).toContain('alpha: OS testos 0 -> testos 1');
    expect(within(card).getByTestId('accept-sha').textContent).toBe('commit 01234567');
    expect(card.textContent).not.toContain(head);
    // Only the files the golden holds are written: a file of the run the golden lacks is not shown as new.
    expect(within(card).getAllByTestId('accept-pair').map((b) => b.textContent)).toEqual(['frame.png', 'kept.txt']);
    expect(card.textContent).toContain('replaces the golden');
    expect(card.textContent).toContain('the capture gives none: the directory is kept as it is');
    expect(card.textContent).not.toContain('new: no golden file');
    expect(within(card).getByTestId('remeasure-kept').textContent).toContain('alpha.look: its run ended fail');
    // Read as `remeasure`'s receipt, by position.
    expect(ipc.calls.filter((c) => c.cmd === 'proof_show').map((c) => c.args)).toContainEqual({ project: 'demo', id: 'remeasure' });
    const reads = ipc.calls.filter((c) => c.cmd === 'evidence_file').map((c) => c.args);
    expect(reads).toEqual([
      { project: 'demo', id: 'remeasure', receipt: 0, subject: head, run: 'alpha.shot', entry: 0 },
      { project: 'demo', id: 'remeasure', receipt: 0, subject: head, run: 'golden', entry: 0 },
    ]);
    await fireEvent.click(within(card).getByTestId('act-accept-env'));
    await settle();
    expect(sent('act_remeasure_accept')).toEqual([{ project: 'demo', sha: head, step }]);
    expect(dom.getByTestId('act-result').textContent).toContain('Accept of the re-measure at 01234567: recorded.');
  });

  it('accepts nothing it does not show', async () => {
    await open('needs', { owner_state: owner(), proof_show: () => ({ id: 'remeasure', receipts: [] }), act_remeasure_accept: recorded });
    const card = dom.getByTestId('needs-remeasure');
    expect(within(card).getByRole('alert').textContent).toContain(`The receipt of proof ${step} is no longer listed`);
    expect((within(card).getByTestId('act-accept-env') as HTMLButtonElement).disabled).toBe(true);
    cleanup(); reset(); resetReads(); resetActs();
    // A receipt without the run that captures a directory shows nothing beside it: no accept either.
    const without = { id: 'remeasure', receipts: [{ ...receipt, items: receipt.items.slice(1) }] };
    await open('needs', { owner_state: owner(), proof_show: () => without, evidence_file: evidence, act_remeasure_accept: recorded });
    expect(dom.getByTestId('needs-remeasure').textContent).toContain('holds no run of alpha.shot that captures it');
    expect((dom.getByTestId('act-accept-env') as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(dom.getByTestId('act-accept-env'));
    await settle();
    expect(sent('act_remeasure_accept')).toEqual([]);
  });
});
