// Owner acts from the app (docs/design/app.md §2.2, §2.7, §3.10, D5a). Every act is one command; Rust checks the
// owner, runs the secret lint and opens the native confirm, so nothing here writes or decides anything: the page
// only builds the texts the owner chose and shows what came back.

import { writable } from 'svelte/store';
import type { CasterError, Question, SendResult } from './gen/contracts';
import * as api from './gen/ipc';
import { ownerState, queue, questions } from './stores/reads';

/** The longest texts Rust accepts (§3.4 input rules); the fields stop there. */
export const ANSWER_MAX = 2000;
export const REASON_MAX = 200;
export const NOTE_MAX = 500;

/** What the last act did, for the line under the screen's title. */
export interface ActResult {
  level: 'ok' | 'info' | 'error';
  text: string;
}

export const actResult = writable<ActResult | null>(null);
/** True while an act waits for its confirm: the buttons stay disabled, so one dialog is open at a time. */
export const acting = writable(false);

/** One option of a question as an answer says it: `b (Exponential backoff, 5 tries)`. */
export function optionText(q: Question, key: string): string {
  const o = q.options.find((x) => x.key === key);
  return o ? `${key} (${o.text})` : key;
}

/**
 * The answer text, the cockpit's convention: the picked options in the question's order, each `key (text)`, then
 * the note, joined with `; `, on one line. Empty when nothing was picked and the note is blank.
 */
export function answerText(q: Question, picked: string[], note: string): string {
  const parts = q.options.filter((o) => picked.includes(o.key)).map((o) => optionText(q, o.key));
  const free = note.split(/\r?\n/).map((l) => l.trim()).filter((l) => l !== '').join(' ');
  if (free !== '') parts.push(free);
  return parts.join('; ');
}

/** The default's answer, spelled out: `a (Fixed delay, 3 tries)`; `null` without a default. */
export function defaultText(q: Question): string | null {
  return q.default ? optionText(q, q.default) : null;
}

function message(e: unknown): string {
  if (e && typeof e === 'object' && 'message' in e) return String((e as CasterError).message);
  return String(e);
}

/** What a hand-off to the orchestrator did, for the result line. */
function toldText(t: SendResult | null): string {
  if (!t) return '';
  return ` ${t.note}`;
}

/** The outcome of any act command. */
interface Outcome {
  cancelled: boolean;
  told: SendResult | null;
}

/**
 * Runs one act: Rust opens the native confirm and answers once the owner pressed a button. A cancelled act wrote
 * nothing; a recorded one refreshes the reads it changed.
 */
export async function act(what: string, f: () => Promise<Outcome>): Promise<boolean> {
  acting.set(true);
  try {
    const out = await f();
    if (out.cancelled) {
      actResult.set({ level: 'info', text: `${what}: cancelled, nothing was written.` });
      return false;
    }
    actResult.set({ level: 'ok', text: `${what}: recorded.${toldText(out.told)}` });
    await Promise.all([ownerState.sync(true), questions.sync(true), queue.sync(true)]);
    return true;
  } catch (e) {
    actResult.set({ level: 'error', text: `${what}: ${message(e)}` });
    return false;
  } finally {
    acting.set(false);
  }
}

/** An act key of Needs you (§2.10), with a counter so the same key pressed twice is seen twice. */
export const actKey = writable<{ key: string; seq: number } | null>(null);
let keySeq = 0;

/** Hands an act key to the Needs you screen; it only ever opens a confirm. */
export function pressActKey(key: string): void {
  keySeq += 1;
  actKey.set({ key, seq: keySeq });
}

export const hold = (project: string, reason: string) =>
  act('Hold', () => api.actHold(project, reason.trim() === '' ? undefined : reason.trim()));
export const go = (project: string) => act('Go', () => api.actGo(project));
export const signoff = (project: string, gate: string) => act(`Sign-off of ${gate}`, () => api.actSignoff(project, gate));
export const answer = (project: string, n: number, text: string) => act(`Q${n}`, () => api.actAnswer(project, n, text));
export const allowProtected = (project: string, id: string) =>
  act(`Protected paths of ${id}`, () => api.actAllowProtected(project, id));
export const queueNote = (project: string, text: string) => act('Queue note', () => api.queueNote(project, text));

/** Back to the start state (tests). */
export function resetActs(): void {
  actResult.set(null);
  acting.set(false);
  actKey.set(null);
}
