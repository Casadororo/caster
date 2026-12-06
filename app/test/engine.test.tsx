// The engine's screens (brief E4, docs/design/engine.md §8, §9): the Engine panel of Overview, Agents, Send answers
// on Needs you, and the crash report of a screen's error boundary. The IPC answers from the Rust snapshots of
// `tests/engine.rs` (`engine__*.snap`), whose timestamps all read 2026-11-21T09:48:00Z.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen as dom, within } from '@testing-library/react';
import { App } from '../src/App';
import * as acts from '../src/lib/acts';
import { resetEngine } from '../src/lib/engine';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, useAppStore } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import type { AppInfo, AskList, EngineStatus, FeedKind, ProjectsView, SessionFeed, StatusSnapshot, StepRecord } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

const BUILD = '20261121-0004-build-G1-S2';
const MERGE = '20261121-0003-merge-G1-S1';
const BRIEF = '20261121-0002-brief-G1-S2';
const PLAN = '20261121-0001-plan';
/** A day after the snapshots: an elapsed time counts to the engine's last tick, not to this clock. */
const NOW = Date.parse('2026-11-22T10:00:00Z');

/** An engine status snapshot; its last tick twelve minutes after the steps started. */
const engine = (name: 'none' | 'running' | 'waiting' | 'interrupted'): EngineStatus => {
  const s = snapshot<EngineStatus>(`status_${name}`, 'engine');
  return s.last_tick ? { ...s, last_tick: '2026-11-21T10:00:00Z' } : s;
};
const stepFeed = () => snapshot<SessionFeed>('step_feed', 'engine');

/**
 * A long stream grown from the step feed snapshot (the session feed's snapshot left with the Session screen, E5a):
 * a prompt, Markdown said lines, a pair of Bash calls, a turn's end and a notice.
 */
function longFeed(): SessionFeed {
  const base = stepFeed();
  const items = [...base.items];
  let seq = items[items.length - 1]!.seq;
  const add = (kind: FeedKind, text: string) => items.push({ ...items[0]!, seq: ++seq, kind, text });
  add('you', 'Plan the greeting slice.');
  for (const n of [1, 2, 3, 4, 5]) add('said', `Reading part **${n}** of the brief: \`src/greeting.txt\` holds one line.`);
  add('tool', 'Bash: cargo test');
  add('tool', 'Bash: cargo clippy');
  add('said', 'The plan has **two** slices:\n\n- `G1-S1` the greeting\n- `G1-S2` its test');
  add('turn_end', '26s');
  add('said', 'Waiting for the brief step.');
  add('notice', 'The plan waits on its review.');
  return { ...base, items };
}

let ipc: TestIpc;
async function mount(over: Record<string, unknown> = {}) {
  ipc = snapshotIpc({
    project_status: snapshot('project_status', 'engine'),
    engine_status: () => engine('running'),
    step_feed: (a: Record<string, unknown>) => (a.step === BUILD ? stepFeed() : { ...stepFeed(), items: [] }),
    ...over,
  });
  setIpc(ipc);
  render(<App/>);
  await settle();
}

function offInfo(): AppInfo {
  const info = snapshot<AppInfo>('app_info');
  return { ...info, caster_cli: '0.1.0', owner: { ...info.owner, acts: false, reasons: ['this window was not started by you'] } };
}

