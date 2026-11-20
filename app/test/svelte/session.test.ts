// Session (§2.4): the real fixture feed as chat, tool folding, bounded paging, live replacement and compose drafts.

import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom } from '@testing-library/svelte';
import App from '../src/App.svelte';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, screen, view } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import type { FeedItem, SendResult, SessionFeed } from '../src/lib/gen/contracts';
import { appended, bounded, foldTools, looksLikeOwnerAct, toolLabel } from '../src/lib/session';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
const fixture = () => snapshot<SessionFeed>('feed', 'session');

async function open(over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(App);
  await settle();
  screen.set('session');
  await settle();
}

beforeEach(() => {
  reset();
  resetReads();
});
afterEach(() => cleanup());

describe('Session screen', () => {
  it('renders the transcript as chat with Markdown, notices, turns and folded tool calls', async () => {
    await open();
    expect(dom.getByTestId('screen-session').dataset.ready).toBe('true');
    expect(dom.getByTestId('session-header').textContent).toContain('main (a3f9c2)');
    expect(dom.getByTestId('session-header').textContent).toContain('claude-opus-5-5');
    expect(dom.getAllByTestId('feed-item').length).toBeGreaterThan(10);
    expect(document.body.textContent).toContain('G1-S4 review:');
    expect(document.body.textContent).toContain('Usage limit reached; resets 16:00');
    expect(dom.getAllByTestId('markdown').length).toBeGreaterThan(3);
    const folds = dom.getAllByTestId('tool-fold');
    expect(folds.some((f) => f.textContent?.includes('2 tool calls: Bash ×2'))).toBe(true);
    expect(dom.queryByTestId('tool-lines')).toBeNull();
    const pair = folds.find((f) => f.textContent?.includes('2 tool calls'))!;
    await fireEvent.click(pair);
    expect(dom.getByTestId('tool-lines').querySelectorAll('li')).toHaveLength(2);
    await fireEvent.click(pair);
    expect(dom.queryByTestId('tool-lines')).toBeNull();
  });

  it('applies live deltas and starts over on a replacement', async () => {
    await open();
    const before = dom.getAllByTestId('feed-item').length;
    const next: FeedItem = { seq: 9999999, when: null, kind: 'said', text: 'A live answer.' };
    ipc.emit('feed:appended', { project: 'demo', feed: { ...fixture(), items: [next] }, replaced: false });
    await settle();
    expect(dom.getAllByTestId('feed-item')).toHaveLength(before + 1);
    expect(document.body.textContent).toContain('A live answer.');
    ipc.emit('feed:appended', { project: 'demo', feed: { ...fixture(), items: [{ ...next, text: 'Replacement.' }] }, replaced: true });
    await settle();
    expect(dom.getAllByTestId('feed-item')).toHaveLength(1);
    expect(document.body.textContent).toContain('Replacement.');
    expect(document.body.textContent).not.toContain('A live answer.');
  });

  it('saves drafts, sends the two lines only from the Send button, and opens a terminal only on its click', async () => {
    await open({
      session_send: () => ({
        session: 'a3f9c2', chars: 17, route: 'handoff', copied: true, terminal_opened: true,
        entered: false, seen_at: '2026-11-15T15:03:00Z', note: 'Copied. Paste it and press Enter.',
      }),
    });
    const text = 'Review G2-S1 now.\nKeep the evidence.';
    const compose = dom.getByTestId('session-compose') as HTMLTextAreaElement;
    await fireEvent.input(compose, { target: { value: text } });
    await new Promise((r) => setTimeout(r, 300));
    expect(ipc.calls.filter((c) => c.cmd === 'settings_set').at(-1)?.args).toEqual({ patch: { drafts: { demo: text } } });
    expect(ipc.calls.filter((c) => c.cmd === 'session_send')).toEqual([]);
    expect(ipc.calls.filter((c) => c.cmd === 'session_open_terminal')).toEqual([]);
    await fireEvent.click(dom.getByTestId('session-terminal'));
    await fireEvent.keyDown(compose, { key: 'Enter' });
    expect(ipc.calls.filter((c) => c.cmd === 'session_send'), 'plain Enter does not send').toEqual([]);
    await fireEvent.keyDown(compose, { key: 'Enter', ctrlKey: true });
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'session_send').map((c) => c.args)).toEqual([{ project: 'demo', text }]);
    expect(ipc.calls.filter((c) => c.cmd === 'session_open_terminal')).toHaveLength(1);
    expect(dom.getByTestId('session-result').textContent).toContain('Seen in the transcript');
    expect(compose.value).toBe('');
  });

  it('keeps older paging available after an ordinary live delta', async () => {
    await open({ session_feed: { ...fixture(), truncated: true } });
    expect(dom.getByTestId('session-earlier')).toBeTruthy();
    const next: FeedItem = { seq: 9999999, when: null, kind: 'said', text: 'A live answer.' };
    ipc.emit('feed:appended', {
      project: 'demo',
      feed: { ...fixture(), items: [next], truncated: false },
      replaced: false,
    });
    await settle();
    expect(dom.getByTestId('session-earlier')).toBeTruthy();
  });

  it('flushes a pending draft when the owner leaves Session', async () => {
    await open();
    const compose = dom.getByTestId('session-compose') as HTMLTextAreaElement;
    await fireEvent.input(compose, { target: { value: 'Keep this draft.' } });
    screen.set('project');
    await settle();
    await new Promise((r) => setTimeout(r, 300));
    expect(ipc.calls.filter((c) => c.cmd === 'settings_set').map((c) => c.args)).toEqual([
      { patch: { drafts: { demo: 'Keep this draft.' } } },
    ]);
  });

  it('does not clear another project draft when a send finishes', async () => {
    let finish!: (out: SendResult) => void;
    const pending = new Promise<SendResult>((resolve) => {
      finish = resolve;
    });
    await open({ session_send: () => pending });
    const compose = dom.getByTestId('session-compose') as HTMLTextAreaElement;
    await fireEvent.input(compose, { target: { value: 'Message for demo.' } });
    await fireEvent.keyDown(compose, { key: 'Enter', ctrlKey: true });
    view.update((old) => (old ? { ...old, focused: 'other' } : old));
    await settle();
    await fireEvent.input(compose, { target: { value: 'Draft for other.' } });
    finish({
      session: 'a3f9c2', chars: 16, route: 'handoff', copied: true, terminal_opened: true,
      entered: false, seen_at: null, note: 'Copied.',
    });
    await settle();
    expect(compose.value).toBe('Draft for other.');
  });

  it('starts an orchestrator from the empty state and offers no composer until it is live', async () => {
    const empty: SessionFeed = { ...fixture(), session: { ...fixture().session, short_id: '', live: false }, items: [] };
    await open({
      app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
      session_feed: empty,
      session_start: snapshot('starting', 'start'),
    });
    expect(dom.getByTestId('session-none').textContent).toContain('No live orchestrator');
    expect((dom.getByTestId('session-compose') as HTMLTextAreaElement).disabled).toBe(true);
    expect(dom.queryByTestId('session-terminal')).toBeNull();
    await fireEvent.click(dom.getByTestId('session-start'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'session_start').map((c) => c.args)).toEqual([{ project: 'demo' }]);
    expect(dom.queryByTestId('session-start')).toBeNull();
    expect(dom.getByTestId('session-start-state').textContent).toContain('Starting');
  });

  it('says why Start orchestrator is hidden while owner acts are off', async () => {
    const empty: SessionFeed = { ...fixture(), session: { ...fixture().session, short_id: '', live: false }, items: [] };
    await open({
      app_info: {
        ...snapshot<Record<string, unknown>>('app_info'),
        caster_cli: '0.1.0',
        owner: { acts: false, reasons: ['agent markers in the environment: CLAUDECODE'], launch: 'caster app' },
      },
      session_feed: empty,
    });
    expect(dom.queryByTestId('session-start')).toBeNull();
    const why = dom.getByTestId('acts-hidden').textContent ?? '';
    expect(why).toContain('CLAUDECODE');
    expect(why).toContain('a terminal that no agent started');
  });

  it('keeps the transcript of an orchestrator that is no longer live, and offers Start above it', async () => {
    const ended: SessionFeed = { ...fixture(), session: { ...fixture().session, live: false } };
    await open({
      app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.1.0' },
      session_feed: ended,
    });
    expect(dom.getByTestId('session-none').textContent).toContain('No live orchestrator');
    expect(dom.getByTestId('session-start')).toBeTruthy();
    expect(dom.getAllByTestId('feed-item').length).toBeGreaterThan(10);
    expect((dom.getByTestId('session-compose') as HTMLTextAreaElement).disabled).toBe(true);
    expect(dom.queryByTestId('session-terminal')).toBeNull();
  });
});

