// The accept card of Needs you (docs/design/specialists.md §6.5, SP19.f): a before-and-after card per rebaseline that
// waits for the owner. Per item, each candidate golden beside the current golden it replaces (and the difference map
// the evidence carries), the sha8 the accept binds, and Accept… through the owner check and the native dialog. The
// card is drawn from `owner state`'s `rebaseline` row; Rust reads that row again before the dialog and after it, and
// refuses when the commit or the proof moved. The frame (`AcceptCard`) takes any receipt and any commit: the
// re-measure's card (`RemeasureCard`, SP19.e) shows, per golden directory the engine captured again under a new proof
// environment, the run's files beside the golden files they replace, bound the same way to the re-measured head and
// its proof step.

import { useEffect, useState, type ReactNode } from 'react';
import type { ProofShowReceipt, RebaselineRequest, RemeasureRequest } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { message } from '../lib/acts';
import { clock } from '../lib/format';
import { sameArgs } from '../lib/evidence';
import { CandidateBeside, type At } from '../screens/Evidence';
import { Button } from './ds/Button';
import { Chip } from './ds/Chip';
import { Icon } from './ds/Icon';

/** Where a card's candidates are read, and the receipt that holds them; `error` when it could not be read. */
export interface AcceptSource {
  at: At;
  receipt: ProofShowReceipt;
}

/** The frame of an accept card: a heading, the items with their candidates beside their goldens (or what `body` draws
 * from the source), the commit the accept binds by its sha8, and the act's controls. */
export function AcceptCard({ testid, heading, sha, items, source, error, body, children }: {
  testid: string;
  heading: ReactNode;
  sha: string;
  items: string[];
  source: AcceptSource | null;
  error: string | null;
  body?: (source: AcceptSource) => ReactNode;
  children: ReactNode;
}) {
  return <section className="box accept-card" data-testid={testid}>
    <div className="accept-h">{heading}<span className="sp"/><code data-testid="accept-sha" title={sha}>commit {sha.slice(0, 8)}</code></div>
    {error ? <p className="ev-err" role="alert">{error}</p>
      : !source ? <p className="t3 accept-h">Reading the candidates…</p>
        : body ? body(source)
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

/** The environment's re-measure that waits for the owner's accept, as `owner state` lists it (specialists §6.5): per
 * golden directory it captures again, the run's files beside the golden files they replace; a directory it keeps is
 * named with why. */
export function RemeasureCard({ project, wait, can, acting, off, onAccept }: {
  project: string;
  wait: RemeasureRequest;
  can: boolean;
  acting: boolean;
  off: { label: string; why: string } | null;
  onAccept: () => void;
}) {
  const [source, setSource] = useState<AcceptSource | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The card is keyed by its project, head and proof step: a new one mounts afresh.
  useEffect(() => {
    let live = true;
    receiptOf(project, 'remeasure', wait.step, wait.subject)
      .then((s) => { if (live) setSource(s); })
      .catch((e: unknown) => { if (live) setError(message(e)); });
    return () => { live = false; };
  }, [project, wait.step, wait.subject]);
  const goldens = wait.goldens ?? [];
  const captured = goldens.filter((g) => !g.kept);
  const kept = goldens.filter((g) => g.kept);
  // Accept only what the card shows: the receipt read, and a run of every directory it captures.
  const shown = source !== null && error === null
    && captured.every((g) => source.receipt.items.some((it) => !it.report && it.item === g.item && sameArgs(it.args, g.args ?? {})));
  const heading = <><span>re-measure of <b className="mono">{wait.specialists.join(', ')}</b></span><span className="t3">{(wait.changes ?? []).join('; ') || 'the proof environment changed'} · ran {clock(wait.at)} · proof {wait.step}</span></>;
  return <AcceptCard testid="needs-remeasure" heading={heading} sha={wait.sha} items={captured.map((g) => g.dir)} source={source} error={error}
    body={(s) => <>
      {captured.length === 0 && <p className="t3">It captures no golden directory again: only the record of the environment and the noise floors change.</p>}
      {captured.map((g) => <CandidateBeside key={`${s.at.subject}|${s.receipt.step}|${g.dir}`} at={s.at} receipt={s.receipt} item={g.item} capture={{ dir: g.dir, args: g.args ?? {} }}/>)}
      {kept.map((g) => <p key={g.dir} className="t3" data-testid="remeasure-kept"><span className="mono">{g.dir}</span>: {g.kept}</p>)}
    </>}>
    <span className="t3">Your accept binds the re-measure at {wait.sha.slice(0, 8)}: the engine commits these goldens, each specialist's record of the environment, and the noise floors that varied. Thresholds never move. A re-measure that runs again asks again.</span>
    <span className="sp"/>
    {can ? <Button primary small data-testid="act-accept-env" disabled={acting || !shown} title={shown ? undefined : 'What it captured is not shown: nothing to accept from this card'} onClick={onAccept}>Accept…</Button>
      : off && <span className="t3" data-testid="accept-env-off" title={off.why}><Icon name="lock" size={12}/>{off.label}</span>}
  </AcceptCard>;
}
