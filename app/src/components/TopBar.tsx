import { useStore } from 'zustand';
import * as acts from '../lib/acts';
import { engineWords } from '../lib/engine';
import { clock, sha7 } from '../lib/format';
import { closeProject, loadStatus, refresh, useAppStore } from '../lib/stores/app';
import { Button } from './ds/Button';
import { Icon } from './ds/Icon';

export function TopBar() {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const info = useAppStore((s) => s.info);
  const acting = useStore(acts.acting);
  const entry = view?.projects.find((p) => p.id === view.focused);
  const card = status?.card ?? entry?.card;
  const allowed = acts.canAct(info);
  const engine = engineWords(null, card?.engine);
  const running = engine.live;
  const merged = status?.slices.filter((s) => ['merged', 'pushed', 'signed_off'].includes(s.stage)).length ?? 0;
  const total = status?.slices.length ?? 0;

  async function toggleHold() {
    if (!view?.focused || !allowed || acting) return;
    const ok = card?.hold.active ? await acts.go(view.focused) : await acts.hold(view.focused, '');
    if (ok) await loadStatus();
  }

  return <header className="topbar" data-testid="top-bar">
    <div className="crumb"><span className="pav">{entry?.name.charAt(0) ?? '…'}</span><span data-testid="project-name">{entry?.name ?? '…'}</span><span className="path">{entry?.repo}</span></div>
    {card && <>
      <button className="tchip" type="button" title="Milestone progress" onClick={() => useAppStore.setState({ screen: 'work' })}><Icon name="flag" size={13}/><b>{entry?.milestone || 'No milestone'}</b>{total > 0 && <><span className="msbar"><i ref={(el) => { if (el) el.style.width = `${merged / total * 100}%`; }}/></span><span className="num">{merged}/{total}</span></>}</button>
      <span className="tchip" title="Integration branch"><Icon name="branch" size={13}/><b>{card.integration.branch}</b><span className="mono t3 fs-11">{sha7(card.integration.head)}</span>{card.integration.ahead ? <span className="ahead">↑{card.integration.ahead}</span> : <span className="t3">in sync</span>}</span>
    </>}
    <span className="sp"/>
    <span className="tchip live" data-testid="top-engine" title={engine.reason || undefined}><span className={`pulse${running ? '' : ' off'}`}/><b>Engine</b><span className="hide-n">{engine.label.toLowerCase()}</span></span>
    {card && <button className={`holdbtn${card.hold.active ? ' on' : ''}${allowed ? '' : ' locked'}`} type="button" data-testid={card.hold.active ? 'hold-pill' : 'top-hold'} disabled={!allowed || acting} title={allowed ? (card.hold.active ? 'Release HOLD' : 'Hold all work') : info?.owner.reasons.join('\n')} onClick={() => void toggleHold()}>{!allowed && <Icon name="lock" size={12}/>}HOLD<span className="sw"/></button>}
    <Button ghost small title="Refresh now (F5)" aria-label="Refresh now" onClick={() => void refresh()}><Icon name="refresh" size={14}/></Button>
    <span className="vsep"/>
    <Button ghost small data-testid="close-project" title="Close project (Ctrl+Shift+W)" onClick={() => void closeProject()}><Icon name="exit" size={14}/><span className="hide-n">Close</span></Button>
    {card && <span className="t3 num" title="Snapshot time">{clock(card.at)}</span>}
  </header>;
}
