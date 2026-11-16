// The frontend tests answer commands from the Rust insta snapshots (docs/design/app.md §6.3), so both sides test
// against one set of data: `crates/caster-app/tests/snapshots/reads__<name>.snap`, the JSON after the insta header.

import { testIpc, type TestIpc, type Answer } from '../src/lib/ipc';

const files = import.meta.glob('../../crates/caster-app/tests/snapshots/*.snap', {
  query: '?raw',
  import: 'default',
  eager: true,
}) as Record<string, string>;

/** The JSON of one snapshot of `tests/reads.rs`. */
export function snapshot<T = unknown>(name: string): T {
  const key = Object.keys(files).find((k) => k.endsWith(`/reads__${name}.snap`));
  if (!key) throw new Error(`no snapshot reads__${name}.snap`);
  const lines = (files[key] ?? '').replace(/\r\n/g, '\n').split('\n');
  const second = lines.indexOf('---', 1);
  return JSON.parse(lines.slice(second + 1).join('\n')) as T;
}

/** A test IPC answering every D1a command from the snapshots; `over` replaces some answers. */
export function snapshotIpc(over: Record<string, Answer> = {}): TestIpc {
  return testIpc({
    app_info: snapshot('app_info'),
    projects_list: snapshot('projects_list'),
    focus_project: snapshot('focus_project'),
    project_status: snapshot('project_status'),
    project_refresh: null,
    settings_get: snapshot('settings_get'),
    settings_set: (a: Record<string, unknown>) => ({
      ...(snapshot('settings_get') as object),
      ...(a.patch as object),
    }),
    ...over,
  });
}

/** Lets pending promises and Svelte's updates settle. */
export async function settle(): Promise<void> {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
}
