<script lang="ts">
  import type { AdoptStepKind, AdoptView, OwnerLanguage } from '../lib/gen/contracts';
  import PlanDiff from './PlanDiff.svelte';
  import ChecksList from './ChecksList.svelte';

  let {
    view,
    busy,
    onplan,
    onapply,
    onundo,
    onclose,
    onfix,
  }: {
    view: AdoptView;
    busy: boolean;
    onplan: (step: AdoptStepKind, lang: OwnerLanguage) => void;
    onapply: (step: AdoptStepKind, lang: OwnerLanguage) => void;
    onundo: () => void;
    onclose: () => void;
    onfix?: (check: string, button: string) => void;
  } = $props();

  let lang: OwnerLanguage = $state('en');
  const step = (kind: AdoptStepKind) => view.steps.find((s) => s.step === kind);
  const init = $derived(step('init'));
  const setup = $derived(step('setup'));
</script>

<section class="adopt" data-testid="adopt-panel" aria-label="Adopt project folder">
  <div class="head">
    <div>
      <h2>Adopt {view.folder?.name}</h2>
      <code>{view.folder?.shown}</code>
    </div>
    <button type="button" onclick={onclose} disabled={busy}>Close</button>
  </div>
  {#if view.busy}<p role="status">{view.busy}</p>{/if}
  <ol class="steps">
    {#each view.steps as item (item.step)}
      <li data-testid={`adopt-step-${item.step}`}>
        <strong>{item.step}</strong> <span class={item.state}>{item.state}</span>
        <p>{item.note}</p>
        {#if item.result}
          <p>{item.result.note}</p>
          {#if item.result.txn}<p>Transaction: <code>{item.result.txn}</code></p>{/if}
          {#if item.result.applied.length}<p>Applied: {item.result.applied.join(', ')}</p>{/if}
          {#if item.result.error}
            <p class="error">{item.result.error.code}: {item.result.error.message}</p>
            {#if item.result.error.remediation?.command}<p>Run: <code>{item.result.error.remediation.command}</code></p>{/if}
          {/if}
        {/if}
      </li>
    {/each}
  </ol>

  {#if step('git')?.state === 'todo' && step('git')?.note.includes('not a git repository')}
    <button type="button" data-testid="adopt-git" onclick={() => onapply('git', lang)} disabled={busy}>Initialise…</button>
  {/if}

  {#if init && !['done', 'skipped'].includes(init.state)}
    <fieldset>
      <legend>Owner language</legend>
      <label><input type="radio" bind:group={lang} value="en" /> English</label>
      <label><input type="radio" bind:group={lang} value="pt-BR" /> Português (Brasil)</label>
    </fieldset>
    {#if view.plan?.step !== 'init'}
      <button type="button" onclick={() => onplan('init', lang)} disabled={busy}>Read init plan</button>
    {/if}
  {/if}

  {#if init && ['done', 'skipped'].includes(init.state) && setup && !['done', 'skipped'].includes(setup.state) && view.plan?.step !== 'setup'}
    <button type="button" data-testid="adopt-setup-plan" onclick={() => onplan('setup', lang)} disabled={busy}>Read setup plan</button>
  {/if}

  {#if view.plan}
    <PlanDiff plan={view.plan} />
    {#if view.plan.step === 'init'}
      <button type="button" data-testid="adopt-init" onclick={() => onapply('init', lang)} disabled={busy}>Apply init…</button>
    {:else if view.plan.step === 'setup'}
      <button type="button" data-testid="adopt-setup" onclick={() => onapply('setup', lang)} disabled={busy}>Run setup…</button>
    {/if}
  {/if}

  {#if init?.state === 'done' && init.result?.txn && setup?.state !== 'done' && setup?.state !== 'failed'}
    <button type="button" data-testid="adopt-undo" onclick={onundo} disabled={busy}>Undo init…</button>
  {/if}
  {#if setup?.state === 'done'}
    <p class="dim">Setup has no Undo. To remove it, run <code>caster uninstall --scope machine</code> in a terminal.</p>
  {/if}
  <ChecksList checks={view.checks} {busy} {onfix} />
</section>

<style>
  .adopt {
    margin-top: 14px;
    border-top: 1px solid var(--line);
    padding-top: 10px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    align-items: start;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 3px;
  }
  .steps {
    padding-left: 24px;
  }
  .steps li {
    margin: 8px 0;
  }
  .steps p {
    margin: 2px 0;
  }
  .done {
    color: var(--green);
  }
  .failed,
  .refused,
  .error {
    color: var(--red);
  }
  .todo,
  .skipped {
    color: var(--dim);
  }
  fieldset {
    border: 0;
    padding: 5px 0;
    margin: 0;
  }
  button {
    margin: 5px 8px 5px 0;
  }
  .dim {
    color: var(--dim);
  }
</style>