beforeEach(() => {
  reset(); resetReads(); resetEngine(); acts.resetActs();
  vi.spyOn(Date, 'now').mockReturnValue(NOW);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe('Engine panel', () => {
  it('engine_panel_shows_state_running_steps_and_next', async () => {
    await mount();
    const panel = dom.getByTestId('engine-panel');
    expect(dom.getByTestId('engine-state').textContent).toBe('Running');
    const rows = dom.getAllByTestId('engine-step');
    expect(rows).toHaveLength(1);
    const row = rows[0]!.textContent ?? '';
    for (const part of ['Build', 'G1-S2', 'lane', 'claude-sonnet-5', '12m', '$0.31']) expect(row, part).toContain(part);
    expect(within(rows[0]!).getByTestId('engine-step-line').textContent).toBe('The greeting is in; running the gate.');
    expect(ipc.calls.filter((c) => c.cmd === 'step_feed').every((c) => c.args.step === BUILD && c.args.project === 'demo')).toBe(true);
    // Next up stays beside it.
    const overview = dom.getByTestId('project-overview');
    expect(overview.textContent).toContain('Next up');
    expect(overview.querySelectorAll('.nx-row').length).toBeGreaterThan(0);
    // The card's engine, not the session badge, in the summary, the strip, the sidebar and the top bar.
    expect(dom.getByTestId('project-summary').textContent).toContain('engine: running');
    expect(dom.getByTestId('engine-cell').textContent).toContain('1 step running');
    expect(dom.getByTestId('side-engine').textContent).toContain('running');
    expect(dom.getByTestId('agents-count').textContent).toBe('1');
    expect(dom.getByTestId('top-engine').textContent).toContain('running');
    // A live engine offers Stop… only; the button asks Rust, which asks the owner.
    expect(dom.queryByTestId('engine-start')).toBeNull();
    expect(dom.queryByTestId('engine-resume')).toBeNull();
    fireEvent.click(within(panel).getByTestId('engine-stop'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'act_engine_stop')).toEqual([{ cmd: 'act_engine_stop', args: { project: 'demo' } }]);
    expect(acts.actResult.getState()?.text).toBe('Stop engine: cancelled, nothing was written.');
  });

  it('says waiting for you and limited until HH:MM, and a project with no engine says so', async () => {
    await mount({ engine_status: () => engine('waiting') });
    expect(dom.getByTestId('engine-state').textContent).toBe('Waiting for you');
    expect(dom.getByTestId('engine-reason').textContent).toContain('every step left waits on your answers');
    cleanup(); reset(); resetEngine();
    const until = new Date('2026-11-21T16:05:00Z');
    const hhmm = `${String(until.getHours()).padStart(2, '0')}:${String(until.getMinutes()).padStart(2, '0')}`;
    await mount({ engine_status: () => ({ ...engine('running'), state: 'limited', reason: 'the usage limit resets at 16:05', limited_until: until.toISOString() }) });
    expect(dom.getByTestId('engine-state').textContent).toBe(`Limited until ${hhmm}`);
    cleanup(); reset(); resetEngine();
    await mount({ project_status: snapshot('project_status'), engine_status: () => engine('none') });
    expect(dom.getByTestId('engine-state').textContent).toBe('Stopped');
    expect(dom.getByTestId('engine-cell').textContent).toContain('The engine has not run in this project yet');
    expect(dom.getByTestId('engine-start')).toBeTruthy();
    expect(dom.getByTestId('agents-count').textContent).toBe('off');
  });

  it('resume_engine_is_offered_only_when_interrupted', async () => {
    const offered = async (name: 'none' | 'running' | 'waiting' | 'interrupted') => {
      cleanup(); reset(); resetEngine();
      await mount({ engine_status: () => engine(name) });
      return ['engine-start', 'engine-stop', 'engine-resume'].filter((id) => dom.queryByTestId(id) !== null);
    };
    expect(await offered('none')).toEqual(['engine-start']);
    expect(await offered('running')).toEqual(['engine-stop']);
    expect(await offered('waiting')).toEqual(['engine-stop']);
    expect(await offered('interrupted')).toEqual(['engine-resume']);
    expect(dom.getByTestId('engine-resume').textContent).toBe('Resume engine…');
    expect(dom.getByTestId('engine-reason').textContent).toContain('ended without a stop');
    fireEvent.click(dom.getByTestId('engine-resume'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'act_engine_start')).toEqual([{ cmd: 'act_engine_start', args: { project: 'demo' } }]);
    expect(acts.actResult.getState()?.text).toBe('Resume engine: cancelled, nothing was written.');
  });

  it('with owner acts off the engine buttons are locked and say why', async () => {
    await mount({ app_info: offInfo() });
    const stop = dom.getByTestId('engine-stop') as HTMLButtonElement;
    expect(stop.disabled).toBe(true);
    expect(dom.getByTestId('engine-acts-off').textContent).toBe('Owner acts are off');
    expect(stop.title).toBe('Owner acts are off: this window was not started by you');
    fireEvent.click(stop);
    await settle();
    expect(ipc.calls.some((c) => c.cmd.startsWith('act_'))).toBe(false);
  });

  it('without a caster CLI the engine buttons are locked and name the missing CLI', async () => {
    const info = snapshot<AppInfo>('app_info');
    await mount({ app_info: { ...info, caster_cli: null, owner: { ...info.owner, acts: true, reasons: [] } } });
    const stop = dom.getByTestId('engine-stop') as HTMLButtonElement;
    expect(stop.disabled).toBe(true);
    expect(dom.getByTestId('engine-acts-off').textContent).toBe('No caster CLI');
    expect(stop.title).toBe('No caster CLI: no caster CLI was found beside the app or on PATH');
  });
});

describe('Agents', () => {
  /** The running snapshot reordered: the oldest step runs, the brief waits on Q1, the build is done. */
  function mixed(): EngineStatus {
    const s = engine('running');
    const by = (id: string) => s.steps.find((x) => x.step === id)!;
    const set = (id: string, over: Partial<StepRecord>) => Object.assign(by(id), over);
    set(BUILD, { state: 'done', ended_at: '2026-11-21T09:58:00Z', result: 'reported' });
    set(BRIEF, { state: 'waiting_owner', questions: ['Q1'] });
    set(PLAN, { state: 'running', ended_at: null });
    return s;
  }

  it('agents_lists_steps_running_first_with_their_streams', async () => {
    const transcript = longFeed();
    await mount({
      engine_status: () => mixed(),
      step_feed: (a: Record<string, unknown>) => (a.step === PLAN ? transcript : a.step === BUILD ? stepFeed() : { ...stepFeed(), items: [] }),
    });
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '3', ctrlKey: true, bubbles: true }));
    await settle();
    const page = dom.getByTestId('screen-agents');
    expect(page.dataset.ready).toBe('true');
    const cards = dom.getAllByTestId('agents-step');
    expect(cards.map((c) => c.getAttribute('aria-label'))).toEqual([`Step ${PLAN}`, `Step ${BRIEF}`, `Step ${BUILD}`, `Step ${MERGE}`]);
    expect(cards.map((c) => c.dataset.state)).toEqual(['running', 'waiting_owner', 'done', 'done']);
    expect(cards[0]!.textContent).toContain('planner');
    expect(cards[0]!.textContent).toContain('claude-opus-5-5');
    expect(cards[1]!.textContent).toContain('on Q1');
    expect(cards[3]!.textContent).toContain('A mechanical step: no agent, no stream.');
    // Running and waiting steps show their streams; a finished one opens on its click.
    expect(within(cards[0]!).getByTestId('agents-stream')).toBeTruthy();
    expect(within(cards[1]!).getByTestId('agents-stream')).toBeTruthy();
    expect(within(cards[2]!).queryByTestId('agents-stream')).toBeNull();
    fireEvent.click(within(cards[2]!).getByTestId('agents-stream-toggle'));
    await settle();
    expect(within(cards[2]!).getByTestId('agents-stream').textContent).toContain('The greeting is in; running the gate.');
    // The stream renders like the feed: its items, Markdown and folded tool calls, with the feed's testids.
    const running = within(cards[0]!);
    expect(running.getAllByTestId('feed-item').length).toBeGreaterThan(10);
    expect(running.getAllByTestId('markdown').length).toBeGreaterThan(3);
    const pair = running.getAllByTestId('tool-fold').find((f) => f.textContent?.includes('2 tool calls: Bash ×2'))!;
    expect(running.queryByTestId('tool-lines')).toBeNull();
    fireEvent.click(pair);
    expect(running.getByTestId('tool-lines').children).toHaveLength(2);
    // Read only: no compose box, no terminal, no session header; the step arguments are listed step IDs.
    for (const gone of ['session-compose', 'session-send', 'session-terminal', 'session-header', 'session-none', 'screen-session']) expect(dom.queryByTestId(gone), gone).toBeNull();
    const asked = ipc.calls.filter((c) => c.cmd === 'step_feed').map((c) => c.args.step);
    expect(new Set(asked)).toEqual(new Set([PLAN, BRIEF, BUILD]));
  });

  it('loads an earlier page of a long stream', async () => {
    const older = { seq: 7, when: null, kind: 'said' as const, text: 'An older line of the build.' };
    await mount({ step_feed: (a: Record<string, unknown>) => (a.before ? { ...stepFeed(), items: [older], truncated: false } : { ...stepFeed(), truncated: true }) });
    useAppStore.setState({ screen: 'agents' });
    await settle();
    const card = dom.getAllByTestId('agents-step')[0]!;
    fireEvent.click(within(card).getByTestId('session-earlier'));
    await settle();
    expect(card.textContent).toContain('An older line of the build.');
    expect(ipc.calls.filter((c) => c.cmd === 'step_feed' && c.args.before !== undefined).map((c) => c.args)).toEqual([{ project: 'demo', step: BUILD, before: stepFeed().items[0]!.seq }]);
  });

  it('shows an empty state before the engine ran', async () => {
    await mount({ project_status: snapshot('project_status'), engine_status: () => engine('none') });
    useAppStore.setState({ screen: 'agents' });
    await settle();
    expect(dom.getByTestId('screen-agents').dataset.ready).toBe('true');
    expect(dom.getByTestId('screen-agents').textContent).toContain('No engine step yet');
  });
});

