export function Chip({ id, color, title }: { id: string; color?: string; title?: string }) {
  return <span className="sid" ref={(el) => { if (el && color) el.style.setProperty('--tc', color); }} title={title}>{color && <i />}{id}</span>;
}
