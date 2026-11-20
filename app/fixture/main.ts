// The fixture page of the README screenshots (docs/design/app.md §6.5): the real frame and screens over the fixture
// IPC, which answers every read from the JSON `caster-app --dump-ipc` wrote for the demo project. The hash picks the
// screen, the theme and the drawer's slice (`#/work?theme=dark&slice=W1-SIG`); `#/launcher` shows the launcher over the
// dumped list and `#/setup` the setup flow's Adopt step from the Rust snapshot `launcher__setup_adopt` (§11). Built by
// `npm run build:fixture` into one HTML file that headless Edge opens over file://.
import '../src/styles/theme.css';
import { mount } from 'svelte';
import dump from 'caster-fixture-dump';
import App from '../src/App.svelte';
import { fixtureIpc, setIpc } from '../src/lib/ipc';
import { parseRoute } from '../src/lib/route';
import { screen } from '../src/lib/stores/app';
import { selected } from '../src/lib/stores/reads';
import setupSnap from '../../crates/caster-app/tests/snapshots/launcher__setup_adopt.snap?raw';

/** The JSON of an insta snapshot: what follows its second `---` line. */
function snapshotJson(text: string): unknown {
  const lines = text.replace(/\r\n/g, '\n').split('\n');
  return JSON.parse(lines.slice(lines.indexOf('---', 1) + 1).join('\n'));
}

const route = parseRoute(window.location.hash);
const data = structuredClone(dump);
// The theme the page asks for is the one the app's settings hold, so the frame applies it.
const info = data.app_info as { settings?: { theme?: string } };
if (info.settings) info.settings.theme = route.theme;
const mode =
  route.mode === 'launcher'
    ? { mode: 'launcher', project: null, setup: null, note: '' }
    : route.mode === 'setup'
      ? { mode: 'setup', project: null, setup: snapshotJson(setupSnap.replaceAll('[scratch]/projects-here', '~/projects')), note: '' }
      : undefined;
setIpc(fixtureIpc(data, mode));
document.documentElement.dataset.theme = route.theme;
screen.set(route.screen);
selected.set(route.slice);

const target = document.getElementById('app');
if (target) mount(App, { target });
