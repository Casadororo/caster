import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { cleanup, render } from '@testing-library/react';
import { App } from '../src/App';
import { setIpc, type TestIpc } from '../src/lib/ipc';
import { listenForSmoke, watchPage } from '../src/lib/smoke';
import { reset } from '../src/lib/stores/app';
import { resetReads } from '../src/lib/stores/reads';
import type { SmokePage } from '../src/lib/gen/contracts';
import { settle, snapshot, snapshotIpc } from './fixtures';

let ipc: TestIpc;
let reports: SmokePage[];
beforeEach(() => { reset(); resetReads(); reports = []; });
afterEach(() => cleanup());
async function mount(over = {}) {
  ipc = snapshotIpc({ smoke_report: (a: Record<string, unknown>) => { reports.push(a.report as SmokePage); return null; }, ...over });
  setIpc(ipc);
  watchPage();
  render(<App/>);
  await listenForSmoke();
  await settle();
}
async function waitForReport(): Promise<SmokePage> {
  for (let i = 0; i < 100 && reports.length === 0; i++) await new Promise((r) => setTimeout(r, 20));
  return reports[0]!;
}

describe('smoke', () => {
  it('visits every project screen and reports its card once', async () => {
    await mount();
    ipc.emit('smoke:run', null);
    ipc.emit('smoke:run', null);
    const page = await waitForReport();
    await settle();
    expect(reports).toHaveLength(1);
    expect(page.screens?.find((s) => s.name === 'project')?.cards).toBe(1);
    expect(page.screens?.map((x) => x.name)).toEqual(['needs', 'project', 'session', 'work', 'budget', 'decisions']);
    expect(page.screens?.every((x) => x.ok && (x.landmarks ?? 0) > 0)).toBe(true);
    expect(page.errors).toEqual([]);
    expect(page.csp_violations).toEqual([]);
    expect(Object.keys(page).sort()).toEqual(['csp_violations', 'errors', 'screens']);
    expect(snapshot('projects_list')).toBeTruthy();
  });
  function refusing(refusals: number) {
    let calls = 0;
    return { smoke_report: (a: Record<string, unknown>) => { calls += 1; if (calls <= refusals) throw { code: 'USAGE', category: 'usage', message: `refused ${calls}`, retryable: false }; reports.push(a.report as SmokePage); return null; } };
  }
  it('sends the cause in a failing report when Rust refuses the report', async () => {
    await mount(refusing(1));
    ipc.emit('smoke:run', null);
    const page = await waitForReport();
    await settle();
    expect(reports).toHaveLength(1);
    expect(page.screens).toEqual([]);
    expect(page.errors).toContain('smoke_report: refused 1');
  });
  it('starts over on the next smoke:run when no report could be sent', async () => {
    await mount(refusing(2));
    ipc.emit('smoke:run', null);
    for (let i = 0; i < 100 && ipc.calls.filter((c) => c.cmd === 'smoke_report').length < 2; i++) await new Promise((r) => setTimeout(r, 20));
    await settle();
    expect(reports).toHaveLength(0);
    ipc.emit('smoke:run', null);
    const page = await waitForReport();
    expect(reports).toHaveLength(1);
    expect(page.screens?.find((s) => s.name === 'project')?.ok).toBe(true);
    expect(page.errors).toEqual([]);
  });
});
