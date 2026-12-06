// The one module that talks to Rust (docs/design/app.md §3.1, §6.3): commands through `invoke`, events through
// `listen`. Three implementations share one interface: the real one (Tauri), a fixture one that answers from the
// JSON `caster-app --dump-ipc` writes (screenshots, §6.5), and a test one that answers from the Rust insta snapshots.
// Generated wrappers in `gen/ipc.ts` call `ipc()`, so screens never import Tauri directly.

import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';

export type Unlisten = () => void;

export interface Ipc {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten>;
}

/** The real IPC: Tauri's `invoke` and `listen`. */
export function realIpc(): Ipc {
  return {
    invoke: <T>(cmd: string, args?: Record<string, unknown>) => tauriInvoke<T>(cmd, args),
    listen: async <T>(event: string, handler: (payload: T) => void) => {
      const un = await tauriListen<T>(event, (e) => handler(e.payload));
      return un;
    },
  };
}

/** An answer: a value, or a function of the arguments. A thrown value (or a rejected promise) is the error. */
export type Answer = unknown | ((args: Record<string, unknown>) => unknown);

/** An IPC that answers from a table and lets a test emit events. */
export interface TestIpc extends Ipc {
  calls: { cmd: string; args: Record<string, unknown> }[];
  emit(event: string, payload: unknown): void;
}

/** The test IPC: commands answer from `answers`; an unknown command rejects like Rust's `USAGE`. */
export function testIpc(answers: Record<string, Answer>): TestIpc {
  const handlers = new Map<string, Set<(p: unknown) => void>>();
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  return {
    calls,
    async invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
      calls.push({ cmd, args });
      if (!(cmd in answers)) {
        throw { code: 'USAGE', category: 'usage', message: `unknown command ${cmd}`, retryable: false };
      }
      const a = answers[cmd];
      return (typeof a === 'function' ? await (a as (x: Record<string, unknown>) => unknown)(args) : a) as T;
    },
    async listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten> {
      const set = handlers.get(event) ?? new Set();
      set.add(handler as (p: unknown) => void);
      handlers.set(event, set);
      return () => set.delete(handler as (p: unknown) => void);
    },
    emit(event: string, payload: unknown) {
      for (const h of handlers.get(event) ?? []) h(payload);
    },
  };
}

/** Per project ID, one command's answer (or `{error}` when it failed). */
export type PerProject = Record<string, unknown>;

/** The JSON of `caster-app --dump-ipc`: each read command's answer. */
export interface Dump {
  app_info: unknown;
  /** What the window shows: the dumped project. */
  app_mode?: unknown;
  /** The launcher's list on the dumped machine. */
  launcher_list?: unknown;
  projects_list: unknown;
  settings_get: unknown;
  diagnostics_get?: unknown;
  project_status: PerProject;
  owner_state?: PerProject;
  questions?: PerProject;
  budget?: PerProject;
  quota?: PerProject;
  decisions?: PerProject;
  queue_show?: PerProject;
  next_actions?: PerProject;
  /** The engine of each project (E4). */
  engine_status?: PerProject;
  /** Per project, per listed step ID: its stream as a feed. */
  step_feed?: Record<string, PerProject>;
  /** Per project, per slice ID. */
  slice_show?: Record<string, PerProject>;
  slice_explain?: Record<string, PerProject>;
  review_show?: Record<string, PerProject>;
  /** The evidence viewer's receipts (SP15.e). */
  proof_show?: Record<string, PerProject>;
}

/**
 * A dumped answer: the value, or its `{error}` thrown as the IPC error; missing is `NOT_FOUND`. A failed read is an
 * object with `error` alone: an answer that merely has an `error` field (the launcher's list) is returned.
 */
function answered(v: unknown, what: string): unknown {
  if (v === undefined) throw { code: 'NOT_FOUND', category: 'flow', message: `no ${what} in the fixture`, retryable: false };
  if (v && typeof v === 'object' && 'error' in v && Object.keys(v).length === 1) throw (v as { error: unknown }).error;
  return v;
}

/**
 * The fixture IPC: answers every read from a dump. `mode` replaces the dumped `app_mode`, so one dump shows the
 * launcher, a setup step or the project.
 */
export function fixtureIpc(dump: Dump, mode?: unknown): TestIpc {
  const view = structuredClone(dump.projects_list) as { focused?: string | null };
  const appMode = mode ?? dump.app_mode;
  const setup = (appMode as { setup?: unknown } | undefined)?.setup;
  const per = (m: PerProject | undefined, cmd: string) => (a: Record<string, unknown>) =>
    answered(m?.[String(a.project)], cmd);
  const bySlice = (m: Record<string, PerProject> | undefined, cmd: string) => (a: Record<string, unknown>) =>
    answered(m?.[String(a.project)]?.[String(a.id)], `${cmd} ${String(a.id)}`);
  return testIpc({
    app_info: dump.app_info,
    app_mode: () => answered(appMode, 'app_mode'),
    launcher_list: () => answered(dump.launcher_list, 'launcher_list'),
    adopt_view: () => answered(setup, 'adopt_view'),
    projects_list: () => view,
    project_status: per(dump.project_status, 'project_status'),
    project_refresh: null,
    project_close: { mode: 'launcher', project: null, setup: null, note: '' },
    window_close: null,
    app_quit: null,
    act_hold: { cancelled: true, recorded: null },
    act_go: { cancelled: true, recorded: null },
    act_answer: { cancelled: true, recorded: null },
    act_signoff: { cancelled: true, recorded: null },
    act_allow_protected: { cancelled: true, recorded: null },
    queue_note: { cancelled: true, recorded: null },
    settings_get: dump.settings_get,
    settings_set: (a: Record<string, unknown>) => ({ ...(dump.settings_get as object), ...(a.patch as object) }),
    diagnostics_get: () => answered(dump.diagnostics_get, 'diagnostics_get'),
    diagnostics_copy: null,
    devtools_open: null,
    owner_state: per(dump.owner_state, 'owner_state'),
    questions: per(dump.questions, 'questions'),
    budget: per(dump.budget, 'budget'),
    quota: per(dump.quota, 'quota'),
    decisions: per(dump.decisions, 'decisions'),
    queue_show: per(dump.queue_show, 'queue_show'),
    next_actions: per(dump.next_actions, 'next_actions'),
    engine_status: per(dump.engine_status, 'engine_status'),
    step_feed: (a: Record<string, unknown>) => answered(dump.step_feed?.[String(a.project)]?.[String(a.step)], `step_feed ${String(a.step)}`),
    act_engine_start: { cancelled: true, recorded: null },
    act_engine_stop: { cancelled: true, recorded: null },
    act_release: { cancelled: true, recorded: null },
    act_request: { cancelled: true, recorded: null },
    act_cancel: { cancelled: true, recorded: null },
    act_go_request: { cancelled: true, recorded: null },
    act_machine: { cancelled: true, recorded: null },
    frontend_error: null,
    slice_show: bySlice(dump.slice_show, 'slice_show'),
    slice_explain: bySlice(dump.slice_explain, 'slice_explain'),
    review_show: bySlice(dump.review_show, 'review_show'),
    proof_show: bySlice(dump.proof_show, 'proof_show'),
    evidence_file: (a: Record<string, unknown>) => answered(undefined, `evidence_file ${String(a.run)}`),
  });
}

let current: Ipc | null = null;

/** Chooses the implementation (main.ts sets the real one; tests their own). */
export function setIpc(i: Ipc): void {
  current = i;
}

/** The implementation in use. */
export function ipc(): Ipc {
  if (!current) current = realIpc();
  return current;
}
