import { useEffect, useRef, useState } from 'react';
import { useStore } from 'zustand';
import type { Stage } from '../lib/gen/contracts';
import { clock } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { selected } from '../lib/stores/reads';
import { SliceDrawer } from '../components/SliceDrawer';
import { Icon } from '../components/ds/Icon';
import { Kbd } from '../components/ds/Kbd';

const STAGES: Stage[] = ['planned', 'briefed', 'building', 'built', 'reviewed', 'merged', 'pushed', 'signed_off'];
const stageName = (stage: Stage) => stage.replace('_', ' ');

export function WorkMap() {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const selectedId = useStore(selected);
  const [track, setTrack] = useState('all');
  const [find, setFind] = useState('');
  const findField = useRef<HTMLInputElement>(null);
  const board = useRef<HTMLDivElement>(null);
  const slices = status?.slices ?? [];
  const tracks = [...new Set(slices.map((s) => s.track))];
  const filtered = slices.filter((s) => (track === 'all' || s.track === track) && (!find.trim() || `${s.id} ${s.title}`.toLowerCase().includes(find.trim().toLowerCase())));
  const running = status?.card.running ?? [];
  const landed = slices.filter((s) => ['merged', 'pushed', 'signed_off'].includes(s.stage)).length;
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === '/' && !(e.target instanceof HTMLInputElement) && !(e.target instanceof HTMLTextAreaElement) && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        findField.current?.focus();
      }
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  return <div className="work" data-testid="screen-work" data-ready={status ? 'true' : undefined} aria-labelledby="work-title">
    <div className="phead"><div><h1 id="work-title">Work map</h1><div className="sub">{view?.projects.find((p) => p.id === view.focused)?.milestone || 'No milestone'} · {slices.length} slices in {tracks.length} tracks · {running.length} running · {landed} merged or later</div></div></div>
    <div className="toolbar"><div className="seg"><button className={track === 'all' ? 'on' : ''} onClick={() => setTrack('all')}>All tracks</button>{tracks.map((t) => <button key={t} className={track === t ? 'on' : ''} onClick={() => setTrack(t)}><span className="td"/>{t}</button>)}</div><label className="findbox"><Icon name="search" size={13}/><input ref={findField} aria-label="Filter slices" placeholder="Filter slices" value={find} onChange={(e) => setFind(e.target.value)} autoComplete="off"/><Kbd>/</Kbd></label><span className="sp"/><div className="pipe" title="Pipeline: jump to a stage" data-testid="work-counts">{STAGES.map((stage) => { const n = slices.filter((s) => s.stage === stage).length; return <button className={`pp${n ? '' : ' zero'}`} title={`${stageName(stage)}: ${n}`} key={stage} onClick={() => { const lane = board.current?.querySelector(`[data-st="${stage}"]`); lane?.scrollIntoView({ behavior: 'smooth', inline: 'start', block: 'nearest' }); }}><span>{stageName(stage)}</span><span>{n}</span></button>; })}</div></div>
    <div className="board-wrap"><div className="board" ref={board}>{STAGES.map((stage) => { const cards = filtered.filter((s) => s.stage === stage); return <section className={`lane${cards.length ? '' : ' lane0'}`} data-st={stage} aria-label={stageName(stage)} key={stage}><header className="lane-h"><span>{stageName(stage)}</span><span className="n">{cards.length}</span></header><div className="lane-b">{cards.length ? cards.map((s) => { const live = running.some((r) => r.id === s.id); return <button type="button" className={`card${selectedId === s.id ? ' sel' : ''}`} data-testid="work-tile" title={`${s.id}: ${s.title} (${stageName(s.stage)})`} aria-pressed={selectedId === s.id} onClick={() => selected.setState(selectedId === s.id ? null : s.id)} key={s.id}><div className="card-top"><i/>{s.id}{live ? <span className="live"><span className="pulse"/>live</span> : <span className="ex">{s.executor}</span>}</div><div className="card-title">{s.title}</div>{s.flags.length > 0 && <div className="flags">{s.flags.map((f) => <span key={f}>{f.replace('_', ' ')}!</span>)}</div>}<div className="card-foot"><span>{s.track}</span><span className="up">{clock(s.updated) || '—'}</span></div>{live && <div className="runline ibar"/>}</button>; }) : <div className="lane-e">{find || track !== 'all' ? 'No match' : 'None yet'}</div>}</div></section>; })}</div></div>
    {selectedId && <SliceDrawer id={selectedId} onClose={() => selected.setState(null)}/>}
  </div>;
}
