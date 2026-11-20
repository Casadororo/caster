import { Button } from './Button';
import { Icon } from './Icon';

export function ErrorPanel({ error, componentStack = '' }: { error: Error; componentStack?: string }) {
  const report = `${error.name}: ${error.message}\n${error.stack ?? ''}\n${componentStack}`;
  return <div className="page error-panel" role="alert" data-testid="error-panel">
    <div className="phead"><div><h1>This screen could not render</h1><div className="sub">The rest of caster is still available.</div></div></div>
    <div className="box" style={{ padding: 16 }}>
      <div className="lbl"><Icon name="warn" size={14}/>{error.name}</div>
      <p>{error.message}</p>
      <pre data-testid="error-stack">{error.stack}{componentStack}</pre>
      <Button small icon={<Icon name="copy" size={13}/>} onClick={() => void navigator.clipboard?.writeText(report)}>Copy diagnostics</Button>
    </div>
  </div>;
}
