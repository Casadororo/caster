import { createRoot } from 'react-dom/client';
import './styles/tokens.css';
import './styles/ds.css';
import './styles/launcher.css';
import './styles/setup.css';
import './styles/overview.css';
import './styles/screens.css';
import { App } from './App';
import { installDemoFixture } from '../fixture/demo';
import { realIpc, setIpc } from './lib/ipc';
import { listenForSmoke, watchPage } from './lib/smoke';

watchPage();
if (import.meta.env.DEV) installDemoFixture();
else setIpc(realIpc());
document.documentElement.dataset.theme = 'dark';

const target = document.getElementById('app');
if (target) createRoot(target).render(<App/>);
void listenForSmoke();
