import { useState } from 'react';
import { useStore } from 'zustand';
import type { ActionDo, ChecksView, NextAction, StatusCard } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import * as acts from '../lib/acts';
import { clock, minutes, sha7 } from '../lib/format';
import { loadStatus, refresh, useAppStore } from '../lib/stores/app';
import { selected } from '../lib/stores/reads';
import { engineWords, useEnginePoll, useEngineStatus } from '../lib/engine';
import { EnginePanel } from '../components/EnginePanel';
import { RequestBox } from '../components/RequestBox';
import { SliceDrawer } from '../components/SliceDrawer';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { Chip } from '../components/ds/Chip';
import { EmptyState } from '../components/ds/EmptyState';
import { Icon } from '../components/ds/Icon';
import { List } from '../components/ds/List';
import { Ring } from '../components/ds/Ring';

const kinds: Record<string, [string, string]> = {
  push: ['push', 'Push to origin'], merge: ['merge', 'Merge'], launch: ['zap', 'Launch lane'], brief: ['doc', 'Write brief'], ask_owner: ['question', 'Ask you'],
};

function doText(d: ActionDo): string {
  return Object.entries(d).filter(([, v]) => v !== null && v !== undefined && v !== '').map(([k, v]) => `${k}: ${typeof v === 'string' ? v : JSON.stringify(v)}`).join('\n');
}

function NextRow({ action, first }: { action: NextAction; first: boolean }) {
  const [open, setOpen] = useState(false);
  const kind = kinds[action.kind] ?? ['dots', action.kind];
  return <div className={`nx-row${first ? ' top' : ''}${open ? ' open' : ''}`}><span className="nx-rank">{action.rank}</span><span className="kind"><Icon name={kind[0]} size={15}/></span><div className="min-w-0"><div className="nx-t">{kind[1]} {action.id && <Chip id={action.id}/>} {first && <span className="upnext">Up next</span>}</div><div className="nx-why">{action.why}</div></div><div className="nx-act"><Button ghost small aria-expanded={open} title="Show the command" onClick={() => setOpen(!open)}><Icon name="terminal" size={13}/><Icon name="chevd" size={11}/></Button></div>{open && <div className="nx-cmd"><div className="cmd" aria-label="what the orchestrator would run">{doText(action.do)}</div></div>}</div>;
}

