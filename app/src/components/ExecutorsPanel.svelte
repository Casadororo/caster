<script lang="ts">
  // The focused project's Executors section (docs/design/app.md §10.8): each executor with its state, the step
  // offered now and its plan or result. Every button calls a Rust command by the executor's name; Rust checks the
  // name against the project's list, runs the owner check and opens the native confirm.
  import type { ExecutorStepKind, ExecutorSteps, ExecutorsView } from '../lib/gen/contracts';
  import PlanDiff from './PlanDiff.svelte';

  let {
    view,
    canAct,
    busy,
    onplan,
    onapply,
    onsmoke,
    onlogin,
  }: {
    view: ExecutorsView | null;
    canAct: boolean;
    busy: boolean;
    onplan: (name: string, step: ExecutorStepKind) => void;
    onapply: (name: string, step: ExecutorStepKind) => void;
    onsmoke: (name: string) => void;
    onlogin: (name: string) => void;
  } = $props();

  const ORDER = ['allow', 'configure', 'clone', 'install', 'login', 'smoke'];
  const VERB: Record<string, string> = { allow: 'Allow', configure: 'Configure', clone: 'Clone', install: 'Install' };
  const PLANNED: ExecutorStepKind[] = ['allow', 'configure', 'install'];

  /** Whether `step` holds: it comes before the step offered now. */
  function holds(steps: ExecutorSteps | undefined, step: string): boolean {
    return ORDER.indexOf(step) < ORDER.indexOf(steps?.offered ?? 'allow');
  }

  function yesNo(v: boolean | null | undefined): string {
    return v === true ? 'yes' : v === false ? 'no' : 'not checked';
  }

  /** The terminal command that shows a step's whole plan. */
  function planCommand(name: string, step: string): string {
    if (step === 'allow') return `caster init --executor ${name} --plan`;
    if (step === 'configure') return `caster setup --executor ${name} --plan`;
    return `caster executor install ${name} --plan`;
  }

  const listed = $derived(view?.list.executors ?? []);
  // A preset kind being added: its allow plan or result, before the project lists it.
  const pending = $derived(Object.keys(view?.steps ?? {}).filter((n) => !listed.some((x) => x.name === n)));
</script>

{#snippet steps(name: string, s: ExecutorSteps | undefined, installed: boolean)}
  {#if s?.last}
    <p class={s.last.ok ? 'ok' : 'error'} data-testid="executor-last" role={s.last.ok ? undefined : 'alert'}>{s.last.note}</p>
    {#if s.last.error}
      <p class="error">{s.last.error.code}: {s.last.error.message}</p>
      {#if s.last.error.remediation?.command}<p>Run in a terminal: <code>{s.last.error.remediation.command}</code></p>{/if}
    {/if}
  {/if}
  {#if s?.smoke && s.smoke.findings.length}
    <ul class="findings">
      {#each s.smoke.findings as f, i (i)}<li>{f}</li>{/each}
    </ul>
  {/if}
  {#if s?.login_open}
    <p role="status" data-testid="executor-login-open">
      A terminal window runs the executor's launcher: log the CLI in there, then quit it. The app asks caster every
      10 s whether a login exists, then runs the smoke.
    </p>
  {/if}
  {#if s?.plan}
    <PlanDiff plan={s.plan} testid="executor-plan" command={planCommand(name, s.plan.step)} />
  {/if}
  {#if canAct && s}
    <div class="buttons">
      {#if s.plan && PLANNED.includes(s.plan.step as ExecutorStepKind)}
        <button type="button" data-testid="executor-apply" disabled={busy} onclick={() => onapply(name, s.plan!.step as ExecutorStepKind)}>
          {VERB[s.plan.step]}…
        </button>
      {:else if s.offered && PLANNED.includes(s.offered as ExecutorStepKind)}
        <button type="button" data-testid="executor-plan-read" disabled={busy} onclick={() => onplan(name, s.offered as ExecutorStepKind)}>
          Read the {s.offered} plan
        </button>
      {:else if s.offered === 'clone'}
        <button type="button" data-testid="executor-clone" disabled={busy} onclick={() => onapply(name, 'clone')}>Clone…</button>
      {/if}
      {#if s.offered === 'login' || s.offered === 'smoke'}
        <button type="button" data-testid="executor-login" disabled={busy || s.login_open} onclick={() => onlogin(name)}>Log in…</button>
      {/if}
      {#if installed}
        <button type="button" data-testid="executor-smoke" disabled={busy} onclick={() => onsmoke(name)}>Smoke</button>
      {/if}
    </div>
  {/if}
{/snippet}

<section class="executors" id="executors" data-testid="executors" aria-label="Project executors">
  <h2>Executors</h2>
  {#if view === null}
    <p class="dim">Executors not read.</p>
  {:else}
    {#if listed.length === 0 && pending.length === 0}
      <p class="dim">No secondary executor is allowed or configured for this project.</p>
    {/if}
    {#each listed as x (x.name)}
      {@const s = view.steps[x.name]}
      <article data-testid={`executor-${x.name}`}>
        <h3>{x.name} <span class="dim">{x.kind}</span></h3>
        <p class="facts">
          allowed: {x.enabled ? 'yes' : 'no'} · configured: {x.configured ? 'yes' : 'no'} · cloned: {holds(s, 'clone')
            ? 'yes'
            : 'no'} · installed: {x.installed ? 'yes' : 'no'} · logged in: {yesNo(s?.logged_in)}
          {#if x.running}· running <code>{x.running}</code>{/if}
        </p>
        {#if x.clone}<p class="dim">clone <code>{x.clone}</code></p>{/if}
        {#if x.home}<p class="dim">home <code>{x.home}</code></p>{/if}
        {@render steps(x.name, s, x.installed)}
      </article>
    {/each}
    {#each pending as name (name)}
      <article data-testid={`executor-${name}`}>
        <h3>{name} <span class="dim">not allowed yet</span></h3>
        {@render steps(name, view.steps[name], false)}
      </article>
    {/each}
    {#if canAct && view.add.length > 0}
      <p class="add">
        Add an executor:
        {#each view.add as kind (kind)}
          <button type="button" data-testid={`executor-add-${kind}`} disabled={busy} onclick={() => onplan(kind, 'allow')}>
            {kind}…
          </button>
        {/each}
      </p>
    {/if}
    <p class="dim">A generic executor needs its command template: add it in a terminal (Adding an executor, in the guides).</p>
  {/if}
</section>

<style>
  .executors {
    margin-top: 12px;
  }
  h2 {
    font-size: 14px;
    margin-bottom: 5px;
  }
  h3 {
    font-size: 13px;
    margin: 0 0 3px;
  }
  article {
    border-left: 3px solid var(--line);
    padding: 4px 9px;
    margin: 7px 0;
  }
  p {
    margin: 4px 0;
  }
  .buttons {
    display: flex;
    gap: 8px;
    margin: 6px 0;
  }
  .findings {
    margin: 4px 0;
    padding-left: 20px;
  }
  .ok {
    color: var(--green);
  }
  .error {
    color: var(--red);
  }
  .dim {
    color: var(--dim);
  }
</style>
