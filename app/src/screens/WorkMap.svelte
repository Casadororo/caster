<script lang="ts">
  // Work map (§2.5): the focused project's slices by stage, one row of tiles per track, with the cockpit's stage
  // colours and flags; below them the lanes, the reviews to decide, the merges ready and the executor runs. A tile
  // opens the read-only drawer of one slice (`slice_show`, and on demand `slice_explain` and `review_show`).
  import type { SliceRow, Stage } from '../lib/gen/contracts';
  import { minutes } from '../lib/format';
  import { status, view } from '../lib/stores/app';
  import { selected } from '../lib/stores/reads';
  import SliceDrawer from '../components/SliceDrawer.svelte';

  const STAGES: Stage[] = ['planned', 'briefed', 'building', 'built', 'reviewed', 'merged', 'pushed', 'signed_off'];

  let find = $state('');
  let stage = $state<Stage | 'all'>('all');

  const slices = $derived($status?.slices ?? []);
  const counts = $derived(STAGES.map((s) => [s, slices.filter((r) => r.stage === s).length] as const));
  const shown = $derived(
    slices.filter(
      (r) =>
        (stage === 'all' || r.stage === stage) &&
        (find === '' || `${r.id} ${r.title}`.toLowerCase().includes(find.toLowerCase())),
    ),
  );
  /** Tracks in plan order, each with its slices. */
  const tracks = $derived.by(() => {
    const m = new Map<string, SliceRow[]>();
    for (const r of shown) m.set(r.track, [...(m.get(r.track) ?? []), r]);
    return [...m.entries()];
  });
  const card = $derived($status?.card ?? null);
  const running = $derived(card?.running ?? []);
  const runs = $derived(($status?.runs ?? []).filter((r) => r.ended_at === null));
  const lanes = $derived($status?.lanes ?? []);

  /** A tile's label: the step (or the ID) and the stage word, with the flags that need a look. */
  function label(r: SliceRow): string {
    const short = r.id.startsWith(`${r.track}-`) ? r.id.slice(r.track.length + 1) : r.id;
    return `${short} ${r.stage.replace('_', ' ')}`;
  }

  function stageWord(s: Stage): string {
    return s.replace('_', ' ');
  }

  let findField: HTMLInputElement | undefined = $state();
  function onkey(e: KeyboardEvent) {
    const t = e.target as HTMLElement | null;
    const inText = t?.tagName === 'INPUT' || t?.tagName === 'TEXTAREA' || t?.tagName === 'SELECT';
    if (e.key === '/' && !inText && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      findField?.focus();
    } else if (e.key === 'Escape' && $selected !== null) {
      selected.set(null);
    }
  }
</script>

<svelte:window onkeydown={onkey} />

