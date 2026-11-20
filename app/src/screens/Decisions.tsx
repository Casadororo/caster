import { useEffect, useState } from 'react';
import { useStore } from 'zustand';
import * as acts from '../lib/acts';
import { useAppStore } from '../lib/stores/app';
import { decisions, queue, queueDate, selected } from '../lib/stores/reads';
import { SliceDrawer } from '../components/SliceDrawer';
import { Button } from '../components/ds/Button';
import { Chip } from '../components/ds/Chip';
import { Icon } from '../components/ds/Icon';

function shift(date: string, by: number): string | null {
  const time = Date.parse(`${date}T00:00:00Z`);
  return Number.isFinite(time) ? new Date(time + by * 86_400_000).toISOString().slice(0, 10) : null;
}

export function Decisions() {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const marks = useAppStore((s) => s.marks);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const info = useAppStore((s) => s.info);
  const d = useStore(decisions.value);
  const qs = useStore(queue.value);
  const day = useStore(queueDate);
  const selectedId = useStore(selected);
  const acting = useStore(acts.acting);
  const result = useStore(acts.actResult);
  const [find, setFind] = useState('');
  const [draft, setDraft] = useState('');
  useEffect(() => { void decisions.sync(); void queue.sync(); }, [status, marks, refreshTick, day]);
  const entries = [...(d?.entries ?? [])].map((entry, index) => ({ entry, index })).sort((a, b) => b.entry.date.localeCompare(a.entry.date) || b.index - a.index).filter(({ entry }) => !find.trim() || `${entry.title} ${entry.text} ${entry.choice ?? ''} ${entry.source}`.toLowerCase().includes(find.trim().toLowerCase()));
  const ready = d !== null && qs !== null;
  const shownDay = qs?.date ?? day ?? '';
  const can = info?.owner.acts === true;
  function step(by: number) {
    const next = shift(day ?? shownDay, by);
    if (next) queueDate.setState(next);
  }
  async function add() {
    const text = draft.trim();
    if (!text || !view?.focused) return;
    if (await acts.queueNote(view.focused, text)) { setDraft(''); queueDate.setState(null); }
  }
  return <div className="page" data-testid="screen-decisions" data-ready={ready ? 'true' : undefined} aria-label="Decisions and queue">
    <div className="phead"><div><h1>Decisions</h1><div className="sub">The ledger of what was decided, by whom and why</div></div></div>
    <div className="filters"><label className="findbox"><Icon name="search" size={13}/><input aria-label="Search decisions" placeholder="Search decisions" value={find} onChange={(e) => setFind(e.target.value)}/></label><span className="sp"/><span className="t3 num">{entries.length} of {d?.entries.length ?? 0}</span></div>
    <div className="dwrap" data-testid="decisions-list"><table className="dt"><thead><tr><th>Date</th><th>Source</th><th>Subject</th><th>Decision</th><th>Affects</th></tr></thead><tbody>{entries.map(({ entry, index }, position) => { const group = position === 0 || entry.date !== entries[position - 1]?.entry.date; return <FragmentDecision key={index} group={group} date={entry.date}><td className="when">{entry.date}</td><td><span className="whoc"><span className={`wa${entry.question !== null ? ' you' : ''}`}><Icon name={entry.question !== null ? 'user' : 'agent'} size={12}/></span>{entry.source}</span></td><td><b>{entry.question !== null && <span className="mono t3">Q{entry.question} </span>}{entry.title}</b>{entry.text && entry.text !== entry.title && <div className="rsn">{entry.text}</div>}</td><td><span className="dv">{entry.choice ?? 'recorded'}</span></td><td>{entry.affects.map((id) => <button className="kchip" key={id} onClick={() => selected.setState(id)}><Chip id={id}/></button>)}</td></FragmentDecision>; })}{entries.length === 0 && <tr><td colSpan={5} className="noresult">{d === null ? 'Loading…' : 'No decisions match this search.'}</td></tr>}</tbody></table></div>
    <section className="box queue-box" data-testid="queue" aria-label="Queue"><div className="sh"><h2>Queue · {shownDay}</h2><div className="r"><Button ghost small aria-label="Previous day" onClick={() => step(-1)}>‹</Button><Button ghost small aria-label="Next day" onClick={() => step(1)}>›</Button></div></div>{qs === null ? <p className="t3">Loading…</p> : <ul>{qs.notes.length ? qs.notes.map((note, i) => <li className="mono" data-testid="queue-note" key={i}>{note.replace(/^- /, '')}</li>) : <li className="t3">Nothing queued for this day.</li>}</ul>}{can && <form className="queue-add" data-testid="queue-add" onSubmit={(e) => { e.preventDefault(); void add(); }}><input className="inp" data-testid="queue-input" aria-label="Add a note to today's queue" placeholder="Add a note" maxLength={acts.NOTE_MAX} value={draft} onChange={(e) => setDraft(e.target.value)}/><Button type="submit" data-testid="act-note" disabled={acting || !draft.trim()}>Add…</Button></form>}{result && <p className={`act-result ${result.level}`} data-testid="act-result" role="status">{result.text}</p>}</section>
    {selectedId && <SliceDrawer id={selectedId} onClose={() => selected.setState(null)}/>}
  </div>;
}

function FragmentDecision({ group, date, children }: { group: boolean; date: string; children: React.ReactNode }) {
  return <>{group && <tr className="grp"><td colSpan={5}>{date}</td></tr>}<tr className="r decision-row" data-testid="decision">{children}</tr></>;
}
