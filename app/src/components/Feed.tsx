import { useState } from 'react';
import type { FeedItem } from '../lib/gen/contracts';
import { clock } from '../lib/format';
import { foldTools, toolLabel } from '../lib/session';
import { Markdown } from './Markdown';
import { Logo } from './Mark';
import { Icon } from './ds/Icon';

/**
 * A conversation feed, read only (docs/design/app.md §2.4): Markdown for what the agent said, notices and errors as
 * banners, turn ends as rules, and runs of tool calls folded into one row that opens. Agents renders each step's
 * stream with it (brief E4), with the testids the Session screen had.
 */
export function Feed({ items, who }: { items: FeedItem[]; who: string }) {
  const [openTools, setOpenTools] = useState(new Set<number>());
  function toggle(key: number) {
    setOpenTools((old) => { const next = new Set(old); if (next.has(key)) next.delete(key); else next.add(key); return next; });
  }
  return <>{foldTools(items).map((row) => {
    if (row.tools) return <div className="orow" key={row.key}><div/><div><button type="button" className={`tg${openTools.has(row.key) ? ' open' : ''}`} data-testid="tool-fold" aria-expanded={openTools.has(row.key)} onClick={() => toggle(row.key)}><Icon name="chevr" size={12}/><Icon name="tool" size={13}/>{toolLabel(row.tools.items)}</button>{openTools.has(row.key) && <div className="tg-list" data-testid="tool-lines">{row.tools.items.map((tool) => <div className="tc" key={tool.seq}>{tool.text}</div>)}</div>}</div></div>;
    const item = row.item;
    if (!item) return null;
    if (item.kind === 'turn_end') return <div className="turn" data-testid="feed-item" key={row.key}><Icon name="check" size={11}/>Turn finished · {item.text}</div>;
    if (item.kind === 'notice' || item.kind === 'error') return <div className={`bnr ${item.kind === 'error' ? 'err' : 'info'}`} data-testid="feed-item" key={row.key}><Icon name={item.kind === 'error' ? 'warn' : 'info'} size={15}/><span>{item.text}</span><span className="tm">{clock(item.when)}</span></div>;
    if (item.kind === 'you') return <div className="urow" data-testid="feed-item" key={row.key}><span className="um">Prompt · {clock(item.when)}</span><div className="ububble">{item.text}</div></div>;
    return <div className="orow" data-testid="feed-item" key={row.key}><div><span className="oav"><Logo size={24}/></span></div><div><div className="who"><b>{who}</b><span className="tm">{clock(item.when)}</span></div><div className="obody"><Markdown text={item.text}/></div></div></div>;
  })}</>;
}
