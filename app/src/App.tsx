import { useEffect } from 'react';
import * as api from './lib/gen/ipc';
import { action, inTextField } from './lib/keys';
import { pressActKey } from './lib/acts';
import { boot, closeProject, cycleTheme, refresh, SCREENS, useAppStore } from './lib/stores/app';
import { AppFrame } from './components/AppFrame';
import { ErrorBoundary } from './components/ErrorBoundary';
import { Help } from './components/Help';
import { EmptyState } from './components/ds/EmptyState';
import { Launcher } from './screens/Launcher';
import { Overview } from './screens/Overview';
import { SetupFlow } from './components/SetupFlow';

function PendingScreen({ name }: { name: string }) {
  return <div className="page" data-ready="true" data-testid={`screen-${name.toLowerCase().replaceAll(' ', '-')}`}><div className="phead"><div><h1>{name}</h1><div className="sub">This screen is part of the React port.</div></div></div><EmptyState title={`${name} arrives in U2`}>U1 includes the frame, Launcher, Setup and Overview. U2 continues this port.</EmptyState></div>;
}

export function App() {
  const mode = useAppStore((s) => s.mode);
  const screen = useAppStore((s) => s.screen);
  const helpOpen = useAppStore((s) => s.helpOpen);

  useEffect(() => { void boot(); }, []);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const a = action({ key: e.key, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, meta: e.metaKey, inText: inTextField(e.target) });
      if (!a) return;
      const inProject = useAppStore.getState().mode?.mode === 'project';
      switch (a.kind) {
        case 'refresh': e.preventDefault(); if (inProject) void refresh(); break;
        case 'screen': {
          e.preventDefault();
          const s = SCREENS[a.index - 1];
          if (inProject && s?.ready) useAppStore.setState({ screen: s.id });
          break;
        }
        case 'closeProject': e.preventDefault(); if (inProject) void closeProject(); break;
        case 'theme': e.preventDefault(); void cycleTheme(); break;
        case 'settings': e.preventDefault(); if (inProject) useAppStore.setState({ screen: 'settings' }); break;
        case 'close': e.preventDefault(); void api.windowClose(); break;
        case 'quit': e.preventDefault(); void api.appQuit(); break;
        case 'help': e.preventDefault(); if (inProject) useAppStore.setState({ helpOpen: true }); break;
        case 'escape': useAppStore.setState({ helpOpen: false }); break;
        case 'act': if (inProject && useAppStore.getState().screen === 'needs' && !useAppStore.getState().helpOpen) { e.preventDefault(); pressActKey(a.key); } break;
        default: break;
      }
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  let content: React.ReactNode;
  if (mode === null) content = <div className="page" data-testid="loading">Loading…</div>;
  else if (mode.mode === 'launcher') content = <ErrorBoundary><Launcher note={mode.note}/></ErrorBoundary>;
  else if (mode.mode === 'setup' && mode.setup) content = <ErrorBoundary><SetupFlow view={mode.setup}/></ErrorBoundary>;
  else {
    const names: Record<string, string> = { needs: 'Needs you', session: 'Session', work: 'Work map', budget: 'Budget', decisions: 'Decisions', settings: 'Settings' };
    content = <AppFrame><ErrorBoundary key={screen}>{screen === 'project' ? <Overview/> : <PendingScreen name={names[screen] ?? screen}/>}</ErrorBoundary></AppFrame>;
  }
  return <>{content}{helpOpen && <Help onClose={() => useAppStore.setState({ helpOpen: false })}/>}</>;
}
