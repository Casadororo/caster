<script lang="ts">
  // The setup flow (§11.3): one step at a time, each with one primary button. 1 Folder; 2 Git (only outside a
  // repository, or inside another one); 3 Adopt (init's plan summary, the owner language, Apply…, the per-file diff
  // behind "Show what changes"); 4 Set up on this machine; 5 Check (doctor runs only here, after setup; failing checks
  // keep their fix buttons; once the project is listed, Open project is always offered, and the failures with no
  // button here are warnings the orchestrator or a terminal handles). A failing step shows its error and Try again;
  // "Back to projects" changes nothing.
  import type { AdoptStep, AdoptStepKind, AdoptView, OwnerLanguage } from '../lib/gen/contracts';
  import * as api from '../lib/gen/ipc';
  import { showMode } from '../lib/stores/app';
  import PlanDiff from './PlanDiff.svelte';
  import ChecksList from './ChecksList.svelte';

  let { view: initial }: { view: AdoptView } = $props();

  // The last answer of this flow's own commands; a new view from Rust (`mode:changed`) replaces it.
  let local = $state.raw<{ base: AdoptView; view: AdoptView } | null>(null);
  const view = $derived(local !== null && local.base === initial ? local.view : initial);
  let picked = $state<OwnerLanguage | null>(null);
  const lang = $derived(picked ?? view.lang);
  let busy = $state(false);
  let error = $state('');
  let showDiff = $state(false);

  const STEPS: { kind: AdoptStepKind | 'folder'; label: string }[] = [
    { kind: 'folder', label: 'Folder' },
    { kind: 'git', label: 'Git' },
    { kind: 'init', label: 'Adopt' },
    { kind: 'setup', label: 'Set up on this machine' },
    { kind: 'checks', label: 'Check' },
  ];

  const current = $derived(view.current ?? 'git');
  const stepOf = (kind: AdoptStepKind): AdoptStep | undefined => view.steps.find((s) => s.step === kind);
  const here = $derived(stepOf(current));
  // A failing check is not a failing step: its list and fix buttons stay. The Check step fails when doctor did not run.
  const failed = $derived(
    here ? ['failed', 'refused'].includes(here.state) && (current !== 'checks' || Boolean(here.result?.error)) : false,
  );
  const failingChecks = $derived((view.checks?.checks ?? []).filter((c) => c.check.status === 'fail'));
  const failing = $derived(failingChecks.length);
  // Failures with no fix button here: once the project can open, the orchestrator or a terminal handles them.
  const later = $derived(failingChecks.filter((c) => !c.button).length);
  const laterText = $derived(
    `${later === 1 ? 'One failing check has' : `${later} failing checks have`} no button here: ` +
      `the orchestrator or a terminal handles ${later === 1 ? 'it' : 'them'} once the project is open.`,
  );
  const nested = $derived((stepOf('git')?.note ?? '').includes('inside the repository at'));
  const planFor = $derived(view.plan && view.plan.step === current ? view.plan : null);
  const done = (kind: AdoptStepKind | 'folder') =>
    kind === 'folder' || ['done', 'skipped'].includes(stepOf(kind)?.state ?? '');

  function errorText(e: unknown): string {
    return e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
  }

  async function run(f: () => Promise<AdoptView>): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    try {
      const next = await f();
      if (next.current !== view.current) showDiff = false;
      local = { base: initial, view: next };
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  const initialise = () => run(() => api.adoptApply('git', lang));
  const readInit = () => run(() => api.adoptPlan('init', lang));
  const applyInit = () => run(() => api.adoptApply('init', lang));
  const readSetup = () => run(() => api.adoptPlan('setup', lang));
  const applySetup = () => run(() => api.adoptApply('setup', lang));
  const undoInit = () => run(api.adoptUndo);
  const checksAgain = () => run(api.setupChecks);
  const fix = (check: string) => run(() => api.setupFix(check));

  async function openProject(): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await showMode(await api.setupOpen());
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function back(): Promise<void> {
    if (busy) return;
    try {
      await api.adoptClose();
      await showMode(await api.appMode());
    } catch (e) {
      error = errorText(e);
    }
  }

  function tryAgain(): void {
    if (current === 'git') void initialise();
    else if (current === 'init') void readInit();
    else if (current === 'setup') void readSetup();
    else void checksAgain();
  }
</script>

<div class="setup" data-testid="setup-flow">
  <header class="head">
    <div>
      <h1>Set up {view.folder?.name}</h1>
      <code class="path">{view.folder?.shown}</code>
    </div>
    <button type="button" class="back" data-testid="setup-back" onclick={back} disabled={busy}>Back to projects</button>
  </header>

  <ol class="steps" aria-label="Setup steps">
    {#each STEPS as s, i (s.kind)}
      <li class:current={s.kind === current} class:done={s.kind !== current && done(s.kind)} aria-current={s.kind === current ? 'step' : undefined}>
        <span class="n">{i + 1}</span>
        {s.label}
      </li>
    {/each}
  </ol>

  <section class="body" data-testid={`setup-step-${current}`}>
    {#if view.busy}<p role="status" class="busy">{view.busy}</p>{/if}

    {#if here?.result?.error}
      <div class="failure" role="alert" data-testid="setup-error">
        <p>{here.result.note}</p>
        <p class="error">{here.result.error.code}: {here.result.error.message}</p>
        {#if here.result.error.remediation?.command}<p>In a terminal: <code>{here.result.error.remediation.command}</code></p>{/if}
      </div>
    {:else if failed && here?.note}
      <p class="error" role="alert" data-testid="setup-error">{here.note}</p>
    {/if}
    {#if error}<p class="error" role="alert" data-testid="setup-error">{error}</p>{/if}

    {#if failed}
      <button type="button" class="primary" data-testid="setup-primary" onclick={tryAgain} disabled={busy}>Try again</button>
    {:else if current === 'git'}
      <h2>Git</h2>
      {#if nested}
        <p data-testid="setup-git-note">{`${view.folder?.name ?? 'This folder'}: ${stepOf('git')?.note ?? ''}.`}</p>
      {:else}
        <p>{view.folder?.name} is not a git repository yet. caster keeps its rules in the repository.</p>
      {/if}
      <button type="button" class="primary" data-testid="setup-primary" onclick={initialise} disabled={busy}>
        Initialise git…
      </button>
    {:else if current === 'init'}
      <h2>Adopt</h2>
      {#if planFor}
        <p data-testid="setup-summary">
          <code>caster init</code> {planFor.summary}{#if planFor.preset}, with the {planFor.preset} preset{/if}; one
          transaction, all or nothing.
        </p>
      {/if}
      <label class="lang">
        Owner language
        <select
          value={lang}
          onchange={(e) => {
            picked = (e.currentTarget as HTMLSelectElement).value as OwnerLanguage;
            void readInit();
          }}
          disabled={busy}
        >
          <option value="en">English</option>
          <option value="pt-BR">Português (Brasil)</option>
        </select>
      </label>
      {#if planFor}
        <button type="button" class="primary" data-testid="setup-primary" onclick={applyInit} disabled={busy}>Apply…</button>
      {:else}
        <button type="button" class="primary" data-testid="setup-primary" onclick={readInit} disabled={busy}>
          Read the plan
        </button>
      {/if}
    {:else if current === 'setup'}
      <h2>Set up on this machine</h2>
      {#if planFor}
        <p data-testid="setup-summary">
          <code>caster setup</code> {planFor.summary}: it lists the project in your user config and installs the caster
          plugin for it. Your project's files do not change.
        </p>
        <button type="button" class="primary" data-testid="setup-primary" onclick={applySetup} disabled={busy}>
          Run setup…
        </button>
      {:else}
        <button type="button" class="primary" data-testid="setup-primary" onclick={readSetup} disabled={busy}>
          Read the plan
        </button>
      {/if}
      {#if stepOf('init')?.state === 'done' && stepOf('init')?.result?.txn}
        <button type="button" class="link" data-testid="setup-undo" onclick={undoInit} disabled={busy}>Undo init…</button>
      {/if}
    {:else}
      <h2>Check</h2>
      {#if view.checks}
        <p data-testid="setup-summary">
          {failing === 0
            ? 'No check fails.'
            : view.ready
              ? `${failing} ${failing === 1 ? 'check fails' : 'checks fail'}. The project can open now.`
              : `${failing} ${failing === 1 ? 'check fails' : 'checks fail'}: fix it, then run the checks again.`}
        </p>
      {/if}
      <ChecksList checks={view.checks} {busy} onfix={(check) => fix(check)} later={view.ready} />
      {#if view.ready && later > 0}
        <p class="later" data-testid="setup-later">{laterText}</p>
      {/if}
      {#if view.ready}
        <button type="button" class="primary" data-testid="setup-primary" onclick={openProject} disabled={busy}>
          Open project
        </button>
        <button type="button" class="secondary" data-testid="setup-checks-again" onclick={checksAgain} disabled={busy}>
          Run checks again
        </button>
      {:else}
        <button type="button" class="primary" data-testid="setup-primary" onclick={checksAgain} disabled={busy}>
          Run checks again
        </button>
      {/if}
    {/if}

    {#if planFor && (current === 'init' || current === 'setup')}
      <button type="button" class="link" data-testid="setup-diff" aria-expanded={showDiff} onclick={() => (showDiff = !showDiff)}>
        {showDiff ? 'Hide' : 'Show'} what changes ({planFor.files.length} {planFor.files.length === 1 ? 'file' : 'files'})
      </button>
      {#if showDiff}<PlanDiff plan={planFor} />{/if}
    {/if}
  </section>
</div>

<style>
  .setup {
    display: flex;
    flex-direction: column;
    height: 100%;
    padding: 14px 18px;
    overflow: auto;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: start;
    gap: 12px;
  }
  h1 {
    font-size: 16px;
    margin: 0 0 3px;
    color: var(--bright);
  }
  h2 {
    font-size: 14px;
    margin: 4px 0 6px;
    color: var(--bright);
  }
  .path {
    color: var(--dim);
  }
  .steps {
    display: flex;
    gap: 14px;
    list-style: none;
    padding: 0;
    margin: 14px 0;
    color: var(--dim);
    flex-wrap: wrap;
  }
  .steps li.current {
    color: var(--bright);
    font-weight: 600;
  }
  .steps li.done {
    color: var(--green);
  }
  .n {
    display: inline-block;
    min-width: 18px;
    text-align: center;
    border: 1px solid currentColor;
    border-radius: 999px;
    margin-right: 4px;
    font-size: 12px;
  }
  .body {
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }
  .primary,
  .secondary {
    margin: 8px 8px 8px 0;
  }
  .later {
    color: var(--amber);
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    color: var(--you);
    cursor: pointer;
    text-decoration: underline;
    margin: 4px 10px 4px 0;
  }
  .lang {
    display: flex;
    gap: 8px;
    align-items: center;
    margin: 6px 0;
  }
  .busy {
    color: var(--dim);
  }
  .error {
    color: var(--red);
  }
  .failure p {
    margin: 3px 0;
  }
</style>
