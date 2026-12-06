// The engine's state for the Engine panel, Agents and Needs you (docs/design/engine.md §8, §9; brief E4): the
// `engine_status` read kept in a store and re-read while a screen that shows it is open, its words, and the engine
// acts. The acts only ask: Rust runs the owner check and the native confirm (`acts::run`), and Cancel writes nothing.

import { useEffect } from 'react';
import { useStore } from 'zustand';
import type { AppInfo, DueProof, EngineStatus, EngineSummary, FeedItem, MachineCard, OwnerLanguage, SpecialistLabel, StepKind, StepRecord, StepState } from './gen/contracts';
import * as api from './gen/ipc';
import { acting, actResult, message } from './acts';
import { loadStatus, read, useAppStore } from './stores/app';
import { current, engineFor, engineState, nextRead, resetEngine } from './stores/engine';

export { engineState, resetEngine } from './stores/engine';

/** How often an open Engine panel, Agents or Needs you reads the engine again, counted from the end of a read. */
export const ENGINE_POLL_MS = 2500;

// Any change of the focused project drops the last one's engine (`showMode` drops it too, before the switch).
useAppStore.subscribe((s, prev) => {
  if ((s.view?.focused ?? null) !== (prev.view?.focused ?? null)) resetEngine();
});

/** The focused project's last `engine_status`; null before it is read, and for another project's. */
export function useEngineStatus(): EngineStatus | null {
  const project = useAppStore((s) => s.view?.focused ?? null);
  return engineFor(useStore(engineState), project);
}

/** The latest `engine_status` read still in flight: its project and number. */
let inFlight: { project: string; read: number } | null = null;

/**
 * Reads `engine_status` for the focused project; a failed read keeps the last value and names the error. A `poll`
 * skips its tick while a read of the same project is still in flight; an act's read after it always runs, and the
 * later read wins.
 */
export async function syncEngine(poll = false): Promise<void> {
  const project = useAppStore.getState().view?.focused;
  if (!project) return;
  if (poll && inFlight?.project === project) return;
  const mine = nextRead();
  inFlight = { project, read: mine };
  try {
    const v = await read('engine_status', () => api.engineStatus(project));
    if (mine !== current() || !v) return;
    if (useAppStore.getState().view?.focused === project) engineState.setState({ project, status: v }, true);
  } finally {
    if (inFlight?.read === mine) inFlight = null;
  }
}

/**
 * Reads the engine now, again on each refresh and each new card, and [`ENGINE_POLL_MS`] after each read ends while
 * mounted, so two polls never overlap.
 */
export function useEnginePoll(): void {
  const project = useAppStore((s) => s.view?.focused ?? '');
  const tick = useAppStore((s) => s.refreshTick);
  const card = useAppStore((s) => JSON.stringify(s.status?.card.engine ?? null));
  useEffect(() => {
    if (!project) return undefined;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      await syncEngine(true);
      if (alive) timer = setTimeout(() => void poll(), ENGINE_POLL_MS);
    };
    void poll();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [project, tick, card]);
}

/** `HH:MM` local time of a timestamp; empty when there is none. */
export function hhmm(iso: string | null | undefined): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

export interface EngineWords {
  /** `stopped`, `running`, `held`, `waiting`, `limited`. */
  word: string;
  /** What the panel says: `Running`, `Waiting for you`, `Limited until 16:00`. */
  label: string;
  reason: string;
  live: boolean;
  /** The engine ended without a stop: Resume engine… is offered. */
  interrupted: boolean;
}

/** The engine's state in words, from `engine_status` when read, else from the card's summary. */
export function engineWords(status: EngineStatus | null, summary: EngineSummary | null | undefined): EngineWords {
  const word = status?.state ?? summary?.state ?? 'stopped';
  const live = status?.live ?? summary?.live ?? false;
  const reason = status?.reason ?? summary?.reason ?? '';
  const until = hhmm(status?.limited_until);
  const label = word === 'running' ? 'Running'
    : word === 'held' ? 'Held'
    : word === 'waiting' ? 'Waiting for you'
    : word === 'limited' ? (until ? `Limited until ${until}` : 'Limited')
    : 'Stopped';
  return { word, label, reason, live, interrupted: status?.interrupted === true };
}

