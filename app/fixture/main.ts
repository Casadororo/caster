// The fixture page of the README screenshots (docs/design/app.md §6.5): the real frame and screens over the fixture
// IPC, which answers every read from the JSON `caster-app --dump-ipc` wrote for the demo project. The hash picks the
// screen, the theme and the drawer's slice (`#/work?theme=dark&slice=W1-SIG`). Built by `npm run build:fixture`
// into one HTML file that headless Edge opens over file://.
import '../src/styles/theme.css';
import { mount } from 'svelte';
import dump from 'caster-fixture-dump';
import App from '../src/App.svelte';
import { fixtureIpc, setIpc } from '../src/lib/ipc';
import { parseRoute } from '../src/lib/route';
import { screen } from '../src/lib/stores/app';
import { selected } from '../src/lib/stores/reads';

const route = parseRoute(window.location.hash);
const data = structuredClone(dump);
// The theme the page asks for is the one the app's settings hold, so the frame applies it.
const info = data.app_info as { settings?: { theme?: string } };
if (info.settings) info.settings.theme = route.theme;
setIpc(fixtureIpc(data));
document.documentElement.dataset.theme = route.theme;
screen.set(route.screen);
selected.set(route.slice);

const target = document.getElementById('app');
if (target) mount(App, { target });
