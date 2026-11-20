export function Mark({ size = 72 }: { size?: number }) {
  return <svg className="mark" data-testid="app-mark" xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true" focusable="false">
    <rect x="32" y="32" width="960" height="960" rx="208" fill="#1f2a37" />
    <path d="M 700 330 A 250 250 0 1 0 700 694" fill="none" stroke="#e8edf3" strokeWidth="112" strokeLinecap="round" />
    <circle cx="742" cy="512" r="64" fill="#f2a83b" />
  </svg>;
}

export function Logo({ size = 22 }: { size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" style={{ flex: 'none', display: 'block' }}>
    <rect width="24" height="24" rx="6.5" fill="var(--logo-bg)"/><rect x=".5" y=".5" width="23" height="23" rx="6" fill="none" stroke="rgba(255,255,255,.08)"/><path d="M14.5 8.1A5.2 5.2 0 1 0 14.5 15.9" fill="none" stroke="var(--logo-fg)" strokeWidth="2.3" strokeLinecap="round"/><circle cx="16.6" cy="12" r="1.75" fill="#f0b54a"/>
  </svg>;
}
