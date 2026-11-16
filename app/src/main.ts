// The frontend's entry: the theme, the real IPC and the frame.
import './styles/theme.css';
import { mount } from 'svelte';
import App from './App.svelte';
import { realIpc, setIpc } from './lib/ipc';

setIpc(realIpc());
document.documentElement.dataset.theme = 'system';

const target = document.getElementById('app');
if (target) mount(App, { target });