<section class="work" data-testid="screen-work" data-ready={$status ? 'true' : undefined} aria-labelledby="work-title">
  <h1 id="work-title">
    Work map <span class="dim">· {$view?.focused ?? ''}</span>
    <span class="tools">
      <label class="visually-hidden" for="work-stage">Stage</label>
      <select id="work-stage" bind:value={stage}>
        <option value="all">all stages</option>
        {#each STAGES as s (s)}<option value={s}>{stageWord(s)}</option>{/each}
      </select>
      <label class="visually-hidden" for="work-find">Find a slice</label>
      <input id="work-find" type="search" placeholder="/ find" bind:value={find} bind:this={findField} />
    </span>
  </h1>
  {#if !$status}
    <p class="dim">Loading…</p>
  {:else}
    <ul class="counts" role="list" data-testid="work-counts">
      {#each counts as [s, n] (s)}
        <li class={`stage-${s}`}><span>{stageWord(s)}</span> <strong>{n}</strong></li>
      {/each}
    </ul>

    <div class="tracks" role="list" aria-label="Slices by track">
      {#each tracks as [track, rows] (track)}
        <div class="track" role="listitem" data-testid="work-track">
          <span class="track-name mono">{track}</span>
          <div class="tiles">
            {#each rows as r (r.id)}
              <button
                type="button"
                class={`tile stage-${r.stage}`}
                class:picked={$selected === r.id}
                data-testid="work-tile"
                title={`${r.id}: ${r.title} (${stageWord(r.stage)})`}
                aria-pressed={$selected === r.id}
                onclick={() => selected.set($selected === r.id ? null : r.id)}
              >
                <span class="mono">{label(r)}</span>
                {#each r.flags as f (f)}<span class="flag">{f.replace('_', ' ')} !</span>{/each}
              </button>
            {/each}
          </div>
        </div>
      {:else}
        <p class="dim">No slice matches.</p>
      {/each}
    </div>

    <div class="panels">
      <section aria-label="Lanes" data-testid="work-lanes">
        <h2>Lanes ({running.length})</h2>
        {#each running as r, i (i)}
          <p class="mono">
            {r.id} · {r.kind} · {minutes(r.age_min)} · {r.state}
            {#if r.stalled}<span class="amber">stalled !</span>{/if}
          </p>
        {:else}
          <p class="dim">{lanes.length > 0 ? `${lanes.length} lane worktrees, none running` : 'none running'}</p>
        {/each}
      </section>
      <section aria-label="Reviews to decide" data-testid="work-decide">
        <h2>Reviews to decide ({card?.ready.decide.length ?? 0})</h2>
        {#each card?.ready.decide ?? [] as id (id)}<p class="mono">{id}</p>{:else}<p class="dim">none</p>{/each}
      </section>
      <section aria-label="Merges ready" data-testid="work-merge">
        <h2>Merges ready ({card?.ready.merge.length ?? 0})</h2>
        {#each card?.ready.merge ?? [] as id (id)}<p class="mono">{id}</p>{:else}<p class="dim">none</p>{/each}
      </section>
      <section aria-label="Executor runs" data-testid="work-runs">
        <h2>Executor runs ({runs.length})</h2>
        {#each runs as r (r.id)}
          <p class="mono">{r.executor} {r.id} running</p>
        {:else}
          <p class="dim">none running</p>
        {/each}
      </section>
    </div>

    {#if $selected}
      <SliceDrawer id={$selected} onclose={() => selected.set(null)} />
    {/if}
  {/if}
</section>

<style>
  .work {
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    min-height: 100%;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 10px;
    color: var(--bright);
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .tools {
    margin-left: auto;
    display: flex;
    gap: 8px;
    font-size: 13px;
    font-weight: normal;
  }
  select,
  input {
    font: inherit;
    color: var(--text);
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 2px 6px;
  }
  h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--dim);
    margin: 0 0 4px;
  }
  .counts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    list-style: none;
    margin: 0 0 12px;
    padding: 0;
  }
  .counts li {
    padding: 2px 8px;
    border-radius: var(--radius);
    font-size: 13px;
  }
  .tracks {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-bottom: 16px;
  }
  .track {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  .track-name {
    min-width: 48px;
    padding-top: 4px;
    color: var(--dim);
  }
  .tiles {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .tile {
    border: 1px solid transparent;
    border-radius: var(--radius);
    padding: 3px 10px;
    cursor: pointer;
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  .tile.picked {
    border-color: var(--focus);
  }
  .flag {
    font-size: 12px;
    font-weight: 600;
  }
  .stage-planned {
    background: var(--st-plan);
    color: var(--st-plan-ink);
  }
  .stage-briefed {
    background: var(--st-brief);
    color: var(--st-brief-ink);
  }
  .stage-building,
  .stage-built,
  .stage-reviewed {
    background: var(--st-fly);
    color: var(--st-fly-ink);
  }
  .stage-merged,
  .stage-pushed,
  .stage-signed_off {
    background: var(--st-done);
    color: var(--st-done-ink);
  }
  .panels {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 16px;
    border-top: 1px solid var(--line);
    padding-top: 10px;
  }
  .panels p {
    margin: 2px 0;
  }
  .dim {
    color: var(--dim);
  }
  .amber {
    color: var(--amber);
  }
</style>
