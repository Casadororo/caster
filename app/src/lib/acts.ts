import { createStore } from 'zustand/vanilla';
import type { AppInfo, CasterError, Question } from './gen/contracts';
import * as api from './gen/ipc';
import { ownerState, queue, questions } from './stores/reads';

export const ANSWER_MAX = 2000;
export const REASON_MAX = 200;
export const NOTE_MAX = 500;
export const REQUEST_MAX = 1000;
export const REQUEST_ID_MAX = 11;

export function canAct(info: AppInfo | null | undefined): boolean {
  return Boolean(info?.owner.acts && info.caster_cli);
}

export interface ActResult {
  level: 'ok' | 'info' | 'error';
  text: string;
}

export const actResult = createStore<ActResult | null>()(() => null);
export const acting = createStore<boolean>()(() => false);

export function optionText(q: Question, key: string): string {
  const o = q.options.find((x) => x.key === key);
  return o ? `${key} (${o.text})` : key;
}

export function answerText(q: Question, picked: string[], note: string): string {
  const parts = q.options.filter((o) => picked.includes(o.key)).map((o) => optionText(q, o.key));
  const free = note.split(/\r?\n/).map((l) => l.trim()).filter((l) => l !== '').join(' ');
  if (free !== '') parts.push(free);
  return parts.join('; ');
}

export function defaultText(q: Question): string | null {
  return q.default ? optionText(q, q.default) : null;
}

export function message(e: unknown): string {
  if (e && typeof e === 'object' && 'message' in e) return String((e as CasterError).message);
  return String(e);
}

interface Outcome {
  cancelled: boolean;
}

export async function act(what: string, f: () => Promise<Outcome>): Promise<boolean> {
  acting.setState(true);
  try {
    const out = await f();
    if (out.cancelled) {
      actResult.setState({ level: 'info', text: `${what}: cancelled, nothing was written.` });
      return false;
    }
    actResult.setState({ level: 'ok', text: `${what}: recorded.` });
    await Promise.all([ownerState.sync(true), questions.sync(true), queue.sync(true)]);
    return true;
  } catch (e) {
    actResult.setState({ level: 'error', text: `${what}: ${message(e)}` });
    return false;
  } finally {
    acting.setState(false);
  }
}

export const actKey = createStore<{ key: string; seq: number } | null>()(() => null);
let keySeq = 0;

export function pressActKey(key: string): void {
  keySeq += 1;
  actKey.setState({ key, seq: keySeq });
}

export const hold = (project: string, reason: string) => act('Hold', () => api.actHold(project, reason.trim() === '' ? undefined : reason.trim()));
export const go = (project: string) => act('Go', () => api.actGo(project));
export const signoff = (project: string, gate: string) => act(`Sign-off of ${gate}`, () => api.actSignoff(project, gate));
export const answer = (project: string, n: number, text: string) => act(`Q${n}`, () => api.actAnswer(project, n, text));
/** `sha` is the full commit the card showed (empty when the refusal recorded none); Rust refuses when the refusal moved. */
export const allowProtected = (project: string, id: string, sha: string) => act(`Protected paths of ${id}`, () => api.actAllowProtected(project, id, sha));
/** The accept of a rebaseline (specialists §6.5): `sha` is the full refused commit and `step` the proof step its card
 * showed, both from `owner state`; Rust refuses when either moved, and while a proof job runs. */
export const baselineAccept = (project: string, id: string, sha: string, step: string) => act(`Accept of ${id}'s rebaseline`, () => api.actBaselineAccept(project, id, sha, step));
/** The accept of the environment's re-measure (specialists §6.5): `sha` is the re-measured integration head in full and
 * `step` the proof step its card showed, both from `owner state`; Rust refuses when either moved, and while a proof job
 * runs. */
export const remeasureAccept = (project: string, sha: string, step: string) => act(`Accept of the re-measure at ${sha.slice(0, 8)}`, () => api.actRemeasureAccept(project, sha, step));
/** Asks `to` (a specialist's ID, or `head`); the request's ID (`R12`) when the owner confirmed it, else null. */
export async function request(project: string, to: string, text: string): Promise<string | null> {
  const made = { id: null as string | null };
  const ok = await act('Request', async () => {
    const out = await api.actRequest(project, to, text);
    made.id = out.recorded?.act.request ?? null;
    return out;
  });
  return ok ? made.id : null;
}
export const cancelRequest = (project: string, id: string) => act(`Cancel of ${id}`, () => api.actCancel(project, id));
/** The go of a request's held quote (`go --request`): its slices go into the plan; the hold on all work stays. */
export const goRequest = (project: string, id: string) => act(`Go for ${id}`, () => api.actGoRequest(project, id));
export const queueNote = (project: string, text: string) => act('Queue note', () => api.queueNote(project, text));

export function resetActs(): void {
  actResult.setState(null);
  acting.setState(false);
  actKey.setState(null);
}
