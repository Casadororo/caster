// The frontend's entry: the error and CSP watch of the smoke self-test, the theme, the real IPC and the frame.
import './styles/theme.css';
import { mount } from 'svelte';
import App from './App.svelte';
import { realIpc, setIpc } from './lib/ipc';
import { listenForSmoke, watchPage } from './lib/smoke';

watchPage();
setIpc(realIpc());
document.documentElement.dataset.theme = 'system';

const target = document.getElementById('app');
if (target) mount(App, { target });
// Rust emits `smoke:run` only in `--smoke` mode (docs/design/app.md §6.4).
void listenForSmoke();