/** A generic specialist in the engine status: its ID, display name and area; the build step is its lane's. */
function withSpecialist(): EngineStatus {
  const s = engine('running');
  s.specialists = [{ id: 'sp-a', name: 'Ana', scope: 'the greeting texts' }];
  s.steps.find((x) => x.step === BUILD)!.agent!.specialist = 'sp-a';
  return s;
}

/** The project's language set to `lang`, as the Settings screen saves it. */
function inLanguage(lang: 'en' | 'pt-BR'): AppInfo {
  const info = snapshot<AppInfo>('app_info');
  return { ...info, settings: { ...info.settings, owner_language: lang } };
}

describe('specialist names', () => {
  it('agents_step_card_shows_specialist_display_name', async () => {
    await mount({ engine_status: () => withSpecialist(), app_info: inLanguage('pt-BR') });
    expect(dom.getByTestId('engine-step-who').textContent).toBe('Ana · pleno · the greeting texts · lane');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '3', ctrlKey: true, bubbles: true }));
    await settle();
    const card = dom.getAllByTestId('agents-step').find((c) => c.getAttribute('aria-label') === `Step ${BUILD}`)!;
    expect(within(card).getByTestId('agents-step-who').textContent).toBe('Ana · pleno · the greeting texts · lane');
    expect(card.textContent).toContain('G1-S2');
    cleanup(); reset(); resetEngine();
    await mount({ engine_status: () => withSpecialist(), app_info: inLanguage('en') });
    expect(dom.getByTestId('engine-step-who').textContent).toBe('Ana · mid-level · the greeting texts · lane');
  });

  it('agents_step_card_without_specialist_unchanged', async () => {
    await mount({ app_info: inLanguage('pt-BR') });
    expect(dom.getByTestId('engine-step-who').textContent).toBe('lane');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '3', ctrlKey: true, bubbles: true }));
    await settle();
    const card = dom.getAllByTestId('agents-step').find((c) => c.getAttribute('aria-label') === `Step ${BUILD}`)!;
    expect(within(card).getByTestId('agents-step-who').textContent).toBe('lane');
    // A specialist the config no longer lists falls back to the role too.
    cleanup(); reset(); resetEngine();
    const gone = withSpecialist();
    gone.specialists = [];
    await mount({ engine_status: () => gone });
    expect(dom.getByTestId('engine-step-who').textContent).toBe('lane');
  });

  it('needs_you_question_group_shows_name_asks', async () => {
    const q = (n: number, group: string) => ({ n, group, title: `T${n}`, question: `Question ${n}?`, context: '', options: [], default: null, blocks: [], source: null, answer: null, step: null });
    const asked = { questions: [q(1, 'sp-a'), q(2, 'plain-group')] } as unknown as AskList;
    await mount({ engine_status: () => withSpecialist(), questions: asked, app_info: inLanguage('pt-BR') });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.getAllByTestId('question-group').map((g) => g.textContent)).toEqual(['· Ana pergunta', '· plain-group']);
  });
});

