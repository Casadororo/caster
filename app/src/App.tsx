import { useEffect, useState } from 'react';
import * as api from './lib/gen/ipc';
import { action, inTextField } from './lib/keys';
import { pressActKey } from './lib/acts';
import { boot, closeProject, cycleTheme, refresh, SCREENS, useAppStore } from './lib/stores/app';
import { selected } from './lib/stores/reads';
import { AppFrame } from './components/AppFrame';
import { ErrorBoundary } from './components/ErrorBoundary';
import { Help } from './components/Help';
import { CommandPalette } from './components/ds/CommandPalette';
import { Launcher } from './screens/Launcher';
import { Overview } from './screens/Overview';
import { NeedsYou } from './screens/NeedsYou';
import { Agents } from './screens/Agents';
import { WorkMap } from './screens/WorkMap';
import { Budget } from './screens/Budget';
import { Decisions } from './screens/Decisions';
import { Settings } from './screens/Settings';
import { Diagnostics } from './screens/Diagnostics';
import { Evidence } from './screens/Evidence';
import { SetupFlow } from './components/SetupFlow';

export function App() {
  const mode = useAppStore((s) => s.mode);
  const screen = useAppStore((s) => s.screen);
  const helpOpen = useAppStore((s) => s.helpOpen);
  const paletteOpen = useAppStore((s) => s.paletteOpen);
  const [devtoolsMessage, setDevtoolsMessage] = useState<string | null>(null);

  useEffect(() => { void boot(); }, []);

  useEffect(() => {
    if (!devtoolsMessage) return undefined;
    const timer = setTimeout(() => setDevtoolsMessage(null), 6000);
    return () => clearTimeout(timer);
  }, [devtoolsMessage]);

  useEffect(() => {
    let last = useAppStore.getState().info?.settings.devtools;
    return useAppStore.subscribe((s) => {
      const next = s.info?.settings.devtools;
      if (next !== last) { last = next; setDevtoolsMessage(null); }
    });
  }, []);

  useEffect(() => {
    if (!devtoolsMessage) return undefined;
    const onEsc = (e: KeyboardEvent) => { if (e.key === 'Escape') setDevtoolsMessage(null); };
    window.addEventListener('keydown', onEsc);
    return () => window.removeEventListener('keydown', onEsc);
  }, [devtoolsMessage]);

  useEffect(() => {
    async function openDevtools() {
      if (!useAppStore.getState().info?.settings.devtools) {
        setDevtoolsMessage('DevTools are off. Enable Allow DevTools (F12) in Settings → Developer.');
        return;
      }
      try {
        await api.devtoolsOpen();
        setDevtoolsMessage(null);
      } catch (e) {
        const message = e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
        setDevtoolsMessage(message);
      }
    }
    function onKey(e: KeyboardEvent) {
      const inProject = useAppStore.getState().mode?.mode === 'project';
      if (e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (inProject) useAppStore.setState((s) => ({ paletteOpen: !s.paletteOpen, helpOpen: false }));
        return;
      }
      const a = action({ key: e.key, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, meta: e.metaKey, inText: inTextField(e.target) });
      if (!a) return;
      switch (a.kind) {
        case 'refresh': e.preventDefault(); if (inProject) void refresh(); break;
        case 'screen': {
          e.preventDefault();
          const s = SCREENS[a.index - 1];
          if (inProject && s?.ready) useAppStore.setState({ screen: s.id, paletteOpen: false });
          break;
        }
        case 'closeProject': e.preventDefault(); if (inProject) void closeProject(); break;
        case 'theme': e.preventDefault(); void cycleTheme(); break;
        case 'settings': e.preventDefault(); if (inProject) useAppStore.setState({ screen: 'settings', paletteOpen: false }); break;
        case 'devtools': e.preventDefault(); void openDevtools(); break;
        case 'close': e.preventDefault(); void api.windowClose(); break;
        case 'quit': e.preventDefault(); void api.appQuit(); break;
        case 'help': e.preventDefault(); if (inProject) useAppStore.setState({ helpOpen: true, paletteOpen: false }); break;
        case 'palette': e.preventDefault(); if (inProject) useAppStore.setState((s) => ({ paletteOpen: !s.paletteOpen, helpOpen: false })); break;
        case 'escape': selected.setState(null); useAppStore.setState({ helpOpen: false, paletteOpen: false }); break;
        case 'move': {
          const focusable = [...document.querySelectorAll<HTMLElement>('.focusable')];
          if (!inProject || focusable.length === 0) break;
          e.preventDefault();
          const current = focusable.indexOf(document.activeElement as HTMLElement);
          const next = current < 0 ? (a.step > 0 ? 0 : focusable.length - 1) : (current + a.step + focusable.length) % focusable.length;
          focusable[next]?.focus();
          break;
        }
        case 'open': {
          const active = document.activeElement;
          if (inProject && active instanceof HTMLElement && active.classList.contains('focusable')) { e.preventDefault(); active.click(); }
          break;
        }
        case 'act': if (inProject && useAppStore.getState().screen === 'needs' && !useAppStore.getState().helpOpen && !useAppStore.getState().paletteOpen) { e.preventDefault(); pressActKey(a.key); } break;
        default: break;
      }
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  let content: React.ReactNode;
  if (mode === null) content = <div className="page" data-testid="loading">Loading…</div>;
  else if (mode.mode === 'launcher') content = <ErrorBoundary screen="launcher"><Launcher note={mode.note}/></ErrorBoundary>;
  else if (mode.mode === 'setup' && mode.setup) content = <ErrorBoundary screen="setup"><SetupFlow view={mode.setup}/></ErrorBoundary>;
  else {
    const pages: Record<string, React.ReactNode> = { project: <Overview/>, needs: <NeedsYou/>, agents: <Agents/>, work: <WorkMap/>, budget: <Budget/>, decisions: <Decisions/>, settings: <Settings/>, diagnostics: <Diagnostics/>, evidence: <Evidence/> };
    content = <AppFrame><ErrorBoundary key={screen} screen={screen}>{pages[screen] ?? <Overview/>}</ErrorBoundary></AppFrame>;
  }
  return <ErrorBoundary>{content}{devtoolsMessage && <div className="devtools-notice" role="status" data-testid="devtools-status" onClick={() => setDevtoolsMessage(null)}>{devtoolsMessage}</div>}{helpOpen && <Help onClose={() => useAppStore.setState({ helpOpen: false })}/>} {paletteOpen && mode?.mode === 'project' && <CommandPalette onClose={() => useAppStore.setState({ paletteOpen: false })}/>}</ErrorBoundary>;
}
