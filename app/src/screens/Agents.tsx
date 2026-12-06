import { useEffect, useRef, useState } from 'react';
import type { DueProof, EngineStatus, FeedItem, MachineCard, SessionFeed, StepRecord } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { ENGINE_POLL_MS, KIND_TEXT, STATE_TEXT, engineWords, proofWait, roleText, runningFirst, specialistLine, stepElapsed, useEnginePoll, useEngineStatus, useOwnerLanguage, usd } from '../lib/engine';
import { minutes } from '../lib/format';
import { appended, prepended } from '../lib/session';
import { read, useAppStore } from '../lib/stores/app';
import { Feed } from '../components/Feed';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { Chip } from '../components/ds/Chip';
import { EmptyState } from '../components/ds/EmptyState';
import { Icon } from '../components/ds/Icon';

/**
 * Agents (docs/design/engine.md §9, brief E4): the engine's steps of every kind, running first, each with its live
 * stream (`@ops/engine/steps/<step>.jsonl`) rendered like a conversation feed. Read only: no compose box, no terminal.
 * Above them, the proofs due that have not started, each with what it waits for (specialists §7.3, §8).
 */
export function Agents() {
  const project = useAppStore((s) => s.view?.focused ?? '');
  const summary = useAppStore((s) => s.status?.card.engine ?? s.view?.projects.find((p) => p.id === s.view?.focused)?.card?.engine ?? null);
  const status = useEngineStatus();
  useEnginePoll();
  const words = engineWords(status, summary);
  const steps = runningFirst(status?.steps ?? []);
  const running = steps.filter((s) => s.state === 'running').length;
  const proofs = useAppStore((s) => s.status?.proofs ?? NONE);
  const machine = useAppStore((s) => s.status?.machine ?? null);
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const isOpen = (s: StepRecord) => toggled[s.step] ?? (s.state === 'running' || s.state === 'waiting_owner');

  return <div className="page agents" data-testid="screen-agents" data-ready={status ? 'true' : undefined} aria-labelledby="agents-title">
    <div className="phead"><div><h1 id="agents-title">Agents</h1><div className="sub" data-testid="agents-summary">Engine {words.label.toLowerCase()} · {running} running · {steps.length} step{steps.length === 1 ? '' : 's'}</div></div></div>
    {proofs.length > 0 && <div className="steps steps-due" data-testid="agents-due">{proofs.map((p) => <DueCard proof={p} machine={machine} key={p.slice ?? 'night'}/>)}</div>}
    {!status ? <p className="t3">Loading the engine's steps…</p> : steps.length === 0 ? <EmptyState title="No engine step yet">Start the engine on Overview: each step it runs shows here with its stream.</EmptyState> : <div className="steps">{steps.map((s) => <StepCard project={project} step={s} status={status} open={isOpen(s)} onToggle={() => setToggled((old) => ({ ...old, [s.step]: !isOpen(s) }))} key={s.step}/>)}</div>}
    {status && status.more > 0 && <p className="t3 steps-more">{status.more} older step{status.more === 1 ? ' is' : 's are'} not shown.</p>}
  </div>;
}

/** No proof due: one empty list, so the store's selector returns the same value between renders. */
const NONE: DueProof[] = [];

/** A proof due that has not started: a step the engine has not begun, and what it waits for. */
function DueCard({ proof, machine }: { proof: DueProof; machine: MachineCard | null }) {
  const waits = proof.stopped || proof.lease !== '' || proof.machine;
  return <article className="step-card" data-testid="agents-proof" data-waits={waits ? 'true' : undefined} aria-label={`Proof ${proof.slice ?? 'of the night'}`}>
    <header className="step-h">
      <span className="pulse off"/>
      <b>{proof.slice ? KIND_TEXT.proof : 'Night proof'}</b>
      {proof.slice && <Chip id={proof.slice}/>}
      <Badge tone={waits ? 'warn' : 'mute'}>{waits ? 'waiting' : 'due'}</Badge>
      <span className="t3" data-testid="agents-proof-why">{proofWait(proof, machine)}</span>
    </header>
  </article>;
}

function StepCard({ project, step, status, open, onToggle }: { project: string; step: StepRecord; status: EngineStatus; open: boolean; onToggle: () => void }) {
  const age = stepElapsed(step, status);
  const tone = step.state === 'running' ? 'ok' : step.state === 'waiting_owner' || step.state === 'limited' ? 'warn' : step.state === 'failed' ? 'bad' : 'mute';
  const lang = useOwnerLanguage();
  const line = specialistLine(status, step, lang);
  const who = step.agent ? roleText(step.agent.role) : '';
  return <article className={`step-card${step.state === 'running' ? ' live' : ''}`} data-testid="agents-step" data-state={step.state} aria-label={`Step ${step.step}`}>
    <header className="step-h">
      <span className={`pulse${step.state === 'running' ? '' : ' off'}`}/>
      <b>{KIND_TEXT[step.kind] ?? step.kind}</b>
      {step.slice && <Chip id={step.slice}/>}
      <Badge tone={tone}>{STATE_TEXT[step.state] ?? step.state}</Badge>
      {step.state === 'waiting_owner' && step.questions.length > 0 && <span className="t3">on {step.questions.join(', ')}</span>}
      <span className="sp"/>
      {step.agent && <span className="step-who"><Icon name="agent" size={13}/><span data-testid="agents-step-who">{line ?? who}</span>{step.agent.model && <span className="t3"> · {step.agent.model}</span>}</span>}
      {age !== null && <span className="step-age"><Icon name="clock" size={12}/>{minutes(age)}</span>}
      {step.cost && <span className="num step-cost">{usd(step.cost.usd_estimate)}</span>}
      {step.agent && <Button ghost small aria-expanded={open} data-testid="agents-stream-toggle" onClick={onToggle}>{open ? 'Hide stream' : 'Show stream'}</Button>}
    </header>
    <div className="step-id mono t3">{step.step}{step.error && <span className="bad-text"> · {step.error}</span>}{!step.error && step.result && step.state !== 'running' && <span> · {step.result}</span>}</div>
    {!step.agent ? <p className="t3 step-none">A mechanical step: no agent, no stream.</p> : open && <StepStream project={project} step={step} who={who ? who.charAt(0).toUpperCase() + who.slice(1) : 'Agent'}/>}
  </article>;
}

function StepStream({ project, step, who }: { project: string; step: StepRecord; who: string }) {
  const [feed, setFeed] = useState<SessionFeed | null>(null);
  const [items, setItems] = useState<FeedItem[]>([]);
  const request = useRef(0);
  const live = step.state === 'running';
  useEffect(() => {
    if (!project) return undefined;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // One read at a time: the next starts ENGINE_POLL_MS after this one ends, and only while the step runs.
    const load = async () => {
      const mine = ++request.current;
      const page = await read('step_feed', () => api.stepFeed(project, step.step));
      if (!alive || mine !== request.current) return;
      if (page) {
        setFeed((old) => ({ ...page, truncated: old ? old.truncated : page.truncated }));
        setItems((old) => appended(old, page.items, false));
      }
      if (live) timer = setTimeout(() => void load(), ENGINE_POLL_MS);
    };
    void load();
    return () => {
      alive = false;
      request.current += 1;
      clearTimeout(timer);
    };
  }, [project, step.step, live]);
  async function earlier() {
    const first = items[0]?.seq;
    if (!first) return;
    const page = await read('step_feed', () => api.stepFeed(project, step.step, first));
    if (page) { setItems((old) => prepended(old, page.items)); setFeed((old) => (old ? { ...old, truncated: page.truncated } : page)); }
  }
  return <div className="step-stream" data-testid="agents-stream" role="region" aria-label={`Stream of ${step.step}`}>
    {!feed ? <p className="session-empty">Loading the stream…</p> : <>
      {feed.truncated && <Button ghost small className="earlier" data-testid="session-earlier" onClick={() => void earlier()}>Load earlier</Button>}
      {items.length === 0 ? <p className="session-empty">The step has printed nothing yet.</p> : <Feed items={items} who={who}/>}
    </>}
  </div>;
}
