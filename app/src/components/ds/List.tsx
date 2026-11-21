import type { HTMLAttributes, ReactNode } from 'react';

export function List({ children, className = '', ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div className={`list ${className}`} {...props}>{children}</div>;
}

export function Row({ children, className = '' }: { children: ReactNode; className?: string }) {
  return <div className={`nx-row ${className}`}>{children}</div>;
}
