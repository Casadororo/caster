import { useEffect, useState, type CSSProperties } from 'react';
import type { LauncherRow, LauncherView, OwnerLanguage } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { showMode } from '../lib/stores/app';
import { Mark } from '../components/Mark';
import { Badge } from '../components/ds/Badge';
import { Banner } from '../components/ds/Banner';
import { Button } from '../components/ds/Button';
import { Icon } from '../components/ds/Icon';
import { Kbd } from '../components/ds/Kbd';

const NAME = /^[A-Za-z0-9._-]{1,64}$/;
const colors = ['#f0b54a', '#7fd3e0', '#ec7a62', '#93c47d', '#86a032'];
const stateBadge: Record<string, [string, 'info' | 'bad' | 'mute']> = {
  needs_setup: ['Needs setup', 'info'],
  config_error: ['Config error', 'bad'],
  folder_missing: ['Folder missing', 'bad'],
};

function errorText(e: unknown): string {
  return e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
}

export function Launcher({ note = '' }: { note?: string }) {
  const [list, setList] = useState<LauncherView | null>(null);
  const [query, setQuery] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [menu, setMenu] = useState<string | null>(null);
  const [lang, setLang] = useState<OwnerLanguage>('en');
  const [selected, setSelected] = useState(0);
  const nameOk = NAME.test(name) && name !== '.' && name !== '..' && !name.endsWith('.');
  const q = query.trim().toLowerCase();
  const projects = (list?.projects ?? []).filter((p) => !q || `${p.name} ${p.shown}`.toLowerCase().includes(q));
  const exact = projects.some((p) => p.name.toLowerCase() === q);

  useEffect(() => {
    let active = true;
    void api.launcherList().then((v) => {
      if (!active) return;
      setList(v);
      setLang(v.lang);
      if (v.error) setError(v.error.message);
    }).catch((e) => { if (active) setError(errorText(e)); });
    return () => { active = false; };
  }, []);

  async function run<T>(f: () => Promise<T>, then: (v: T) => void | Promise<void>): Promise<void> {
    if (busy) return;
    setBusy(true);
    setError('');
    setMenu(null);
    try {
      await then(await f());
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  const open = (row: LauncherRow) => run(() => api.launcherOpen(row.key), showMode);
  const openFolder = () => run(api.launcherOpenFolder, showMode);
  const create = (projectName = name) => run(() => api.launcherCreate(projectName), showMode);
  const remove = (row: LauncherRow) => run(() => api.launcherRemove(row.key), setList);
  const del = (row: LauncherRow) => run(() => api.launcherDelete(row.key), setList);

  async function setOwnerLanguage(value: OwnerLanguage) {
    setLang(value);
    try {
      await api.settingsSet({ owner_language: value });
    } catch (e) {
      setError(errorText(e));
    }
  }

  function searchKey(e: React.KeyboardEvent<HTMLInputElement>) {
    const count = projects.length + (q && !exact ? 1 : 0);
    if (e.key === 'ArrowDown') { e.preventDefault(); setSelected((n) => Math.min(count - 1, n + 1)); }
    if (e.key === 'ArrowUp') { e.preventDefault(); setSelected((n) => Math.max(0, n - 1)); }
    if (e.key === 'Escape') { setQuery(''); setSelected(0); }
    if (e.key === 'Enter') {
      e.preventDefault();
      const row = projects[selected];
      if (row) void open(row);
      else if (q && !exact) void create(query.trim());
    }
  }

  return <div className="launch" data-testid="launcher">
    {list && !list.acts && <Banner icon="lock" acts><b>Owner buttons are off:</b> {list.note}</Banner>}
    <div className="l-wrap">
      <div className="l-brand"><Mark size={40}/><div><div className="nm">caster</div><div className="vr" data-testid="launcher-version">{list ? `Version ${list.version}` : ''} · one project per window</div></div></div>
      {note && <p className="launcher-note" role="status" data-testid="launcher-note">{note}</p>}
      <div className="l-panel">
        <label className="l-search"><Icon name="search" size={17}/><input aria-label="Search projects" placeholder="Search projects, or type a name to create one" value={query} autoComplete="off" spellCheck={false} onChange={(e) => { setQuery(e.target.value); setSelected(0); }} onKeyDown={searchKey}/></label>
        <div className="l-sec"><div className="l-sec-h">Recent projects<span className="sp"/><span style={{ textTransform: 'none', letterSpacing: 0, fontWeight: 400 }}>{projects.length} on this machine</span></div>
          {list === null && <p className="t3" style={{ padding: 10 }}>Loading…</p>}
          {list?.projects.length === 0 && <p className="t3" style={{ padding: 10 }} data-testid="launcher-empty">No project yet. Create one, or open a folder as a project.</p>}
          {list && list.projects.length > 0 && projects.length === 0 && <p className="t3" style={{ padding: 10 }}>No project matches “{query}”.</p>}
          {projects.map((row, i) => {
            const badge = stateBadge[row.state];
            return <div className={`l-row ${row.state}${selected === i ? ' sel' : ''}`} data-testid="launcher-row" data-state={row.state} key={row.key} style={{ '--pc': colors[i % colors.length] } as CSSProperties} onClick={() => void open(row)}>
              <div className="l-av">{row.name.charAt(0).toUpperCase()}<span className={`sd ${row.state}`}/></div>
              <div style={{ minWidth: 0 }}><div className="l-n">{row.name}{badge && <Badge tone={badge[1]}>{badge[0]}</Badge>}</div><div className="l-s"><span className="mono">{row.shown}</span><span className="ds">·</span>{row.detail || row.state}</div></div>
              <div className="l-r"><Kbd>↵</Kbd><Button ghost small className="icon" aria-label={`Actions for ${row.name}`} aria-haspopup="menu" aria-expanded={menu === row.key} onClick={(e) => { e.stopPropagation(); setMenu(menu === row.key ? null : row.key); }}><Icon name="dots" size={14}/></Button></div>
              {menu === row.key && <div className="l-menu" role="menu" data-testid="row-menu" onClick={(e) => e.stopPropagation()}>
                <Button ghost small role="menuitem" onClick={() => void open(row)}>Open</Button>
                <Button ghost small role="menuitem" onClick={() => void run(() => api.launcherReveal(row.key), () => {})}>Show in Explorer</Button>
                {list?.acts && <Button ghost small role="menuitem" onClick={() => void remove(row)}>Remove from list…</Button>}
                {list?.acts && <Button ghost small role="menuitem" onClick={() => void del(row)}>Delete…</Button>}
              </div>}
            </div>;
          })}
        </div>
        {q && !exact && <div className="l-sec"><div className={`l-row act${selected === projects.length ? ' sel' : ''}`} onClick={() => void create(query.trim())}><div className="l-av ghost"><Icon name="plus" size={15}/></div><div><div className="l-n">Create project “{query.trim()}”</div><div className="l-s">A new folder, made into a caster project; you pick the location next</div></div></div></div>}
        <div className="l-sec" style={{ borderTop: '1px solid var(--line)' }}><div className="l-sec-h">Start</div>
          {list?.acts && <><div className="l-row act"><div className="l-av ghost"><Icon name="folderplus" size={15}/></div><div><div className="l-n">Create new project…</div><div className="l-s">A new folder made into a caster project</div></div><div className="l-r"><Kbd>Ctrl</Kbd><Kbd>N</Kbd></div></div>
            <form className="l-create" onSubmit={(e) => { e.preventDefault(); if (nameOk) void create(); }}><input className="inp" aria-label="Name" placeholder="Project name" value={name} maxLength={64} autoComplete="off" spellCheck={false} onChange={(e) => setName(e.target.value)}/><Button primary small type="submit" data-testid="launcher-create" disabled={busy || !nameOk}>Create…</Button></form><div className="l-create h">Letters, digits, . _ -; you pick the location next.</div>
            <div className="l-row act" onClick={() => void openFolder()}><div className="l-av ghost"><Icon name="folder" size={15}/></div><div><div className="l-n">Open folder as project…</div><div className="l-s">Choose an existing folder; caster sets it up when needed</div></div><div className="l-r"><Button ghost small data-testid="launcher-open" disabled={busy}>Open…</Button></div></div>
          </>}
          {list && !list.acts && <p className="launcher-note" data-testid="launcher-off">{list.note}</p>}
        </div>
        <div className="l-foot"><span className="lang"><Icon name="globe" size={13}/><label>Owner language<select className="sel sm" value={lang} onChange={(e) => void setOwnerLanguage(e.target.value as OwnerLanguage)}><option value="en">English</option><option value="pt-BR">Português (Brasil)</option></select></label></span><span className="sp"/><span className="kh"><Kbd>↑</Kbd><Kbd>↓</Kbd>navigate</span><span className="kh"><Kbd>↵</Kbd>open</span><span className="kh"><Kbd>Esc</Kbd>clear</span></div>
      </div>
      <div className="l-meta"><span>CLI {list?.caster_cli ?? 'not found'}</span><span>·</span><span>Owner acts {list?.acts ? 'on' : 'off'}</span></div>
      {error && <p className="launcher-error" role="alert" data-testid="launcher-error">{error}</p>}
    </div>
  </div>;
}
