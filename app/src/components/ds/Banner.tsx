import type { ReactNode } from 'react';
import { Icon } from './Icon';

export function Banner({ icon = 'pause', acts = false, children, action }: { icon?: string; acts?: boolean; children: ReactNode; action?: ReactNode }) {
  return <div className={`gban${acts ? ' acts' : ''}`} data-testid={acts ? 'acts-off' : undefined}><Icon name={icon} size={15}/><div className="msg">{children}</div>{action}</div>;
}
