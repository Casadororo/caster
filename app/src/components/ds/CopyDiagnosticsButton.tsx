import { useEffect, useState } from 'react';
import * as api from '../../lib/gen/ipc';
import { Button } from './Button';
import { Icon } from './Icon';

function message(error: unknown): string {
  if (error && typeof error === 'object' && 'message' in error) return String(error.message);
  return String(error);
}

export function CopyDiagnosticsButton() {
  const [copying, setCopying] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!copied) return undefined;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);

  async function copy() {
    setCopying(true);
    setCopied(false);
    setError(null);
    try {
      await api.diagnosticsCopy();
      setCopied(true);
    } catch (e) {
      setError(message(e));
    } finally {
      setCopying(false);
    }
  }

  return <>
    <Button small icon={<Icon name="copy" size={13}/>} data-testid="copy-diagnostics" disabled={copying} onClick={() => void copy()}>{copied ? 'Copied' : 'Copy diagnostics'}</Button>
    {error && <span className="copy-error" role="status" data-testid="copy-diagnostics-error">{error}</span>}
  </>;
}