describe('feed transformations', () => {
  const item = (seq: number, kind: FeedItem['kind'] = 'said'): FeedItem => ({ seq, when: null, kind, text: String(seq) });

  it('keeps at most 300 items and folds only consecutive tool calls', () => {
    const items = Array.from({ length: 450 }, (_, i) => item(i + 1));
    const kept = bounded(items);
    expect(kept).toHaveLength(300);
    expect(kept[0]?.seq).toBe(151);
    expect(kept.at(-1)?.seq).toBe(450);
    const rows = foldTools([item(1, 'tool'), item(2, 'tool'), item(3), item(4, 'tool')]);
    expect(rows).toHaveLength(3);
    expect(rows[0]?.tools?.items).toHaveLength(2);
    expect(toolLabel(rows[0]!.tools!.items)).toBe('2 tool calls: 1, 2');
    expect(toolLabel([{ ...item(1, 'tool'), text: 'Bash: one' }, { ...item(2, 'tool'), text: 'Bash: two' }])).toBe('2 tool calls: Bash ×2');
  });

  it('deduplicates appended pages and drops the old view for replacements', () => {
    expect(appended([item(1), item(2)], [item(2), item(3)], false).map((i) => i.seq)).toEqual([1, 2, 3]);
    expect(appended([item(1), item(2)], [item(8)], true).map((i) => i.seq)).toEqual([8]);
    expect(looksLikeOwnerAct('go')).toBe(true);
    expect(looksLikeOwnerAct('Q3: use b')).toBe(true);
    expect(looksLikeOwnerAct('please go on')).toBe(false);
  });
});
