import { createStore } from 'zustand/vanilla';
import type { CasterError, Question, SendResult } from './gen/contracts';
import * as api from './gen/ipc';
import { ownerState, queue, questions } from './stores/reads';

export const ANSWER_MAX = 2000;
export const REASON_MAX = 200;
export const NOTE_MAX = 500;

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

function message(e: unknown): string {
  if (e && typeof e === 'object' && 'message' in e) return String((e as CasterError).message);
  return String(e);
}

function toldText(t: SendResult | null): string {
  return t ? ` ${t.note}` : '';
}

interface Outcome {
  cancelled: boolean;
  told: SendResult | null;
}

export async function act(what: string, f: () => Promise<Outcome>): Promise<boolean> {
  acting.setState(true);
  try {
    const out = await f();
    if (out.cancelled) {
      actResult.setState({ level: 'info', text: `${what}: cancelled, nothing was written.` });
      return false;
    }
    actResult.setState({ level: 'ok', text: `${what}: recorded.${toldText(out.told)}` });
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
export const allowProtected = (project: string, id: string) => act(`Protected paths of ${id}`, () => api.actAllowProtected(project, id));
export const queueNote = (project: string, text: string) => act('Queue note', () => api.queueNote(project, text));

export function resetActs(): void {
  actResult.setState(null);
  acting.setState(false);
  actKey.setState(null);
}
