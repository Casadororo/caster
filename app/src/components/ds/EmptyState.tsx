import { Icon } from './Icon';

export function EmptyState({ title, children }: { title: string; children: React.ReactNode }) {
  return <div className="empty"><span className="ei"><Icon name="doc" size={16}/></span><div><b style={{ color: 'var(--t1)' }}>{title}</b><div className="t3" style={{ fontSize: '12.5px' }}>{children}</div></div></div>;
}
