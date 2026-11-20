<script lang="ts">
  // The Project screen (§11.4): the one open project's summary and overview, its checks with their fix buttons, the
  // plan a check's "Review init…" or "Run setup…" reads, and its executors. Projects are opened and closed from the
  // launcher; there is no list here.
  import Overview from '../components/Overview.svelte';
  import ChecksList from '../components/ChecksList.svelte';
  import PlanDiff from '../components/PlanDiff.svelte';
  import ExecutorsPanel from '../components/ExecutorsPanel.svelte';
  import ActsOff from '../components/ActsOff.svelte';
  import type { AdoptView, ChecksView, ExecutorStepKind, ExecutorsView, StartState } from '../lib/gen/contracts';
  import * as api from '../lib/gen/ipc';
  import { minutes, pct } from '../lib/format';
  import { info, status, view } from '../lib/stores/app';

  const entry = $derived($view?.projects.find((p) => p.id === $view?.focused) ?? null);
  const card = $derived($status?.card ?? entry?.card ?? null);
  const canAct = $derived(Boolean($info?.owner.acts && $info.caster_cli));
  let plan: AdoptView | null = $state(null);
  let checks: ChecksView | null = $state(null);
  let start: StartState | null = $state(null);
  // A failed read of the start state: shown, so Start orchestrator never disappears without a reason.
  let startError = $state('');
  let executors: ExecutorsView | null = $state(null);
  let busy = $state(false);
  let actionError = $state('');

  $effect(() => {
    const id = $view?.focused;
    start = null;
    startError = '';
    if (!id) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    const load = () =>
      api
        .sessionStartState(id)
        .then((state) => {
          if (!active) return;
          start = state;
          startError = '';
        })
        .catch((e) => {
          if (!active) return;
          start = null;
          startError = errorText(e);
        });
    void load();
    void api
      .onStartChanged((ev) => {
        if (active && ev.project === id) start = ev.state;
      })
      .then((off) => (unlisten = off));
    const timer = setInterval(load, 5000);
    return () => {
      active = false;
      clearInterval(timer);
      unlisten?.();
    };
  });

  // The project's executors (§10.8): read when it opens, and followed while a login runs.
  $effect(() => {
    const id = $view?.focused;
    executors = null;
    if (!id) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    api
      .executorsList(id)
      .then((v) => {
        if (active) executors = v;
      })
      .catch(() => {
        if (active) executors = null;
      });
    void api
      .onExecutorsChanged((ev) => {
        if (active && ev.project === id) executors = ev.view;
      })
      .then((off) => (unlisten = off));
    return () => {
      active = false;
      unlisten?.();
    };
  });

  function errorText(e: unknown): string {
    return e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
  }

  async function run<T>(f: () => Promise<T>, put: (v: T) => void): Promise<void> {
    if (busy) return;
    busy = true;
    actionError = '';
    try {
      put(await f());
    } catch (e) {
      actionError = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function runChecks(): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.checksRun(project), (v) => (checks = v));
  }

  async function fixCheck(check: string, button: string): Promise<void> {
    const project = $view?.focused;
    if (!project) return;
    await run(() => api.checksFix(project, check), (v) => (checks = v));
    if (button === 'Review init…' || button === 'Run setup…') {
      const v = await api.adoptView();
      plan = v.folder && v.plan ? v : null;
    } else if (button === 'Executors') {
      // The fix ran the executor's own step (its clone, or its install plan): show it in the Executors section.
      await run(() => api.executorsList(project), (v) => (executors = v));
      document.getElementById('executors')?.scrollIntoView?.();
    }
  }

  async function applyPlan(): Promise<void> {
    const step = plan?.plan?.step === 'init' ? 'init' : 'setup';
    await run(() => api.adoptApply(step, plan?.lang), (v) => (plan = v.plan ? v : null));
    await runChecks();
  }

  async function closePlan(): Promise<void> {
    await run(api.adoptClose, () => (plan = null));
  }

  async function executorPlan(name: string, step: ExecutorStepKind): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.executorPlan(project, name, step), (v) => (executors = v));
  }

  async function executorApply(name: string, step: ExecutorStepKind): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.executorApply(project, name, step), (v) => (executors = v));
  }

  async function executorSmoke(name: string): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.executorSmoke(project, name), (v) => (executors = v));
  }

  async function executorLogin(name: string): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.executorLogin(project, name), (v) => (executors = v));
  }

  async function startOrchestrator(): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.sessionStart(project), (v) => (start = v));
  }