/** The engine's snapshot with `sp-a`'s proof of G1-S2 queued for the machine, and G1-S3's waiting for a lease. */
function machineStatus(): StatusSnapshot {
  const s = snapshot<StatusSnapshot>('project_status', 'engine');
  return {
    ...s,
    proofs: [
      { slice: 'G1-S2', lease: '', machine: true, stopped: false },
      { slice: 'G1-S3', lease: "`@machine/display`, which G1-S2's lane holds", machine: false, stopped: false },
    ],
    machine: { jobs: [{ slice: 'G1-S2', specialists: ['sp-a'], since: '2026-11-21T09:40:00.123456Z' }], minutes: 12, display: true, night: '22:00-06:00' },
  };
}

describe('the machine', () => {
  it('needs_you_machine_card_shows_minutes_and_display_name', async () => {
    await mount({ project_status: machineStatus(), engine_status: () => withSpecialist(), app_info: { ...inLanguage('pt-BR'), caster_cli: '0.2.0' } });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.getByTestId('machine-headline').textContent).toBe('Ana precisa da tela por ~12 min. Liberar agora?');
    expect(dom.getByTestId('machine-otherwise').textContent).toBe('Senão espera a janela da noite, 22:00-06:00.');
    expect(dom.getByTestId('machine-only').textContent).toContain('Liberar solta só estes jobs');
    expect(dom.getByTestId('act-machine').textContent).toBe('Liberar…');
    // In English; and a specialist the engine does not name shows by its ID.
    cleanup(); reset(); resetEngine();
    await mount({ project_status: machineStatus(), engine_status: () => withSpecialist(), app_info: inLanguage('en') });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.getByTestId('machine-headline').textContent).toBe('Ana needs the screen for ~12 min. Release it now?');
    cleanup(); reset(); resetEngine();
    await mount({ project_status: machineStatus() });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.getByTestId('machine-headline').textContent).toBe('sp-a needs the screen for ~12 min. Release it now?');
  });

  it('release sends the jobs the card showed, through the owner dialog act', async () => {
    await mount({ project_status: machineStatus(), engine_status: () => withSpecialist() });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.getByTestId('act-machine').textContent).toBe('Release…');
    fireEvent.click(dom.getByTestId('act-machine'));
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'act_machine').map((c) => c.args)).toEqual([{ project: 'demo', jobs: 'G1-S2@2026-11-21T09:40:00.123456Z' }]);
    expect(acts.actResult.getState()?.text).toBe('Release the machine: cancelled, nothing was written.');
    // With owner acts off, no button: the card says why.
    cleanup(); reset(); resetEngine();
    await mount({ project_status: machineStatus(), app_info: offInfo() });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.queryByTestId('act-machine')).toBeNull();
    expect(dom.getByTestId('machine-off')).toBeTruthy();
  });

  it('agents and the engine panel show each proof due with what it waits for', async () => {
    await mount({ project_status: machineStatus() });
    expect(dom.getAllByTestId('engine-proof-why').map((w) => w.textContent)).toEqual([
      'waits for the machine: Release… on Needs you or the night window 22:00-06:00',
      "waits for @machine/display, which G1-S2's lane holds",
    ]);
    useAppStore.setState({ screen: 'agents' });
    await settle();
    expect(dom.getAllByTestId('agents-proof-why').map((w) => w.textContent)).toEqual([
      'waits for the machine: Release… on Needs you or the night window 22:00-06:00',
      "waits for @machine/display, which G1-S2's lane holds",
    ]);
    // Not queued yet, or waiting for nothing.
    cleanup(); reset(); resetEngine();
    const s = machineStatus();
    await mount({ project_status: { ...s, machine: null, proofs: [
      { slice: 'G1-S2', lease: '', machine: true, stopped: false },
      { slice: 'G1-S3', lease: '', machine: false, stopped: true },
      { slice: null, lease: '', machine: false, stopped: false },
    ] } });
    useAppStore.setState({ screen: 'agents' });
    await settle();
    expect(dom.getAllByTestId('agents-proof-why').map((w) => w.textContent)).toEqual([
      'waits for the machine: the engine queues it at its next tick',
      'waits for its specialist, which starts nothing now',
      'due: the engine starts it when it can',
    ]);
    expect(dom.getAllByTestId('agents-proof')[2]?.getAttribute('aria-label')).toBe('Proof of the night');
  });
});

