<script lang="ts">
  // The launcher (§11.1, §11.2): the project list on the left, each row with its state and a ⋮ menu (Open, Show in
  // Explorer, Remove from list…, Delete…); on the right the caster mark and version, Create new project, Open folder
  // as project and the owner language. Rows are named by opaque keys; the only free text sent is a project name.
  import { onMount } from 'svelte';
  import type { LauncherRow, LauncherView, OwnerLanguage } from '../lib/gen/contracts';
  import * as api from '../lib/gen/ipc';
  import { showMode } from '../lib/stores/app';
  import Mark from '../components/Mark.svelte';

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
      <p class="dim pad">Loading…</p>
    {:else if list.projects.length === 0}
      <p class="dim pad" data-testid="launcher-empty">No project yet. Create one, or open a folder as a project.</p>
    {:else}
      <ul role="list">
        {#each list.projects as row (row.key)}
          <li class="row" class:selected={menu === row.key} data-testid="launcher-row" data-state={row.state}>
            <button type="button" class="open" onclick={() => open(row)} disabled={busy} title={row.shown}>
              <span class="name">{row.name}</span>
              <span class="path">{row.shown}</span>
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

  <section class="side" aria-label="caster">
    <div class="center">
      <Mark size={72} />
      <p class="brand">caster</p>
      <p class="version" data-testid="launcher-version">{list ? `Version ${list.version}` : ''}</p>

      <div class="panel">
        {#if list && !list.acts}
          <div class="item">
            <p class="off" data-testid="launcher-off">{list.note}</p>
          </div>
        {:else if list}
          <form
            class="item"
            onsubmit={(e) => {
              e.preventDefault();
              if (nameOk) void create();
            }}
          >
            <div class="text">
              <h2>Create new project</h2>
              <p class="desc">Create a new folder and make it a caster project.</p>
              <label class="name-field">
                <span class="visually-hidden">Name</span>
                <input
                  id="launcher-name"
                  placeholder="Name"
                  bind:value={name}
                  maxlength="64"
                  autocomplete="off"
                  spellcheck="false"
                />
              </label>
              <p class="hint">Letters, digits, <code>.</code> <code>_</code> <code>-</code>; you pick the location next.</p>
            </div>
            <button type="submit" class="primary" data-testid="launcher-create" disabled={busy || !nameOk}>Create</button>
          </form>
          <div class="item">
            <div class="text">
              <h2>Open folder as project</h2>
              <p class="desc">Choose an existing folder; caster sets it up when needed.</p>
            </div>
            <button type="button" class="primary" data-testid="launcher-open" onclick={openFolder} disabled={busy}>Open</button>
          </div>
        {/if}
        <div class="item">
          <div class="text">
            <h2><label for="launcher-lang">Owner language</label></h2>
            <p class="desc">The language of caster's nudges in a new project.</p>
          </div>
          <select id="launcher-lang" bind:value={lang} onchange={setLang}>
            <option value="en">English</option>
            <option value="pt-BR">Português (Brasil)</option>
          </select>
        </div>
      </div>
      {#if error}<p class="error" role="alert" data-testid="launcher-error">{error}</p>{/if}
    </div>
  </section>
</div>

<style>
  .launcher {
    display: flex;
    height: 100%;
  }
  .list {
    width: 290px;
    flex: none;
    overflow: auto;
    padding: 14px 8px;
    background: var(--raise);
    border-right: 1px solid var(--line);
  }
  h1 {
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--dim);
    margin: 0 8px 8px;
  }
  .pad {
    margin: 0 8px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row {
    display: flex;
    align-items: stretch;
    border-radius: var(--radius);
  }
  .row:hover,
  .row.selected {
    background: var(--sel);
  }
  .open {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 7px 8px;
    background: none;
    border: 0;
    border-radius: var(--radius);
    text-align: left;
    cursor: pointer;
  }
  .name {
    font-weight: 600;
    color: var(--bright);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .path {
    font-family: var(--mono);
    color: var(--dim);
    font-size: 11px;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .state {
    font-size: 11px;
    border-radius: 999px;
    padding: 0 7px;
    margin-top: 2px;
    border: 1px solid var(--line);
  }
  .state.needs_setup {
    color: var(--you);
    border-color: var(--you);
  }
  .state.config_error,
  .state.folder_missing {
    color: var(--red);
    border-color: var(--red);
  }
  .detail {
    font-size: 11px;
    color: var(--dim);
  }
  .menu {
    position: relative;
  }
  .dots {
    height: 100%;
    background: none;
    border: 0;
    border-radius: var(--radius);
    padding: 0 9px;
    cursor: pointer;
    font-size: 16px;
    color: var(--dim);
    visibility: hidden;
  }
  .row:hover .dots,
  .row:focus-within .dots,
  .row.selected .dots {
    visibility: visible;
  }
  .dots:hover {
    color: var(--bright);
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
    padding: 4px 0;
  }
  .items button {
    background: none;
    border: 0;
    text-align: left;
    padding: 6px 12px;
    cursor: pointer;
  }
  .items button:hover {
    background: var(--sel);
  }
  .danger {
    color: var(--red);
  }
  .side {
    flex: 1;
    min-width: 0;
    overflow: auto;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
  }
  .center {
    width: 100%;
    max-width: 440px;
    display: flex;
    flex-direction: column;
    align-items: center;
  }
  .brand {
    font-size: 26px;
    font-weight: 700;
    color: var(--bright);
    margin: 10px 0 0;
  }
  .version {
    color: var(--dim);
    margin: 2px 0 18px;
    min-height: 1.4em;
  }
  .panel {
    width: 100%;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--raise);
  }
  .item {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 14px;
    margin: 0;
  }
  .item + .item {
    border-top: 1px solid var(--line);
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  h2 {
    font-size: 14px;
    font-weight: 600;
    margin: 0;
    color: var(--bright);
  }
  .desc {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--dim);
  }
  .name-field input {
    width: 100%;
    margin-top: 8px;
    padding: 4px 8px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
    background: var(--bg);
    color: var(--text);
    font: inherit;
  }
  .hint {
    font-size: 11px;
    color: var(--faint);
    margin: 4px 0 0;
  }
  select {
    font: inherit;
    padding: 3px 6px;
    border-radius: var(--radius);
    border: 1px solid var(--line);
    background: var(--bg);
    color: var(--text);
  }
  .off {
    margin: 0;
    color: var(--amber);
  }
  .note {
    color: var(--amber);
    margin: 0 8px 8px;
  }
  .dim {
    color: var(--dim);
  }
  .error {
    color: var(--red);
    margin: 12px 0 0;
    align-self: stretch;
  }
</style>
