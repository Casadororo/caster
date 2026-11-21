import { engineWords } from '../lib/engine';
import { SCREENS, useAppStore } from '../lib/stores/app';
import { Icon } from './ds/Icon';
import { Kbd } from './ds/Kbd';
import { Logo } from './Mark';

const icons: Record<string, string> = { project: 'overview', needs: 'inbox', agents: 'agent', work: 'board', budget: 'gauge', decisions: 'timeline' };

export function Sidebar() {
  const screen = useAppStore((s) => s.screen);
  const info = useAppStore((s) => s.info);
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const entry = view?.projects.find((p) => p.id === view.focused);
  const card = status?.card ?? entry?.card;
  const engine = engineWords(null, card?.engine);
  const running = engine.live;
  const steps = card?.engine?.running.length ?? 0;
  const owner = info?.owner;
  const needs = (card?.owner.open_questions ?? 0) + (card?.owner.gates_waiting.length ?? 0) + (card?.owner.protected_waiting?.length ?? 0);

  function counter(id: string) {
    if (id === 'needs' && needs) return <span className="badge">{needs}</span>;
    if (id === 'agents') return <span className="cnt" data-testid="agents-count">{running ? <><span className="pulse"/>{steps}</> : 'off'}</span>;
    if (id === 'work') return <span className="cnt">{card?.running.length ?? 0} running</span>;
    if (id === 'budget' && card?.budget.window_used_pct !== null && card?.budget.window_used_pct !== undefined) return <span className="cnt">{Math.round(card.budget.window_used_pct)}%</span>;
    return null;
  }

  return <aside className="side">
    <div className="brand"><Logo/><b>caster</b><span className="ver">{info?.version}</span></div>
    <button className="jump" type="button" title="Command palette (Ctrl+K)" onClick={() => useAppStore.setState({ paletteOpen: true, helpOpen: false })}><Icon name="search" size={14}/><span>Jump to…</span><Kbd>Ctrl</Kbd><Kbd>K</Kbd></button>
    <div className="nav-label">Project</div>
    <nav className="nav" aria-label="Screens">{[...SCREENS].sort((a, b) => a.id === 'project' ? -1 : b.id === 'project' ? 1 : 0).map((s) => <a key={s.id} href={`#/${s.id}`} className={screen === s.id ? 'on' : ''} aria-current={screen === s.id ? 'page' : undefined} title={`${s.label} (Ctrl+${SCREENS.findIndex((x) => x.id === s.id) + 1})`} onClick={(e) => { e.preventDefault(); useAppStore.setState({ screen: s.id }); }}><Icon name={icons[s.id] ?? 'dots'}/><span>{s.label}</span>{counter(s.id)}</a>)}</nav>
    <div className="nav-label">App</div>
    <nav className="nav" aria-label="App"><a href="#/settings" className={screen === 'settings' ? 'on' : ''} aria-current={screen === 'settings' ? 'page' : undefined} onClick={(e) => { e.preventDefault(); useAppStore.setState({ screen: 'settings' }); }}><Icon name="sliders"/><span>Settings</span></a><a href="#/diagnostics" className={screen === 'diagnostics' ? 'on' : ''} aria-current={screen === 'diagnostics' ? 'page' : undefined} onClick={(e) => { e.preventDefault(); useAppStore.setState({ screen: 'diagnostics' }); }}><Icon name="info"/><span>Diagnostics</span></a></nav>
    <div className="side-foot">
      <div className={`orch-card${running ? '' : ' stopped'}`} data-testid="side-engine"><div className="r1"><span className={`pulse${running ? '' : ' off'}`}/>Engine<span className="st">{engine.label.toLowerCase()}</span></div><div className="r2">{running ? (engine.reason || `${steps} step${steps === 1 ? '' : 's'} running`) : (engine.reason || 'Nothing new runs until it starts.')}</div></div>
      <div className={`acts-line${owner?.acts ? '' : ' off'}`} data-testid="owner-acts" title={owner?.reasons.join('\n')}><Icon name={owner?.acts ? 'shield' : 'lock'} size={13}/>{owner ? `Owner acts ${owner.acts ? 'on · confirmed' : 'off'}` : 'Owner acts …'}</div>
    </div>
  </aside>;
}