describe('a project switch', () => {
  it('drops the last project engine: no screen shows its steps and no step_feed asks for them', async () => {
    const view = snapshot<ProjectsView>('projects_list');
    const demo = snapshot<StatusSnapshot>('project_status', 'engine');
    let lists: ProjectsView = view;
    let answer: (v: EngineStatus) => void = () => undefined;
    await mount({
      projects_list: () => lists,
      project_status: (a: Record<string, unknown>) => (a.project === 'demo' ? demo : { ...demo, card: { ...demo.card, engine: null } }),
      engine_status: (a: Record<string, unknown>) => (a.project === 'demo' ? engine('waiting') : new Promise<EngineStatus>((resolve) => { answer = resolve; })),
    });
    useAppStore.setState({ screen: 'agents' });
    await settle();
    expect(dom.getAllByTestId('agents-step').length).toBeGreaterThan(0);
    const demoFeeds = ipc.calls.filter((c) => c.cmd === 'step_feed').length;
    expect(demoFeeds).toBeGreaterThan(0);

    // The owner opens another project; its engine is still being read.
    lists = { ...view, focused: 'other' };
    ipc.emit('mode:changed', { mode: 'project', project: 'other', setup: null, note: '' });
    await settle();
    expect(useAppStore.getState().view?.focused).toBe('other');
    for (const screen of ['project', 'agents', 'needs'] as const) {
      useAppStore.setState({ screen });
      await settle();
      expect(dom.queryAllByTestId('engine-step'), screen).toHaveLength(0);
      expect(dom.queryAllByTestId('agents-step'), screen).toHaveLength(0);
      expect(dom.queryByTestId('needs-step'), screen).toBeNull();
    }
    // One read of the other engine at a time, however many screens asked for it meanwhile.
    expect(ipc.calls.filter((c) => c.cmd === 'engine_status' && c.args.project === 'other')).toHaveLength(1);
    // The last project's steps are never asked for again, under any project.
    expect(ipc.calls.filter((c) => c.cmd === 'step_feed')).toHaveLength(demoFeeds);

    answer(engine('none'));
    await settle();
    useAppStore.setState({ screen: 'agents' });
    await settle();
    expect(dom.getByTestId('screen-agents').textContent).toContain('No engine step yet');
    expect(ipc.calls.filter((c) => c.cmd === 'step_feed')).toHaveLength(demoFeeds);
  });
});

