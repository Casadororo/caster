import { createRoot } from 'react-dom/client';
import '../src/styles/tokens.css';
import '../src/styles/ds.css';
import '../src/styles/launcher.css';
import '../src/styles/setup.css';
import '../src/styles/overview.css';
import '../src/styles/screens.css';
import '../src/styles/engine.css';
import dump from 'caster-fixture-dump';
import { App } from '../src/App';
import { fixtureIpc, setIpc } from '../src/lib/ipc';
import { parseRoute } from '../src/lib/route';
import { useAppStore } from '../src/lib/stores/app';
import { selected } from '../src/lib/stores/reads';
import setupSnap from '../../crates/caster-app/tests/snapshots/launcher__setup_adopt.snap?raw';

function snapshotJson(text: string): unknown {
  const lines = text.replace(/\r\n/g, '\n').split('\n');
  return JSON.parse(lines.slice(lines.indexOf('---', 1) + 1).join('\n'));
}

const route = parseRoute(window.location.hash);
const data = structuredClone(dump);
const info = data.app_info as { settings?: { theme?: string } };
if (info.settings) info.settings.theme = route.theme;
const mode = route.mode === 'launcher' ? { mode: 'launcher', project: null, setup: null, note: '' } : route.mode === 'setup' ? { mode: 'setup', project: null, setup: snapshotJson(setupSnap.replaceAll('[scratch]/projects-here', 'D:/demo')), note: '' } : undefined;
setIpc(fixtureIpc(data, mode));
document.documentElement.dataset.theme = route.theme;
useAppStore.setState({ screen: route.screen });
selected.setState(route.slice);

const target = document.getElementById('app');
if (target) createRoot(target).render(<App/>);
