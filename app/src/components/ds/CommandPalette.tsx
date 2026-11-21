import { useEffect, useMemo, useRef, useState } from 'react';
import { closeProject, cycleTheme, SCREENS, useAppStore, type ScreenId } from '../../lib/stores/app';
import { selected } from '../../lib/stores/reads';
import { Icon } from './Icon';
import { Kbd } from './Kbd';
import { Logo } from '../Mark';

interface Item {
  group: string;
  label: string;
  sub?: string;
  hint?: string;
  icon: string;
  run(): void;
}

export function CommandPalette({ onClose }: { onClose: () => void }) {
  const view = useAppStore((s) => s.view);
  const status = useAppStore((s) => s.status);
  const theme = useAppStore((s) => s.theme);
  const [query, setQuery] = useState('');
  const [selection, setSelection] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const entry = view?.projects.find((p) => p.id === view.focused);
  const items = useMemo<Item[]>(() => {
    const go: [ScreenId | 'settings', string, string][] = [...SCREENS.map((s) => [s.id, s.label, s.id === 'project' ? 'overview' : s.id === 'needs' ? 'inbox' : s.id === 'session' ? 'chat' : s.id === 'work' ? 'board' : s.id === 'budget' ? 'gauge' : 'timeline'] as [ScreenId, string, string]), ['settings', 'Settings', 'sliders']];
    const result: Item[] = go.map(([id, label, icon]) => ({ group: 'Go to', label, icon, run: () => useAppStore.setState({ screen: id }) }));
    result.push({ group: 'Go to', label: 'All projects', icon: 'folder', run: () => void closeProject() });
    for (const slice of status?.slices ?? []) result.push({ group: 'Slices', label: slice.id, sub: slice.title, hint: slice.stage.replace('_', ' '), icon: 'doc', run: () => { selected.setState(slice.id); useAppStore.setState({ screen: 'work' }); } });
    result.push({ group: 'App', label: `Switch theme (now ${theme})`, icon: theme === 'light' ? 'moon' : 'sun', run: () => void cycleTheme() });
    result.push({ group: 'App', label: 'Close project', icon: 'exit', run: () => void closeProject() });
    return result;
  }, [status, theme]);
  const filtered = items.filter((item) => !query.trim() || `${item.label} ${item.sub ?? ''} ${item.group}`.toLowerCase().includes(query.trim().toLowerCase()));
  useEffect(() => { input.current?.focus(); }, []);
  useEffect(() => {
    const item = list.current?.querySelector('.cmdk-it.sel');
    if (typeof item?.scrollIntoView === 'function') item.scrollIntoView({ block: 'nearest' });
  }, [selection, query]);
  function run(item: Item | undefined) { if (!item) return; onClose(); item.run(); }
  function onKey(e: React.KeyboardEvent) {
    if (e.key === 'ArrowDown') { e.preventDefault(); setSelection((n) => Math.min(filtered.length - 1, n + 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setSelection((n) => Math.max(0, n - 1)); }
    else if (e.key === 'Enter') { e.preventDefault(); run(filtered[selection]); }
    else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); onClose(); }
  }
  let group = '';
  return <div className="layer" data-testid="command-palette" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}><div className="cmdk" role="dialog" aria-label="Command palette" aria-modal="true"><div className="cmdk-in"><Icon name="search" size={17}/><input ref={input} aria-label="Search commands" placeholder="Search screens, slices and actions…" autoComplete="off" spellCheck={false} value={query} onChange={(e) => { setQuery(e.target.value); setSelection(0); }} onKeyDown={onKey}/><span className="cmdk-ctx"><span className="pav">{entry?.name.charAt(0)}</span>{entry?.name}</span></div><div className="cmdk-list" ref={list}>{filtered.map((item, i) => { const heading = item.group !== group; group = item.group; return <div key={`${item.group}-${item.label}`}>{heading && <div className="cmdk-g">{item.group}</div>}<button className={`cmdk-it${i === selection ? ' sel' : ''}`} onMouseEnter={() => setSelection(i)} onClick={() => run(item)}><Icon name={item.icon} size={15}/><span className={`lb${item.group === 'Slices' ? ' mono' : ''}`}>{item.label}</span>{item.sub && <span className="sub">{item.sub}</span>}<span className="hint">{item.hint}{i === selection && <Kbd>↵</Kbd>}</span></button></div>; })}{filtered.length === 0 && <div className="cmdk-empty">Nothing matches “{query}”</div>}</div><div className="cmdk-foot"><span><Kbd>↑</Kbd><Kbd>↓</Kbd>navigate</span><span><Kbd>↵</Kbd>select</span><span><Kbd>Esc</Kbd>close</span><span className="sp"/><Logo size={14}/></div></div></div>;
}
