<script lang="ts">
  // The Projects screen (§2.3): a card per project of the user config (and the `-C` project), sorted by
  // needs-you count then name by Rust, and the focused project's overview below. With no project, it says where the
  // user config lives and how to add one (§2.12).
  import ProjectCard from '../components/ProjectCard.svelte';
  import Overview from '../components/Overview.svelte';
  import { focus, info, status, view } from '../lib/stores/app';

  const projects = $derived($view?.projects ?? []);
  const focusedCard = $derived($status?.card ?? projects.find((p) => p.id === $view?.focused)?.card ?? null);
</script>

<section class="projects" data-testid="screen-projects" aria-labelledby="projects-title">
  <h1 id="projects-title">Projects ({projects.length})</h1>
  {#if $view === null}
    <p class="dim">Loading…</p>
  {:else if projects.length === 0}
    <div class="empty" data-testid="projects-empty">
      <p>No caster project is configured on this machine.</p>
      <p>
        The user config lives at
        <code>{$info?.user_config ?? 'the location `caster config paths` prints'}</code>.
      </p>
      <p>
        Add a project by running <code>caster setup</code> in its repository, or start the app with
        <code>caster app -C &lt;repo&gt;</code>.
      </p>
    </div>
  {:else}
    <div class="cards" role="list">
      {#each projects as p (p.id)}
        <div role="listitem">
          <ProjectCard entry={p} focused={p.id === $view.focused} onopen={(id) => focus(id)} />
        </div>
      {/each}
    </div>
    {#if focusedCard}
      <Overview card={focusedCard} />
    {/if}
  {/if}
</section>

<style>
  .projects {
    padding: 12px 16px;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 10px;
    color: var(--bright);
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
</style>
