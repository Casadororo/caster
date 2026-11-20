import { useState } from 'react';
import type { AdoptStep, AdoptStepKind, AdoptView, OwnerLanguage, PlanView } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { showMode, useAppStore } from '../lib/stores/app';
import { Banner } from './ds/Banner';
import { Button } from './ds/Button';
import { Icon } from './ds/Icon';
import { Logo } from './Mark';
import { PlanDiff } from './PlanDiff';
import { ChecksList } from './ChecksList';

const STEPS: { kind: AdoptStepKind | 'folder' | 'commit' | 'private'; label: string }[] = [
  { kind: 'folder', label: 'Folder' },
  { kind: 'git', label: 'Git' },
  { kind: 'init', label: 'Adopt' },
  { kind: 'setup', label: 'Set up on this machine' },
  { kind: 'checks', label: 'Check' },
  { kind: 'commit', label: 'Commit the adoption' },
  { kind: 'private', label: 'Private origin (optional)' },
];

function errorText(e: unknown): string {
  return e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
}

function PlanSummary({ plan }: { plan: PlanView }) {
  const creates = plan.files.filter((f) => f.action === 'create').length;
  const changes = plan.files.filter((f) => f.action !== 'create' && f.action !== 'gitconfig').length;
  const configs = plan.files.filter((f) => f.action === 'gitconfig').length;
  return <div className="box diff"><div className="diff-h"><b>What changes</b><span className="t3" style={{ fontSize: 12 }}>{plan.files.length} changes · one transaction</span><span className="dstat"><span className="a">+{creates} new</span><span className="m">~{changes} edited</span><span className="c">{configs} git config</span></span></div>
    {plan.files.map((file) => {
      const op = file.action === 'create' ? 'create' : file.action === 'gitconfig' ? 'config' : 'change';
      const fill = Math.min(5, Math.max(1, Math.ceil(file.lines.length / 5)));
      return <div className={`drow ${op}`} key={`${file.path}:${file.action}`}><span className="dop">{op === 'create' ? 'New' : op === 'config' ? 'Git' : 'Edit'}</span><span className="dpath">{file.path}</span><span className="dln">{op === 'config' ? '1 value' : `${file.lines.length} lines`}</span><span className="dbars">{Array.from({ length: 5 }, (_, i) => <i className={i < fill ? 'f' : ''} key={i}/>)}</span></div>;
    })}
  </div>;
}

