import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { PlanDiff } from '../src/components/PlanDiff';
import { SetupFlow } from '../src/components/SetupFlow';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { reset, useAppStore } from '../src/lib/stores/app';
import type { AdoptView, AppInfo, PlanView } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

beforeEach(() => reset());
afterEach(() => cleanup());

describe('adoption plans', () => {
  it('adopt_plan_renders_text_only', () => {
    const hostile = ['<script>window.pwned = true</script>', '<img src=x onerror=alert(1)>', 'javascript:alert(1)'];
    const plan: PlanView = { step: 'init', preset: 'generic', chained: [], lfs: false, hidden_lines: 0, summary: 'creates 1 file', verify: null, bootstrap: false, files: [{ path: '<img src=x onerror=alert(1)>', action: 'create', hidden_lines: 0, lines: hostile.map((text, i) => ({ kind: i === 0 ? 'add' : i === 1 ? 'del' : 'ctx', text })) }] };
    const { container, unmount } = render(<PlanDiff plan={plan}/>);
    const root = container.querySelector('[data-testid="adopt-plan"]')!;
    expect(root.textContent).toContain(hostile[0]);
    expect(root.textContent).toContain(hostile[1]);
    expect(root.textContent).toContain(hostile[2]);
    expect(root.querySelectorAll('script, img, iframe, a')).toHaveLength(0);
    expect((window as unknown as { pwned?: boolean }).pwned).toBeUndefined();
    unmount();
  });
});

// The E5a steps of the setup flow (docs/design/engine.md §10): the gate command on Adopt, Commit and Private origin.
// The views are the Rust snapshots of `tests/adopt.rs` and `tests/launcher.rs`.
const BOOTSTRAP = 'echo "caster: bootstrap gate, no build yet; set gate.verify in caster.toml"';

/** Init's plan as the launcher's snapshot reads it, with the bootstrap gate command of the generic preset. */
function initPlan(verify = BOOTSTRAP): AdoptView {
  const v = snapshot<AdoptView>('setup_adopt', 'launcher');
  return { ...v, plan: { ...v.plan!, verify, bootstrap: verify === BOOTSTRAP } };
}

const commitPlan = () => snapshot<AdoptView>('commit_plan', 'adopt');
const committed = () => snapshot<AdoptView>('commit_done', 'adopt');
const originDone = () => snapshot<AdoptView>('origin_done', 'adopt');
/** The checks passed and the project is listed; the commit is still to come. */
function listed(): AdoptView {
  const v = commitPlan();
  return { ...v, current: 'checks', commit: null, steps: v.steps.map((s) => (s.step === 'commit' ? { ...s, note: '' } : s)) };
}
/** Committed, and the folder has no remote yet. */
function noRemote(): AdoptView {
  const v = committed();
  return { ...v, origin: { remote: 'origin', url: null }, steps: v.steps.map((s) => (s.step === 'origin' ? { ...s, note: '' } : s)) };
}

let ipc: TestIpc;
function show(view: AdoptView, over: Record<string, unknown> = {}) {
  ipc = snapshotIpc(over);
  setIpc(ipc);
  render(<SetupFlow view={view}/>);
}
const primary = () => screen.getByTestId('setup-primary') as HTMLButtonElement;
const args = (cmd: string) => ipc.calls.filter((c) => c.cmd === cmd).map((c) => c.args);

