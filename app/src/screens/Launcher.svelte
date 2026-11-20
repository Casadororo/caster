<script lang="ts">
  // The launcher (§11.1, §11.2): the project list on the left, each row with its state and a ⋮ menu (Open, Show in
  // Explorer, Remove from list…, Delete…); on the right the caster mark and version, Create new project, Open folder
  // as project and the owner language. Rows are named by opaque keys; the only free text sent is a project name.
  import { onMount } from 'svelte';
  import type { LauncherRow, LauncherView, OwnerLanguage } from '../lib/gen/contracts';
  import * as api from '../lib/gen/ipc';
  import { showMode } from '../lib/stores/app';

  let { note = '' }: { note?: string } = $props();

  let list: LauncherView | null = $state(null);
  let name = $state('');
  let busy = $state(false);
  let error = $state('');
  let menu: string | null = $state(null);
  let lang: OwnerLanguage = $state('en');

  const NAME = /^[A-Za-z0-9._-]{1,64}$/;
  const nameOk = $derived(NAME.test(name) && name !== '.' && name !== '..' && !name.endsWith('.'));
  const STATE_TEXT: Record<string, string> = {
    ready: 'ready',
    needs_setup: 'needs setup',
    config_error: 'config error',
    folder_missing: 'folder missing',
  };

  function errorText(e: unknown): string {
    return e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
  }

  async function load(): Promise<void> {
    try {
      list = await api.launcherList();
      lang = list.lang;
      if (list.error) error = list.error.message;
    } catch (e) {
      error = errorText(e);
    }
  }

  onMount(() => {
    void load();
  });

  async function run<T>(f: () => Promise<T>, then: (v: T) => void | Promise<void>): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    menu = null;
    try {
      await then(await f());
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  const open = (row: LauncherRow) => run(() => api.launcherOpen(row.key), showMode);
  const openFolder = () => run(api.launcherOpenFolder, showMode);
  const create = () => run(() => api.launcherCreate(name), showMode);
  const reveal = (row: LauncherRow) => run(() => api.launcherReveal(row.key), () => {});
  const remove = (row: LauncherRow) => run(() => api.launcherRemove(row.key), (v) => void (list = v));
  const del = (row: LauncherRow) => run(() => api.launcherDelete(row.key), (v) => void (list = v));

  async function setLang(): Promise<void> {
    try {
      await api.settingsSet({ owner_language: lang });
    } catch (e) {
      error = errorText(e);
    }
  }
</script>

<div class="launcher" data-testid="launcher">
  <section class="list" aria-labelledby="launcher-projects">
    <h1 id="launcher-projects">Projects</h1>
    {#if note}<p class="note" role="status" data-testid="launcher-note">{note}</p>{/if}
    {#if list === null}
      <p class="dim">Loading…</p>
    {:else if list.projects.length === 0}
      <p class="dim" data-testid="launcher-empty">No project yet. Create one, or open a folder as a project.</p>
    {:else}
      <ul role="list">
        {#each list.projects as row (row.key)}
          <li class="row" data-testid="launcher-row" data-state={row.state}>
            <button type="button" class="open" onclick={() => open(row)} disabled={busy} title={row.shown}>
              <span class="name">{row.name}</span>
              <span class="path mono">{row.shown}</span>
              {#if row.state !== 'ready'}
                <span class={`state ${row.state}`}>{STATE_TEXT[row.state] ?? row.state}</span>
                {#if row.detail}<span class="detail">{row.detail}</span>{/if}
              {/if}
            </button>
            <div class="menu">
              <button
                type="button"
                class="dots"
                aria-label={`Actions for ${row.name}`}
                aria-haspopup="menu"
                aria-expanded={menu === row.key}
                onclick={() => (menu = menu === row.key ? null : row.key)}>⋮</button
              >
              {#if menu === row.key}
                <div class="items" role="menu" data-testid="row-menu">
                  <button type="button" role="menuitem" onclick={() => open(row)}>Open</button>
                  <button type="button" role="menuitem" onclick={() => reveal(row)}>Show in Explorer</button>
                  {#if list.acts}
                    <button type="button" role="menuitem" onclick={() => remove(row)}>Remove from list…</button>
                    <button type="button" role="menuitem" class="danger" onclick={() => del(row)}>Delete…</button>
                  {/if}
                </div>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <aside class="side">
    <div class="mark">
      <span class="brand">caster</span>
      <span class="dim mono" data-testid="launcher-version">{list?.version ?? ''}</span>
    </div>
    {#if list && !list.acts}
      <p class="dim" data-testid="launcher-off">{list.note}</p>
    {:else if list}
      <form
        class="block"
        onsubmit={(e) => {
          e.preventDefault();
          if (nameOk) void create();
        }}
      >
        <h2>Create new project</h2>
        <p class="hint">Create a new folder and make it a caster project.</p>
        <label for="launcher-name">Name</label>
        <div class="line">
          <input id="launcher-name" bind:value={name} maxlength="64" autocomplete="off" spellcheck="false" />
          <button type="submit" class="primary" data-testid="launcher-create" disabled={busy || !nameOk}>Create</button>
        </div>
        <p class="hint">Letters, digits, <code>.</code> <code>_</code> <code>-</code>; you pick the location next.</p>
      </form>
      <div class="block">
        <h2>Open folder as project</h2>
        <p class="hint">Choose an existing folder; caster sets it up when needed.</p>
        <button type="button" data-testid="launcher-open" onclick={openFolder} disabled={busy}>Open</button>
      </div>
    {/if}
    <div class="block">
      <label for="launcher-lang">Owner language</label>
      <select id="launcher-lang" bind:value={lang} onchange={setLang}>
        <option value="en">English</option>
        <option value="pt-BR">Português (Brasil)</option>
      </select>
    </div>
    {#if error}<p class="error" role="alert" data-testid="launcher-error">{error}</p>{/if}
  </aside>
</div>

<style>
  .launcher {
    display: flex;
    height: 100%;
  }
  .list {
    flex: 1;
    min-width: 0;
    overflow: auto;
    padding: 14px 16px;
    border-right: 1px solid var(--line);
  }
  h1 {
    font-size: 15px;
    margin: 0 0 10px;
    color: var(--bright);
  }
  h2 {
    font-size: 13px;
    margin: 0 0 6px;
    color: var(--bright);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row {
    display: flex;
    align-items: stretch;
    border-bottom: 1px solid var(--line);
  }
  .open {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 8px 6px;
    background: none;
    border: 0;
    text-align: left;
    cursor: pointer;
  }
  .open:hover {
    background: var(--sel);
  }
  .name {
    font-weight: 600;
    color: var(--bright);
  }
  .path {
    color: var(--dim);
    font-size: 12px;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .state {
    font-size: 12px;
    border-radius: 999px;
    padding: 0 8px;
    border: 1px solid var(--line);
  }
  .state.needs_setup {
    color: var(--you);
  }
  .state.config_error,
  .state.folder_missing {
    color: var(--red);
    border-color: var(--red);
  }
  .detail {
    font-size: 12px;
    color: var(--dim);
  }
  .menu {
    position: relative;
  }
  .dots {
    height: 100%;
    background: none;
    border: 0;
    padding: 0 10px;
    cursor: pointer;
    font-size: 16px;
  }
  .items {
    position: absolute;
    right: 0;
    top: 100%;
    z-index: 5;
    display: flex;
    flex-direction: column;
    min-width: 180px;
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }
  .items button {
    background: none;
    border: 0;
    text-align: left;
    padding: 6px 10px;
    cursor: pointer;
  }
  .items button:hover {
    background: var(--sel);
  }
  .danger {
    color: var(--red);
  }
  .side {
    width: 300px;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    background: var(--raise);
  }
  .mark {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .brand {
    font-weight: 700;
    font-size: 20px;
    color: var(--bright);
  }
  .block {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .line {
    display: flex;
    gap: 6px;
  }
  .line input {
    flex: 1;
    min-width: 0;
  }
  .primary {
    font-weight: 600;
  }
  .hint {
    font-size: 12px;
    color: var(--dim);
    margin: 0;
  }
  .note {
    color: var(--amber);
  }
  .dim {
    color: var(--dim);
  }
  .mono {
    font-family: var(--mono);
  }
  .error {
    color: var(--red);
  }
</style>