export function SetupFlow({ view: initial }: { view: AdoptView }) {
  const [local, setLocal] = useState<{ base: AdoptView; view: AdoptView } | null>(null);
  const view = local?.base === initial ? local.view : initial;
  const [picked, setPicked] = useState<OwnerLanguage | null>(null);
  const lang = picked ?? view.lang;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [showDiff, setShowDiff] = useState(false);
  const info = useAppStore((s) => s.info);
  const current = view.current ?? 'git';
  const stepOf = (kind: AdoptStepKind): AdoptStep | undefined => view.steps.find((s) => s.step === kind);
  const here = stepOf(current);
  const failed = here ? ['failed', 'refused'].includes(here.state) && (current !== 'checks' || Boolean(here.result?.error)) : false;
  const failingChecks = (view.checks?.checks ?? []).filter((c) => c.check.status === 'fail');
  const failing = failingChecks.length;
  const later = failingChecks.filter((c) => !c.button).length;
  const nested = (stepOf('git')?.note ?? '').includes('inside the repository at');
  const planFor = view.plan && view.plan.step === current ? view.plan : null;
  const done = (kind: AdoptStepKind | 'folder') => kind === 'folder' || ['done', 'skipped'].includes(stepOf(kind)?.state ?? '');
  const currentIndex = STEPS.findIndex((s) => s.kind === current);

  async function run(f: () => Promise<AdoptView>): Promise<void> {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      const next = await f();
      if (next.current !== view.current) setShowDiff(false);
      setLocal({ base: initial, view: next });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  const initialise = () => run(() => api.adoptApply('git', lang));
  const readInit = (language: OwnerLanguage = lang) => run(() => api.adoptPlan('init', language));
  const applyInit = () => run(() => api.adoptApply('init', lang));
  const readSetup = () => run(() => api.adoptPlan('setup', lang));
  const applySetup = () => run(() => api.adoptApply('setup', lang));
  const checksAgain = () => run(api.setupChecks);
  const fix = (check: string) => run(() => api.setupFix(check));

  async function openProject() {
    if (busy) return;
    setBusy(true);
    try { await showMode(await api.setupOpen()); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  }

  async function back() {
    if (busy) return;
    try { await api.adoptClose(); await showMode(await api.appMode()); } catch (e) { setError(errorText(e)); }
  }

  function tryAgain() {
    if (current === 'git') void initialise();
    else if (current === 'init') void readInit();
    else if (current === 'setup') void readSetup();
    else void checksAgain();
  }

  function primary() {
    if (failed) return <Button primary data-testid="setup-primary" onClick={tryAgain} disabled={busy}>Try again</Button>;
    if (current === 'git') return <Button primary data-testid="setup-primary" onClick={() => void initialise()} disabled={busy}>Initialise git…</Button>;
    if (current === 'init') return planFor ? <Button primary data-testid="setup-primary" onClick={() => void applyInit()} disabled={busy}>Apply…</Button> : <Button primary data-testid="setup-primary" onClick={() => void readInit()} disabled={busy}>Read the plan</Button>;
    if (current === 'setup') return planFor ? <Button primary data-testid="setup-primary" onClick={() => void applySetup()} disabled={busy}>Run setup…</Button> : <Button primary data-testid="setup-primary" onClick={() => void readSetup()} disabled={busy}>Read the plan</Button>;
    return view.ready ? <Button primary data-testid="setup-primary" onClick={() => void openProject()} disabled={busy}>Open project</Button> : <Button primary data-testid="setup-primary" onClick={() => void checksAgain()} disabled={busy}>Run checks again</Button>;
  }

  const title = current === 'git' ? 'Initialise a git repository' : current === 'init' ? `Adopt ${view.folder?.name} as a caster project` : current === 'setup' ? 'Set up on this machine' : 'Check the project';
  return <div className="setup" data-testid="setup-flow">
    {info && !info.owner.acts && <Banner icon="lock" acts><b>Owner buttons are off:</b> {info.owner.reasons.join(' · ')}</Banner>}
    <header className="su-top"><Button ghost small data-testid="setup-back" onClick={() => void back()} disabled={busy}><Icon name="arrowl" size={14}/>Back to projects</Button><span className="vsep"/><Logo size={20}/><b>Set up {view.folder?.name}</b><code style={{ fontSize: 11 }}>{view.folder?.shown}</code><span className="sp"/><span className="t3" style={{ fontSize: 12 }}>Step {currentIndex + 1} of {STEPS.length}</span></header>
    <div className="su-body"><div className="su-grid"><aside><div className="lbl" style={{ margin: '6px 0 16px' }}>Setup</div><ol className="su-steps">{STEPS.map((s, i) => {
      const state = s.kind === current ? 'current' : (s.kind === 'folder' || s.kind === 'git' || s.kind === 'init' || s.kind === 'setup' || s.kind === 'checks') && done(s.kind) ? 'done' : 'todo';
      return <li className={`su-step ${state}`} aria-current={s.kind === current ? 'step' : undefined} key={s.kind}><span className="su-node">{state === 'done' ? <Icon name="check" size={12}/> : i + 1}</span><div><div className="su-sn">{s.label}</div><div className="su-sd">{(s.kind === 'git' || s.kind === 'init' || s.kind === 'setup' || s.kind === 'checks') ? stepOf(s.kind)?.note : s.kind === 'folder' ? view.folder?.shown : 'Available with the E5 adoption flow'}</div></div></li>;
    })}</ol></aside>
      <section className="su-main"><div className="su-card" data-testid={`setup-step-${current}`}><div className="kick">Step {currentIndex + 1} · {STEPS[currentIndex]?.label}</div><h1>{title}</h1>
        {view.busy && <p role="status">{view.busy}</p>}
        {here?.result?.error && <div role="alert" data-testid="setup-error" className="setup-error"><p>{here.result.note}</p><p>{here.result.error.code}: {here.result.error.message}</p>{here.result.error.remediation?.command && <p>In a terminal: <code>{here.result.error.remediation.command}</code></p>}</div>}
        {failed && !here?.result?.error && here?.note && <p className="setup-error" role="alert" data-testid="setup-error">{here.note}</p>}
        {error && <p className="setup-error" role="alert" data-testid="setup-error">{error}</p>}
        {current === 'git' && <p className="su-lead" data-testid={nested ? 'setup-git-note' : undefined}>{nested ? `${view.folder?.name ?? 'This folder'}: ${stepOf('git')?.note ?? ''}.` : `${view.folder?.name} is not a git repository yet. caster keeps its rules in the repository.`}</p>}
        {current === 'init' && <>
          {planFor && <p className="su-lead" data-testid="setup-summary"><code>caster init</code> {planFor.summary}{planFor.preset && `, with the ${planFor.preset} preset`}; one transaction, all or nothing.</p>}
          <div className="su-opts"><div className="field"><label>Preset</label><div className="ro"><Icon name="cpu" size={13}/>{planFor?.preset ?? 'generic'}</div></div><div className="field"><label htmlFor="setup-lang">Owner language</label><select id="setup-lang" className="sel" value={lang} onChange={(e) => { const value = e.target.value as OwnerLanguage; setPicked(value); void readInit(value); }} disabled={busy}><option value="en">English</option><option value="pt-BR">Português (Brasil)</option></select></div></div>
          {planFor && <PlanSummary plan={planFor}/>} 
        </>}
        {current === 'setup' && <>
          {planFor && <p className="su-lead" data-testid="setup-summary"><code>caster setup</code> {planFor.summary}: it lists the project in your user config and installs the caster plugin for it.</p>}
          {stepOf('init')?.state === 'done' && stepOf('init')?.result?.txn && <Button data-testid="setup-undo" onClick={() => void run(api.adoptUndo)} disabled={busy}>Undo init…</Button>}
        </>}
        {current === 'checks' && <>
          {view.checks && <p className="su-lead" data-testid="setup-summary">{failing === 0 ? 'No check fails.' : view.ready ? `${failing} ${failing === 1 ? 'check fails' : 'checks fail'}. The project can open now.` : `${failing} ${failing === 1 ? 'check fails' : 'checks fail'}: fix it, then run the checks again.`}</p>}
          <ChecksList checks={view.checks} busy={busy} onfix={(check) => void fix(check)} later={view.ready}/>
          {view.ready && later > 0 && <p className="t3" data-testid="setup-later">{later === 1 ? 'One failing check has' : `${later} failing checks have`} no button here: the orchestrator or a terminal handles {later === 1 ? 'it' : 'them'} once the project is open.</p>}
        </>}
        {planFor && (current === 'init' || current === 'setup') && <><Button ghost small data-testid="setup-diff" aria-expanded={showDiff} onClick={() => setShowDiff(!showDiff)}>{showDiff ? 'Hide' : 'Show'} what changes ({planFor.files.length} {planFor.files.length === 1 ? 'file' : 'files'})</Button>{showDiff && <PlanDiff plan={planFor}/>}</>}
        <div className="su-foot"><span className="note2"><Icon name="shield" size={14}/>All or nothing. Nothing is written until you confirm.</span>{current === 'checks' && view.ready && <Button data-testid="setup-checks-again" onClick={() => void checksAgain()} disabled={busy}>Run checks again</Button>}{primary()}</div>
      </div></section>
    </div></div>
  </div>;
}
