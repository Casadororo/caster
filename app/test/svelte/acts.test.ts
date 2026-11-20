// Owner acts from the app (docs/design/app.md §2.2, §2.7, §2.10, §3.10, D5a) over the Rust snapshots: the act
// buttons and keys of Needs you, the queue note box, the owner-acts banner, and the answer text the page builds.
// Every act is one command; the native confirm is Rust's, so here a command's answer stands for the owner's click.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom } from '@testing-library/svelte';
import App from '../src/App.svelte';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, screen } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import { answerText, defaultText, resetActs } from '../src/lib/acts';
import { action } from '../src/lib/keys';
import type { Question, StatusSnapshot } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;

const told = () => snapshot('act_answer_told', 'acts');
const cancelled = () => snapshot('act_cancelled', 'acts');

async function open(id: 'needs' | 'decisions', over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(App);
  await settle();
  screen.set(id);
  await settle();
}

function sent(cmd: string): Record<string, unknown>[] {
  return ipc.calls.filter((c) => c.cmd === cmd).map((c) => c.args);
}

function key(k: string, target: Window | Element = window) {
  fireEvent.keyDown(target, { key: k });
}

beforeEach(() => {
  reset();
  resetReads();
  resetActs();
});
afterEach(() => cleanup());

describe('the answer text', () => {
  const q = snapshot<{ questions: Question[] }>('questions').questions[0] as Question;

  it('spells out the picked options, then the note, on one line', () => {
    expect(answerText(q, ['b'], '')).toBe('b (Exponential backoff, 5 tries)');
    expect(answerText(q, ['b', 'a'], ' only on 5xx\nand 429 ')).toBe(
      'a (Fixed delay, 3 tries); b (Exponential backoff, 5 tries); only on 5xx and 429',
    );
    expect(answerText(q, [], '  ')).toBe('');
    expect(defaultText(q)).toBe('a (Fixed delay, 3 tries)');
  });

  it('maps the act keys outside text fields only', () => {
    const k = (key: string, inText = false) => ({ key, ctrl: false, alt: false, shift: false, meta: false, inText });
    expect(action(k('2'))).toEqual({ kind: 'act', key: '2' });
    for (const [typed, want] of [
      ['d', 'D'],
      ['A', 'A'],
      ['s', 'S'],
      ['H', 'H'],
      ['g', 'G'],
    ]) {
      expect(action(k(typed as string))).toEqual({ kind: 'act', key: want });
    }
    for (const typed of ['1', 'a', 'D', 'h', 'G']) expect(action(k(typed, true))).toBeNull();
    expect(action(k('0'))).toBeNull();
    expect(action(k('x'))).toBeNull();
  });
});