describe('Needs you', () => {
  it('offers Send answers… when a step waits, and says why when owner acts are off', async () => {
    await mount({ engine_status: () => engine('waiting') });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    const step = dom.getByTestId('needs-step');
    expect(step.textContent).toContain('Build');
    expect(step.textContent).toContain('waits on Q1');
    const send = dom.getByTestId('act-release');
    expect(send.textContent).toBe('Send answers…');
    expect(dom.queryByText('Release…')).toBeNull();
    fireEvent.click(send);
    await settle();
    expect(ipc.calls.filter((c) => c.cmd === 'act_release')).toEqual([{ cmd: 'act_release', args: { project: 'demo' } }]);
    cleanup(); reset(); resetEngine();
    await mount({ engine_status: () => engine('waiting'), app_info: offInfo() });
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.queryByTestId('act-release')).toBeNull();
    expect(dom.getByTestId('release-off').textContent).toBe('Owner acts are off');
    expect(dom.getByTestId('release-off').title).toBe('this window was not started by you');
    cleanup(); reset(); resetEngine();
    await mount();
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.queryByTestId('needs-step')).toBeNull();
    expect(dom.queryByTestId('act-release')).toBeNull();
  });
});

describe('crash reports', () => {
  it('a_screen_crash_is_written_to_app_log', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    let broken = false;
    await mount({ engine_status: () => (broken ? { ...engine('running'), steps: 42 } : engine('running')) });
    broken = true;
    useAppStore.setState({ screen: 'agents' });
    await settle();
    expect(dom.getByTestId('error-panel')).toBeTruthy();
    const sent = ipc.calls.filter((c) => c.cmd === 'frontend_error');
    expect(sent).toHaveLength(1);
    const report = sent[0]!.args as Record<string, string>;
    expect(Object.keys(report).sort()).toEqual(['components', 'message', 'name', 'screen', 'stack']);
    expect(report.screen).toBe('agents');
    expect(report.name).toBe('TypeError');
    expect(report.message).toMatch(/map/);
    expect(report.components).toContain('Agents');
    for (const [key, max] of [['screen', 40], ['name', 200], ['message', 2000], ['stack', 8000], ['components', 8000]] as const) expect(report[key]!.length, key).toBeLessThanOrEqual(max);
    // The rest of the app stays: another screen renders.
    useAppStore.setState({ screen: 'needs' });
    await settle();
    expect(dom.getByTestId('screen-needs')).toBeTruthy();
    expect(ipc.calls.filter((c) => c.cmd === 'frontend_error')).toHaveLength(1);
  });
});
