// The accept card of Needs you (docs/design/specialists.md §6.5, SP19.f): a before-and-after card per rebaseline that
// waits for the owner. Per item, each candidate golden beside the current golden it replaces (and the difference map
// the evidence carries), the sha8 the accept binds, and Accept… through the owner check and the native dialog. The
// card is drawn from `owner state`'s `rebaseline` row; Rust reads that row again before the dialog and after it, and
// refuses when the commit or the proof moved. The frame (`AcceptCard`) takes any receipt and any commit, so a
// re-measure's card (SP19.e) can reuse it with its own source and act.

import { useEffect, useState, type ReactNode } from 'react';
import type { ProofShowReceipt, RebaselineRequest } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { message } from '../lib/acts';
import { clock } from '../lib/format';
import { CandidateBeside, type At } from '../screens/Evidence';
import { Button } from './ds/Button';
import { Chip } from './ds/Chip';
import { Icon } from './ds/Icon';

/** Where a card's candidates are read, and the receipt that holds them; `error` when it could not be read. */
export interface AcceptSource {
  at: At;
  receipt: ProofShowReceipt;
}

/** The frame of an accept card: a heading, the items with their candidates beside their goldens, the commit the accept
 * binds by its sha8, and the act's controls. */
export function AcceptCard({ testid, heading, sha, items, source, error, children }: {
  testid: string;
  heading: ReactNode;
  sha: string;
  items: string[];
  source: AcceptSource | null;
  error: string | null;
  children: ReactNode;
}) {
  return <section className="box accept-card" data-testid={testid}>
    <div className="accept-h">{heading}<span className="sp"/><code data-testid="accept-sha" title={sha}>commit {sha.slice(0, 8)}</code></div>
    {error ? <p className="ev-err" role="alert">{error}</p>
      : !source ? <p className="t3 accept-h">Reading the candidates…</p>
        : items.map((item) => <CandidateBeside key={`${source.at.subject}|${source.receipt.step}|${item}`} at={source.at} receipt={source.receipt} item={item}/>)}
    <div className="accept-f">{children}</div>
  </section>;
}

/** The receipt of slice `id` whose proof step is `step` and whose subject is `subject`, read from `proof show`, with
 * its position for the reads; an error when it is not listed (the receipts moved since the card's row was read). */
async function receiptOf(project: string, id: string, step: string, subject: string): Promise<AcceptSource> {
  const shown = await api.proofShow(project, id);
  const n = shown.receipts.findIndex((r) => r.step === step && r.subject === subject);
  const receipt = shown.receipts[n];
  if (!receipt) throw new Error(`The receipt of proof ${step} is no longer listed for ${id}: look again once the state is read anew.`);
  return { at: { project, id, receipt: n, subject }, receipt };
}

/** One rebaseline that waits for the owner's accept, as `owner state` lists it. */
export function RebaselineCard({ project, wait, can, acting, off, onAccept }: {
  project: string;
  wait: RebaselineRequest;
  can: boolean;
  acting: boolean;
  off: { label: string; why: string } | null;
  onAccept: () => void;
}) {
  const [source, setSource] = useState<AcceptSource | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The card is keyed by its project, slice, commit and proof step: a new one mounts afresh.
  useEffect(() => {
    let live = true;
    receiptOf(project, wait.id, wait.step, wait.subject)
      .then((s) => { if (live) setSource(s); })
      .catch((e: unknown) => { if (live) setError(message(e)); });
    return () => { live = false; };
  }, [project, wait.id, wait.step, wait.subject]);
  // Accept only what the card shows: the receipt read, and a run in report mode of every item.
  const shown = source !== null && error === null && wait.items.every((item) => source.receipt.items.some((it) => it.report && it.item === item));
  const heading = <><Chip id={wait.id}/><span>rebaselines <b className="mono">{wait.items.join(', ')}</b></span><span className="t3">refused at {clock(wait.at)} (REBASELINE_PENDING) · proof {wait.step}</span></>;
  return <AcceptCard testid="needs-rebaseline" heading={heading} sha={wait.sha} items={wait.items} source={source} error={error}>
    <span className="t3">Your accept binds commit {wait.sha.slice(0, 8)} and these candidates: they become the goldens when it merges. A new lane commit, or a proof that runs again, asks again.</span>
    <span className="sp"/>
    {can ? <Button primary small data-testid="act-accept" disabled={acting || !shown} title={shown ? undefined : 'The candidates are not shown: nothing to accept from this card'} onClick={onAccept}>Accept…</Button>
      : off && <span className="t3" data-testid="accept-off" title={off.why}><Icon name="lock" size={12}/>{off.label}</span>}
  </AcceptCard>;
}
