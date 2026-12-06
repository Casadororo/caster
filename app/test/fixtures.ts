// The frontend tests answer commands from the Rust insta snapshots (docs/design/app.md §6.3), so both sides test
// against one set of data: `crates/caster-app/tests/snapshots/<file>__<name>.snap`, the JSON after the insta header.

import { testIpc, type TestIpc, type Answer } from '../src/lib/ipc';
import type { LauncherView } from '../src/lib/gen/contracts';

const files = import.meta.glob('../../crates/caster-app/tests/snapshots/*.snap', {
  query: '?raw',
  import: 'default',
  eager: true,
}) as Record<string, string>;

/** The JSON of one snapshot of `tests/reads.rs`, or of another test file of the crate (`acts`). */
export function snapshot<T = unknown>(name: string, file = 'reads'): T {
  const key = Object.keys(files).find((k) => k.endsWith(`/${file}__${name}.snap`));
  if (!key) throw new Error(`no snapshot ${file}__${name}.snap`);
  const lines = (files[key] ?? '').replace(/\r\n/g, '\n').split('\n');
  const second = lines.indexOf('---', 1);
  return JSON.parse(lines.slice(second + 1).join('\n')) as T;
}

/** A snapshot's answer: its value, or its `error` thrown as the IPC error (`review_show` of a slice without one). */
function answerOf(name: string): unknown {
  const v = snapshot<Record<string, unknown>>(name);
  if (v && typeof v === 'object' && 'error' in v) throw v.error;
  return v;
}

/** A slice command answering for the snapshot's slice (G1-S1) only, as Rust answers an unknown ID. */
function forSlice(name: string): Answer {
  return (a: Record<string, unknown>) => {
    if (a.id !== 'G1-S1') throw { code: 'USAGE', category: 'usage', message: `"${String(a.id)}" is not a known slice`, retryable: false };
    return answerOf(name);
  };
}

/** The launcher's list snapshot with a distinct key per row (the snapshot redacts every key to `[key]`). */
export function launcherList(): LauncherView {
  const v = snapshot<LauncherView>('list', 'launcher');
  return { ...v, projects: v.projects.map((p, i) => ({ ...p, key: `p${i}` })) };
}

/** A test IPC answering every command from the snapshots; `over` replaces some answers. */
export function snapshotIpc(over: Record<string, Answer> = {}): TestIpc {
  return testIpc({
    owner_state: () => answerOf('owner_state'),
    questions: () => answerOf('questions'),
    budget: () => answerOf('budget'),
    quota: () => answerOf('quota'),
    decisions: () => answerOf('decisions'),
    queue_show: () => answerOf('queue_show'),
    next_actions: () => answerOf('next_actions'),
    slice_show: forSlice('slice_show'),
    slice_explain: forSlice('slice_explain'),
    review_show: forSlice('review_show'),
    proof_show: forSlice('proof_show'),
    evidence_file: (a: Record<string, unknown>) => {
      if (a.id !== 'G1-S1') throw { code: 'USAGE', category: 'usage', message: `"${String(a.id)}" is not a known slice`, retryable: false };
      return answerOf(a.run === 'golden' ? 'evidence_golden' : 'evidence_file');
    },
    app_info: { ...snapshot<Record<string, unknown>>('app_info'), caster_cli: '0.2.0' },
    app_mode: snapshot('app_mode'),
    launcher_list: () => launcherList(),
    projects_list: snapshot('projects_list'),
    project_status: snapshot('project_status'),
    project_refresh: null,
    engine_status: () => snapshot('status_none', 'engine'),
    step_feed: (a: Record<string, unknown>) => { throw { code: 'USAGE', category: 'usage', message: `"${String(a.step)}" is not a step of this project's engine`, retryable: false }; },
    act_engine_start: { cancelled: true, recorded: null },
    act_engine_stop: { cancelled: true, recorded: null },
    act_release: { cancelled: true, recorded: null },
    act_request: { cancelled: true, recorded: null },
    act_cancel: { cancelled: true, recorded: null },
    act_go_request: { cancelled: true, recorded: null },
    act_machine: { cancelled: true, recorded: null },
    frontend_error: null,
    settings_get: snapshot('settings_get'),
    settings_set: (a: Record<string, unknown>) => ({
      ...(snapshot('settings_get') as object),
      ...(a.patch as object),
    }),
    ...over,
  });
}

/** Lets pending promises and React's updates settle. */
export async function settle(): Promise<void> {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
}
