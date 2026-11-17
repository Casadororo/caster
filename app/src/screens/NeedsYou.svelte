<script lang="ts">
  // Needs you (§2.2): everything that waits on the owner in the focused project, in the design's order: the hold,
  // the questions (blocking ones first), the gates, the protected requests, the sessions waiting for input, the
  // budget verdict when it is `slow` or `hold`, and rejected slices without a diagnosis. With owner acts on (D5a)
  // each item has its act buttons and keys; every one only asks Rust, which opens the native confirm (§2.8). With
  // owner acts off the buttons are hidden, not disabled, and the banner says why once.
  import type { Question } from '../lib/gen/contracts';
  import { clock, count } from '../lib/format';
  import { info, refreshTick, status, view } from '../lib/stores/app';
  import { ownerState, questions } from '../lib/stores/reads';
  import * as acts from '../lib/acts';

  const owner = ownerState.value;
  const asked = questions.value;

  $effect(() => {
    void $status;
    void $refreshTick;
    void ownerState.sync();
    void questions.sync();
  });

  const project = $derived($view?.focused ?? '');
  const hold = $derived($owner?.hold ?? $status?.card.hold ?? null);
  /** Blocking questions first, then by number. */
  const open: Question[] = $derived(
    [...($asked?.questions ?? [])]
      .filter((q) => q.answer === null)
      .sort((a, b) => Number(b.blocks.length > 0) - Number(a.blocks.length > 0) || a.n - b.n),
  );
  const gates = $derived(($owner?.gates ?? []).filter((g) => !g.signed_off));
  const protectedReqs = $derived($owner?.protected ?? []);
  const waiting = $derived(($status?.sessions ?? []).filter((s) => s.needs !== ''));
  const verdict = $derived($status?.card.budget.verdict ?? 'go');
  const rejected = $derived(
    ($status?.slices ?? []).filter((r) => r.flags.includes('rejected') && !r.flags.includes('diagnose')),
  );
  /** What waits on the owner: a gate counts once it is ready for sign-off; a gate still waiting only shows. */
  const total = $derived(
    (hold?.active ? 1 : 0) +
      open.length +
      gates.filter((g) => !g.signed_off && g.waiting_on.length === 0).length +
      protectedReqs.length +
      waiting.length +
      (verdict === 'go' ? 0 : 1) +
      rejected.length,
  );
  const ready = $derived($owner !== null && $asked !== null);
  const check = $derived($info?.owner ?? null);
  /** Act buttons show only while the owner check passes (§4.1). */
  const can = $derived(check?.acts === true);
  const result = acts.actResult;
  const acting = acts.acting;
  const actKey = acts.actKey;

  /** The focused question: the one the owner clicked or typed in last, else the first open one. */
  let focusedN = $state<number | null>(null);
  const focusedQ = $derived(open.find((q) => q.n === focusedN) ?? open[0] ?? null);
  /** The options picked per question, and the note per question. */
  let picks = $state<Record<number, string[]>>({});
  let notes = $state<Record<number, string>>({});
  let holdReason = $state('');
  const readyGates = $derived(gates.filter((g) => !g.signed_off && g.waiting_on.length === 0));

  function picked(n: number): string[] {
    return picks[n] ?? [];
  }

  function toggle(q: Question, key: string) {
    focusedN = q.n;
    const now = picked(q.n);
    picks = { ...picks, [q.n]: now.includes(key) ? now.filter((k) => k !== key) : [...now, key] };
  }

  function clear(n: number) {
    picks = { ...picks, [n]: [] };
    notes = { ...notes, [n]: '' };
  }

  async function takeDefault(q: Question) {
    const text = acts.defaultText(q);
    if (text !== null && (await acts.answer(project, q.n, text))) clear(q.n);
  }

  async function answer(q: Question) {
    const text = acts.answerText(q, picked(q.n), notes[q.n] ?? '');
    if (text === '') {
      acts.actResult.set({ level: 'info', text: 'Q' + q.n + ': pick an option or write a note first.' });
      return;
    }
    if (await acts.answer(project, q.n, text)) clear(q.n);
  }

  async function holdNow() {
    if (await acts.hold(project, holdReason)) holdReason = '';
  }

  /** The keys of §2.10 on this screen; each only opens a confirm. */
  $effect(() => {
    const k = $actKey;
    if (!k || !can || $acting || !ready) return;
    acts.actKey.set(null);
    const q = focusedQ;
    if (/^[1-9]$/.test(k.key)) {
      const o = q?.options[Number(k.key) - 1];
      if (q && o) toggle(q, o.key);
    } else if (k.key === 'D') {
      if (q) void takeDefault(q);
    } else if (k.key === 'A') {
      if (q) void answer(q);
    } else if (k.key === 'S') {
      const g = readyGates[0];
      if (g) void acts.signoff(project, g.name);
    } else if (k.key === 'H') {
      if (!hold?.active) void holdNow();
    } else if (k.key === 'G') {
      if (hold?.active) void acts.go(project);
    }
  });
