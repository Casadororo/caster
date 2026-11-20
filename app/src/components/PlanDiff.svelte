<script lang="ts">
  import type { PlanView } from '../lib/gen/contracts';

  // `command` is the terminal command that shows the whole plan; adoption's is `caster <step> --plan`.
  let { plan, testid = 'adopt-plan', command }: { plan: PlanView; testid?: string; command?: string } = $props();
  const adoption = $derived(plan.step === 'init' || plan.step === 'setup');
</script>

<div class="plan" data-testid={testid}>
  <p>
    <strong>{plan.step} plan</strong>
    {#if plan.preset} · preset {plan.preset}{/if}
    · {plan.files.length} steps
    {#if plan.chained.length} · hook managers chained: {plan.chained.join(', ')}{/if}
    {#if adoption}· Git LFS: {plan.lfs ? 'yes' : 'no'}{/if}
  </p>
  {#each plan.files as file (`${file.path}:${file.action}`)}
    <details open>
      <summary><span class="action">{file.action}</span> <code>{file.path}</code></summary>
      <pre aria-label={`Diff for ${file.path}`}>{#each file.lines as line, i (i)}<span class={line.kind}>{line.text}
</span>{/each}</pre>
      {#if file.hidden_lines > 0}<p class="dim">{file.hidden_lines} more lines in this file</p>{/if}
    </details>
  {/each}
  {#if plan.hidden_lines > 0}
    <p class="dim">{plan.hidden_lines} more lines: <code>{command ?? `caster ${plan.step} --plan`}</code> in a terminal shows them.</p>
  {/if}
</div>

<style>
  .plan {
    margin: 10px 0;
    border: 1px solid var(--line);
    background: var(--raise);
    padding: 8px 10px;
  }
  p {
    margin: 3px 0 8px;
  }
  details {
    margin: 5px 0;
  }
  summary {
    cursor: pointer;
  }
  .action {
    display: inline-block;
    min-width: 80px;
    color: var(--dim);
  }
  pre {
    overflow: auto;
    max-height: 360px;
    margin: 6px 0;
    padding: 7px;
    background: var(--bg);
    font: 12px/1.35 var(--mono);
    white-space: pre;
  }
  pre span {
    display: block;
    min-height: 1.35em;
  }
  .add {
    color: var(--green);
  }
  .del {
    color: var(--red);
  }
  .hunk,
  .meta {
    color: var(--you);
  }
  .ctx {
    color: var(--dim);
  }
  .dim {
    color: var(--dim);
  }
</style>
