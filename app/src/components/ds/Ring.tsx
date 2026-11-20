export function Ring({ value, size = 40, width = 4, color = 'var(--acc)' }: { value: number; size?: number; width?: number; color?: string }) {
  const radius = (size - width) / 2;
  const circumference = 2 * Math.PI * radius;
  return <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} style={{ flex: 'none', display: 'block' }} aria-label={`${value}% used`}>
    <circle cx={size / 2} cy={size / 2} r={radius} fill="none" stroke="var(--bg4)" strokeWidth={width} />
    <circle cx={size / 2} cy={size / 2} r={radius} fill="none" stroke={color} strokeWidth={width} strokeLinecap="round" strokeDasharray={`${(circumference * value / 100).toFixed(1)} ${circumference.toFixed(1)}`} transform={`rotate(-90 ${size / 2} ${size / 2})`} />
  </svg>;
}
