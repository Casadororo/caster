import { Icon } from './Icon';

export function EmptyState({ title, children }: { title: string; children: React.ReactNode }) {
  return <div className="empty"><span className="ei"><Icon name="doc" size={16}/></span><div><b className="empty-title">{title}</b><div className="t3 empty-copy">{children}</div></div></div>;
}