</script>

<section class="project" data-testid="screen-project" aria-labelledby="project-title">
  {#if $view === null || !entry}
    <p class="dim">Loading…</p>
  {:else}
    <div class="title">
      <h1 id="project-title">
        {entry.name}
        {#if entry.milestone}<span class="milestone">→ {entry.milestone}</span>{/if}
      </h1>
      {#if !entry.badges.session && canAct && (start?.state === 'none' || start?.state === 'failed')}
        <button type="button" data-testid="session-start" onclick={startOrchestrator} disabled={busy}>
          Start orchestrator…
        </button>
      {/if}
    </div>
    <p class="summary" data-testid="project-summary">
      {#if entry.badges.needs_you > 0}<span class="needs">(!) {entry.badges.needs_you} need you</span>{:else}<span
          class="ok">ok</span
        >{/if}
      {#if entry.badges.hold}· <span class="hold">HOLD</span>{/if}
      · running {entry.badges.running}
      {#if card}
        · budget {card.budget.verdict}
        {#if card.budget.window_used_pct !== null}({pct(card.budget.window_used_pct)}{#if card.budget.resets_in_min !== null},
            resets {minutes(card.budget.resets_in_min)}{/if}){/if}
      {/if}
      · orch: {entry.badges.session ?? 'none found'}
      {#if entry.badges.errors > 0}· <span class="warn">{entry.badges.errors} read {entry.badges.errors === 1 ? 'error' : 'errors'}</span>{/if}
    </p>
    {#if start && start.state !== 'none'}
      <p class="dim" data-testid="session-start-state">{start.note}</p>
    {/if}
    {#if canAct && !entry.badges.session && startError}
      <p class="error" data-testid="session-start-error">The orchestrator's state did not read: {startError}</p>
    {/if}
    <ActsOff what="Start orchestrator, checks and executor steps" />
    {#if actionError}<p class="error" role="alert">{actionError}</p>{/if}

    {#if card}
      <Overview {card} />
    {:else}
      <p class="dim">Reading the project…</p>
    {/if}

    <section aria-label="Project checks">
      <h2>Checks</h2>
      {#if canAct}<button type="button" data-testid="checks-run" onclick={runChecks} disabled={busy}>Run checks</button>{/if}
      <ChecksList {checks} {busy} onfix={canAct ? fixCheck : undefined} />
      {#if plan?.plan}
        <div class="plan" data-testid="project-plan">
          <PlanDiff plan={plan.plan} />
          <button type="button" data-testid="project-plan-apply" onclick={applyPlan} disabled={busy}>
            {plan.plan.step === 'init' ? 'Apply init…' : 'Run setup…'}
          </button>
          <button type="button" onclick={closePlan} disabled={busy}>Close</button>
        </div>
      {/if}
    </section>
    <ExecutorsPanel
      view={executors}
      {canAct}
      {busy}
      onplan={executorPlan}
      onapply={executorApply}
      onsmoke={executorSmoke}
      onlogin={executorLogin}
    />
  {/if}
</section>

<style>
  .project {
    padding: 12px 16px;
  }
  .title {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 4px;
    color: var(--bright);
  }
  .milestone {
    color: var(--dim);
    font-weight: normal;
  }
  h2 {
    font-size: 14px;
    margin-bottom: 5px;
  }
  .summary {
    margin: 0 0 8px;
  }
  .needs {
    color: var(--you);
    font-weight: 600;
  }
  .ok {
    color: var(--green);
  }
  .hold {
    color: var(--red);
    font-weight: 600;
  }
  .warn {
    color: var(--amber);
  }
  .dim {
    color: var(--dim);
  }
  .error {
    color: var(--red);
  }
  .plan button {
    margin: 5px 8px 5px 0;
  }
</style>
