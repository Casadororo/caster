import { useEffect, useState } from 'react';
import type { Diagnostics as DiagnosticsData } from '../lib/gen/contracts';
import * as api from '../lib/gen/ipc';
import { clock } from '../lib/format';
import { read } from '../lib/stores/app';
import { Badge } from '../components/ds/Badge';
import { Button } from '../components/ds/Button';
import { CopyDiagnosticsButton } from '../components/ds/CopyDiagnosticsButton';
import { Icon } from '../components/ds/Icon';

function Fact({ label, value, mono = true }: { label: string; value: string | null; mono?: boolean }) {
  return <div className="diag-kv"><span>{label}</span><span className={mono ? 'mono' : ''}>{value ?? 'not available'}</span></div>;
}

function args(value: unknown): string {
  const text = JSON.stringify(value);
  return text === undefined ? String(value) : text;
}

export function Diagnostics() {
  const [data, setData] = useState<DiagnosticsData | null>(null);
  const [loading, setLoading] = useState(true);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    let live = true;
    void read('diagnostics_get', () => api.diagnosticsGet()).then((next) => {
      if (live && next) setData(next);
    }).finally(() => {
      if (live) setLoading(false);
    });
    return () => { live = false; };
  }, [revision]);

  return <div className="page diag" data-testid="screen-diagnostics" data-ready={data ? 'true' : undefined}>
    <div className="phead"><div><h1>Diagnostics</h1><div className="sub">A redacted view of this app, its owner check and recent activity</div></div><div className="acts"><Button small icon={<Icon name="refresh" size={13}/>} data-testid="diagnostics-refresh" disabled={loading} onClick={() => { setLoading(true); setRevision((n) => n + 1); }}>Refresh</Button><CopyDiagnosticsButton/></div></div>
    {!data ? (loading ? <p className="t3">Loading…</p> : <p className="t3" role="alert" data-testid="diagnostics-error">Could not read diagnostics. Press Refresh.</p>) : <>
      <div className="diag-summary">
        <section className="box diag-card" data-testid="diagnostics-versions"><div className="sh"><h2>Versions</h2></div><Fact label="App" value={data.versions.app}/><Fact label="CLI" value={data.versions.cli ?? 'not found'}/><Fact label="Plugin tree" value={data.versions.plugin_tree}/></section>
        <section className="box diag-card" data-testid="diagnostics-paths"><div className="sh"><h2>Paths</h2></div><Fact label="Data dir" value={data.paths.data_dir}/><Fact label="User config" value={data.paths.user_config ?? 'default'}/><Fact label="Ops dir" value={data.paths.ops_dir ?? 'no open project'}/></section>
      </div>
      <section className="box diag-section" data-testid="diagnostics-owner"><div className="sh"><h2>Owner check</h2><div className="r"><Badge tone={data.owner.acts ? 'ok' : 'warn'}>{data.owner.acts ? 'Owner acts on' : 'Owner acts off'}</Badge></div></div><div className="diag-launch"><span>Launch proof</span><span className="mono" data-testid="diagnostics-launch">{data.owner.launch}</span></div>{data.owner.reasons.map((reason) => <p className="diag-reason" data-testid="diagnostics-owner-reason" key={reason}>{reason}</p>)}{data.owner_facts.map((fact) => <div className="diag-fact" data-testid="diagnostics-owner-fact" key={fact.name}><Badge tone={fact.ok ? 'ok' : 'bad'}>{fact.ok ? 'ok' : 'failed'}</Badge><span className="mono">{fact.name}</span><span>{fact.detail}</span></div>)}</section>
      <section className="box diag-section" data-testid="diagnostics-trace"><div className="sh"><h2>Recent IPC calls</h2><span className="n">last {data.trace.length} · errors first</span></div><div className="diag-table"><table className="dt"><thead><tr><th>Time</th><th>Command</th><th>Duration</th><th>Outcome</th><th>Arguments</th></tr></thead><tbody>{data.trace.map((entry, index) => <tr data-testid="diagnostics-trace-entry" key={`${entry.at}-${entry.command}-${index}`}><td className="when">{clock(entry.at) || entry.at}</td><td className="mono">{entry.command}</td><td className="mono">{entry.duration_ms} ms</td><td><Badge tone={entry.ok ? 'ok' : 'bad'}>{entry.ok ? 'ok' : entry.error ?? 'error'}</Badge></td><td><code className="diag-args">{args(entry.args)}</code></td></tr>)}{data.trace.length === 0 && <tr><td colSpan={5} className="noresult">No IPC calls recorded.</td></tr>}</tbody></table></div></section>
      <section className="box diag-section" data-testid="diagnostics-log"><div className="sh"><h2>app.log</h2><span className="n">last {data.app_log.length} lines</span></div>{data.app_log.length ? <pre className="diag-log">{data.app_log.join('\n')}</pre> : <p className="noresult">No app.log lines.</p>}</section>
    </>}
  </div>;
}