describe('setup flow: gate command, commit and origin', () => {
  it('shows the gate command in a field, notes the bootstrap, and reads the plan again on Enter', async () => {
    show(initPlan(), { adopt_plan: initPlan('cargo test --workspace'), adopt_apply: initPlan('cargo test --workspace') });
    const field = screen.getByTestId('setup-verify') as HTMLInputElement;
    expect(field.value).toBe(BOOTSTRAP);
    expect(field.maxLength).toBe(1000);
    expect(screen.getByTestId('setup-bootstrap').textContent).toContain('A bootstrap gate');
    // Typing alone reads nothing; Enter reads init's plan again with the owner's command.
    fireEvent.change(field, { target: { value: '  cargo test --workspace ' } });
    expect(args('adopt_plan')).toEqual([]);
    fireEvent.keyDown(field, { key: 'Enter' });
    await settle();
    expect(args('adopt_plan')).toEqual([{ step: 'init', lang: 'en', verify: 'cargo test --workspace' }]);
    expect((screen.getByTestId('setup-verify') as HTMLInputElement).value).toBe('cargo test --workspace');
    expect(screen.queryByTestId('setup-bootstrap')).toBeNull();
    // Blur with the plan's own command reads nothing again; Apply… sends no edit.
    fireEvent.blur(screen.getByTestId('setup-verify'));
    await settle();
    expect(args('adopt_plan')).toHaveLength(1);
    fireEvent.click(primary());
    await settle();
    expect(args('adopt_apply')).toEqual([{ step: 'init', lang: 'en', verify: undefined, origin: undefined }]);
  });

  it('applies an unread edit with the gate command, and an empty field reads nothing', async () => {
    show(initPlan(), { adopt_apply: initPlan('make check') });
    const field = screen.getByTestId('setup-verify') as HTMLInputElement;
    fireEvent.change(field, { target: { value: '   ' } });
    fireEvent.blur(field);
    await settle();
    expect(args('adopt_plan')).toEqual([]);
    fireEvent.change(field, { target: { value: 'make check' } });
    fireEvent.click(primary());
    await settle();
    expect(args('adopt_apply')).toEqual([{ step: 'init', lang: 'en', verify: 'make check', origin: undefined }]);
  });

  it('continues from the checks to the commit plan, and Commit… applies it', async () => {
    show(listed(), { adopt_plan: commitPlan(), adopt_apply: committed() });
    expect(primary().textContent?.trim()).toBe('Continue');
    expect(screen.getByTestId('setup-checks-again')).toBeTruthy();
    fireEvent.click(primary());
    await settle();
    expect(args('adopt_plan')).toEqual([{ step: 'commit', lang: 'en', verify: undefined }]);
    expect(screen.getByTestId('setup-step-commit')).toBeTruthy();
    const panel = screen.getByTestId('setup-commit');
    expect(panel.textContent).toContain('Adopt caster (generic preset)');
    expect(panel.textContent).toContain('on main');
    for (const p of ['caster.toml', 'AGENTS.md', '.caster/hooks/pre-commit']) expect(panel.textContent).toContain(p);
    expect(primary().textContent?.trim()).toBe('Commit…');
    fireEvent.click(primary());
    await settle();
    expect(args('adopt_apply')).toEqual([{ step: 'commit', lang: 'en', verify: undefined, origin: undefined }]);
    // Committed: the Private origin step, whose remote exists, offers Attest… and Skip.
    expect(screen.getByTestId('setup-step-origin')).toBeTruthy();
    expect(primary().textContent?.trim()).toBe('Attest…');
    expect(screen.getByTestId('setup-origin-url').textContent).toContain('[scratch]/origin.git');
    expect(screen.queryByTestId('setup-origin')).toBeNull();
  });

  it('adds the typed origin, then opens the project; Skip opens it without one', async () => {
    show(noRemote(), { adopt_apply: originDone(), setup_open: { mode: 'project', project: 'demo', setup: null, note: '' } });
    const field = screen.getByTestId('setup-origin') as HTMLInputElement;
    expect(field.maxLength).toBe(300);
    expect(primary().textContent?.trim()).toBe('Add origin…');
    expect(primary().disabled).toBe(true);
    expect((screen.getByTestId('setup-skip') as HTMLButtonElement).disabled).toBe(false);
    fireEvent.change(field, { target: { value: ' https://example.invalid/acme/acme.git ' } });
    expect(primary().disabled).toBe(false);
    fireEvent.click(primary());
    await settle();
    expect(args('adopt_apply')).toEqual([{ step: 'origin', lang: 'en', verify: undefined, origin: 'https://example.invalid/acme/acme.git' }]);
    expect(screen.getByTestId('setup-origin-url').textContent).toContain('https://example.invalid/acme/acme.git');
    expect(screen.queryByTestId('setup-skip')).toBeNull();
    expect(primary().textContent?.trim()).toBe('Open project');
    fireEvent.click(primary());
    await settle();
    expect(args('setup_open')).toEqual([{}]);
    cleanup();
    show(noRemote(), { setup_open: { mode: 'project', project: 'demo', setup: null, note: '' } });
    fireEvent.click(screen.getByTestId('setup-skip'));
    await settle();
    expect(args('setup_open')).toEqual([{}]);
    expect(args('adopt_apply')).toEqual([]);
  });

  it('with owner acts off, Commit…, Add origin… and Attest… are off and say why', () => {
    const info = snapshot<AppInfo>('app_info');
    useAppStore.setState({ info: { ...info, owner: { ...info.owner, acts: false, reasons: ['the CLI is 0.1.0, the app 0.2.0'] } } });
    for (const view of [commitPlan(), noRemote(), committed()]) {
      show(view);
      expect(primary().disabled, view.current ?? '').toBe(true);
      expect(primary().title).toBe('Owner buttons are off: the CLI is 0.1.0, the app 0.2.0');
      expect(document.body.textContent).toContain('Owner buttons are off:');
      expect(args('adopt_apply')).toEqual([]);
      cleanup();
    }
  });
});
