<script lang="ts">
  // The project switcher (Ctrl+K, §2.1): every project with its needs-you count; type to filter, Up/Down to move,
  // Enter to focus, Esc to close.
  import type { ProjectEntry } from '../lib/gen/contracts';

  let {
    projects,
    focused = null,
    onpick,
    onclose,
  }: {
    projects: ProjectEntry[];
    focused?: string | null;
    onpick: (id: string) => void;
    onclose: () => void;
  } = $props();

  let query = $state('');
  let index = $state(0);
  let input: HTMLInputElement | undefined = $state();

  const shown = $derived(
    projects.filter((p) => {
      const q = query.trim().toLowerCase();
      return q === '' || p.name.toLowerCase().includes(q) || p.id.toLowerCase().includes(q);
    }),
  );

  $effect(() => {
    input?.focus();
  });

  function key(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onclose();
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      index = Math.min(index + 1, Math.max(shown.length - 1, 0));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      index = Math.max(index - 1, 0);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const p = shown[index];
      if (p) onpick(p.id);
    }
  }
</script>

<div class="backdrop" role="presentation" onclick={onclose}></div>
<div class="switcher" role="dialog" aria-modal="true" aria-label="Switch project" data-testid="switcher">
  <input
    bind:this={input}
    bind:value={query}
    oninput={() => (index = 0)}
    onkeydown={key}
    type="text"
    placeholder="Filter projects"
    aria-label="Filter projects"
    spellcheck="false"
    autocomplete="off"
  />
  <ul role="listbox" aria-label="Projects">
    {#each shown as p, i (p.id)}
      <li role="option" aria-selected={i === index}>
        <button type="button" class:current={p.id === focused} class:sel={i === index} onclick={() => onpick(p.id)}>
          <span>{p.name}</span>
          <span class="count">{p.badges.needs_you > 0 ? `${p.badges.needs_you} need you` : ''}</span>
        </button>
      </li>
    {:else}
      <li class="none">no project matches</li>
    {/each}
  </ul>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
  }
  .switcher {
    position: fixed;
    top: 72px;
    left: 50%;
    width: 440px;
    margin-left: -220px;
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 8px;
  }
  input {
    width: 100%;
    font: inherit;
    padding: 6px 8px;
    background: var(--bg);
    color: var(--text);
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }
  ul {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    max-height: 320px;
    overflow: auto;
  }
  button {
    display: flex;
    justify-content: space-between;
    width: 100%;
    background: none;
    border: none;
    padding: 6px 8px;
    text-align: left;
    cursor: pointer;
  }
  button.sel {
    background: var(--sel);
  }
  button.current {
    font-weight: 600;
  }
  .count {
    color: var(--amber);
  }
  .none {
    color: var(--dim);
    padding: 6px 8px;
  }
</style>
