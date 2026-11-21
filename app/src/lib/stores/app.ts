import { create } from 'zustand';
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
import { resetEngine } from './engine';

export type ScreenId = 'needs' | 'project' | 'agents' | 'work' | 'budget' | 'decisions' | 'settings' | 'diagnostics';

export const SCREENS: { id: ScreenId; label: string; ready: boolean }[] = [
  { id: 'needs', label: 'Needs you', ready: true },
  { id: 'project', label: 'Overview', ready: true },
  { id: 'agents', label: 'Agents', ready: true },
  { id: 'work', label: 'Work map', ready: true },
  { id: 'budget', label: 'Budget', ready: true },
  { id: 'decisions', label: 'Decisions', ready: true },
];

export interface AppState {
  mode: AppMode | null;
  info: AppInfo | null;
  view: ProjectsView | null;
  status: StatusSnapshot | null;
  marks: ReadMarks | null;
  readErrors: string[];
  notices: Notice[];
  feedEvent: FeedAppended | null;
  screen: ScreenId;
  theme: Theme;
  helpOpen: boolean;
  paletteOpen: boolean;
  refreshTick: number;
}

const initial: AppState = {
  mode: null,
  info: null,
  view: null,
  status: null,
  marks: null,
  readErrors: [],
  notices: [],
  feedEvent: null,
  screen: 'project',
  theme: 'system',
  helpOpen: false,
  paletteOpen: false,
  refreshTick: 0,
};

export const useAppStore = create<AppState>()(() => initial);

export function reset(): void {
  useAppStore.setState(initial, true);
}

function message(e: unknown): string {
  if (e && typeof e === 'object' && 'message' in e) return String((e as CasterError).message);
  return String(e);
}

export async function read<T>(op: string, f: () => Promise<T>): Promise<T | null> {
  try {
    const v = await f();
    useAppStore.setState((s) => ({ readErrors: s.readErrors.filter((x) => !x.startsWith(`${op}:`)) }));
    return v;
  } catch (e) {
    useAppStore.setState((s) => ({
      readErrors: [...s.readErrors.filter((x) => !x.startsWith(`${op}:`)), `${op}: ${message(e)}`],
    }));
    return null;
  }
}

export function applyTheme(t: Theme): void {
  useAppStore.setState({ theme: t });
  if (typeof document !== 'undefined') document.documentElement.dataset.theme = t;
}

export async function loadStatus(): Promise<void> {
  const id = useAppStore.getState().view?.focused;
  if (!id) {
    useAppStore.setState({ status: null });
    return;
  }
  const s = await read('project_status', () => api.projectStatus(id));
  if (s) useAppStore.setState({ status: s });
}

const bootUnlisteners: Array<() => void> = [];

export function disposeBoot(): void {
  for (const unlisten of bootUnlisteners.splice(0)) unlisten();
}

import.meta.hot?.dispose(disposeBoot);

export async function boot(): Promise<void> {
  disposeBoot();
  let viewEvents = 0;
  bootUnlisteners.push(await api.onProjectsChanged((v) => {
    viewEvents += 1;
    useAppStore.setState({ view: v });
  }));
  bootUnlisteners.push(await api.onStatusChanged((ev) => {
    if (ev.project === useAppStore.getState().view?.focused) useAppStore.setState({ marks: ev.marks, status: ev.status });
  }));
  bootUnlisteners.push(await api.onFeedAppended((ev) => {
    if (ev.project === useAppStore.getState().view?.focused) useAppStore.setState({ feedEvent: ev });
  }));
  bootUnlisteners.push(await api.onAppNotice((n) => useAppStore.setState((s) => ({ notices: [...s.notices.slice(-4), n] }))));
  bootUnlisteners.push(await api.onAppOpenNeeds(() => useAppStore.setState({ screen: 'needs' })));
  bootUnlisteners.push(await api.onOwnerChanged((owner) => useAppStore.setState((s) => ({ info: s.info ? { ...s.info, owner } : null }))));
  bootUnlisteners.push(await api.onModeChanged((m) => void showMode(m)));
  const i = await read('app_info', () => api.appInfo());
  if (i) {
    useAppStore.setState({ info: i });
    applyTheme(i.settings.theme);
    if (i.open_needs) useAppStore.setState({ screen: 'needs' });
  }
  const m = await read('app_mode', () => api.appMode());
  if (!m) {
    useAppStore.setState({ mode: { mode: 'launcher', project: null, setup: null, note: '' } });
    return;
  }
  useAppStore.setState({ mode: m });
  if (m.mode !== 'project') return;
  const seen = viewEvents;
  const v = await read('projects_list', () => api.projectsList());
  if (v && viewEvents === seen) useAppStore.setState({ view: v });
  await loadStatus();
}

export async function showMode(m: AppMode): Promise<void> {
  const before = useAppStore.getState().mode;
  useAppStore.setState({ mode: m });
  if (before?.mode !== m.mode || before?.project !== m.project) useAppStore.setState({ readErrors: [], notices: [] });
  if (m.mode !== 'project') {
    resetEngine();
    useAppStore.setState({ view: null, status: null, marks: null, feedEvent: null });
    return;
  }
  if (before?.mode === 'project' && before.project === m.project && useAppStore.getState().view) return;
  resetEngine();
  useAppStore.setState({ status: null, marks: null, screen: 'project' });
  const v = await read('projects_list', () => api.projectsList());
  if (v) useAppStore.setState({ view: v });
  await loadStatus();
}

export async function closeProject(): Promise<void> {
  const m = await read('project_close', () => api.projectClose());
  if (m) await showMode(m);
}

export async function refresh(): Promise<void> {
  const id = useAppStore.getState().view?.focused ?? null;
  useAppStore.setState((s) => ({ refreshTick: s.refreshTick + 1 }));
  await read('project_refresh', () => api.projectRefresh(id ?? undefined));
}

export async function cycleTheme(): Promise<void> {
  const themes: Theme[] = ['system', 'dark', 'light'];
  const current = useAppStore.getState().theme;
  const next = themes[(themes.indexOf(current) + 1) % themes.length] ?? 'system';
  applyTheme(next);
  await read('settings_set', () => api.settingsSet({ theme: next }));
}
