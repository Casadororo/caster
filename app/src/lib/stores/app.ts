// The app's state on the frontend: what Rust last said, and the UI's own choices (screen, theme, dialogs).
// Every value comes from a command or an event; nothing here is computed from the disk. The window shows the
// launcher, a setup flow or one open project (docs/design/app.md §11): `mode` says which.

import { get, writable } from 'svelte/store';
import type {
  AppInfo,
  AppMode,
  CasterError,
  FeedAppended,
  Notice,
  ProjectsView,
  ReadMarks,
  StatusSnapshot,
  Theme,
} from '../gen/contracts';
import * as api from '../gen/ipc';

export type ScreenId = 'needs' | 'project' | 'session' | 'work' | 'budget' | 'decisions' | 'settings';

/** The rail, in the order of Ctrl+1 … Ctrl+6. `ready` screens are built; the others arrive with later versions. */
export const SCREENS: { id: ScreenId; label: string; ready: boolean }[] = [
  { id: 'needs', label: 'Needs you', ready: true },
  { id: 'project', label: 'Project', ready: true },
  { id: 'session', label: 'Session', ready: true },
  { id: 'work', label: 'Work map', ready: true },
  { id: 'budget', label: 'Budget', ready: true },
  { id: 'decisions', label: 'Decisions', ready: true },
];

/** What the window shows: the launcher, a setup flow or the open project; `null` before the first answer. */
export const mode = writable<AppMode | null>(null);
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
export const screen = writable<ScreenId>('project');
export const theme = writable<Theme>('system');
export const helpOpen = writable(false);
/** Bumped by F5: the open screen's reads run again even when the snapshot did not change. */
export const refreshTick = writable(0);

const THEMES: Theme[] = ['system', 'dark', 'light'];

/** Back to the start state (tests mount the app several times in one module). */
export function reset(): void {
  mode.set(null);
  info.set(null);
  view.set(null);
  status.set(null);
  marks.set(null);
  readErrors.set([]);
  notices.set([]);
  feedEvent.set(null);
  screen.set('project');
  theme.set('system');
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
  // A second launch, a tray click or a Delete switched what the window shows.
  await api.onModeChanged((m) => void showMode(m));
  const i = await read('app_info', () => api.appInfo());
  if (i) {
    info.set(i);
    applyTheme(i.settings.theme);
    if (i.open_needs) screen.set('needs');
  }
  const m = await read('app_mode', () => api.appMode());
  if (!m) {
    mode.set({ mode: 'launcher', project: null, setup: null, note: '' });
    return;
  }
  mode.set(m);
  if (m.mode !== 'project') return;
  const seen = viewEvents;
  const v = await read('projects_list', () => api.projectsList());
  if (v && viewEvents === seen) view.set(v);
  await loadStatus();
}

/** Shows what Rust says the window shows; a project that opened loads its view and snapshot. */
export async function showMode(m: AppMode): Promise<void> {
  const before = get(mode);
  mode.set(m);
  // A switch (the launcher, a setup flow, another project) starts with no read error and no notice of the last view.
  if (before?.mode !== m.mode || before?.project !== m.project) {
    readErrors.set([]);
    notices.set([]);
  }
  if (m.mode !== 'project') {
    view.set(null);
    status.set(null);
    marks.set(null);
    feedEvent.set(null);
    return;
  }
  if (before?.mode === 'project' && before.project === m.project && get(view)) return;
  status.set(null);
  marks.set(null);
  screen.set('project');
  const v = await read('projects_list', () => api.projectsList());
  if (v) view.set(v);
  await loadStatus();
}

/** Close project (Ctrl+Shift+W): back to the launcher; nothing on disk changes. */
export async function closeProject(): Promise<void> {
  const m = await read('project_close', () => api.projectClose());
  if (m) await showMode(m);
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
