// The `--smoke` self-test (docs/design/app.md §6.4). `watchPage` runs first in main.ts and collects, from the page's
// start, every error, unhandled rejection and CSP violation. In `--smoke` mode Rust emits `smoke:run` until the page
// answers; the page then visits every built screen of the open project (Project, Needs you, Session, Work map, Budget,
// Decisions), waits for its data, counts its `data-testid` landmarks and calls `smoke_report`; without an open project
// it reports the launcher. Rust adds the page origin and the files the app wrote, writes the report and exits.

import { get } from 'svelte/store';
import type { SmokePage, SmokeScreen } from './gen/contracts';
import * as api from './gen/ipc';
import { SCREENS, type ScreenId, mode, readErrors, screen, view } from './stores/app';

/** The longest wait for one screen's data. */
const SCREEN_WAIT_MS = 20_000;

const errors: string[] = [];
const violations: string[] = [];
let watching = false;
let started = false;

/** The message of a thrown value: an IPC error's `message`, else the value as text. */
function describe(r: unknown): string {
  return r && typeof r === 'object' && 'message' in r ? String((r as { message: unknown }).message) : String(r);
}

/** Collects errors, unhandled rejections and CSP violations; call it before anything else runs. */
export function watchPage(w: Window = window): void {
  if (watching) return;
  watching = true;
  w.addEventListener('error', (e: ErrorEvent) => errors.push(`error: ${e.message}`));
  w.addEventListener('unhandledrejection', (e: PromiseRejectionEvent) =>
    errors.push(`unhandled rejection: ${describe(e.reason)}`),
  );
  w.document.addEventListener('securitypolicyviolation', (e: SecurityPolicyViolationEvent) =>
    violations.push(`${e.effectiveDirective} ${e.blockedURI || 'inline'}`),
  );
}

/** Polls `ok` every 50 ms until it holds or `ms` pass; says whether it held. */
async function until(ok: () => boolean, ms: number): Promise<boolean> {
  const end = Date.now() + ms;
  while (!ok()) {
    if (Date.now() >= end) return false;
    await new Promise((r) => setTimeout(r, 50));
  }
  return true;
}

/**
 * Whether a screen shows its data: for Project, the open project's overview once a round ran; for the read screens,
 * their reads answered (`data-ready` on the screen).
 */
function dataShown(id: ScreenId): boolean {
  const el = document.querySelector(`[data-testid="screen-${id}"]`);
  if (!el) return false;
  if (id !== 'project') return el.getAttribute('data-ready') === 'true';
  const v = get(view);
  if (v === null || v.projects.length !== 1) return false;
  return document.querySelector('[data-testid="project-overview"]') !== null;
}

/** Visits one screen and describes what it showed. */
async function visit(id: ScreenId): Promise<SmokeScreen> {
  const t0 = Date.now();
  screen.set(id);
  const shown = await until(() => dataShown(id), SCREEN_WAIT_MS);
  const failedReads = get(readErrors);
  for (const r of failedReads) errors.push(`${id}: ${r}`);
  return {
    name: id,
    landmarks: document.querySelectorAll('[data-testid]').length,
    cards: document.querySelectorAll('[data-testid="project-overview"]').length,
    ms: Date.now() - t0,
    ok: shown && failedReads.length === 0,
  };
}

/** The launcher, when no project is open: its list answered. */
async function visitLauncher(): Promise<SmokeScreen> {
  const t0 = Date.now();
  const shown = await until(
    () => document.querySelector('[data-testid="launcher-row"], [data-testid="launcher-empty"]') !== null,
    SCREEN_WAIT_MS,
  );
  const failedReads = get(readErrors);
  for (const r of failedReads) errors.push(`launcher: ${r}`);
  return {
    name: 'launcher',
    landmarks: document.querySelectorAll('[data-testid]').length,
    cards: 0,
    ms: Date.now() - t0,
    ok: shown && failedReads.length === 0,
  };
}

/** Visits every built screen of the open project (or the launcher) and returns what the page saw. */
export async function runSmoke(): Promise<SmokePage> {
  await until(() => get(mode) !== null, SCREEN_WAIT_MS);
  const screens: SmokeScreen[] = [];
  if (get(mode)?.mode !== 'project') {
    screens.push(await visitLauncher());
    return { screens, errors: [...errors], csp_violations: [...violations] };
  }
  for (const s of SCREENS.filter((x) => x.ready)) screens.push(await visit(s.id));
  screen.set('project');
  return { screens, errors: [...errors], csp_violations: [...violations] };
}

/**
 * Runs the self-test and sends its report. A failure is never lost to the 60 s timeout: when the run throws or the
 * report is refused, a report without screens (so the run fails) carries the cause in `errors`; when even that
 * cannot be sent, the next `smoke:run` starts over.
 */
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
    const failed: SmokePage = {
      screens: [],
      errors: [...(page.errors ?? []), `smoke_report: ${describe(e)}`],
      csp_violations: page.csp_violations ?? [],
    };
    try {
      await api.smokeReport(failed);
    } catch {
      started = false;
    }
  }
}

/** Answers the first `smoke:run` with the self-test's report; later ones are ignored while it runs or once it is sent. */
export async function listenForSmoke(): Promise<void> {
  started = false;
  await api.onSmokeRun(() => {
    if (started) return;
    started = true;
    void answer();
  });
}
