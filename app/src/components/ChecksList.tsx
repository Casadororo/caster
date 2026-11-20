import type { ChecksView } from '../lib/gen/contracts';
import { clock } from '../lib/format';
import { Button } from './ds/Button';

export function ChecksList({ checks, busy = false, onfix, later = false }: { checks: ChecksView | null; busy?: boolean; onfix?: (check: string, button: string) => void; later?: boolean }) {
  const visible = (checks?.checks ?? []).filter((c) => c.check.status === 'fail' || c.check.status === 'warn');
  const folded = (checks?.checks ?? []).filter((c) => c.check.status === 'pass' || c.check.status === 'skip');
  return <div className="setup-checks" data-testid="checks">
    {checks === null ? <p className="t3">Checks not run.</p> : <>
      <p className="t3">Last run {clock(checks.at) || checks.at}</p>
      {visible.map((item) => <article className={later && item.check.status === 'fail' && !(item.button && onfix) ? 'warn' : item.check.status} key={item.check.id}>
        <strong>{item.check.status.toUpperCase()} {item.check.id}</strong><p>{item.check.message}</p>
        {item.check.evidence.length > 0 && <ul>{item.check.evidence.map((line, i) => <li key={i}>{line}</li>)}</ul>}
        {item.check.fix && <p>Fix: <code>{item.check.fix}</code></p>}
        {item.button && onfix && <Button small data-testid="checks-fix" disabled={busy} onClick={() => onfix(item.check.id, item.button!)}>{item.button}</Button>}
      </article>)}
      {folded.length > 0 && <p className="t3">{folded.length} checks passed or skipped.</p>}
    </>}
  </div>;
}
