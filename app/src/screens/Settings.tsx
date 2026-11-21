import { useState } from 'react';
import * as api from '../lib/gen/ipc';
import type { OwnerLanguage, SettingsPatch, Theme } from '../lib/gen/contracts';
import { applyTheme, closeProject, read, useAppStore } from '../lib/stores/app';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { Icon } from '../components/ds/Icon';

function Row({ icon, title, children, control }: { icon: string; title: React.ReactNode; children: React.ReactNode; control: React.ReactNode }) {
  return <div className="set-row"><span className="t3"><Icon name={icon} size={16}/></span><div className="l"><b>{title}</b><span>{children}</span></div>{control}</div>;
}

export function Settings() {
  const info = useAppStore((s) => s.info);
  const view = useAppStore((s) => s.view);
  const [saving, setSaving] = useState(false);
  async function save(patch: SettingsPatch) {
    setSaving(true);
    const settings = await read('settings_set', () => api.settingsSet(patch));
    if (settings) useAppStore.setState((s) => ({ info: s.info ? { ...s.info, settings } : null }));
    setSaving(false);
  }
  async function theme(value: Theme) { applyTheme(value); await save({ theme: value }); }
  const entry = view?.projects.find((p) => p.id === view.focused);
  return <div className="page" data-testid="screen-settings" data-ready={info ? 'true' : 'false'}><div className="set"><div className="phead"><div><h1>Settings</h1><div className="sub">For this machine and the open project</div></div></div>
    {info && <>
      <div className="set-sec"><div className="lbl">Appearance</div><div className="box"><Row icon={info.settings.theme === 'light' ? 'sun' : 'moon'} title="Theme" control={<div className="seg" aria-label="Theme">{(['system', 'dark', 'light'] as Theme[]).map((t) => <button className={info.settings.theme === t ? 'on' : ''} aria-pressed={info.settings.theme === t} disabled={saving} onClick={() => void theme(t)} key={t}>{t[0]?.toUpperCase()}{t.slice(1)}</button>)}</div>}>Dark is the default; System follows this machine.</Row></div></div>
      <div className="set-sec"><div className="lbl">Behaviour</div><div className="box"><Row icon="bell" title="Notifications" control={<button className={`switch${info.settings.notifications ? ' on' : ''}`} role="switch" aria-label="Notifications" aria-checked={info.settings.notifications} disabled={saving} onClick={() => void save({ notifications: !info.settings.notifications })}/>}>A Windows notification when something needs you.</Row><Row icon="tray" title="Close to tray" control={<button className={`switch${info.settings.close_to_tray ? ' on' : ''}`} role="switch" aria-label="Keep caster running in the tray when the window closes" aria-checked={info.settings.close_to_tray} disabled={saving} onClick={() => void save({ close_to_tray: !info.settings.close_to_tray })}/>}>Closing the window keeps caster watching in the tray. Ctrl+W closes; Ctrl+Q quits.</Row><Row icon="globe" title="Owner language" control={<select className="sel" aria-label="Owner language" value={info.settings.owner_language} disabled={saving} onChange={(e) => void save({ owner_language: e.target.value as OwnerLanguage })}><option value="en">English</option><option value="pt-BR">Português (Brasil)</option></select>}>The language of caster's prompts in new projects.</Row></div></div>
      <div className="set-sec"><div className="lbl">Owner acts</div><div className="box"><Row icon={info.owner.acts ? 'shield' : 'lock'} title={info.owner.acts ? 'On · every act asks in a native dialog' : 'Off in this window'} control={<Badge tone={info.owner.acts ? 'ok' : 'warn'}>{info.owner.acts ? 'Enabled' : 'Locked'}</Badge>}>{info.owner.acts ? 'Answer, Hold, sign-off and protected changes are yours; caster confirms each one.' : info.owner.reasons.join(' · ')}</Row></div></div>
      <div className="set-sec" data-testid="settings-developer"><div className="lbl">Developer</div><div className="box"><Row icon="terminal" title="Allow DevTools (F12)" control={<button className={`switch${info.settings.devtools ? ' on' : ''}`} role="switch" aria-label="Allow DevTools (F12)" aria-checked={info.settings.devtools} disabled={saving} onClick={() => void save({ devtools: !info.settings.devtools })}/>}>Open the WebView2 developer tools. Applies to windows opened after the change.</Row><Row icon="info" title="Diagnostics" control={<a href="#/diagnostics" className="diag-link" data-testid="settings-diagnostics-link" onClick={(e) => { e.preventDefault(); useAppStore.setState({ screen: 'diagnostics' }); }}>Open Diagnostics</a>}>Versions, paths, the owner check, recent IPC calls and app.log.</Row></div></div>
      {entry && <div className="set-sec"><div className="lbl">Project</div><div className="box"><Row icon="folder" title={entry.name} control={<Button small onClick={() => void closeProject()}><Icon name="exit" size={13}/>Close project</Button>}><span className="mono">{entry.repo}</span></Row></div></div>}
      <div className="set-sec"><div className="lbl">About</div><div className="box"><Row icon="info" title={`caster ${info.version}`} control={<span/>}>CLI {info.caster_cli ?? 'not found'} beside the app</Row></div></div>
    </>}
  </div></div>;
}
