import type { ReactNode } from 'react';

export function Badge({ tone = 'mute', verdict = false, children }: { tone?: 'ok' | 'warn' | 'bad' | 'info' | 'mute'; verdict?: boolean; children: ReactNode }) {
  return <span className={`pill ${tone}${verdict ? ' verdict' : ''}`}>{children}</span>;
}
