import { useEffect, useRef, useState } from 'react';
import * as api from '../lib/gen/ipc';
import type { FeedItem, SessionFeed } from '../lib/gen/contracts';
import { clock } from '../lib/format';
import { read, useAppStore } from '../lib/stores/app';
import { appended, foldTools, prepended, toolLabel } from '../lib/session';
import { Markdown } from '../components/Markdown';
import { Logo } from '../components/Mark';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { Icon } from '../components/ds/Icon';

export function Session() {
  const view = useAppStore((s) => s.view);
  const refreshTick = useAppStore((s) => s.refreshTick);
  const project = view?.focused ?? '';
  return <SessionView project={project} key={`${project}:${refreshTick}`}/>;
}

function SessionView({ project }: { project: string }) {
  const [feed, setFeed] = useState<SessionFeed | null>(null);
  const [items, setItems] = useState<FeedItem[]>([]);
  const [openTools, setOpenTools] = useState(new Set<number>());
  const [result, setResult] = useState('');
  const request = useRef(0);
  const chat = useRef<HTMLDivElement>(null);
  const live = feed?.session.live === true && feed.session.short_id !== '';
  const rows = foldTools(items);
  useEffect(() => {
    const mine = ++request.current;
    if (!project) return;
    void read('session_feed', () => api.sessionFeed(project)).then((page) => {
      if (!page || mine !== request.current) return;
      setFeed(page);
      setItems(appended([], page.items, true));
    });
  }, [project]);
  useEffect(() => useAppStore.subscribe((state) => {
    const event = state.feedEvent;
    if (!event || event.project !== project) return;
    setFeed((old) => ({ ...event.feed, truncated: event.replaced ? event.feed.truncated : (old?.truncated ?? false) || event.feed.truncated }));
    setItems((old) => appended(old, event.feed.items, event.replaced));
    if (event.replaced) setOpenTools(new Set());
  }), [project]);
  useEffect(() => { if (chat.current) chat.current.scrollTop = chat.current.scrollHeight; }, [items.length]);
  async function earlier() {
    const first = items[0]?.seq;
    if (!first || !project) return;
    const page = await read('session_feed', () => api.sessionFeed(project, first));
    if (page) { setItems((old) => prepended(old, page.items)); setFeed((old) => old ? { ...page, items: prepended(old.items, page.items) } : page); }
  }
  async function openTerminal() {
    if (!project) return;
    try { await api.sessionOpenTerminal(project); setResult('The session terminal is open.'); }
    catch (e) { setResult(e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e)); }
  }
  function toggleTools(key: number) {
    setOpenTools((old) => { const next = new Set(old); if (next.has(key)) next.delete(key); else next.add(key); return next; });
  }
  return <section className="sess" data-testid="screen-session" data-ready={feed ? 'true' : undefined} aria-label="Session">
    <header className="sess-h"><span className="oav"><Logo size={30}/></span><div><div className="nm">Orchestrator {feed && <Badge tone={live ? 'warn' : 'mute'}>{live ? feed.session.busy ? 'working' : 'idle' : 'stopped'}</Badge>}</div>{feed?.session.short_id && <div className="mt" data-testid="session-header"><code>{feed.session.name || 'orchestrator'}</code><code>{feed.session.short_id}</code><span>· {feed.session.state || 'unknown'}</span>{feed.session.model && <span>· {feed.session.model}</span>}{feed.session.context !== null && <span>· context {feed.session.context.toLocaleString()}</span>}</div>}</div><span className="sp"/>{live && <Button ghost small data-testid="session-terminal" onClick={() => void openTerminal()}><Icon name="terminal" size={13}/>Open in terminal</Button>}</header>
    <div className="feed" ref={chat} role="region" aria-label="Conversation"><div className="feed-in"><div className="day">Conversation · read only</div>{!feed ? <p className="session-empty">Loading the conversation…</p> : <>{!live && <div className="session-empty" data-testid="session-none">No live orchestrator session was found. The recorded conversation remains available below.</div>}{feed.session.short_id && <>{feed.truncated && <Button ghost small className="earlier" data-testid="session-earlier" onClick={() => void earlier()}>Load earlier</Button>}{feed.recap && <aside className="recap"><Markdown text={feed.recap}/></aside>}{rows.length === 0 ? <p className="session-empty">The transcript has no conversation items yet.</p> : rows.map((row) => {
      if (row.tools) return <div className="orow" key={row.key}><div/><div><button type="button" className={`tg${openTools.has(row.key) ? ' open' : ''}`} data-testid="tool-fold" aria-expanded={openTools.has(row.key)} onClick={() => toggleTools(row.key)}><Icon name="chevr" size={12}/><Icon name="tool" size={13}/>{toolLabel(row.tools.items)}</button>{openTools.has(row.key) && <div className="tg-list" data-testid="tool-lines">{row.tools.items.map((tool) => <div className="tc" key={tool.seq}>{tool.text}</div>)}</div>}</div></div>;
      const item = row.item;
      if (!item) return null;
      if (item.kind === 'turn_end') return <div className="turn" data-testid="feed-item" key={row.key}><Icon name="check" size={11}/>Turn finished · {item.text}</div>;
      if (item.kind === 'notice' || item.kind === 'error') return <div className={`bnr ${item.kind === 'error' ? 'err' : 'info'}`} data-testid="feed-item" key={row.key}><Icon name={item.kind === 'error' ? 'warn' : 'info'} size={15}/><span>{item.text}</span><span className="tm">{clock(item.when)}</span></div>;
      if (item.kind === 'you') return <div className="urow" data-testid="feed-item" key={row.key}><span className="um">You · {clock(item.when)}</span><div className="ububble">{item.text}</div></div>;
      return <div className="orow" data-testid="feed-item" key={row.key}><div><span className="oav"><Logo size={24}/></span></div><div><div className="who"><b>Orchestrator</b><span className="tm">{clock(item.when)}</span></div><div className="obody"><Markdown text={item.text}/></div></div></div>;
    })}</>}</>}</div></div>
    {result && <p className="act-result" data-testid="session-result" role="status">{result}</p>}
  </section>;
}
