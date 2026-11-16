<script lang="ts">
  // The left rail of §2.1: the screens, and the owner check in the footer. Screens of later versions are listed
  // but disabled.
  import { SCREENS, info, screen } from '../lib/stores/app';

  const owner = $derived($info?.owner ?? null);
  const ownerTitle = $derived(owner && !owner.acts ? owner.reasons.join('\n') : 'started through ' + (owner?.launch ?? ''));
</script>

<nav class="rail" aria-label="Screens">
  <ul role="list">
    {#each SCREENS as s, i (s.id)}
      <li>
        <button
          type="button"
          class:active={$screen === s.id}
          disabled={!s.ready}
          aria-current={$screen === s.id ? 'page' : undefined}
          title={s.ready ? `${s.label} (Ctrl+${i + 1})` : `${s.label}: arrives in a later version`}
          onclick={() => screen.set(s.id)}
        >
          {s.label}
        </button>
      </li>
    {/each}
  </ul>
  <div class="footer" data-testid="owner-acts" title={ownerTitle}>
    owner acts: {owner ? (owner.acts ? 'on' : 'off') : '…'}
  </div>
</nav>

<style>
  .rail {
    display: flex;
    flex-direction: column;
    width: 168px;
    border-right: 1px solid var(--line);
    background: var(--raise);
    padding: 8px 0;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  button {
    display: block;
    width: 100%;
    text-align: left;
    background: none;
    border: none;
    padding: 6px 16px;
    cursor: pointer;
  }
  button.active {
    background: var(--sel);
    color: var(--bright);
    font-weight: 600;
  }
  button:disabled {
    color: var(--faint);
    cursor: default;
  }
  .footer {
    margin-top: auto;
    padding: 8px 16px;
    color: var(--dim);
    border-top: 1px solid var(--line);
  }
</style>