/** A role as the screens show it: `brief writer`. */
export function roleText(role: string | null | undefined): string {
  return (role ?? '').replace(/_/g, ' ');
}

/** The words of a specialist's line, in the owner's language (specialists §9.5); `pt-BR` first, English the fallback. */
const SPECIALIST_WORDS: Record<OwnerLanguage, { mid: string; asks: string }> = {
  'pt-BR': { mid: 'pleno', asks: 'pergunta' },
  en: { mid: 'mid-level', asks: 'asks' },
};

/** The app's language for these words: the owner language of the settings. */
export function useOwnerLanguage(): OwnerLanguage {
  return useAppStore((s) => s.info?.settings.owner_language) ?? 'en';
}

/** The specialist `id` as `engine status` lists it, or null for none (no ID, or one the config no longer has). */
export function specialistOf(status: EngineStatus | null | undefined, id: string | null | undefined): SpecialistLabel | null {
  return id ? status?.specialists.find((l) => l.id === id) ?? null : null;
}

/** A specialist's display name; its ID when the config gives it none. */
export function specialistName(label: SpecialistLabel): string {
  return label.name || label.id;
}

/** `<nome> · pleno · <frente> · lane` for a step of a specialist (the slice shows beside it); null for any other step. */
export function specialistLine(status: EngineStatus | null | undefined, step: StepRecord, lang: OwnerLanguage): string | null {
  const label = specialistOf(status, step.agent?.specialist);
  if (!label) return null;
  return [specialistName(label), (SPECIALIST_WORDS[lang] ?? SPECIALIST_WORDS.en).mid, label.scope, roleText(step.agent?.role)].filter((x) => x).join(' · ');
}

/** A question's group as Needs you shows it: `<nome> pergunta` for a specialist's ID, the group as it is otherwise. */
export function groupText(status: EngineStatus | null | undefined, group: string, lang: OwnerLanguage): string {
  const label = specialistOf(status, group);
  return label ? `${specialistName(label)} ${(SPECIALIST_WORDS[lang] ?? SPECIALIST_WORDS.en).asks}` : group;
}

/** Names in a sentence: `a`, `a and b`, `a, b and c` (`and` in the owner's language). */
function joined(names: string[], and: string): string {
  if (names.length <= 1) return names[0] ?? '';
  return `${names.slice(0, -1).join(', ')}${and}${names[names.length - 1]}`;
}

/**
 * Who a machine card names (specialists §8): the specialists whose runs take the machine, each by its display name
 * (its ID when the engine names none), in the card's order; the slices when no run's lease reads.
 */
export function machineNames(status: EngineStatus | null | undefined, card: MachineCard): string[] {
  const ids = [...new Set(card.jobs.flatMap((j) => j.specialists))];
  if (ids.length === 0) return card.jobs.map((j) => j.slice);
  return ids.map((id) => {
    const label = specialistOf(status, id);
    return label ? specialistName(label) : id;
  });
}

/** The machine card's question in the owner's language: `Ana precisa da tela por ~30 min. Liberar agora?`. */
export function machineHeadline(status: EngineStatus | null | undefined, card: MachineCard, lang: OwnerLanguage): string {
  const names = machineNames(status, card);
  const many = names.length > 1;
  if (lang === 'pt-BR') {
    const needs = card.display ? (many ? 'precisam da tela' : 'precisa da tela') : (many ? 'precisam da máquina parada' : 'precisa da máquina parada');
    return `${joined(names, ' e ')} ${needs} por ~${card.minutes} min. Liberar agora?`;
  }
  const needs = card.display ? (many ? 'need the screen' : 'needs the screen') : (many ? 'need the machine idle' : 'needs the machine idle');
  return `${joined(names, ' and ')} ${needs} for ~${card.minutes} min. Release it now?`;
}

