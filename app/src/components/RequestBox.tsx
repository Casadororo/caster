import { useState } from 'react';
import { useStore } from 'zustand';
import type { SpecialistLabel } from '../lib/gen/contracts';
import * as acts from '../lib/acts';
import { specialistName } from '../lib/engine';
import { Button } from './ds/Button';

/** The request box (specialists §5.1, §9.5): ask a specialist or the Head, and cancel a request by its ID. The
 *  names are only labels: the `request` op resolves what is sent, and the owner confirms in the native dialog. */
export function RequestBox({ project, specialists, can }: { project: string; specialists: SpecialistLabel[]; can: boolean }) {
  const acting = useStore(acts.acting);
  const [to, setTo] = useState('head');
  const [text, setText] = useState('');
  const sel = to === 'head' || specialists.some((s) => s.id === to) ? to : 'head';
  const [last, setLast] = useState<string | null>(null);
  const [cancelId, setCancelId] = useState('');

  async function ask() {
    const t = text.trim();
    if (!t || acting) return;
    const id = await acts.request(project, sel, t);
    if (id) { setText(''); setLast(id); setCancelId(id); }
  }

  async function cancel() {
    const id = cancelId.trim();
    if (!id || acting) return;
    if (await acts.cancelRequest(project, id)) { setCancelId(''); if (id.toUpperCase() === last) setLast(null); }
  }

  return <section className="box request-box" data-testid="request-box" aria-label="Ask the team">
    <div className="sh"><h2>Ask the team</h2></div>
    {can ? <>
      <form className="request-add" data-testid="request-add" onSubmit={(e) => { e.preventDefault(); void ask(); }}>
        <select className="sel" data-testid="request-to" aria-label="Ask" value={sel} onChange={(e) => setTo(e.target.value)}>
          <option value="head">Head</option>
          {specialists.filter((s) => s.id !== 'head').map((s) => <option value={s.id} key={s.id}>{specialistName(s)}</option>)}
        </select>
        <input className="inp" data-testid="request-text" aria-label="What you want" placeholder="What do you want?" maxLength={acts.REQUEST_MAX} value={text} onChange={(e) => setText(e.target.value)}/>
        <Button primary type="submit" data-testid="act-request" disabled={acting || !text.trim()}>Ask…</Button>
      </form>
      <form className="request-add" data-testid="request-cancel-form" onSubmit={(e) => { e.preventDefault(); void cancel(); }}>
        <span className="t3" data-testid="request-last">{last ? `Last request: ${last}` : 'Cancel a request by its ID'}</span>
        <input className="inp" data-testid="request-cancel-id" aria-label="Request ID" placeholder="R12" maxLength={acts.REQUEST_ID_MAX} value={cancelId} onChange={(e) => setCancelId(e.target.value)}/>
        <Button type="submit" data-testid="act-cancel-request" disabled={acting || !cancelId.trim()}>Cancel request…</Button>
      </form>
    </> : <p className="t3" data-testid="request-off">Owner acts are off.</p>}
  </section>;
}
