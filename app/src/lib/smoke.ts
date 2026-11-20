import type { SmokePage, SmokeScreen } from './gen/contracts';
import * as api from './gen/ipc';
import { SCREENS, useAppStore, type ScreenId } from './stores/app';

const SCREEN_WAIT_MS = 20_000;
const errors: string[] = [];
const violations: string[] = [];
let watching = false;
let started = false;

function describe(r: unknown): string {
  return r && typeof r === 'object' && 'message' in r ? String((r as { message: unknown }).message) : String(r);
}

export function watchPage(w: Window = window): void {
  if (watching) return;
  watching = true;
  w.addEventListener('error', (e: ErrorEvent) => errors.push(`error: ${e.message}`));
  w.addEventListener('unhandledrejection', (e: PromiseRejectionEvent) => errors.push(`unhandled rejection: ${describe(e.reason)}`));
  w.document.addEventListener('securitypolicyviolation', (e: SecurityPolicyViolationEvent) => violations.push(`${e.effectiveDirective} ${e.blockedURI || 'inline'}`));
}

async function until(ok: () => boolean, ms: number): Promise<boolean> {
  const end = Date.now() + ms;
  while (!ok()) {
    if (Date.now() >= end) return false;
    await new Promise((r) => setTimeout(r, 50));
  }
  return true;
}

function dataShown(id: ScreenId): boolean {
  const el = document.querySelector(`[data-testid="screen-${id}"]`);
  if (!el) return false;
  if (id !== 'project') return el.getAttribute('data-ready') === 'true';
  const v = useAppStore.getState().view;
  return v !== null && v.projects.length === 1 && document.querySelector('[data-testid="project-overview"]') !== null;
}

async function visit(id: ScreenId): Promise<SmokeScreen> {
  const t0 = Date.now();
  useAppStore.setState({ screen: id });
  const shown = await until(() => dataShown(id), SCREEN_WAIT_MS);
  const failedReads = useAppStore.getState().readErrors;
  for (const r of failedReads) errors.push(`${id}: ${r}`);
  return { name: id, landmarks: document.querySelectorAll('[data-testid]').length, cards: document.querySelectorAll('[data-testid="project-overview"]').length, ms: Date.now() - t0, ok: shown && failedReads.length === 0 };
}

async function visitLauncher(): Promise<SmokeScreen> {
  const t0 = Date.now();
  const shown = await until(() => document.querySelector('[data-testid="launcher-row"], [data-testid="launcher-empty"]') !== null, SCREEN_WAIT_MS);
  const failedReads = useAppStore.getState().readErrors;
  for (const r of failedReads) errors.push(`launcher: ${r}`);
  return { name: 'launcher', landmarks: document.querySelectorAll('[data-testid]').length, cards: 0, ms: Date.now() - t0, ok: shown && failedReads.length === 0 };
}

export async function runSmoke(): Promise<SmokePage> {
  await until(() => useAppStore.getState().mode !== null, SCREEN_WAIT_MS);
  const screens: SmokeScreen[] = [];
  if (useAppStore.getState().mode?.mode !== 'project') {
    screens.push(await visitLauncher());
    return { screens, errors: [...errors], csp_violations: [...violations] };
  }
  for (const s of SCREENS.filter((x) => x.ready)) screens.push(await visit(s.id));
  useAppStore.setState({ screen: 'project' });
  return { screens, errors: [...errors], csp_violations: [...violations] };
}

async function answer(): Promise<void> {
  let page: SmokePage;
  try {
    page = await runSmoke();
  } catch (e) {
    page = { screens: [], errors: [...errors, `smoke run: ${describe(e)}`], csp_violations: [...violations] };
  }
  try {
    await api.smokeReport(page);
  } catch (e) {
    const failed: SmokePage = { screens: [], errors: [...(page.errors ?? []), `smoke_report: ${describe(e)}`], csp_violations: page.csp_violations ?? [] };
    try { await api.smokeReport(failed); } catch { started = false; }
  }
}

export async function listenForSmoke(): Promise<void> {
  started = false;
  const unlisten = await api.onSmokeRun(() => {
    if (started) return;
    started = true;
    void answer();
  });
  import.meta.hot?.dispose(unlisten);
}
