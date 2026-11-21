import { createRoot } from 'react-dom/client';
import './styles/tokens.css';
import './styles/ds.css';
import './styles/launcher.css';
import './styles/setup.css';
import './styles/overview.css';
import './styles/screens.css';
import './styles/engine.css';
import { App } from './App';
import { realIpc, setIpc } from './lib/ipc';
import { listenForSmoke, watchPage } from './lib/smoke';

watchPage();
if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
  const { installDemoFixture } = await import('../fixture/demo');
  installDemoFixture();
} else {
  setIpc(realIpc());
}
document.documentElement.dataset.theme = 'dark';

const target = document.getElementById('app');
if (target) createRoot(target).render(<App/>);
void listenForSmoke();
