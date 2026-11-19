// The app's state on the frontend: what Rust last said, and the UI's own choices (screen, theme, dialogs).
// Every value comes from a command or an event; nothing here is computed from the disk.

import { get, writable } from 'svelte/store';
import type { AppInfo, CasterError, FeedAppended, Notice, ProjectsView, ReadMarks, StatusSnapshot, Theme } from '../gen/contracts';
import * as api from '../gen/ipc';

export type ScreenId = 'needs' | 'projects' | 'session' | 'work' | 'budget' | 'decisions' | 'settings';

/** The rail, in the order of Ctrl+1 … Ctrl+6. `ready` screens are built; the others arrive with later versions. */
export const SCREENS: { id: ScreenId; label: string; ready: boolean }[] = [
  { id: 'needs', label: 'Needs you', ready: true },
  { id: 'projects', label: 'Projects', ready: true },
  { id: 'session', label: 'Session', ready: true },
  { id: 'work', label: 'Work map', ready: true },
  { id: 'budget', label: 'Budget', ready: true },
  { id: 'decisions', label: 'Decisions', ready: true },
];

export const info = writable<AppInfo | null>(null);
export const view = writable<ProjectsView | null>(null);
/** The focused project's last snapshot. */
export const status = writable<StatusSnapshot | null>(null);
/** The focused project's read marks (decisions, queue) from its last `status:changed`; `null` before the first. */
export const marks = writable<ReadMarks | null>(null);
/** Reads that failed: `op: message`, shown in the amber strip; the last good data stays visible. */
export const readErrors = writable<string[]>([]);
export const notices = writable<Notice[]>([]);
/** The latest focused-project feed delta, including whether it replaces the visible page. */
export const feedEvent = writable<FeedAppended | null>(null);
export const screen = writable<ScreenId>('projects');
export const theme = writable<Theme>('system');
export const switcherOpen = writable(false);
export const helpOpen = writable(false);
/** Bumped by F5: the open screen's reads run again even when the snapshot did not change. */
export const refreshTick = writable(0);

const THEMES: Theme[] = ['system', 'dark', 'light'];

/** Back to the start state (tests mount the app several times in one module). */
export function reset(): void {
  info.set(null);
  view.set(null);
  status.set(null);
  marks.set(null);
  readErrors.set([]);
  notices.set([]);
  feedEvent.set(null);
  screen.set('projects');
  theme.set('system');
  switcherOpen.set(false);
  helpOpen.set(false);
  refreshTick.set(0);
}

function message(e: unknown): string {
  if (e && typeof e === 'object' && 'message' in e) return String((e as CasterError).message);
  return String(e);
}

/** Runs a read; a failure goes to the amber strip under its op name. */
export async function read<T>(op: string, f: () => Promise<T>): Promise<T | null> {
  try {
    const v = await f();
    readErrors.update((xs) => xs.filter((x) => !x.startsWith(`${op}:`)));
    return v;
  } catch (e) {
    readErrors.update((xs) => [...xs.filter((x) => !x.startsWith(`${op}:`)), `${op}: ${message(e)}`]);
    return null;
  }
}

/** Applies a theme to the page: `data-theme` on the root element (the CSS picks the colours). */
export function applyTheme(t: Theme): void {
  theme.set(t);
  if (typeof document !== 'undefined') document.documentElement.dataset.theme = t;
}

/** Loads the focused project's snapshot. */
export async function loadStatus(): Promise<void> {
  const id = get(view)?.focused;
  if (!id) {
    status.set(null);
    return;
  }
  const s = await read('project_status', () => api.projectStatus(id));
  if (s) status.set(s);
}

/**
 * Event subscriptions, then the first load. The listeners come first: the worker starts its first round before the
 * page exists and announces it only once, so an event that arrives while the first reads are in flight must not be
 * lost. Such an event is at least as new as the `projects_list` answer it overtakes, so that answer is then dropped.
 */
export async function boot(): Promise<void> {
  let viewEvents = 0;
  await api.onProjectsChanged((v) => {
    viewEvents += 1;
    view.set(v);
  });
  await api.onStatusChanged((ev) => {
    if (ev.project === get(view)?.focused) {
      marks.set(ev.marks);
      status.set(ev.status);
    }
  });
  await api.onFeedAppended((ev) => {
    if (ev.project === get(view)?.focused) feedEvent.set(ev);
  });
  await api.onAppNotice((n) => notices.update((xs) => [...xs.slice(-4), n]));
  await api.onAppOpenNeeds(() => screen.set('needs'));
  // The owner check found before an act changed (a CLI of another version): the act buttons follow it.
  await api.onOwnerChanged((c) => info.update((i) => (i ? { ...i, owner: c } : i)));
  const i = await read('app_info', () => api.appInfo());
  if (i) {
    info.set(i);
    applyTheme(i.settings.theme);
    if (i.open_needs) screen.set('needs');
  }
  const seen = viewEvents;
  const v = await read('projects_list', () => api.projectsList());
  if (v && viewEvents === seen) view.set(v);
  await loadStatus();
}

/** Focuses a project: Rust queues its round first; its last snapshot shows at once. */
export async function focus(id: string): Promise<void> {
  const v = await read('focus_project', () => api.focusProject(id));
  if (v) {
    view.set(v);
    marks.set(null);
  }
  await loadStatus();
}

/** The project before or after the focused one, in card order. */
export async function step(by: -1 | 1): Promise<void> {
  const v = get(view);
  if (!v || v.projects.length === 0) return;
  const i = v.projects.findIndex((p) => p.id === v.focused);
  const next = v.projects[(i + by + v.projects.length) % v.projects.length];
  if (next) await focus(next.id);
}

/** Refresh now (F5): a forced round for the focused project, or every project when none is focused. */
export async function refresh(): Promise<void> {
  const id = get(view)?.focused ?? null;
  refreshTick.update((n) => n + 1);
  await read('project_refresh', () => api.projectRefresh(id ?? undefined));
}

/** Cycles the theme (Ctrl+Shift+L) and saves it. */
export async function cycleTheme(): Promise<void> {
  const next = THEMES[(THEMES.indexOf(get(theme)) + 1) % THEMES.length] ?? 'system';
  applyTheme(next);
  await read('settings_set', () => api.settingsSet({ theme: next }));
}
