import { useEffect, useState } from 'react';
import { useStore } from 'zustand';
import type { DueProof, EngineStatus, EngineStepItem, EngineSummary, OwnerLanguage, StepRecord } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import * as acts from '../lib/acts';
import { ENGINE_POLL_MS, KIND_TEXT, type EngineWords, actsOff, engineWords, lastLine, proofWait, roleText, specialistLine, startEngine, stepElapsed, stopEngine, usd, useEngineStatus, useOwnerLanguage } from '../lib/engine';
import { minutes } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { Badge } from './ds/Badge';
import { Button } from './ds/Button';
import { Chip } from './ds/Chip';
import { EmptyState } from './ds/EmptyState';
import { Icon } from './ds/Icon';
import { List } from './ds/List';

/**
 * Start…, Stop… or Resume engine… (docs/design/engine.md §9): one button for the engine's state. Rust asks the owner
 * in a native dialog. With owner acts off the button is locked and its title says why; the frame's banner shows the
 * reasons once.
 */
export function EngineActs({ words }: { words: EngineWords }) {
  const project = useAppStore((s) => s.view?.focused ?? '');
  const info = useAppStore((s) => s.info);
  const acting = useStore(acts.acting);
  const off = actsOff(info);
  const can = off === null;
  const button = words.live
    ? { id: 'engine-stop', label: 'Stop…', icon: 'pause', run: () => stopEngine(project) }
    : words.interrupted
      ? { id: 'engine-resume', label: 'Resume engine…', icon: 'play', run: () => startEngine(project, true) }
      : { id: 'engine-start', label: 'Start…', icon: 'play', run: () => startEngine(project, false) };
  return <span className="engine-acts">
    <Button small primary={!words.live} locked={!can} data-testid={button.id} disabled={!can || acting || !project} title={off ? `${off.label}: ${off.why}` : undefined} onClick={() => void button.run()}><Icon name={can ? button.icon : 'lock'} size={12}/>{button.label}</Button>
    {off && <span className="t3 engine-off" data-testid="engine-acts-off" title={off.why}>{off.label}</span>}
  </span>;
}

interface Row {
  step: string;
  kind: StepRecord['kind'];
  slice: string | null;
  role: string;
  /** `<nome> · pleno · <frente> · lane` of a specialist's step; empty for any other. */
  line: string;
  model: string;
  age: number | null;
  cost: string;
}

function rows(status: EngineStatus | null, summary: EngineSummary | null | undefined, lang: OwnerLanguage): Row[] {
  if (status) {
    return status.steps.filter((s) => s.state === 'running').map((s) => ({
      step: s.step, kind: s.kind, slice: s.slice, role: roleText(s.agent?.role), line: specialistLine(status, s, lang) ?? '', model: s.agent?.model ?? '',
      age: stepElapsed(s, status), cost: usd(s.cost?.usd_estimate),
    }));
  }
  return (summary?.running ?? []).map((s: EngineStepItem) => ({
    step: s.step, kind: s.kind, slice: s.slice, role: roleText(s.role), line: '', model: '', age: s.age_min, cost: '',
  }));
}

/** The last stream line of each running agent step (`key`: their IDs, comma-separated), read again while the panel is open. */
function useLastLines(project: string, key: string): Record<string, string> {
  const [lines, setLines] = useState<Record<string, string>>({});
  useEffect(() => {
    const steps = key ? key.split(',') : [];
    if (!project || steps.length === 0) return undefined;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    // One round at a time: the next starts ENGINE_POLL_MS after every read of this one has ended.
    const load = async () => {
      await Promise.all(steps.map((step) => api.stepFeed(project, step).then((page) => {
        if (alive) setLines((old) => ({ ...old, [step]: lastLine(page.items) }));
      }).catch(() => undefined)));
      if (alive) timer = setTimeout(() => void load(), ENGINE_POLL_MS);
    };
    void load();
    return () => { alive = false; clearTimeout(timer); };
  }, [project, key]);
  return lines;
}

/** No proof due: one empty list, so the store's selector returns the same value between renders. */
const NO_PROOFS: DueProof[] = [];

/**
 * The Engine panel of Overview (docs/design/engine.md §9, brief E4): the engine's state with its reason (limited
 * until HH:MM from `limited_until`), Start…, Stop… or Resume engine…, the running steps with their kind, slice,
 * role, model, elapsed time, cost so far and last stream line, and the proofs due that have not started with what
 * each waits for (specialists §7.3, §8).
 */
export function EnginePanel({ summary }: { summary: EngineSummary | null | undefined }) {
  const project = useAppStore((s) => s.view?.focused ?? '');
  const status = useEngineStatus();
  const words = engineWords(status, summary);
  const lang = useOwnerLanguage();
  const running = rows(status, summary, lang);
  const lines = useLastLines(project, running.filter((r) => r.role !== '').map((r) => r.step).join(','));
  const proofs = useAppStore((s) => s.status?.proofs ?? NO_PROOFS);
  const machine = useAppStore((s) => s.status?.machine ?? null);
  const tone = words.word === 'running' ? 'ok' : words.word === 'stopped' ? (words.interrupted ? 'bad' : 'mute') : 'warn';
  return <section data-testid="engine-panel" aria-label="Engine">
    <div className="sh"><h2>Engine</h2><Badge tone={tone}><span data-testid="engine-state">{words.label}</span></Badge><span className="n">{running.length} running</span><div className="r"><EngineActs words={words}/></div></div>
    {(words.reason || words.interrupted) && <p className="engine-reason" data-testid="engine-reason">{words.interrupted && <Icon name="warn" size={13}/>}{words.reason || 'The engine ended without a stop.'}</p>}
    <List>{running.length ? running.map((r) => <div className="eng-row" data-testid="engine-step" key={r.step}>
      <div className="eng-top"><span className="pulse"/><b>{KIND_TEXT[r.kind] ?? r.kind}</b>{r.slice && <Chip id={r.slice}/>}{r.role && <span className="t3" data-testid="engine-step-who">{r.line || r.role}</span>}{r.model && <span className="mono t3">{r.model}</span>}<span className="sp"/>{r.age !== null && <span className="age"><Icon name="clock" size={12}/>{minutes(r.age)}</span>}{r.cost && <span className="num">{r.cost}</span>}</div>
      <div className="eng-line" data-testid="engine-step-line">{lines[r.step] || (r.role ? 'No stream line yet.' : 'A mechanical step.')}</div>
    </div>) : <EmptyState title={words.live ? 'No step running' : 'The engine is not running'}>{words.live ? 'The engine waits for its next action.' : 'Nothing new runs until it starts.'}</EmptyState>}</List>
    {proofs.length > 0 && <List>{proofs.map((p) => <div className="eng-row" data-testid="engine-proof" key={p.slice ?? 'night'}>
      <div className="eng-top"><span className="pulse off"/><b>{p.slice ? KIND_TEXT.proof : 'Night proof'}</b>{p.slice && <Chip id={p.slice}/>}<span className="t3" data-testid="engine-proof-why">{proofWait(p, machine)}</span></div>
    </div>)}</List>}
  </section>;
}
