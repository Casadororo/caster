import { useEffect, useState } from 'react';
import { useStore } from 'zustand';
import type { Question } from '../lib/gen/contracts';
import * as acts from '../lib/acts';
import { clock, count } from '../lib/format';
import { KIND_TEXT, actsOff, sendAnswers, groupText, machineButton, machineHeadline, machineOnly, machineOtherwise, releaseMachine, useEnginePoll, useEngineStatus, useOwnerLanguage } from '../lib/engine';
import { useAppStore } from '../lib/stores/app';
import { ownerState, questions } from '../lib/stores/reads';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { Chip } from '../components/ds/Chip';
import { EmptyState } from '../components/ds/EmptyState';
import { Icon } from '../components/ds/Icon';
import { Kbd } from '../components/ds/Kbd';
import { RebaselineCard, RemeasureCard } from '../components/AcceptCard';

export function NeedsYou() {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const info = useAppStore((s) => s.info);
  const owner = useStore(ownerState.value);
  const asked = useStore(questions.value);
  const acting = useStore(acts.acting);
  const engine = useEngineStatus();
  useEnginePoll();
  const lang = useOwnerLanguage();
  const [focusedN, setFocusedN] = useState<number | null>(null);
  const [picks, setPicks] = useState<Record<number, string[]>>({});
  const [notes, setNotes] = useState<Record<number, string>>({});
  const [holdReason, setHoldReason] = useState('');
  const project = view?.focused ?? '';
  const hold = owner?.hold ?? status?.card.hold ?? null;
  const open = [...(asked?.questions ?? [])].filter((q) => q.answer === null).sort((a, b) => Number(b.blocks.length > 0) - Number(a.blocks.length > 0) || a.n - b.n);
  const answered = (asked?.questions ?? []).filter((q) => q.answer !== null);
  const gates = (owner?.gates ?? []).filter((g) => !g.signed_off);
  const readyGates = gates.filter((g) => g.waiting_on.length === 0);
  const protectedReqs = owner?.protected ?? [];
  // The rebaselines that wait for the owner's accept (specialists §6.5, SP19.f), one card each.
  const rebaselines = owner?.rebaseline ?? [];
  // The environment's re-measure that waits for the owner's accept (specialists §6.5), at most one.
  const remeasures = owner?.remeasure ?? [];
  const waiting = (status?.sessions ?? []).filter((s) => s.needs !== '');
  const verdict = status?.card.budget.verdict ?? 'go';
  const rejected = (status?.slices ?? []).filter((r) => r.flags.includes('rejected') && !r.flags.includes('diagnose'));
  const steps = engine?.waiting ?? [];
  const machine = status?.machine ?? null;
  const total = (hold?.active ? 1 : 0) + (steps.length ? 1 : 0) + (machine ? 1 : 0) + open.length + readyGates.length + protectedReqs.length + waiting.length + (verdict === 'go' ? 0 : 1) + rejected.length;
  const ready = owner !== null && asked !== null;
  const can = acts.canAct(info);
  const focusedQ = open.find((q) => q.n === focusedN) ?? open[0] ?? null;
  const all = total + rebaselines.length + remeasures.length;

  useEffect(() => { void ownerState.sync(); void questions.sync(); }, [status, refreshTick]);
  useEffect(() => acts.actKey.subscribe((key) => {
    if (!key || !can || acting || !ready) return;
    acts.actKey.setState(null);
    const q = focusedQ;
    if (/^[1-9]$/.test(key.key)) {
      const option = q?.options[Number(key.key) - 1];
      if (q && option) {
        setFocusedN(q.n);
        setPicks((old) => {
          const now = old[q.n] ?? [];
          return { ...old, [q.n]: now.includes(option.key) ? now.filter((k) => k !== option.key) : [...now, option.key] };
        });
      }
    } else if (key.key === 'D' && q) {
      const text = acts.defaultText(q);
      if (text !== null) void acts.answer(project, q.n, text).then((ok) => { if (ok) { setPicks((old) => ({ ...old, [q.n]: [] })); setNotes((old) => ({ ...old, [q.n]: '' })); } });
    } else if (key.key === 'A' && q) {
      const text = acts.answerText(q, picks[q.n] ?? [], notes[q.n] ?? '');
      if (text === '') acts.actResult.setState({ level: 'info', text: `Q${q.n}: pick an option or write a note first.` });
      else void acts.answer(project, q.n, text).then((ok) => { if (ok) { setPicks((old) => ({ ...old, [q.n]: [] })); setNotes((old) => ({ ...old, [q.n]: '' })); } });
    } else if (key.key === 'S' && readyGates[0]) void acts.signoff(project, readyGates[0].name);
    else if (key.key === 'H' && !hold?.active) void acts.hold(project, holdReason).then((ok) => { if (ok) setHoldReason(''); });
    else if (key.key === 'G' && hold?.active) void acts.go(project);
  }), [can, acting, ready, focusedQ, readyGates, project, picks, notes, hold?.active, holdReason]);

  function toggle(q: Question, option: string) {
    setFocusedN(q.n);
    setPicks((old) => {
      const now = old[q.n] ?? [];
      return { ...old, [q.n]: now.includes(option) ? now.filter((k) => k !== option) : [...now, option] };
    });
  }

  function clear(n: number) {
    setPicks((old) => ({ ...old, [n]: [] }));
    setNotes((old) => ({ ...old, [n]: '' }));
  }

  async function takeDefault(q: Question) {
    const text = acts.defaultText(q);
    if (text !== null && await acts.answer(project, q.n, text)) clear(q.n);
  }

  async function answer(q: Question) {
    const text = acts.answerText(q, picks[q.n] ?? [], notes[q.n] ?? '');
    if (text === '') {
      acts.actResult.setState({ level: 'info', text: `Q${q.n}: pick an option or write a note first.` });
      return;
    }
    if (await acts.answer(project, q.n, text)) clear(q.n);
  }

  return <div className="page" data-testid="screen-needs" data-ready={ready ? 'true' : undefined} aria-labelledby="needs-title"><div className="needs">
    <div className="phead"><div><h1 id="needs-title">Needs you</h1><div className="sub">{all ? `${all} item${all > 1 ? 's wait' : ' waits'} on you` : 'Nothing waits on you'}</div></div><span className="t3" data-testid="needs-count">{all} open</span></div>
    <div className={`holdbar${hold?.active ? ' on' : ''}`} data-testid="needs-hold"><div className="hi"><Icon name="pause" size={16}/></div><div className="ht"><b>HOLD is {hold?.active ? 'on' : 'off'}</b><span>{hold?.active ? `Since ${clock(hold.since) || 'the last snapshot'}${hold.reason ? ` · ${hold.reason}` : ''}. Nothing new starts until you release it.` : 'Work flows normally. HOLD pauses every lane and merge until you release it.'}</span></div>{can && !hold?.active && <input className="inp" data-testid="hold-reason" aria-label="Hold reason (optional)" placeholder="Reason (optional)" maxLength={acts.REASON_MAX} value={holdReason} onChange={(e) => setHoldReason(e.target.value)}/>} {can && <Button primary={hold?.active} data-testid={hold?.active ? 'act-go' : 'act-hold'} disabled={acting} onClick={() => hold?.active ? void acts.go(project) : void acts.hold(project, holdReason).then((ok) => { if (ok) setHoldReason(''); })}>{hold?.active ? 'Release…' : 'Hold…'}<Kbd>{hold?.active ? 'G' : 'H'}</Kbd></Button>}</div>
    {steps.length > 0 && <><div className="sh"><h2>Engine steps waiting on you</h2><span className="n">{steps.length}</span></div><div className="box needs-steps" data-testid="needs-steps">{steps.map((w) => <div className="row" data-testid="needs-step" key={w.step}><Icon name="agent" size={14}/><b>{KIND_TEXT[w.kind] ?? w.kind}</b>{w.slice && <Chip id={w.slice}/>}<span>waits on {w.questions.length ? w.questions.join(', ') : 'your answers'}{w.since && <span className="t3"> · since {clock(w.since)}</span>}</span><span className="mono t3">{w.step}</span></div>)}<div className="row needs-steps-f"><span className="t3">Answer what you want first: an unanswered question takes its default, or is named for the agent to choose.</span><span className="sp"/>{can ? <Button primary data-testid="act-release" disabled={acting} onClick={() => void sendAnswers(project)}>Send answers…</Button> : <span className="t3" data-testid="release-off" title={actsOff(info)?.why}><Icon name="lock" size={12}/>{actsOff(info)?.label}</span>}</div></div></>}
    {machine && <><div className="sh"><h2>{lang === 'pt-BR' ? 'A máquina' : 'The machine'}</h2><span className="n">{machine.jobs.length}</span></div><div className="box needs-steps" data-testid="needs-machine"><div className="row"><Icon name="cpu" size={14}/><b data-testid="machine-headline">{machineHeadline(engine, machine, lang)}</b></div><div className="row">{machine.jobs.map((j) => <Chip id={j.slice} key={j.slice}/>)}<span className="t3" data-testid="machine-otherwise">{machineOtherwise(machine, lang)}</span></div><div className="row needs-steps-f"><span className="t3" data-testid="machine-only">{machineOnly(lang)}</span><span className="sp"/>{can ? <Button primary data-testid="act-machine" disabled={acting} onClick={() => void releaseMachine(project, machine)}>{machineButton(lang)}</Button> : <span className="t3" data-testid="machine-off" title={actsOff(info)?.why}><Icon name="lock" size={12}/>{actsOff(info)?.label}</span>}</div></div></>}
    <div className="sh"><h2>Questions</h2><span className="n">{open.length} open</span></div>
    {!ready ? <p className="t3">Loading…</p> : open.length === 0 ? <EmptyState title="No open questions">The orchestrator asks here when a decision is yours.</EmptyState> : open.map((q) => <article className={`qcard${can && focusedQ?.n === q.n ? ' focused' : ''}`} data-testid="needs-question" aria-label={`Question ${q.n}`} key={q.n} onFocus={() => setFocusedN(q.n)} onClick={() => setFocusedN(q.n)}>
      <div className="q-top"><span className="q-id">Q{q.n}</span><b>{q.title}</b>{q.group && <span data-testid="question-group">· {groupText(engine, q.group, lang)}</span>}<span className="sp"/>{q.blocks.length > 0 && <><span>blocks</span>{q.blocks.map((id) => <Chip id={id} key={id}/>)}</>}</div>
      <h2>{q.question}</h2>{q.context && <p className="ctx">{q.context}</p>}
      {q.options.length > 0 && <div className="opts">{q.options.map((o, i) => {
        const picked = (picks[q.n] ?? []).includes(o.key);
        const body = <><span className="ok"><Kbd>{o.key}</Kbd>{o.recommended && <span className="defl">Recommended</span>}{q.default === o.key && <span className="defl" data-testid="needs-default">Default</span>}<span className="radio"/></span><span className="ot">{o.text}</span><span className="t3">Option {i + 1}</span></>;
        return can ? <button type="button" className={`opt focusable${picked ? ' sel' : ''}`} data-testid="needs-option" aria-pressed={picked} aria-label={`Pick option ${o.key}`} onClick={() => toggle(q, o.key)} key={o.key}><span data-testid="needs-pick" className="needs-pick">{body}</span></button> : <div className="opt" data-testid="needs-option" key={o.key}>{body}</div>;
      })}</div>}
      {can && <><textarea className="note" data-testid="needs-note" aria-label={`Note for Q${q.n}`} placeholder={q.options.length ? 'Add a note (optional). It is sent after the option you pick.' : 'Your answer'} maxLength={acts.ANSWER_MAX} value={notes[q.n] ?? ''} onChange={(e) => setNotes((old) => ({ ...old, [q.n]: e.target.value }))}/><div className="q-foot"><span className="hint"><Icon name="info" size={13}/>Press <Kbd>1</Kbd>…<Kbd>9</Kbd> to pick</span><span className="sp"/>{q.default && <Button ghost data-testid="act-default" disabled={acting} onClick={() => void takeDefault(q)}>Take default ({q.default})</Button>}<Button primary data-testid="act-answer" disabled={acting} onClick={() => void answer(q)}>Answer…<Kbd>A</Kbd></Button></div></>}
    </article>)}
    {gates.length > 0 && <><div className="sh"><h2>Gates</h2><span className="n">{gates.length} waiting</span></div>{gates.map((g) => <div className="box gate" data-testid="needs-gate" key={g.name}><div className="gate-h"><span className="gi"><Icon name="flag" size={15}/></span><span className="gn">{g.name}</span><span className="t3">covers {g.covers.join(', ')}</span><span className="sp"/><Badge tone={g.waiting_on.length ? 'warn' : 'ok'}>{g.waiting_on.length ? 'waiting' : 'ready'}</Badge></div><div className="gw"><div className="lbl">Waits on</div>{g.waiting_on.length ? g.waiting_on.map((id) => <div className="gw-row" key={id}><Chip id={id}/><span>{status?.slices.find((s) => s.id === id)?.title}</span><span className="stl">{status?.slices.find((s) => s.id === id)?.stage.replace('_', ' ')}</span></div>) : <span className="t3">Every covered slice is merged.</span>}</div><div className="gate-f"><span>{g.waiting_on.length ? `waiting on ${g.waiting_on.join(', ')}` : 'Ready for owner sign-off.'}</span><span className="sp"/>{can && g.waiting_on.length === 0 && <Button small data-testid="act-signoff" disabled={acting} onClick={() => void acts.signoff(project, g.name)}>Sign off…{readyGates[0]?.name === g.name && <Kbd>S</Kbd>}</Button>}</div></div>)}</>}
    {protectedReqs.length > 0 && <><div className="sh"><h2>Protected paths</h2><span className="n">{protectedReqs.length}</span></div><div className="list needs-other">{protectedReqs.map((p) => <div className="row" data-testid="needs-protected" key={p.id}><Chip id={p.id}/><span>changes {p.paths.join(', ')}</span><span className="t3">refused at {clock(p.at)} ({p.code})</span>{p.sha && <span className="mono t3" data-testid="needs-protected-sha">commit {p.sha.slice(0, 8)}</span>}{can && <Button small data-testid="act-allow" disabled={acting} onClick={() => void acts.allowProtected(project, p.id, p.sha ?? '')}>Allow…</Button>}</div>)}</div></>}
    {rebaselines.length > 0 && <><div className="sh"><h2>New baselines</h2><span className="n">{rebaselines.length}</span></div>{rebaselines.map((w) => <RebaselineCard key={`${project}|${w.id}|${w.sha}|${w.step}`} project={project} wait={w} can={can} acting={acting} off={actsOff(info)} onAccept={() => void acts.baselineAccept(project, w.id, w.sha, w.step)}/>)}</>}
    {remeasures.length > 0 && <><div className="sh"><h2>New proof environment</h2><span className="n">{remeasures.length}</span></div>{remeasures.map((w) => <RemeasureCard key={`${project}|${w.sha}|${w.step}`} project={project} wait={w} can={can} acting={acting} off={actsOff(info)} onAccept={() => void acts.remeasureAccept(project, w.sha, w.step)}/>)}</>}
    {(waiting.length > 0 || verdict !== 'go' || rejected.length > 0) && <><div className="sh"><h2>Also</h2></div><div className="list needs-other">{waiting.map((s) => <div className="row" data-testid="needs-session" key={s.session_id}><b>Session</b><span>{s.name} ({s.short_id}) waits for input: {s.needs}</span></div>)}{verdict !== 'go' && <div className="row" data-testid="needs-budget"><b>Budget</b><Badge tone={verdict === 'slow' ? 'warn' : 'bad'}>{verdict}</Badge><span>{status?.card.budget.window_used_pct ?? '—'} % of the window used</span></div>}{rejected.map((r) => <div className="row" data-testid="needs-rejected" key={r.id}><b>Rejected</b><Chip id={r.id}/><span>accepted: no; no diagnosis planned</span></div>)}</div></>}
    {answered.length > 0 && <><div className="sh"><h2>Answered</h2><span className="n">{answered.length}</span></div><div className="list">{answered.map((q) => <div className="ans-row" data-testid="needs-answered" key={q.n}><span className="ok-text"><Icon name="checkc" size={15}/></span><span className="mono t3">Q{q.n}</span><span><b>{q.title}</b> <span className="t3">→</span> {q.answer}</span></div>)}</div></>}
    {ready && all === 0 && <p className="t3" data-testid="needs-empty">Nothing needs you in {project}. {count(0, 'item')} wait.</p>}
  </div></div>;
}
