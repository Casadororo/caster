<script lang="ts">
  import ProjectCard from '../components/ProjectCard.svelte';
  import Overview from '../components/Overview.svelte';
  import AdoptPanel from '../components/AdoptPanel.svelte';
  import ChecksList from '../components/ChecksList.svelte';
  import ExecutorsPanel from '../components/ExecutorsPanel.svelte';
  import type {
    AdoptStepKind,
    AdoptView,
    ChecksView,
    ExecutorStepKind,
    ExecutorsView,
    OwnerLanguage,
    StartState,
  } from '../lib/gen/contracts';
  import * as api from '../lib/gen/ipc';
  import { focus, info, status, view } from '../lib/stores/app';

  const projects = $derived($view?.projects ?? []);
  const focusedCard = $derived($status?.card ?? projects.find((p) => p.id === $view?.focused)?.card ?? null);
  const canAdopt = $derived(Boolean($info?.owner.acts && $info.caster_cli));
  let adopt: AdoptView | null = $state(null);
  let checks: ChecksView | null = $state(null);
  let start: StartState | null = $state(null);
  let executors: ExecutorsView | null = $state(null);
  let busy = $state(false);
  let actionError = $state('');

  $effect(() => {
    const id = $view?.focused;
    start = null;
    if (!id) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    // A project whose config did not load has no start state: the poll then shows nothing and offers no Start.
    const load = () => api.sessionStartState(id).then((state) => {
      if (active) start = state;
    }).catch(() => {
      if (active) start = null;
    });
    void load();
    void api.onStartChanged((ev) => {
      if (active && ev.project === id) start = ev.state;
    }).then((off) => (unlisten = off));
    const timer = setInterval(load, 5000);
    return () => {
      active = false;
      clearInterval(timer);
      unlisten?.();
    };
  });

  // The focused project's executors (§10.8): read when it is focused, and followed while a login runs.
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

  async function pick(): Promise<void> {
    await run(api.adoptPick, (v) => (adopt = v.folder ? v : null));
  }

  async function plan(step: AdoptStepKind, lang: OwnerLanguage): Promise<void> {
    await run(() => api.adoptPlan(step, lang), (v) => (adopt = v));
  }

  async function apply(step: AdoptStepKind, lang: OwnerLanguage): Promise<void> {
    await run(() => api.adoptApply(step, lang), (v) => (adopt = v));
  }

  async function undo(): Promise<void> {
    await run(api.adoptUndo, (v) => (adopt = v));
  }

  async function close(): Promise<void> {
    await run(api.adoptClose, () => (adopt = null));
  }

  async function runChecks(): Promise<void> {
    const project = $view?.focused;
    if (project) await run(() => api.checksRun(project), (v) => (checks = v));
  }

  async function fixCheck(check: string, button: string): Promise<void> {
    const project = $view?.focused;
    if (!project) return;
    await run(() => api.checksFix(project, check), (v) => {
      checks = v;
      if (adopt) adopt = { ...adopt, checks: v };
    });
    if (button === 'Review init…' || button === 'Run setup…') {
      const view = await api.adoptView();
      if (view.folder) adopt = view;
    } else if (button === 'Executors') {
      // The fix ran the executor's own step (its clone, or its install plan): show it in the Executors section.
      await run(() => api.executorsList(project), (v) => (executors = v));
      document.getElementById('executors')?.scrollIntoView?.();
    }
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

<section class="projects" data-testid="screen-projects" aria-labelledby="projects-title">
  <div class="title">
    <h1 id="projects-title">Projects ({projects.length})</h1>
    {#if canAdopt && !adopt}
      <button type="button" data-testid="projects-add" onclick={pick} disabled={busy}>Add a project folder…</button>
    {/if}
  </div>
  {#if !$info?.caster_cli}
    <p class="dim">Adoption needs a caster CLI beside the app or on PATH.</p>
  {:else if !$info?.owner.acts}
    <p class="dim">Adoption and checks are read-only while owner acts are off.</p>
  {/if}
  {#if actionError}<p class="error" role="alert">{actionError}</p>{/if}
  {#if $view === null}
    <p class="dim">Loading…</p>
  {:else if projects.length === 0}
    <div class="empty" data-testid="projects-empty">
      <p>No caster project is configured on this machine.</p>
      <p>
        The user config lives at
        <code>{$info?.user_config ?? 'the location `caster config paths` prints'}</code>.
      </p>
      <p>Pick its folder above, or run <code>caster setup</code> in its repository.</p>
    </div>
  {:else}
    <div class="cards" role="list">
      {#each projects as p (p.id)}
        <div role="listitem">
          <ProjectCard entry={p} focused={p.id === $view.focused} onopen={(id) => focus(id)} />
          {#if p.id === $view.focused && !p.badges.session && canAdopt && (start?.state === 'none' || start?.state === 'failed')}
            <button type="button" class="start" data-testid="session-start" onclick={startOrchestrator} disabled={busy}>
              Start orchestrator…
            </button>
          {/if}
          {#if p.id === $view.focused && start && start.state !== 'none'}
            <p class="start-note" data-testid="session-start-state">{start.note}</p>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  {#if adopt}
    <!-- A fix acts on the focused project's last run: none for a folder that is not that project. -->
    <AdoptPanel
      view={adopt}
      {busy}
      onplan={plan}
      onapply={apply}
      onundo={undo}
      onclose={close}
      onfix={adopt.folder?.project && adopt.folder.project === $view?.focused ? fixCheck : undefined}
    />
  {:else if focusedCard}
    <Overview card={focusedCard} />
    {#if $view?.focused}
      <section aria-label="Project checks">
        <h2>Checks</h2>
        {#if canAdopt}<button type="button" data-testid="checks-run" onclick={runChecks} disabled={busy}>Run checks</button>{/if}
        <ChecksList {checks} {busy} onfix={fixCheck} />
      </section>
      <ExecutorsPanel
        view={executors}
        canAct={canAdopt}
        {busy}
        onplan={executorPlan}
        onapply={executorApply}
        onsmoke={executorSmoke}
        onlogin={executorLogin}
      />
    {/if}
  {/if}
</section>

<style>
  .projects {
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
    margin: 0 0 10px;
    color: var(--bright);
  }
  h2 {
    font-size: 14px;
    margin-bottom: 5px;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: var(--gap);
  }
  .cards > div {
    display: flex;
  }
  .cards > div > :global(button) {
    flex: 1;
  }
  .empty {
    max-width: 640px;
    color: var(--text);
  }
  .dim {
    color: var(--dim);
  }
  .error {
    color: var(--red);
  }
</style>