</script>

<section class="needs" data-testid="screen-needs" data-ready={ready ? 'true' : undefined} aria-labelledby="needs-title">
  <h1 id="needs-title">
    Needs you <span class="dim">· {project}</span>
    <span class="open" data-testid="needs-count">{total} open</span>
  </h1>
  {#if check && !check.acts}
    <p class="banner" data-testid="acts-off">Owner acts are off: {check.reasons.join('; ')}</p>
  {/if}
  {#if $result}
    <p class={'result ' + $result.level} data-testid="act-result" role="status">{$result.text}</p>
  {/if}

  <div class="row" data-testid="needs-hold">
    <span class="kind">HOLD</span>
    {#if hold?.active}
      <span class="red">since {clock(hold.since)}{hold.reason ? ` (${hold.reason})` : ''}</span>
      {#if can}
        <span class="acts">
          <button type="button" data-testid="act-go" disabled={$acting} onclick={() => acts.go(project)}>Go…</button>
          <kbd>G</kbd>
        </span>
      {/if}
    {:else}
      <span>off</span>
      {#if can}
        <span class="acts">
          <input
            type="text"
            class="reason"
            data-testid="hold-reason"
            aria-label="Hold reason (optional)"
            placeholder="reason (optional)"
            maxlength={acts.REASON_MAX}
            bind:value={holdReason}
          />
          <button type="button" data-testid="act-hold" disabled={$acting} onclick={holdNow}>Hold…</button>
          <kbd>H</kbd>
        </span>
      {/if}
    {/if}
  </div>

  {#if !ready}
    <p class="dim">Loading…</p>
  {:else}
    {#if open.length > 0}
      <h2>Questions <span class="dim">({open.length})</span></h2>
      {#each open as q (q.n)}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
        <article
          class="question"
          class:focused={can && focusedQ?.n === q.n}
          data-testid="needs-question"
          aria-label={`Question ${q.n}`}
          onfocusin={() => (focusedN = q.n)}
          onclick={() => (focusedN = q.n)}
        >
          <header>
            <span class="kind mono">Q{q.n}</span>
            <span class="title">{q.title}</span>
            <span class="meta dim">
              {#if q.blocks.length > 0}<span class="amber">blocks {q.blocks.join(', ')}</span>{/if}
              {#if q.group} · {q.group}{/if}
            </span>
          </header>
          <p class="ask">{q.question}</p>
          {#if q.context}<p class="dim">Context: {q.context}</p>{/if}
          {#if q.options.length > 0}
            <ol class="options" role="list">
              {#each q.options as o, i (o.key)}
                <li data-testid="needs-option">
                  {#if can}
                    <button
                      type="button"
                      class="pick"
                      data-testid="needs-pick"
                      aria-pressed={picked(q.n).includes(o.key)}
                      aria-label={'Pick option ' + o.key}
                      onclick={() => toggle(q, o.key)}>{picked(q.n).includes(o.key) ? '(o)' : '( )'}</button
                    >
                  {/if}
                  {#if o.key !== String(i + 1)}<span class="dim mono">{i + 1}</span>{/if}
                  <span class="mono key">{o.key}</span>
                  <span>{o.text}</span>
                  {#if o.recommended}<span class="dim">(recommended)</span>{/if}
                  {#if q.default === o.key}<span class="default" data-testid="needs-default">← default</span>{/if}
                </li>
              {/each}
            </ol>
          {/if}
          {#if can}
            <div class="answer">
              <input
                type="text"
                class="note-field"
                data-testid="needs-note"
                aria-label={'Note for Q' + q.n}
                placeholder={q.options.length > 0 ? 'note (optional, added after the options)' : 'your answer'}
                maxlength={acts.ANSWER_MAX}
                value={notes[q.n] ?? ''}
                oninput={(e) => (notes = { ...notes, [q.n]: e.currentTarget.value })}
              />
              {#if q.default}
                <button type="button" data-testid="act-default" disabled={$acting} onclick={() => takeDefault(q)}
                  >Take default ({q.default})</button
                >
              {/if}
              <button type="button" data-testid="act-answer" disabled={$acting} onclick={() => answer(q)}>Answer…</button>
              {#if focusedQ?.n === q.n}<kbd>A</kbd>{/if}
            </div>
          {/if}
        </article>
      {/each}
    {/if}

    {#if gates.length > 0}
      <h2>Gates</h2>
      {#each gates as g (g.name)}
        <div class="row" data-testid="needs-gate">
          <span class="kind">Gate</span>
          <span class="mono">{g.name}</span>
          <span class="dim">covers {g.covers.join(', ')}</span>
          {#if !g.signed_off && g.waiting_on.length === 0}
            <span class="green">ready: every covered slice is merged</span>
            {#if can}
              <span class="acts">
                <button
                  type="button"
                  data-testid="act-signoff"
                  disabled={$acting}
                  onclick={() => acts.signoff(project, g.name)}>Sign off…</button
                >
                {#if readyGates[0]?.name === g.name}<kbd>S</kbd>{/if}
              </span>
            {/if}
          {:else}
            <span>waiting on <span class="mono">{g.waiting_on.join(', ')}</span> (not merged yet)</span>
          {/if}
        </div>
      {/each}
    {/if}

    {#if protectedReqs.length > 0}
      <h2>Protected paths</h2>
      {#each protectedReqs as p (p.id)}
        <div class="row" data-testid="needs-protected">
          <span class="kind">Protected</span>
          <span class="mono">{p.id}</span>
          <span>changes <span class="mono">{p.paths.join(', ')}</span></span>
          <span class="dim">merge stage refused at {clock(p.at)} ({p.code})</span>
          {#if can}
            <span class="acts">
              <button
                type="button"
                data-testid="act-allow"
                disabled={$acting}
                onclick={() => acts.allowProtected(project, p.id)}>Allow…</button
              >
            </span>
          {/if}
        </div>
      {/each}
    {/if}

    {#if waiting.length > 0 || verdict !== 'go' || rejected.length > 0}
      <h2>Also</h2>
      {#each waiting as s (s.session_id)}
        <div class="row" data-testid="needs-session">
          <span class="kind">Session</span>
          <span class="mono">{s.name} ({s.short_id})</span>
          <span>waits for input in its terminal: {s.needs}</span>
        </div>
      {/each}
      {#if verdict !== 'go'}
        <div class="row" data-testid="needs-budget">
          <span class="kind">Budget</span>
          <span class="amber">{verdict}</span>
          {#if $status?.card.budget.window_used_pct !== null}<span class="dim">{$status?.card.budget.window_used_pct} % of the window used</span>{/if}
        </div>
      {/if}
      {#each rejected as r (r.id)}
        <div class="row" data-testid="needs-rejected">
          <span class="kind">Rejected</span>
          <span class="mono">{r.id}</span>
          <span>accepted: no; no diagnosis planned</span>
        </div>
      {/each}
    {/if}

    {#if total === 0}
      <p class="dim" data-testid="needs-empty">Nothing needs you in {project}.</p>
    {:else}
      <p class="dim foot">{count(total, 'item')} {total === 1 ? 'waits' : 'wait'} on you.</p>
    {/if}
  {/if}
</section>

<style>
  .needs {
    padding: 12px 16px;
    max-width: 1100px;
  }
  h1 {
    font-size: 15px;
    margin: 0 0 6px;
    color: var(--bright);
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  h1 .open {
    margin-left: auto;
    font-size: 13px;
    color: var(--amber);
  }
  h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--dim);
    margin: 14px 0 4px;
  }
  .result {
    margin: 0 0 8px;
    padding: 6px 10px;
    border-radius: var(--radius);
    background: var(--raise);
  }
  .result.ok {
    color: var(--green);
  }
  .result.error {
    color: var(--red);
  }
  .acts {
    margin-left: auto;
    display: flex;
    gap: 6px;
    align-items: baseline;
  }
  .acts button,
  .answer button {
    background: var(--raise);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 2px 10px;
    cursor: pointer;
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  kbd {
    font-size: 12px;
    color: var(--dim);
  }
  .reason {
    width: 220px;
  }
  .answer {
    display: flex;
    gap: 8px;
    align-items: baseline;
    justify-content: flex-end;
    margin-top: 6px;
  }
  .note-field {
    flex: 1;
  }
  .pick {
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    color: var(--you);
  }
  .question.focused {
    border-color: var(--you);
  }
  .banner {
    margin: 0 0 8px;
    padding: 6px 10px;
    color: var(--amber);
    background: var(--amber-bg);
    border-radius: var(--radius);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }
  .kind {
    min-width: 72px;
    font-weight: 600;
    color: var(--bright);
  }
  .question {
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--raise);
    padding: 8px 12px;
    margin-bottom: 8px;
  }
  .question header {
    display: flex;
    gap: 10px;
    align-items: baseline;
  }
  .question .title {
    font-weight: 600;
    color: var(--bright);
  }
  .question .meta {
    margin-left: auto;
    font-size: 13px;
  }
  .ask {
    margin: 4px 0;
  }
  p {
    margin: 2px 0;
  }
  .options {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
  }
  .options li {
    display: flex;
    gap: 8px;
    align-items: baseline;
    padding: 2px 0;
  }
  .key {
    color: var(--you);
  }
  .default {
    color: var(--you);
    margin-left: auto;
  }
  .dim {
    color: var(--dim);
  }
  .amber {
    color: var(--amber);
  }
  .red {
    color: var(--red);
  }
  .green {
    color: var(--green);
  }
  .foot {
    margin-top: 10px;
  }
</style>
