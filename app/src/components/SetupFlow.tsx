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

const STEPS: { kind: AdoptStepKind | 'folder'; label: string }[] = [
  { kind: 'folder', label: 'Folder' },
  { kind: 'git', label: 'Git' },
  { kind: 'init', label: 'Adopt' },
  { kind: 'setup', label: 'Set up on this machine' },
  { kind: 'checks', label: 'Check' },
  { kind: 'commit', label: 'Commit' },
  { kind: 'origin', label: 'Private origin' },
];

/** The gate command field's cap, as Rust's `GateCommand::MAX`; the address field's, as `RemoteAddress::MAX`. */
const VERIFY_MAX = 1000;
const ORIGIN_MAX = 300;

function errorText(e: unknown): string {
  return e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
}

function PlanSummary({ plan }: { plan: PlanView }) {
  const creates = plan.files.filter((f) => f.action === 'create').length;
  const changes = plan.files.filter((f) => f.action !== 'create' && f.action !== 'gitconfig').length;
  const configs = plan.files.filter((f) => f.action === 'gitconfig').length;
  return <div className="box diff"><div className="diff-h"><b>What changes</b><span className="t3 fs-12">{plan.files.length} changes · one transaction</span><span className="dstat"><span className="a">+{creates} new</span><span className="m">~{changes} edited</span><span className="c">{configs} git config</span></span></div>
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
  /** The owner's edit of the gate command, until init's plan is read again with it. */
  const [verifyDraft, setVerifyDraft] = useState<string | null>(null);
  const [address, setAddress] = useState('');
  const info = useAppStore((s) => s.info);
  const actsOff = info ? !info.owner.acts : false;
  const offWhy = actsOff ? `Owner buttons are off: ${info?.owner.reasons.join(' · ') ?? ''}` : undefined;
  const current = view.current ?? 'git';
  const stepOf = (kind: AdoptStepKind): AdoptStep | undefined => view.steps.find((s) => s.step === kind);
  const here = stepOf(current);
  const failed = here ? ['failed', 'refused'].includes(here.state) && current !== 'origin' && (current !== 'checks' || Boolean(here.result?.error)) : false;
  const failingChecks = (view.checks?.checks ?? []).filter((c) => c.check.status === 'fail');
  const failing = failingChecks.length;
  const later = failingChecks.filter((c) => !c.button).length;
  const nested = (stepOf('git')?.note ?? '').includes('inside the repository at');
  const planFor = view.plan && view.plan.step === current ? view.plan : null;
  // Ready implies listed; a view that only says ready (a project's own flow) is listed too.
  const listed = view.listed || view.ready;
  const verifyShown = planFor?.verify ?? '';
  const verifyText = verifyDraft ?? verifyShown;
  const verifyEdited = verifyDraft !== null && verifyDraft.trim() !== '' && verifyDraft.trim() !== verifyShown;
  const originDone = ['done', 'skipped'].includes(stepOf('origin')?.state ?? '');
  const done = (kind: AdoptStepKind | 'folder') => kind === 'folder' || ['done', 'skipped'].includes(stepOf(kind)?.state ?? '');
  const currentIndex = STEPS.findIndex((s) => s.kind === current);

  async function run(f: () => Promise<AdoptView>): Promise<void> {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      const next = await f();
      if (next.current !== view.current) setShowDiff(false);
      setVerifyDraft(null);
      setLocal({ base: initial, view: next });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  const initialise = () => run(() => api.adoptApply('git', lang));
  const readInit = (language: OwnerLanguage = lang) => run(() => api.adoptPlan('init', language));
  /** An edited gate command reads init's plan again; Apply… then runs init with it. */
  const readVerify = () => { if (verifyEdited) void run(() => api.adoptPlan('init', lang, verifyText.trim())); };
  const applyInit = () => run(() => api.adoptApply('init', lang, verifyEdited ? verifyText.trim() : undefined));
  const readSetup = () => run(() => api.adoptPlan('setup', lang));
  const applySetup = () => run(() => api.adoptApply('setup', lang));
  const checksAgain = () => run(api.setupChecks);
  const readCommit = () => run(() => api.adoptPlan('commit', lang));
  const applyCommit = () => run(() => api.adoptApply('commit', lang));
  const applyOrigin = () => run(() => api.adoptApply('origin', lang, undefined, view.origin?.url ? undefined : address.trim()));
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
    else if (current === 'commit') void readCommit();
    else void checksAgain();
  }

  function primary() {
    if (failed) return <Button primary data-testid="setup-primary" onClick={tryAgain} disabled={busy}>Try again</Button>;
    if (current === 'git') return <Button primary data-testid="setup-primary" onClick={() => void initialise()} disabled={busy}>Initialise git…</Button>;
    if (current === 'init') return planFor ? <Button primary data-testid="setup-primary" onClick={() => void applyInit()} disabled={busy}>Apply…</Button> : <Button primary data-testid="setup-primary" onClick={() => void readInit()} disabled={busy}>Read the plan</Button>;
    if (current === 'setup') return planFor ? <Button primary data-testid="setup-primary" onClick={() => void applySetup()} disabled={busy}>Run setup…</Button> : <Button primary data-testid="setup-primary" onClick={() => void readSetup()} disabled={busy}>Read the plan</Button>;
    if (current === 'commit') return view.commit ? <Button primary data-testid="setup-primary" onClick={() => void applyCommit()} disabled={busy || actsOff} title={offWhy}>Commit…</Button> : <Button primary data-testid="setup-primary" onClick={() => void readCommit()} disabled={busy}>Read the plan</Button>;
    if (current === 'origin') {
      if (originDone) return <Button primary data-testid="setup-primary" onClick={() => void openProject()} disabled={busy}>Open project</Button>;
      if (view.origin?.url) return <Button primary data-testid="setup-primary" onClick={() => void applyOrigin()} disabled={busy || actsOff} title={offWhy}>Attest…</Button>;
      return <Button primary data-testid="setup-primary" onClick={() => void applyOrigin()} disabled={busy || actsOff || address.trim() === ''} title={offWhy}>Add origin…</Button>;
    }
    if (view.ready) return <Button primary data-testid="setup-primary" onClick={() => void openProject()} disabled={busy}>Open project</Button>;
    return listed ? <Button primary data-testid="setup-primary" onClick={() => void readCommit()} disabled={busy}>Continue</Button> : <Button primary data-testid="setup-primary" onClick={() => void checksAgain()} disabled={busy}>Run checks again</Button>;
  }

  const title = current === 'git' ? 'Initialise a git repository' : current === 'init' ? `Adopt ${view.folder?.name} as a caster project` : current === 'setup' ? 'Set up on this machine' : current === 'commit' ? 'Commit the adoption' : current === 'origin' ? 'Private origin' : 'Check the project';
  return <div className="setup" data-testid="setup-flow">
    {info && !info.owner.acts && <Banner icon="lock" acts><b>Owner buttons are off:</b> {info.owner.reasons.join(' · ')}</Banner>}
    <header className="su-top"><Button ghost small data-testid="setup-back" onClick={() => void back()} disabled={busy}><Icon name="arrowl" size={14}/>Back to projects</Button><span className="vsep"/><Logo size={20}/><b>Set up {view.folder?.name}</b><code className="fs-11">{view.folder?.shown}</code><span className="sp"/><span className="t3 fs-12">Step {currentIndex + 1} of {STEPS.length}</span></header>
    <div className="su-body"><div className="su-grid"><aside><div className="lbl setup-label">Setup</div><ol className="su-steps">{STEPS.map((s, i) => {
      const state = s.kind === current ? 'current' : done(s.kind) ? 'done' : 'todo';
      return <li className={`su-step ${state}`} aria-current={s.kind === current ? 'step' : undefined} key={s.kind}><span className="su-node">{state === 'done' ? <Icon name="check" size={12}/> : i + 1}</span><div><div className="su-sn">{s.label}</div><div className="su-sd">{s.kind === 'folder' ? view.folder?.shown : stepOf(s.kind)?.note}</div></div></li>;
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
          {planFor && <div className="field su-field"><label htmlFor="setup-verify">Gate command</label><input id="setup-verify" data-testid="setup-verify" className="inp mono" type="text" spellCheck={false} autoComplete="off" maxLength={VERIFY_MAX} value={verifyText} onChange={(e) => setVerifyDraft(e.target.value)} onBlur={readVerify} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); readVerify(); } }} disabled={busy}/>
            <p className="t3 fs-12" data-testid={planFor.bootstrap && !verifyEdited ? 'setup-bootstrap' : 'setup-verify-note'}>{planFor.bootstrap && !verifyEdited ? 'A bootstrap gate: it passes until you set your build and test command here, or later as gate.verify in caster.toml.' : verifyEdited ? 'Press Enter to read the plan again with this command.' : 'The pre-commit gate runs this command before every commit.'}</p></div>}
          {planFor && <PlanSummary plan={planFor}/>} 
        </>}
        {current === 'setup' && <>
          {planFor && <p className="su-lead" data-testid="setup-summary"><code>caster setup</code> {planFor.summary}: it lists the project in your user config and installs the caster plugin for it.</p>}
          {stepOf('init')?.state === 'done' && stepOf('init')?.result?.txn && <Button data-testid="setup-undo" onClick={() => void run(api.adoptUndo)} disabled={busy}>Undo init…</Button>}
        </>}
        {current === 'checks' && <>
          {view.checks && <p className="su-lead" data-testid="setup-summary">{failing === 0 ? 'No check fails.' : listed ? `${failing} ${failing === 1 ? 'check fails' : 'checks fail'}. ${view.ready ? 'The project can open now.' : 'The adoption can be committed now.'}` : `${failing} ${failing === 1 ? 'check fails' : 'checks fail'}: fix it, then run the checks again.`}</p>}
          <ChecksList checks={view.checks} busy={busy} onfix={(check) => void fix(check)} later={listed}/>
          {listed && later > 0 && <p className="t3" data-testid="setup-later">{later === 1 ? 'One failing check has' : `${later} failing checks have`} no button here: the orchestrator or a terminal handles {later === 1 ? 'it' : 'them'} once the project is open.</p>}
        </>}
        {current === 'commit' && <>
          <p className="su-lead"><code>caster adopt commit</code> makes one commit of the files init wrote, on the integration branch, through the pre-commit gate. Open project waits for it.</p>
          {view.commit && <div className="box su-commit" data-testid="setup-commit"><div className="diff-h"><b>{view.commit.subject}</b><span className="t3 fs-12">on {view.commit.branch}{view.commit.sha ? ` · ${view.commit.sha}` : ''}</span></div>{view.commit.paths.map((p) => <div className="drow create" key={p}><span className="dop">Add</span><span className="dpath">{p}</span></div>)}</div>}
        </>}
        {current === 'origin' && <>
          <p className="su-lead">Optional. The private remote caster may push to: <code>git remote add</code>, then Attest… records that it is private. Nothing is pushed here.</p>
          {view.origin?.url ? <div className="field su-field"><label>Remote {view.origin.remote}</label><div className="ro" data-testid="setup-origin-url"><Icon name="lock" size={13}/>{view.origin.url}</div></div>
            : <div className="field su-field"><label htmlFor="setup-origin">Address of the private remote {view.origin?.remote ?? 'origin'}</label><input id="setup-origin" data-testid="setup-origin" className="inp mono" type="text" spellCheck={false} autoComplete="off" maxLength={ORIGIN_MAX} placeholder="https://host/owner/repo.git" value={address} onChange={(e) => setAddress(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter' && address.trim() !== '' && !actsOff) { e.preventDefault(); void applyOrigin(); } }} disabled={busy || originDone}/></div>}
          {here?.note && <p className="t3" data-testid="setup-origin-note">{here.note}</p>}
        </>}
        {planFor && (current === 'init' || current === 'setup') && <><Button ghost small data-testid="setup-diff" aria-expanded={showDiff} onClick={() => setShowDiff(!showDiff)}>{showDiff ? 'Hide' : 'Show'} what changes ({planFor.files.length} {planFor.files.length === 1 ? 'file' : 'files'})</Button>{showDiff && <PlanDiff plan={planFor}/>}</>}
        <div className="su-foot"><span className="note2"><Icon name="shield" size={14}/>All or nothing. Nothing is written until you confirm.</span>{current === 'checks' && listed && <Button data-testid="setup-checks-again" onClick={() => void checksAgain()} disabled={busy}>Run checks again</Button>}{current === 'origin' && !originDone && <Button data-testid="setup-skip" onClick={() => void openProject()} disabled={busy || !view.ready}>Skip and open project</Button>}<Button ghost data-testid="setup-cancel" onClick={() => void back()} disabled={busy}>Cancel</Button>{primary()}</div>
      </div></section>
    </div></div>
  </div>;
}
