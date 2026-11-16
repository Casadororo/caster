<script lang="ts">
  // The shortcut help (`?`, §2.10).
  import { HELP } from '../lib/keys';

  let { onclose }: { onclose: () => void } = $props();
</script>

<div class="backdrop" role="presentation" onclick={onclose}></div>
<div class="help" role="dialog" aria-modal="true" aria-label="Keyboard shortcuts" data-testid="help">
  <h2>Keyboard shortcuts</h2>
  <table>
    <tbody>
      {#each HELP as [keys, what] (keys)}
        <tr>
          <th scope="row" class="mono">{keys}</th>
          <td>{what}</td>
        </tr>
      {/each}
    </tbody>
  </table>
  <button type="button" onclick={onclose}>Close</button>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
  }
  .help {
    position: fixed;
    top: 72px;
    left: 50%;
    width: 520px;
    margin-left: -260px;
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 12px 16px;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 8px;
  }
  th {
    text-align: left;
    padding-right: 16px;
    font-weight: normal;
    color: var(--bright);
  }
  button {
    margin-top: 10px;
    background: var(--sel);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 4px 12px;
    cursor: pointer;
  }
</style>
