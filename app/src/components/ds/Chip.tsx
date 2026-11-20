import type { CSSProperties } from 'react';

export function Chip({ id, color, title }: { id: string; color?: string; title?: string }) {
  const style = { '--tc': color } as CSSProperties;
  return <span className="sid" style={style} title={title}>{color && <i />}{id}</span>;
}