export function Overview() {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const info = useAppStore((s) => s.info);
  const selectedId = useStore(selected);
  const acting = useStore(acts.acting);
  const engine = useEngineStatus();
  useEnginePoll();
  const [checks, setChecks] = useState<ChecksView | null>(null);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState('');
  const entry = view?.projects.find((p) => p.id === view.focused);
  const card: StatusCard | null = status?.card ?? entry?.card ?? null;
  const allowed = acts.canAct(info);

  async function runChecks() {
    if (!view?.focused || busy) return;
    setBusy(true);
    try { setChecks(await api.checksRun(view.focused)); } catch (e) { setActionError(acts.message(e)); } finally { setBusy(false); }
  }

  async function fixCheck(check: string) {
    if (!view?.focused || busy) return;
    setBusy(true);
    try { setChecks(await api.checksFix(view.focused, check)); } catch (e) { setActionError(acts.message(e)); } finally { setBusy(false); }
  }

  async function toggleHold() {
    if (!view?.focused || !card || !allowed || acting) return;
    const ok = card.hold.active ? await acts.go(view.focused) : await acts.hold(view.focused, '');
    if (ok) await loadStatus();
  }

  if (!entry || !card) return <div className="page" data-testid="screen-project"><p className="t3">Loading…</p></div>;
  const words = engineWords(engine, card.engine);
  const engineMeta = words.reason || (card.engine ? `${card.engine.running.length} step${card.engine.running.length === 1 ? '' : 's'} running` : 'The engine has not run in this project yet');
  const budgetPct = card.budget.window_used_pct;
  const ready = [
    ['brief', card.ready.brief], ['launch', card.ready.launch], ['review', card.ready.review], ['merge', card.ready.merge],
  ] as const;
  const readyText = ready.filter(([, ids]) => ids.length > 0).map(([label, ids]) => `${ids.length} to ${label}`).join(' · ');
  const checkRows = (checks?.checks ?? []).filter((c) => c.check.family !== 'EXE');
  const warnings = checkRows.filter((c) => c.check.status === 'fail' || c.check.status === 'warn');
  const passed = checkRows.filter((c) => c.check.status === 'pass' || c.check.status === 'skip');

  return <div className="page" data-testid="screen-project" data-ready="true" aria-labelledby="project-title"><div data-testid="project-overview">
    <div className="phead"><div><h1 id="project-title">Overview</h1><div className="sub" data-testid="project-summary">Snapshot at <span className="num">{clock(card.at) || card.at}</span> · {entry.milestone && <>milestone {entry.milestone} · </>}budget {card.budget.verdict} · engine: {words.label.toLowerCase()}</div></div><div className="acts"><Button ghost small onClick={() => void refresh()}><Icon name="refresh" size={13}/>Refresh</Button></div></div>
    {actionError && <p role="alert">{actionError}</p>}
    <div className="strip">
      <div className={`cell${words.live ? '' : ' hot'}`} data-testid="engine-cell"><div className="lbl"><Icon name="agent" size={13}/>Engine</div><div className="val"><span className={`pulse${words.live ? '' : ' off'}`}/>{words.label}</div><div className="meta" title={engineMeta}>{engineMeta}</div><div className="foot"/></div>
      <div className={`cell${card.hold.active ? ' hot' : ''}`}><div className="lbl"><Icon name="pause" size={13}/>Hold</div><div className={`val${card.hold.active ? ' hold-value' : ''}`}>{card.hold.active ? 'On' : 'Off'}</div><div className="meta">{card.hold.active ? `since ${clock(card.hold.since) || card.hold.since} · everything paused` : 'Work flows normally'}</div><div className="foot"><Button small primary={card.hold.active} disabled={!allowed || acting} onClick={() => void toggleHold()}>{card.hold.active ? 'Release…' : 'Hold…'}</Button></div></div>
      <div className="cell"><div className="lbl"><Icon name="gauge" size={13}/>Budget · 5h window</div><div className="bud-row">{budgetPct !== null && <Ring value={Math.round(budgetPct)}/>}<div><div className="big">{budgetPct === null ? '—' : Math.round(budgetPct)}<span className="t3 fs-14">{budgetPct === null ? '' : '%'}</span></div><div className="meta">{card.budget.resets_in_min === null ? 'No quota reading' : `resets in ${minutes(card.budget.resets_in_min)}`}</div></div></div><div className="foot"><Badge tone={card.budget.verdict === 'go' ? 'ok' : card.budget.verdict === 'slow' ? 'warn' : 'bad'} verdict>{card.budget.verdict}</Badge><span className="meta">{card.budget.pace}</span></div></div>
      <div className="cell"><div className="lbl"><Icon name="branch" size={13}/>Integration</div><div className="val">{card.integration.branch}<span className="mono t3 head-sha">{sha7(card.integration.head)}</span></div><div className="meta">{card.integration.ahead ? `not on origin/${card.integration.branch} yet` : `in sync with origin/${card.integration.branch}`}</div><div className="foot"><div className="minis"><span className={`mini${card.integration.ahead ? ' hl' : ''}`}>↑{card.integration.ahead} to push</span><span className="mini">↓{card.integration.behind}</span><span className="mini">{card.integration.dirty ? `${card.integration.dirty} dirty` : 'clean'}</span></div></div></div>
    </div>
    <div className="ov"><div className="col">
      <EnginePanel summary={card.engine}/>
      <section><div className="sh"><h2>Next up</h2><span className="n">{card.next.length}</span><div className="r">{readyText}</div></div><List>{card.next.length ? card.next.map((a, i) => <NextRow action={a} first={i === 0} key={a.rank}/>) : <EmptyState title="No action ranked">The engine is caught up.</EmptyState>}</List></section>
      <section><div className="sh"><h2>Running now</h2><span className="n">{card.running.length}</span><div className="r"><Button ghost small onClick={() => useAppStore.setState({ screen: 'work' })}>Work map <Icon name="arrowr" size={12}/></Button></div></div><List>{card.running.length ? card.running.map((r, i) => { const slice = status?.slices.find((s) => s.id === r.id); return <button type="button" className="run-row" onClick={() => selected.setState(r.id)} aria-label={`Open ${r.id}`} key={`${r.id}-${i}`}><div className="run-top"><span className="pulse"/><Chip id={r.id}/><span className="tt">{slice?.title}</span><span className="ex"><Icon name="cpu" size={13}/>{r.kind}</span></div><div className="run-bot"><span>{slice?.stage} · <span className="t3">{r.state}</span></span><span className="age"><Icon name="clock" size={12}/>{minutes(r.age_min)}</span></div><div className="ibar"/></button>; }) : <EmptyState title="Nothing running">No lane or engine step is running.</EmptyState>}</List></section>
    </div><div className="col">
      <RequestBox project={entry.id} specialists={engine?.specialists ?? []} can={allowed}/>
      <section><div className="sh"><h2>Needs attention</h2><span className="n">{card.owner.open_questions + card.owner.gates_waiting.length + card.warnings.length}</span></div><List>
        {status?.questions.filter((q) => !q.answer).map((q) => <div className="att-row" key={q.n}><span className="ai"><Icon name="question" size={15}/></span><div><div className="at">Q{q.n} {q.title}</div><div className="ad">{q.question}</div></div><Button small onClick={() => useAppStore.setState({ screen: 'needs' })}>Open</Button></div>)}
        {card.owner.gates_waiting.map((g) => <div className="att-row" key={g}><span className="ai mute"><Icon name="flag" size={15}/></span><div><div className="at">Gate <span className="mono">{g}</span></div><div className="ad">Waits for owner sign-off</div></div></div>)}
        {(card.owner.protected_waiting ?? []).length > 0 && <div className="att-row" data-testid="protected-waiting"><span className="ai"><Icon name="lock" size={15}/></span><div className="at">protected paths wait for allow-protected: {(card.owner.protected_waiting ?? []).join(', ')}</div></div>}
        {card.warnings.map((w, i) => <div className="att-row" key={i}><span className="ai"><Icon name="warn" size={15}/></span><div className="at">{w}</div></div>)}
        {card.owner.open_questions + card.owner.gates_waiting.length + card.warnings.length === 0 && <EmptyState title="Nothing needs you">No question, gate or warning is waiting.</EmptyState>}
      </List></section>
      <section aria-label="Project checks"><div className="sh"><h2>Checks</h2>{checks && <span className="n">{passed.length} passed · {warnings.length} warnings</span>}<div className="r">{allowed && <Button ghost small data-testid="checks-run" disabled={busy} onClick={() => void runChecks()}><Icon name="refresh" size={13}/>Run checks</Button>}</div></div>
        {checks && <div className="ck-sum">{checkRows.map((c) => <i className={c.check.status === 'pass' ? '' : 'w'} key={c.check.id}/>)}</div>}
        <List>{checkRows.map((c) => <div className={`ck${c.check.status === 'pass' ? ' pass' : ' warn'}`} key={c.check.id}><span className="ci"><Icon name={c.check.status === 'pass' ? 'checkc' : 'warn'} size={15}/></span><div><div className="cn">{c.check.message}</div><div className="cd">{c.check.fix}</div></div>{c.button && allowed && <Button small data-testid="checks-fix" disabled={busy} onClick={() => void fixCheck(c.check.id)}>{c.button}</Button>}</div>)}{!checks && <EmptyState title="Checks not run">Run the project checks when you need a fresh diagnosis.</EmptyState>}</List>
      </section>
    </div></div>
    {selectedId && <SliceDrawer id={selectedId} onClose={() => selected.setState(null)}/>}
  </div></div>;
}
