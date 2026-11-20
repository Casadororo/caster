export function Progress({ value, thin = false, tone = '' }: { value: number; thin?: boolean; tone?: 'warn' | 'bad' | 'ok' | '' }) {
  return <div className={`meter${thin ? ' thin' : ''}${tone ? ` ${tone}` : ''}`}><b ref={(el) => { if (el) el.style.width = `${Math.max(0, Math.min(100, value))}%`; }} /></div>;
}
