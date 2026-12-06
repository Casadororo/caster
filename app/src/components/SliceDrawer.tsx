import { useEffect, useState } from 'react';
import { useStore } from 'zustand';
import { clock, minutes, sha7 } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { reviewShow, selected, sliceDetail, sliceExplain } from '../lib/stores/reads';
import { Badge } from './ds/Badge';
import { Button } from './ds/Button';
import { Chip } from './ds/Chip';
import { Icon } from './ds/Icon';

export function SliceDrawer({ id, onClose }: { id: string; onClose: () => void }) {
  const status = useAppStore((s) => s.status);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const detail = useStore(sliceDetail.value);
  const explained = useStore(sliceExplain.value);
  const reviewed = useStore(reviewShow.value);
  const [showExplain, setShowExplain] = useState(false);
  const [showReview, setShowReview] = useState(false);
  useEffect(() => {
    selected.setState(id);
    void sliceDetail.sync();
    if (showExplain) void sliceExplain.sync();
    if (showReview) void reviewShow.sync();
  }, [id, status, refreshTick, showExplain, showReview]);
  const d = detail?.row.id === id ? detail : null;
  const row = status?.slices.find((r) => r.id === id) ?? d?.row;
  const review = d?.review ?? null;
  const reached = d?.evidence.filter((e) => e.matched) ?? [];
  const firstOpen = d?.evidence.findIndex((e) => !e.matched) ?? -1;
  const running = status?.card.running.find((r) => r.id === id);
  return <div className="sheet-wrap">
    <button className="sheet-back" aria-label="Close slice" onClick={onClose}/>
    <aside className="sheet" role="dialog" aria-label={`Slice ${id}`} data-testid="work-drawer">
      <div className="sheet-h"><div className="sheet-r1"><Chip id={id}/>{row && <span className="trk"><i/>{row.track}</span>}<span className="sp"/><Button ghost small data-testid="drawer-evidence-open" title="Its proof receipts and evidence, beside the goldens" onClick={() => { selected.setState(id); useAppStore.setState({ screen: 'evidence' }); }}><Icon name="eye" size={13}/>Proof and evidence</Button><Button ghost small onClick={() => setShowExplain(!showExplain)} aria-expanded={showExplain}><Icon name="info" size={13}/>Explain the stage</Button><Button ghost small className="icon" title="Close (Esc)" aria-label="Close slice sheet" onClick={onClose}><Icon name="x" size={14}/></Button></div>
        <h2>{row?.title ?? id}</h2><div className="sheet-sub">{row && <><Badge>{row.stage.replace('_', ' ')}</Badge><span>updated {clock(row.updated) || 'unknown'}</span></>}</div></div>
      {!d ? <div className="sheet-body"><section><p className="t3">Loading…</p></section></div> : <>
        <div className="sheet-meta"><div><div className="lbl"><Icon name="doc" size={12}/>Brief</div><div className="v"><code>{d.brief_path ?? 'none'}</code>{d.brief_commit && <code>{sha7(d.brief_commit)}</code>}</div></div><div><div className="lbl"><Icon name="branch" size={12}/>Lane</div><div className="v"><code>{d.row.lane ?? 'none'}</code>{d.lane_head && <code>{sha7(d.lane_head)}</code>}</div></div><div><div className="lbl"><Icon name="merge" size={12}/>Merge</div><div className="v"><code>{d.merge_sha ? sha7(d.merge_sha) : 'not merged'}</code></div></div></div>
        <div className="sheet-body"><section><div className="ssh"><h3>Evidence</h3><span className="t3">{reached.length} of {d.evidence.length}</span></div><ol className="steps" data-testid="drawer-evidence">{d.evidence.map((e, i) => <li className={`step ${e.matched ? 'ok' : i === firstOpen ? 'next' : 'todo'}`} key={`${e.stage}-${i}`}><span className="node">{e.matched && <Icon name="check" size={11}/>}</span><div><div className="sn">{e.stage.replace('_', ' ')}{i === firstOpen && <span className="nxt">next</span>}</div><div className="sd">{e.source}: {e.detail}</div></div></li>)}</ol>
          {running && <div className="blk"><div className="blk-h"><span className="pulse"/><b>Running now</b><div className="r">{minutes(running.age_min)}</div></div><div className="files">{running.kind} · {running.state}</div></div>}
          {showExplain && explained?.id === id && <ol className="steps" data-testid="drawer-explain">{explained.chain.map((e, i) => <li className={`step ${e.matched ? 'ok' : 'todo'}`} key={i}><span className="node">{e.matched && <Icon name="check" size={11}/>}</span><div><div className="sn">{e.stage.replace('_', ' ')}</div><div className="sd">{e.source}: {e.detail}</div></div></li>)}</ol>}
        </section><section>
          {d.report && <div className="blk" data-testid="drawer-report"><div className="blk-h"><Icon name="agent" size={14}/><b>Lane report</b><div className="r"><Badge tone="ok">Accepted {d.report.accepted}</Badge></div></div><div className="stats">{d.report.numbers.map((n, i) => <div key={i}><span className="v">{n}</span></div>)}{d.report.gate && <div><span className="k">Gate</span><span className="v">{d.report.gate}</span></div>}</div><div className="files"><div className="lbl">Changed · {d.report.changed.length} files</div>{d.report.changed.map((f) => <div className="f" key={f}><Icon name="file" size={12}/>{f}</div>)}</div></div>}
          {review && <div className="blk"><div className="blk-h"><Icon name="eye" size={14}/><b>Review</b><span className="t3">by {review.reviewer}</span><div className="r"><Badge tone="warn">{review.verdict.replaceAll('_', ' ')}</Badge></div></div>{review.lenses.map((lens) => <div className="lens" key={lens.name}><span className="ln">{lens.name}</span><span className="lb"><b className={lens.score >= 8 ? 'ok' : lens.score >= 6 ? 'warn' : 'bad'} ref={(el) => { if (el) el.style.width = `${lens.score * 10}%`; }}/></span><span className="ls">{lens.score}<span>/10</span></span></div>)}<div className="confirmed"><Icon name="checkc" size={14}/><span>{review.confirmed}</span></div><div className="blk-h"><b>Findings</b><span className="t3">{review.findings.length}</span><div className="r"><Button ghost small onClick={() => setShowReview(!showReview)} aria-expanded={showReview}>Review</Button></div></div>{review.findings.map((f) => <div className="fd" key={f.n}><div className="fd-h"><span className={`sev ${f.severity.toLowerCase()}`}>{f.severity}</span><span className="tag">{f.lens}</span><span className="mono t3">#{f.n}</span><code className="at">{f.file}{f.line ? `:${f.line}` : ''}</code></div><div className="fs">{f.summary}</div><div className="fx"><span>Fix</span><b>{f.fix}</b></div>{f.decision && <span className={`dec ${f.decision.value}`}>Decided · {f.decision.value}</span>}</div>)}</div>}
          {!d.report && !review && <div className="sheet-note">No lane report or review is recorded for {id} in this snapshot yet.</div>}
          {showReview && reviewed?.review.id === id && <div data-testid="drawer-review">{reviewed.digest ?? reviewed.review.findings.map((f) => f.summary).join('\n')}</div>}
        </section></div>
      </>}
    </aside>
  </div>;
}
