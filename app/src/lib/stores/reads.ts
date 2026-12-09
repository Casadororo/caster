import { createStore, type StoreApi } from 'zustand/vanilla';
import type {
  AskList,
  Budget,
  DecisionList,
  NextOutput,
  OwnerState,
  ProofShow,
  QueueShow,
  QuotaOutput,
  ReviewShow,
  SliceDetail,
  StageExplain,
  StatusSnapshot,
} from '../gen/contracts';
import * as api from '../gen/ipc';
import { read, useAppStore } from './app';

export interface Cell<T> {
  value: StoreApi<T | null>;
  sync(force?: boolean): Promise<void>;
  reset(): void;
}

export function stagesKey(s: StatusSnapshot): string {
  return s.slices.map((r) => `${r.id}:${r.stage}:${r.flags.join('+')}`).join(',');
}

function cell<T>(op: string, key: (s: StatusSnapshot | null) => string, fetch: (project: string) => Promise<T>): Cell<T> {
  const value = createStore<T | null>()(() => null);
  let last: string | null = null;
  let seq = 0;
  return {
    value,
    async sync(force = false) {
      const state = useAppStore.getState();
      const project = state.view?.focused ?? null;
      if (!project) return;
      const k = `${project}|${state.refreshTick}|${key(state.status)}`;
      if (!force && k === last) return;
      last = k;
      const mine = ++seq;
      const v = await read(op, () => fetch(project));
      if (mine !== seq) return;
      if (v === null) {
        last = null;
        return;
      }
      if (useAppStore.getState().view?.focused === project) value.setState(v, true);
    },
    reset() {
      last = null;
      seq += 1;
      value.setState(null, true);
    },
  };
}

// Read again when the snapshot's stamp moves too (the ledger, among others): a refusal that changes no stage, such as a
// rebaseline's `REBASELINE_PENDING` or a protected refusal of a new commit, changes the cards it draws (SP19.f).
export const ownerState = cell<OwnerState>(
  'owner_state',
  (s) => (s ? JSON.stringify([s.card.hold, s.card.owner, stagesKey(s), s.stamp]) : ''),
  (p) => api.ownerState(p),
);
export const questions = cell<AskList>(
  'questions',
  (s) => (s ? JSON.stringify([s.card.owner.open_questions, s.questions.map((q) => [q.n, q.answer])]) : ''),
  (p) => api.questions(p),
);
export const budget = cell<Budget>(
  'budget',
  (s) => (s ? JSON.stringify([s.card.budget, s.usage]) : ''),
  (p) => api.budget(p),
);
export const span = createStore<'90m' | '24h' | '7d'>()(() => '24h');
export const quota = cell<QuotaOutput>(
  'quota',
  (s) => `${span.getState()}|${s ? JSON.stringify(s.usage) : ''}`,
  (p) => api.quota(p, span.getState()),
);
export const decisions = cell<DecisionList>(
  'decisions',
  () => useAppStore.getState().marks?.decisions ?? '',
  (p) => api.decisions(p),
);
export const queueDate = createStore<string | null>()(() => null);
export const queue = cell<QueueShow>(
  'queue_show',
  () => `${queueDate.getState() ?? 'today'}|${useAppStore.getState().marks?.queue ?? ''}`,
  (p) => api.queueShow(p, queueDate.getState() ?? undefined),
);
export const nextActions = cell<NextOutput>(
  'next_actions',
  (s) => (s ? JSON.stringify([s.card.integration.head, stagesKey(s), s.card.owner, s.card.hold]) : ''),
  (p) => api.nextActions(p),
);
export const selected = createStore<string | null>()(() => null);

function rowKey(s: StatusSnapshot | null): string {
  const id = selected.getState();
  const row = s?.slices.find((r) => r.id === id);
  return `${id}|${row ? `${row.stage}:${row.flags.join('+')}:${row.updated ?? ''}:${row.lane ?? ''}` : ''}`;
}

export const sliceDetail = cell<SliceDetail>('slice_show', rowKey, (p) => api.sliceShow(p, selected.getState() ?? ''));
export const sliceExplain = cell<StageExplain>('slice_explain', rowKey, (p) => api.sliceExplain(p, selected.getState() ?? ''));
export const reviewShow = cell<ReviewShow>('review_show', rowKey, (p) => api.reviewShow(p, selected.getState() ?? ''));
/** `proof_show`'s answer with the project and the slice it was read for. */
export interface ProofShown {
  project: string;
  id: string;
  shown: ProofShow;
}
/** The evidence viewer's receipts (SP15.e): read again when the slice's row or the integration head moves. */
export const proofShow = cell<ProofShown>(
  'proof_show',
  (s) => `${rowKey(s)}|${s?.card.integration.head ?? ''}`,
  async (p) => {
    const id = selected.getState() ?? '';
    return { project: p, id, shown: await api.proofShow(p, id) };
  },
);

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
  proofShow,
] as Cell<unknown>[];

export function resetReads(): void {
  for (const c of ALL) c.reset();
  span.setState('24h');
  queueDate.setState(null);
  selected.setState(null);
}