/** When the card's jobs run without the act, in the owner's language. */
export function machineOtherwise(card: MachineCard, lang: OwnerLanguage): string {
  const many = card.jobs.length > 1;
  if (lang === 'pt-BR') {
    const waits = many ? 'esperam' : 'espera';
    return card.night ? `Senão ${waits} a janela da noite, ${card.night}.` : `Senão ${waits}: [proof] night não define janela.`;
  }
  const waits = many ? 'they wait' : 'it waits';
  return card.night ? `Otherwise ${waits} for the night window, ${card.night}.` : `Otherwise ${waits}: [proof] night sets no window.`;
}

/** What Release… lets go, in the owner's language. */
export function machineOnly(lang: OwnerLanguage): string {
  return lang === 'pt-BR'
    ? 'Liberar solta só estes jobs: um que entrar na fila depois espera por você ou pela noite de novo.'
    : 'Releasing lets go only these jobs: one queued later waits for you or the night again.';
}

/** The Release… button of the machine card, in the owner's language. */
export function machineButton(lang: OwnerLanguage): string {
  return lang === 'pt-BR' ? 'Liberar…' : 'Release…';
}

/**
 * What a proof due and not started waits for (specialists §7.3, §8), for Agents and the Engine panel: its specialist
 * when it starts nothing, the lease another slice's work holds, the machine (Release… on Needs you once the engine
 * queued it, or the night window), or nothing.
 */
