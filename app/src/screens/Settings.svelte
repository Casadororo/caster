<script lang="ts">
  import { applyTheme, info, read } from '../lib/stores/app';
  import type { Theme } from '../lib/gen/contracts';
  import * as api from '../lib/gen/ipc';

  let saving = $state(false);

  async function setTheme(event: Event) {
    const theme = (event.currentTarget as HTMLSelectElement).value as Theme;
    applyTheme(theme);
    await save({ theme });
  }

  async function setCloseToTray(event: Event) {
    await save({ close_to_tray: (event.currentTarget as HTMLInputElement).checked });
  }

  async function save(patch: { theme?: Theme; close_to_tray?: boolean }) {
    saving = true;
    const settings = await read('settings_set', () => api.settingsSet(patch));
    if (settings) info.update((old) => (old ? { ...old, settings } : old));
    saving = false;
  }
</script>

<section class="settings" data-testid="screen-settings" data-ready={$info ? 'true' : 'false'}>
  <h1>Settings</h1>
  {#if $info}
    <label>
      Theme
      <select value={$info.settings.theme} onchange={setTheme} disabled={saving}>
        <option value="system">System</option>
        <option value="dark">Dark</option>
        <option value="light">Light</option>
      </select>
    </label>
    <label class="check">
      <input
        type="checkbox"
        checked={$info.settings.close_to_tray}
        onchange={setCloseToTray}
        disabled={saving}
      />
      Keep caster running in the tray when the window closes
    </label>
    <p class="note">Ctrl+W closes to the tray. Ctrl+Q quits.</p>
  {/if}
</section>

<style>
  .settings {
    max-width: 680px;
    padding: 28px;
  }
  h1 {
    margin-top: 0;
    font-size: 22px;
  }
  label {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 18px 0;
  }
  select {
    font: inherit;
    color: var(--text);
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 5px 8px;
  }
  .check {
    align-items: flex-start;
  }
  .note {
    color: var(--dim);
  }
</style>
