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

/** The JSON of `caster-app --dump-ipc`: each read command's answer. */
export interface Dump {
  app_info: unknown;
  projects_list: unknown;
  project_status: Record<string, unknown>;
  settings_get: unknown;
}

/** The fixture IPC: answers every read from a dump; `focus_project` moves the focus in its copy. */
export function fixtureIpc(dump: Dump): TestIpc {
  const view = structuredClone(dump.projects_list) as { focused?: string | null };
  return testIpc({
    app_info: dump.app_info,
    projects_list: () => view,
    focus_project: (a: Record<string, unknown>) => {
      view.focused = String(a.project);
      return view;
    },
    project_status: (a: Record<string, unknown>) => {
      const s = dump.project_status[String(a.project)];
      if (s && typeof s === 'object' && 'error' in s) throw (s as { error: unknown }).error;
      return s;
    },
    project_refresh: null,
    settings_get: dump.settings_get,
    settings_set: (a: Record<string, unknown>) => ({ ...(dump.settings_get as object), ...(a.patch as object) }),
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
