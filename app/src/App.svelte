<script lang="ts">
  // The window (§11): the launcher, a setup flow, or the frame of §2.1 around the one open project: the top bar,
  // the amber error strip, the rail and the selected screen, with the keyboard map of §2.10.
  import { onMount } from 'svelte';
  import TopBar from './components/TopBar.svelte';
  import Rail from './components/Rail.svelte';
  import ErrorStrip from './components/ErrorStrip.svelte';
  import Help from './components/Help.svelte';
  import SetupFlow from './components/SetupFlow.svelte';
  import Launcher from './screens/Launcher.svelte';
  import Project from './screens/Project.svelte';
  import NeedsYou from './screens/NeedsYou.svelte';
  import Session from './screens/Session.svelte';
  import WorkMap from './screens/WorkMap.svelte';
  import Budget from './screens/Budget.svelte';
  import Decisions from './screens/Decisions.svelte';
  import Settings from './screens/Settings.svelte';
  import * as api from './lib/gen/ipc';
  import { action, inTextField } from './lib/keys';
  import { pressActKey } from './lib/acts';
  import {
    SCREENS,
    boot,
    closeProject,
    cycleTheme,
    helpOpen,
    mode,
    notices,
    refresh,
    screen,
  } from './lib/stores/app';

  onMount(() => {
    void boot();
  });

  const inProject = $derived($mode?.mode === 'project');

  function onkey(e: KeyboardEvent) {
    const a = action({
      key: e.key,
      ctrl: e.ctrlKey,
      alt: e.altKey,
      shift: e.shiftKey,
      meta: e.metaKey,
      inText: inTextField(e.target),
    });
    if (!a) return;
    switch (a.kind) {
      case 'refresh':
        // F5 and Ctrl+R would reload the page; here they refresh the data.
        e.preventDefault();
        if (inProject) void refresh();
        break;
      case 'screen': {
        e.preventDefault();
        const s = SCREENS[a.index - 1];
        if (inProject && s?.ready) screen.set(s.id);
        break;
      }
      case 'closeProject':
        e.preventDefault();
        if (inProject) void closeProject();
        break;
      case 'theme':
        e.preventDefault();
        void cycleTheme();
        break;
      case 'settings':
        e.preventDefault();
        if (inProject) screen.set('settings');
        break;
      case 'close':
        e.preventDefault();
        void api.windowClose();
        break;
      case 'quit':
        e.preventDefault();
        void api.appQuit();
        break;
      case 'help':
        e.preventDefault();
        if (inProject) helpOpen.set(true);
        break;
      case 'escape':
        helpOpen.set(false);
        break;
      case 'act':
        // Needs you's keys; each only opens a native confirm.
        if (inProject && $screen === 'needs' && !$helpOpen) {
          e.preventDefault();
          pressActKey(a.key);
        }
        break;
      default:
        break;
    }
  }
</script>

<svelte:window onkeydown={onkey} />

{#if $mode === null}
  <p class="loading" data-testid="loading">Loading…</p>
{:else if $mode.mode === 'launcher'}
  <Launcher note={$mode.note} />
{:else if $mode.mode === 'setup' && $mode.setup}
  <SetupFlow view={$mode.setup} />
{:else}
  <div class="frame">
    <TopBar />
    <ErrorStrip />
    <div class="body">
      <Rail />
      <main class="screen">
        {#if $screen === 'project'}
          <Project />
        {:else if $screen === 'needs'}
          <NeedsYou />
        {:else if $screen === 'session'}
          <Session />
        {:else if $screen === 'work'}
          <WorkMap />
        {:else if $screen === 'budget'}
          <Budget />
        {:else if $screen === 'decisions'}
          <Decisions />
        {:else if $screen === 'settings'}
          <Settings />
        {/if}
      </main>
    </div>
    {#if $notices.length > 0}
      <div class="notices" role="log" aria-label="Notices">
        {#each $notices as n, i (i)}
          <div class={`notice ${n.level}`}>{n.text}</div>
        {/each}
      </div>
    {/if}
  </div>
  {#if $helpOpen}
    <Help onclose={() => helpOpen.set(false)} />
  {/if}
{/if}

<style>
  .frame {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .body {
    display: flex;
    flex: 1;
    min-height: 0;
  }
  .screen {
    flex: 1;
    overflow: auto;
  }
  .loading {
    padding: 16px;
    color: var(--dim);
  }
  .notices {
    border-top: 1px solid var(--line);
    padding: 4px 12px;
    font-size: 13px;
    color: var(--dim);
  }
  .notice.warn,
  .notice.error {
    color: var(--amber);
  }
</style>
