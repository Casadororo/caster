// Hash routes of the fixture page (docs/design/app.md §6.5): `#/needs?theme=dark&slice=G1-S1` opens a screen of the
// open project in a theme, with the Work map's drawer on one slice; `#/launcher` and `#/setup` open the launcher and
// a setup step (§11). The app itself keeps its mode and screen in stores.

import type { ModeWord, Theme } from './gen/contracts';
import type { ScreenId } from './stores/app';

export interface Route {
  mode: ModeWord;
  screen: ScreenId;
  theme: Theme;
  slice: string | null;
}

const SCREEN_IDS: ScreenId[] = ['needs', 'project', 'agents', 'work', 'budget', 'decisions', 'settings', 'diagnostics', 'evidence'];
const THEMES: Theme[] = ['system', 'dark', 'light'];

/** The route of a location hash; anything unknown falls back to the Project screen in the system theme. */
export function parseRoute(hash: string): Route {
  const [path = '', query = ''] = hash.replace(/^#\/?/, '').split('?');
  const params = new URLSearchParams(query);
  const mode: ModeWord = path === 'launcher' ? 'launcher' : path === 'setup' ? 'setup' : 'project';
  const screen = SCREEN_IDS.find((s) => s === path) ?? 'project';
  const theme = THEMES.find((t) => t === params.get('theme')) ?? 'system';
  const slice = params.get('slice');
  return { mode, screen, theme, slice: slice && /^[A-Za-z0-9._-]{1,64}$/.test(slice) ? slice : null };
}
