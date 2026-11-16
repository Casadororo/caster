// Hash routes of the fixture page (docs/design/app.md §6.5): `#/needs?theme=dark&slice=G1-S1` opens a screen in a
// theme, with the Work map's drawer on one slice. The app itself keeps its screen in a store.

import type { Theme } from './gen/contracts';
import type { ScreenId } from './stores/app';

export interface Route {
  screen: ScreenId;
  theme: Theme;
  slice: string | null;
}

const SCREEN_IDS: ScreenId[] = ['needs', 'projects', 'session', 'work', 'budget', 'decisions'];
const THEMES: Theme[] = ['system', 'dark', 'light'];

/** The route of a location hash; anything unknown falls back to Projects in the system theme. */
export function parseRoute(hash: string): Route {
  const [path = '', query = ''] = hash.replace(/^#\/?/, '').split('?');
  const params = new URLSearchParams(query);
  const screen = SCREEN_IDS.find((s) => s === path) ?? 'projects';
  const theme = THEMES.find((t) => t === params.get('theme')) ?? 'system';
  const slice = params.get('slice');
  return { screen, theme, slice: slice && /^[A-Za-z0-9._-]{1,64}$/.test(slice) ? slice : null };
}
