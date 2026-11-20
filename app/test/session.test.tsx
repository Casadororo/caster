import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen as dom } from '@testing-library/react';
import { App } from '../src/App';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, useAppStore } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import type { FeedItem, SessionFeed } from '../src/lib/gen/contracts';
import { appended, bounded, foldTools, looksLikeOwnerAct, toolLabel } from '../src/lib/session';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
const fixture = () => snapshot<SessionFeed>('feed', 'session');
async function open(over = {}) {
  ipc = snapshotIpc({ project_status: snapshot('project_status_seeded'), ...over });
  setIpc(ipc);
  render(<App/>);
  await settle();
  useAppStore.setState({ screen: 'session' });
  await settle();
}
beforeEach(() => { reset(); resetReads(); });
afterEach(() => cleanup());

describe('Session screen', () => {
  it('renders the read-only transcript as chat with Markdown, notices, turns and folded tools', async () => {
    await open();
    expect(dom.getByTestId('screen-session').dataset.ready).toBe('true');
    expect(dom.getByTestId('session-header').textContent).toContain('main');
    expect(dom.getByTestId('session-header').textContent).toContain('a3f9c2');
    expect(dom.getByTestId('session-header').textContent).toContain('claude-opus-5-5');
    expect(dom.getAllByTestId('feed-item').length).toBeGreaterThan(10);
    expect(document.body.textContent).toContain('G1-S4 review:');
    expect(document.body.textContent).toContain('Usage limit reached; resets 16:00');
    expect(dom.getAllByTestId('markdown').length).toBeGreaterThan(3);
    expect(dom.queryByTestId('session-compose')).toBeNull();
    expect(dom.queryByTestId('session-send')).toBeNull();
    expect(dom.queryByTestId('session-start')).toBeNull();
    const pair = dom.getAllByTestId('tool-fold').find((f) => f.textContent?.includes('2 tool calls: Bash ×2'))!;
    expect(dom.queryByTestId('tool-lines')).toBeNull();
    await fireEvent.click(pair);
    expect(dom.getByTestId('tool-lines').children).toHaveLength(2);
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
  it('opens a terminal only on its click', async () => {
    await open();
    expect(ipc.calls.filter((c) => c.cmd === 'session_open_terminal')).toEqual([]);
    await fireEvent.click(dom.getByTestId('session-terminal'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'session_open_terminal')).toHaveLength(1);
    expect(dom.getByTestId('session-result').textContent).toContain('terminal is open');
  });
  it('keeps older paging available after an ordinary live delta', async () => {
    await open({ session_feed: { ...fixture(), truncated: true } });
    expect(dom.getByTestId('session-earlier')).toBeTruthy();
    const next: FeedItem = { seq: 9999999, when: null, kind: 'said', text: 'A live answer.' };
    ipc.emit('feed:appended', { project: 'demo', feed: { ...fixture(), items: [next], truncated: false }, replaced: false });
    await settle();
    expect(dom.getByTestId('session-earlier')).toBeTruthy();
  });
  it('keeps the transcript of an orchestrator that is no longer live without Start or compose', async () => {
    const ended: SessionFeed = { ...fixture(), session: { ...fixture().session, live: false } };
    await open({ session_feed: ended });
    expect(dom.getByTestId('session-none').textContent).toContain('No live orchestrator');
    expect(dom.getAllByTestId('feed-item').length).toBeGreaterThan(10);
    expect(dom.queryByTestId('session-compose')).toBeNull();
    expect(dom.queryByTestId('session-start')).toBeNull();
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
