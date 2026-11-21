import type { PlanView } from '../lib/gen/contracts';

export function PlanDiff({ plan, testid = 'adopt-plan', command }: { plan: PlanView; testid?: string; command?: string }) {
  return <div className="plan-diff" data-testid={testid}>
    <p><strong>{plan.step} plan</strong>{plan.preset && ` · preset ${plan.preset}`} · {plan.files.length} steps{plan.chained.length > 0 && ` · hook managers chained: ${plan.chained.join(', ')}`}</p>
    {plan.files.map((file) => <details open key={`${file.path}:${file.action}`}><summary><span className="t3">{file.action}</span> <code>{file.path}</code></summary><pre aria-label={`Diff for ${file.path}`}>{file.lines.map((line, i) => <span className={line.kind} key={i}>{line.text}{'\n'}</span>)}</pre>{file.hidden_lines > 0 && <p className="t3">{file.hidden_lines} more lines in this file</p>}</details>)}
    {plan.hidden_lines > 0 && <p className="t3">{plan.hidden_lines} more lines: <code>{command ?? `caster ${plan.step} --plan`}</code> in a terminal shows them.</p>}
  </div>;
}
