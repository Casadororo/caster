import type { ReactNode } from 'react';
import { useStore } from 'zustand';
import * as acts from '../lib/acts';
import { clock } from '../lib/format';
import { useAppStore } from '../lib/stores/app';
import { Banner } from './ds/Banner';
import { Sidebar } from './Sidebar';
import { TopBar } from './TopBar';

export function AppFrame({ children }: { children: ReactNode }) {
  const info = useAppStore((s) => s.info);
  const status = useAppStore((s) => s.status);
  const readErrors = useAppStore((s) => s.readErrors);
  const notices = useAppStore((s) => s.notices);
  const result = useStore(acts.actResult);
  const hold = status?.card.hold;
  return <div className="shell">
    <Sidebar/>
    <div className="panel">
      <TopBar/>
      {info && !info.owner.acts && <Banner icon="lock" acts><b>Owner buttons are off:</b> {info.owner.reasons.join(' · ')}</Banner>}
      {hold?.active && <Banner><b>HOLD is on</b> since {clock(hold.since) || 'the last snapshot'}{hold.reason ? ` · ${hold.reason}` : ''}. Nothing new starts.</Banner>}
      {result && <p className={`act-result ${result.level}`} data-testid="act-result" role="status">{result.text}</p>}
      {[...(status?.errors ?? []), ...readErrors].map((line, i) => <div className="gban" role="status" data-testid="error-strip" key={`${line}-${i}`}><div className="msg">{line}</div></div>)}
      <main className="main">{children}</main>
      {notices.length > 0 && <div className="notices" role="log" aria-label="Notices">{notices.map((n, i) => <div key={i}>{n.text}</div>)}</div>}
    </div>
  </div>;
}
