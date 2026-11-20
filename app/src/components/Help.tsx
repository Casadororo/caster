import { HELP } from '../lib/keys';
import { Button } from './ds/Button';
import { Kbd } from './ds/Kbd';

export function Help({ onClose }: { onClose: () => void }) {
  return <div className="layer" role="dialog" aria-label="Keyboard shortcuts" data-testid="help"><div className="box" style={{ margin: '10vh auto', padding: 20, maxWidth: 520 }}><div className="phead"><h1>Keyboard shortcuts</h1><Button ghost small onClick={onClose}>Close</Button></div>{HELP.map(([key, text]) => <div className="kv" key={key}><Kbd>{key}</Kbd><span>{text}</span></div>)}</div></div>;
}
