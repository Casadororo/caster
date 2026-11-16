// The read screens' data (docs/design/app.md §2.2, §2.5 to §2.7): one cell per registry read, for the focused project.
//
// No read loops (§3.8): a cell re-reads only when the part of the snapshot its data depends on changed (its key),
// when the focused project changed, or on F5; never on every `status:changed`. Screens call `sync()` when they open
// and whenever the snapshot or the F5 counter changes, and the cell decides whether a read is due, so each round
// costs at most one read per open screen. The decisions and the queue are in no snapshot field: their keys are the
// read marks of `status:changed`, which Rust announces when the decisions file or the queue folder changed.
//
// A reply counts only while it is the cell's latest read: a slower reply to an older key (a span or a day the owner
// has since left) is dropped. A failed read forgets its key, so the next round or screen visit reads again rather
// than leaving the screen on "Loading…" until F5.

import { get, writable, type Writable } from 'svelte/store';
import type {
  AskList,
  Budget,
  DecisionList,
  NextOutput,
  OwnerState,
  QueueShow,
  QuotaOutput,
  ReviewShow,
  SliceDetail,
  StageExplain,
  StatusSnapshot,
} from '../gen/contracts';
import * as api from '../gen/ipc';
import { marks, read, refreshTick, status, view } from './app';

/** One read of the focused project. */
export interface Cell<T> {
  value: Writable<T | null>;
  /** Reads when the key, the project or the F5 counter changed since the last read (or always with `force`). */
  sync(force?: boolean): Promise<void>;
  /** Forgets the value and the key (tests and project switches). */
  reset(): void;
}

/** What a snapshot says about the stages of the slices: changes when any slice moves. */
export function stagesKey(s: StatusSnapshot): string {
  return s.slices.map((r) => `${r.id}:${r.stage}:${r.flags.join('+')}`).join(',');
}

function cell<T>(op: string, key: (s: StatusSnapshot | null) => string, fetch: (project: string) => Promise<T>): Cell<T> {
  const value = writable<T | null>(null);
  let last: string | null = null;
  /** Bumped by every read and by `reset`: a reply whose number is no longer current is stale. */
  let seq = 0;
  return {
    value,
    async sync(force = false) {
      const project = get(view)?.focused ?? null;
      if (!project) return;
      const k = `${project}|${get(refreshTick)}|${key(get(status))}`;
      if (!force && k === last) return;
      last = k;
      const mine = ++seq;
      const v = await read(op, () => fetch(project));
      if (mine !== seq) return;
      if (v === null) {
        last = null;
        return;
      }
      if (get(view)?.focused === project) value.set(v);
    },
    reset() {
      last = null;
      seq += 1;
      value.set(null);
    },
  };
}

/** The hold, the gates and the protected requests: they follow the owner summary and the slice stages. */
export const ownerState = cell<OwnerState>(
  'owner_state',
  (s) => (s ? JSON.stringify([s.card.hold, s.card.owner, stagesKey(s)]) : ''),
  (p) => api.ownerState(p),
);

/** The open questions: they follow the snapshot's questions. */
export const questions = cell<AskList>(
  'questions',
  (s) => (s ? JSON.stringify([s.card.owner.open_questions, s.questions.map((q) => [q.n, q.answer])]) : ''),
  (p) => api.questions(p),
);

/** The budget: it follows the card's budget and the quota readings. */
export const budget = cell<Budget>(
  'budget',
  (s) => (s ? JSON.stringify([s.card.budget, s.usage]) : ''),
  (p) => api.budget(p),
);

/** The quota history span the Budget screen shows. */
export const span = writable<'90m' | '24h' | '7d'>('24h');

/** The quota readings and their history: they follow the readings and the span. */
export const quota = cell<QuotaOutput>(
  'quota',
  (s) => `${get(span)}|${s ? JSON.stringify(s.usage) : ''}`,
  (p) => api.quota(p, get(span)),
);

/** The decisions: they follow the decisions file's read mark. */
export const decisions = cell<DecisionList>(
  'decisions',
  () => get(marks)?.decisions ?? '',
  (p) => api.decisions(p),
);

/** The queue day the Decisions screen shows (`null`: today). */
export const queueDate = writable<string | null>(null);

/** A day's queue: read when the screen opens, on F5, when the day changes and when the queue folder's mark moved. */
export const queue = cell<QueueShow>(
  'queue_show',
  () => `${get(queueDate) ?? 'today'}|${get(marks)?.queue ?? ''}`,
  (p) => api.queueShow(p, get(queueDate) ?? undefined),
);

/** The ranked next actions: they follow the head, the stages, the owner summary and the hold. */
export const nextActions = cell<NextOutput>(
  'next_actions',
  (s) => (s ? JSON.stringify([s.card.integration.head, stagesKey(s), s.card.owner, s.card.hold]) : ''),
  (p) => api.nextActions(p),
);

/** The slice the Work map's drawer shows. */
export const selected = writable<string | null>(null);

/** The selected slice's row as the snapshot has it: the drawer re-reads when it changes. */
function rowKey(s: StatusSnapshot | null): string {
  const id = get(selected);
  const row = s?.slices.find((r) => r.id === id);
  return `${id}|${row ? `${row.stage}:${row.flags.join('+')}:${row.updated ?? ''}:${row.lane ?? ''}` : ''}`;
}

/** The drawer's slice: its evidence, review and brief. */
export const sliceDetail = cell<SliceDetail>('slice_show', rowKey, (p) => api.sliceShow(p, get(selected) ?? ''));

/** On demand: the evidence chain behind the stage. */
export const sliceExplain = cell<StageExplain>('slice_explain', rowKey, (p) => api.sliceExplain(p, get(selected) ?? ''));

/** On demand: the slice's review. */
export const reviewShow = cell<ReviewShow>('review_show', rowKey, (p) => api.reviewShow(p, get(selected) ?? ''));

/** Every cell, for a reset. */
const ALL: Cell<unknown>[] = [
  ownerState,
  questions,
  budget,
  quota,
  decisions,
  queue,
  nextActions,
  sliceDetail,
  sliceExplain,
  reviewShow,
] as Cell<unknown>[];

/** Back to the start state. */
export function resetReads(): void {
  for (const c of ALL) c.reset();
  span.set('24h');
  queueDate.set(null);
  selected.set(null);
}