describe('Needs you acts', () => {
  it('shows the act buttons while owner acts are on', async () => {
    await open('needs');
    expect(dom.getByTestId('act-hold').textContent).toBe('Hold…');
    expect(dom.getByTestId('act-default').textContent).toBe('Take default (a)');
    expect(dom.getByTestId('act-answer').textContent).toBe('Answer…');
    expect(dom.getAllByTestId('needs-pick')).toHaveLength(2);
    expect(dom.queryByTestId('act-signoff'), 'release-1 still waits on G1-S2 and G1-S3').toBeNull();
    expect(dom.queryByTestId('acts-off')).toBeNull();
  });

  it('takes the default: one act_answer with the default spelled out, and says what came back', async () => {
    await open('needs', { act_answer: told });
    await fireEvent.click(dom.getByTestId('act-default'));
    await settle();
    expect(sent('act_answer')).toEqual([{ project: 'demo', n: 1, answer: 'a (Fixed delay, 3 tries)' }]);
    const r = dom.getByTestId('act-result').textContent ?? '';
    expect(r).toContain('Q1: recorded.');
    expect(r).toContain('Paste it in the session window');
    expect(sent('owner_state').length, 'the owner state is read again').toBeGreaterThan(1);
  });

  it('answers the picked options and the note; Cancel says nothing was written', async () => {
    await open('needs', { act_answer: cancelled });
    await fireEvent.click(dom.getAllByTestId('needs-pick')[1] as HTMLElement);
    await fireEvent.input(dom.getByTestId('needs-note'), { target: { value: 'only on 5xx' } });
    await fireEvent.click(dom.getByTestId('act-answer'));
    await settle();
    expect(sent('act_answer')).toEqual([
      { project: 'demo', n: 1, answer: 'b (Exponential backoff, 5 tries); only on 5xx' },
    ]);
    expect(dom.getByTestId('act-result').textContent).toContain('cancelled, nothing was written');
  });

  it('answers from the keyboard: 2 picks b, A answers; letters in a text field type', async () => {
    await open('needs', { act_answer: told, act_hold: cancelled });
    key('2');
    await settle();
    expect(dom.getAllByTestId('needs-pick')[1]?.getAttribute('aria-pressed')).toBe('true');
    key('A');
    await settle();
    expect(sent('act_answer')).toEqual([{ project: 'demo', n: 1, answer: 'b (Exponential backoff, 5 tries)' }]);

    const reason = dom.getByTestId('hold-reason') as HTMLInputElement;
    key('H', reason);
    await settle();
    expect(sent('act_hold'), 'H typed into the reason field does not act').toEqual([]);
    await fireEvent.input(reason, { target: { value: 'waiting for CI' } });
    key('H');
    await settle();
    expect(sent('act_hold')).toEqual([{ project: 'demo', reason: 'waiting for CI' }]);
    key('G');
    await settle();
    expect(sent('act_go'), 'G only while a hold is active').toEqual([]);
  });

  it('shows Go, sign-off and allow when they apply', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state', 'acts');
    owner.hold = { active: true, since: '2026-11-10T14:05:00Z', reason: 'ci red' };
    await open('needs', {
      owner_state: owner,
      act_go: () => snapshot('act_cancelled', 'acts'),
      act_signoff: told,
      act_allow_protected: told,
    });
    expect(dom.queryByTestId('act-hold')).toBeNull();
    await fireEvent.click(dom.getByTestId('act-go'));
    await fireEvent.click(dom.getByTestId('act-signoff'));
    await fireEvent.click(dom.getByTestId('act-allow'));
    await settle();
    expect(sent('act_go')).toEqual([{ project: 'demo' }]);
    expect(sent('act_signoff')).toEqual([{ project: 'demo', gate: 'first' }]);
    expect(sent('act_allow_protected')).toEqual([{ project: 'demo', id: 'G1-S2' }]);
    key('S');
    await settle();
    expect(sent('act_signoff')).toHaveLength(2);
  });

  it('does not offer sign-off for a gate already signed off', async () => {
    const owner = snapshot<Record<string, unknown>>('owner_state', 'acts');
    owner.gates = (owner.gates as Record<string, unknown>[]).map((g) =>
      g.name === 'first' ? { ...g, signed_off: true } : g,
    );
    await open('needs', { owner_state: owner });
    expect(dom.queryByTestId('act-signoff')).toBeNull();
    key('S');
    await settle();
    expect(sent('act_signoff')).toEqual([]);
  });

  it('shows the refusal Rust gives, and hides the buttons when the owner check changes', async () => {
    await open('needs', {
      act_answer: () => {
        throw {
          code: 'SECRET_DETECTED',
          category: 'policy',
          message: 'the text matches the generic token pattern on line 1',
          retryable: false,
        };
      },
    });
    await fireEvent.click(dom.getByTestId('act-default'));
    await settle();
    expect(dom.getByTestId('act-result').textContent).toContain('Q1: the text matches the generic token pattern');
    ipc.emit('owner:changed', { acts: false, reasons: ['the caster CLI is 9.9.0'], launch: 'caster app' });
    await settle();
    expect(dom.queryByTestId('act-default')).toBeNull();
    expect(dom.getByTestId('acts-off').textContent).toContain('9.9.0');
    expect(dom.getByTestId('owner-acts').textContent).toContain('off');
  });

  it('keeps the act buttons through a round', async () => {
    await open('needs');
    const s = snapshot<StatusSnapshot>('project_status_seeded');
    ipc.emit('status:changed', { project: 'demo', status: { ...s, card: { ...s.card, at: '2026-11-10T14:09:00Z' } } });
    await settle();
    expect(dom.getByTestId('act-answer')).toBeTruthy();
  });
});

describe('the queue note', () => {
  it('adds a note to today after the confirm, and only with owner acts on', async () => {
    await open('decisions', { queue_note: () => snapshot('queue_note', 'acts') });
    const input = dom.getByTestId('queue-input') as HTMLInputElement;
    expect((dom.getByTestId('act-note') as HTMLButtonElement).disabled, 'nothing to add yet').toBe(true);
    await fireEvent.input(input, { target: { value: 'rerun the bench' } });
    await fireEvent.click(dom.getByTestId('act-note'));
    await settle();
    expect(sent('queue_note')).toEqual([{ project: 'demo', text: 'rerun the bench' }]);
    expect(dom.getByTestId('act-result').textContent).toContain('Queue note: recorded.');
    expect(input.value).toBe('');
    cleanup();
    reset();
    resetReads();
    const info = snapshot<{ owner: { acts: boolean } }>('app_info');
    info.owner.acts = false;
    await open('decisions', { app_info: info });
    expect(dom.queryByTestId('queue-add')).toBeNull();
  });
});
