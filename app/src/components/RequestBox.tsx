import { useEffect, useState } from 'react';
import { useStore } from 'zustand';
import type { OwnerRequest, RequestQuote, SpecialistLabel } from '../lib/gen/contracts';
import * as acts from '../lib/acts';
import { specialistName } from '../lib/engine';
import { count, minutes } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { ownerState } from '../lib/stores/reads';
import { Button } from './ds/Button';

/** A held quote in words: `22 tasks, ~9h (from 20 merged slices)`. */
export function quoteText(q: RequestQuote): string {
  const eta = q.eta_min === null ? 'no estimate yet' : `~${minutes(q.eta_min)} (from ${count(q.eta_sample, 'merged slice')})`;
  return `${count(q.tasks, 'task')}, ${eta}`;
}

/** The request box (specialists §5.1, §9.5): ask a specialist or the Head, and act on the requests `owner state`
 *  lists: Cancel… on each open one and on one whose quote waits for the go, and Go… on that quote. Owner state is read
 *  only while the card counts an open request or names a waiting quote. The names are only labels and the IDs only
 *  keys: the ops resolve and check what is sent, and the owner confirms in the native dialog, which shows the request
 *  and its quote as Rust reads them. */
export function RequestBox({ project, specialists, can }: { project: string; specialists: SpecialistLabel[]; can: boolean }) {
  const acting = useStore(acts.acting);
  const owner = useStore(ownerState.value);
  const status = useAppStore((s) => s.status);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const [to, setTo] = useState('head');
  const [text, setText] = useState('');
  const sel = to === 'head' || specialists.some((s) => s.id === to) ? to : 'head';
  const open = status?.card.owner.open_requests ?? 0;
  const waiting = status?.card.owner.quote_waiting ?? '';
  const any = open > 0 || waiting !== '';
  const requests: OwnerRequest[] = any ? owner?.requests ?? [] : [];

  useEffect(() => { if (any) void ownerState.sync(); }, [any, status, refreshTick]);

  function who(ids: string[]): string {
    return ids.map((id) => {
      const label = specialists.find((s) => s.id === id);
      return label ? specialistName(label) : id === 'head' ? 'Head' : id;
    }).join(', ');
  }

  async function ask() {
    const t = text.trim();
    if (!t || acting) return;
    if (await acts.request(project, sel, t)) setText('');
  }

  return <section className="box request-box" data-testid="request-box" aria-label="Ask the team">
    <div className="sh"><h2>Ask the team</h2></div>
    {can ? <form className="request-add" data-testid="request-add" onSubmit={(e) => { e.preventDefault(); void ask(); }}>
      <select className="sel" data-testid="request-to" aria-label="Ask" value={sel} onChange={(e) => setTo(e.target.value)}>
        <option value="head">Head</option>
        {specialists.filter((s) => s.id !== 'head').map((s) => <option value={s.id} key={s.id}>{specialistName(s)}</option>)}
      </select>
      <input className="inp" data-testid="request-text" aria-label="What you want" placeholder="What do you want?" maxLength={acts.REQUEST_MAX} value={text} onChange={(e) => setText(e.target.value)}/>
      <Button primary type="submit" data-testid="act-request" disabled={acting || !text.trim()}>Ask…</Button>
    </form> : <p className="t3" data-testid="request-off">Owner acts are off.</p>}
    {requests.length === 0
      ? <p className="t3 request-none" data-testid="requests-none">{any ? [open > 0 ? `${count(open, 'open request')}.` : '', waiting ? `${waiting}'s quote waits for your go.` : ''].filter((x) => x).join(' ') : 'No open request.'}</p>
      : <ul className="request-list" data-testid="request-list" aria-label="Your requests">
        {requests.map((r) => <li className="request-row" data-testid="request-row" key={r.id}>
          <div className="request-top"><span className="mono">{r.id}</span><span className="t3">to {who(r.to)}</span>
            {r.quote ? <span className="request-quote" data-testid="request-quote">{quoteText(r.quote)} · waits for your go</span> : <span className="t3" data-testid="request-open">open</span>}</div>
          <div className="request-text" title={r.text}>{r.text}</div>
          {can && <div className="request-acts">
            {r.quote?.go && <Button small primary data-testid="act-go-request" disabled={acting} onClick={() => void acts.goRequest(project, r.id)}>Go…</Button>}
            <Button small data-testid="act-cancel-request" disabled={acting} onClick={() => void acts.cancelRequest(project, r.id)}>Cancel…</Button>
          </div>}
        </li>)}
      </ul>}
  </section>;
}