export function proofWait(p: DueProof, card: MachineCard | null | undefined): string {
  const waits: string[] = [];
  if (p.stopped) waits.push('its specialist, which starts nothing now');
  if (p.lease) waits.push(p.lease.replace(/`/g, ''));
  if (p.machine) {
    const queued = card?.jobs.some((j) => j.slice === p.slice) ?? false;
    const night = card?.night ? ` or the night window ${card.night}` : '';
    waits.push(queued ? `the machine: Release… on Needs you${night}` : 'the machine: the engine queues it at its next tick');
  }
  return waits.length ? `waits for ${waits.join('; ')}` : 'due: the engine starts it when it can';
}

/** What a step kind does, for a step's title. */
export const KIND_TEXT: Record<StepKind, string> = {
  push: 'Push', merge: 'Merge', worktree: 'Worktree', cleanup: 'Clean up', brief: 'Brief', build: 'Build',
  review: 'Review', plan: 'Plan', decide: 'Decide', fix: 'Fix', slices: 'Slices', proof: 'Proof',
};

/** A step's state in words. */
export const STATE_TEXT: Record<StepState, string> = {
  queued: 'queued', running: 'running', done: 'done', failed: 'failed', waiting_owner: 'waiting for you',
  cancelled: 'cancelled', limited: 'limited',
};

/** Minutes between `from` and `to` (or now), never negative; null when `from` is not a time. */
export function elapsedMin(from: string | null | undefined, to?: string | null, now: number = Date.now()): number | null {
  if (!from) return null;
  const start = new Date(from).getTime();
  const end = to ? new Date(to).getTime() : now;
  if (Number.isNaN(start) || Number.isNaN(end)) return null;
  return Math.max(0, Math.floor((end - start) / 60_000));
}

/**
 * How long a step has run, in minutes: to its end, or to the engine's last tick while it runs (the engine's clock,
 * not this machine's), or to now when the engine never ticked.
 */
export function stepElapsed(step: StepRecord, status: EngineStatus | null): number | null {
  return elapsedMin(step.started_at, step.ended_at ?? status?.last_tick ?? null);
}

/** A cost estimate as `$0.31`; empty when there is none. */
export function usd(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '';
  return `$${n.toFixed(2)}`;
}

/** The order of Agents: running steps first, then those waiting for you, then queued ones, then the rest; newest first within each. */
export function runningFirst(steps: StepRecord[]): StepRecord[] {
  const rank: Record<string, number> = { running: 0, waiting_owner: 1, queued: 2, limited: 3 };
  return steps.map((s, i) => ({ s, i })).sort((a, b) => (rank[a.s.state] ?? 4) - (rank[b.s.state] ?? 4) || a.i - b.i).map((x) => x.s);
}

/** The last line of a step's stream: its last item's last non-empty line, Markdown markers dropped. */
export function lastLine(items: FeedItem[]): string {
  const item = items.at(-1);
  if (!item) return '';
  const line = item.text.split(/\r?\n/).map((l) => l.trim()).filter((l) => l !== '').at(-1) ?? '';
  const plain = line.replace(/[*_`#>]/g, '').trim();
  return plain.length > 160 ? `${plain.slice(0, 159)}…` : plain;
}

/**
 * Why the engine acts are locked, or null when they can run (`canAct`): the owner check's reasons while owner acts
 * are off, else the missing `caster` CLI.
 */
export function actsOff(info: AppInfo | null | undefined): { label: string; why: string } | null {
  if (info?.owner.acts && info.caster_cli) return null;
  if (info?.owner.acts) return { label: 'No caster CLI', why: 'no caster CLI was found beside the app or on PATH' };
  return { label: 'Owner acts are off', why: info?.owner.reasons.join('; ') || 'the owner check did not pass' };
}

interface EngineOutcome<T> {
  cancelled: boolean;
  recorded: T | null;
}

/** One engine act: Rust asks the owner; Cancel writes nothing; the engine and the card are read again after. */
async function engineAct<T>(what: string, f: () => Promise<EngineOutcome<T>>, done: (r: T) => string): Promise<boolean> {
  acting.setState(true);
  try {
    const out = await f();
    if (out.cancelled || out.recorded === null) {
      actResult.setState({ level: 'info', text: `${what}: cancelled, nothing was written.` });
      return false;
    }
    actResult.setState({ level: 'ok', text: done(out.recorded) });
    await Promise.all([syncEngine(), loadStatus()]);
    return true;
  } catch (e) {
    actResult.setState({ level: 'error', text: `${what}: ${message(e)}` });
    return false;
  } finally {
    acting.setState(false);
  }
}

/** Start…, or Resume engine… when the engine was interrupted: one act, `engine.start`. */
export const startEngine = (project: string, resume: boolean) => engineAct(
  resume ? 'Resume engine' : 'Start engine',
  () => api.actEngineStart(project),
  (r) => `The engine ${resume ? 'resumed' : 'started'} (pid ${r.pid}).`,
);

/** Stop…: the engine cancels its running steps, which stay resumable. */
export const stopEngine = (project: string) => engineAct(
  'Stop engine',
  () => api.actEngineStop(project),
  (r) => (r.stopped ? 'The engine stopped.' : 'The stop is asked: the engine stops after its current tick.'),
);

/** Send answers…: the steps waiting on you resume at the engine's next tick. */
export const sendAnswers = (project: string) => engineAct(
  'Send answers',
  () => api.actRelease(project),
  (r) => (r.steps.length ? `Answers sent: ${r.steps.join(', ')} resume${r.steps.length === 1 ? 's' : ''} at the engine's next tick.` : 'Answers sent.'),
);

/** The machine card's jobs as Rust takes them back (`<slice>@<since>`, by spaces): it refuses when others wait. */
export function machineJobs(card: MachineCard): string {
  return card.jobs.map((j) => `${j.slice}@${j.since}`).join(' ');
}

/** Release…: the proof jobs the machine card shows run at the engine's next tick (specialists §8). */
export const releaseMachine = (project: string, card: MachineCard) => engineAct(
  'Release the machine',
  () => api.actMachine(project, machineJobs(card)),
  () => `The machine is released: ${card.jobs.map((j) => j.slice).join(', ')} run${card.jobs.length === 1 ? 's' : ''} at the engine's next tick.`,
);
