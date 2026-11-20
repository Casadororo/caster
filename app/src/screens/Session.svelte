<script lang="ts">
  // The orchestrator as chat (§2.4): paged live feed, safe Markdown, folded tools and a confirmed hand-off composer.
  import { onDestroy, tick, untrack } from 'svelte';
  import Markdown from '../components/Markdown.svelte';
  import ActsOff from '../components/ActsOff.svelte';
  import * as api from '../lib/gen/ipc';
  import type { FeedItem, SendResult, SessionFeed, StartState } from '../lib/gen/contracts';
  import { clock } from '../lib/format';
  import { feedEvent, info, read, refreshTick, view } from '../lib/stores/app';
  import { appended, foldTools, looksLikeOwnerAct, prepended, toolLabel } from '../lib/session';

  let feed = $state<SessionFeed | null>(null);
  let items = $state<FeedItem[]>([]);
  let project = $state('');
  let request = 0;
  let draft = $state('');
  let sending = $state(false);
  let starting = $state(false);
  let start = $state<StartState | null>(null);
  let result = $state('');
  let openTools = $state(new Set<number>());
  let follow = $state(true);
  let chat: HTMLElement;
  let composer: HTMLTextAreaElement;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;

  const rows = $derived(foldTools(items));
  const live = $derived(feed?.session.live === true && feed.session.short_id !== '');
  const canSend = $derived(live && $info?.owner.acts === true && !sending && draft.trim() !== '');
  const canStart = $derived(!live && !starting && $info?.owner.acts === true && Boolean($info.caster_cli) && start?.state !== 'starting');
  const ready = $derived(feed !== null);

  async function load(id: string) {
    const mine = ++request;
    const page = await read('session_feed', () => api.sessionFeed(id));
    if (!page || mine !== request || id !== project) return;
    feed = page;
    items = appended([], page.items, true);
    follow = true;
  }

  async function loadStart(id: string) {
    const state = await read('session_start_state', () => api.sessionStartState(id));
    if (state && id === project) start = state;
  }

  async function beginStart() {
    if (!canStart || !project) return;
    const id = project;
    starting = true;
    result = '';
    try {
      const state = await api.sessionStart(id);
      if (id === project) start = state;
    } catch (e) {
      if (id === project) result = e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
    } finally {
      starting = false;
    }
  }

  $effect(() => {
    const id = $view?.focused ?? '';
    void $refreshTick;
    untrack(() => {
      if (id === project && feed !== null) {
        void load(id);
        void loadStart(id);
        return;
      }
      project = id;
      feed = null;
      start = null;
      items = [];
      result = '';
      draft = (id && $info?.settings.drafts[id]) || '';
      if (id) {
        void load(id);
        void loadStart(id);
      }
    });
  });

  $effect(() => {
    const ev = $feedEvent;
    if (!ev || ev.project !== project) return;
    untrack(() => {
      const truncated = ev.replaced ? ev.feed.truncated : (feed?.truncated ?? false) || ev.feed.truncated;
      feed = { ...ev.feed, truncated };
      items = appended(items, ev.feed.items, ev.replaced);
      if (ev.replaced) openTools = new Set();
    });
  });

  $effect(() => {
    const id = project;
    let unlisten: (() => void) | undefined;
    void api.onStartChanged((ev) => {
      if (ev.project !== id) return;
      start = ev.state;
      if (ev.state.state === 'running') void load(id);
    }).then((off) => (unlisten = off));
    return () => unlisten?.();
  });

  $effect(() => {
    if (start?.state !== 'starting' || !project) return;
    const id = project;
    const timer = setInterval(() => void loadStart(id), 5000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    void items.length;
    if (follow) void scrollEnd();
  });

  async function scrollEnd() {
    await tick();
    if (chat) chat.scrollTop = chat.scrollHeight;
  }

  function scrolled() {
    if (!chat) return;
    follow = chat.scrollHeight - chat.scrollTop - chat.clientHeight < 48;
  }

  async function earlier() {
    const first = items[0]?.seq;
    const id = project;
    if (!first || !id) return;
    const page = await read('session_feed', () => api.sessionFeed(id, first));
    if (page && id === project) {
      items = prepended(items, page.items);
      feed = { ...page, items };
      follow = false;
    }
  }

  function persistDraft(id: string, text: string) {
    if (!id) return;
    void read('settings_set', () => api.settingsSet({ drafts: { [id]: text } })).then((settings) => {
      if (settings) info.update((old) => (old ? { ...old, settings } : old));
    });
  }

  function saveDraft() {
    const id = project;
    const text = draft;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      saveTimer = undefined;
      persistDraft(id, text);
    }, 250);
  }

  async function send() {
    if (!canSend) return;
    const id = project;
    const text = draft;
    sending = true;
    result = '';
    try {
      const out: SendResult = await api.sessionSend(id, text);
      if (id !== project) return;
      result = out.note;
      if (out.copied && draft === text) {
        draft = '';
        saveDraft();
      }
      if (out.seen_at) result += ` Seen in the transcript at ${clock(out.seen_at)}.`;
    } catch (e) {
      if (id === project) result = e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
    } finally {
      sending = false;
    }
  }

  async function openTerminal() {
    if (!project) return;
    try {
      await api.sessionOpenTerminal(project);
      result = 'The session terminal is open.';
    } catch (e) {
      result = e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e);
    }
  }

  function composeKey(e: KeyboardEvent) {
    if (e.ctrlKey && e.key === 'Enter') {
      e.preventDefault();
      void send();
    }
  }

  function globalKey(e: KeyboardEvent) {
    if (e.key === 'End' && !(e.target instanceof HTMLTextAreaElement)) {
      follow = true;
      void scrollEnd();
    } else if (e.ctrlKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === 'l') {
      e.preventDefault();
      composer?.focus();
    }
  }

  function toggleTools(key: number) {
    const next = new Set(openTools);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    openTools = next;
  }

  onDestroy(() => {
    request += 1;
    if (saveTimer !== undefined) {
      clearTimeout(saveTimer);
      persistDraft(project, draft);
    }
  });
</script>

<svelte:window onkeydown={globalKey} />

<section class="session" data-testid="screen-session" data-ready={ready ? 'true' : undefined} aria-label="Session">
  <header class="head">
    <div>
      <h1>Session <span class="dim">· {project}</span></h1>
      {#if feed && feed.session.short_id}
        <p class="facts mono" data-testid="session-header">
          {feed.session.name || 'orchestrator'} ({feed.session.short_id}) · {feed.session.state || 'unknown'}
          {#if feed.session.model} · {feed.session.model}{/if}
          {#if feed.session.context !== null} · context {feed.session.context.toLocaleString()}{/if}
        </p>
      {/if}
    </div>
    {#if live}<button type="button" data-testid="session-terminal" onclick={openTerminal}>Open in terminal</button>{/if}
  </header>

  <div class="chat" bind:this={chat} onscroll={scrolled} role="region" aria-label="Conversation">
    {#if !feed}
      <p class="dim empty">Loading the conversation…</p>
    {:else}
      {#if !live}
        <div class="empty" data-testid="session-none">
          <p class="dim">No live orchestrator session was found.</p>
          {#if start}<p class="dim" data-testid="session-start-state">{start.note}</p>{/if}
          {#if canStart && (start === null || start.state === 'none' || start.state === 'failed')}
            <button type="button" data-testid="session-start" onclick={beginStart}>Start orchestrator…</button>
          {/if}
          <ActsOff what="Start orchestrator and Send" />
        </div>
      {/if}
      <!-- A session that was found but is not live keeps its transcript below the start. -->
      {#if feed.session.short_id}
        {#if feed.truncated}<button class="earlier" type="button" data-testid="session-earlier" onclick={earlier}>Load earlier</button>{/if}
        {#if feed.recap}<aside class="recap"><Markdown text={feed.recap} /></aside>{/if}
        {#each rows as row (row.key)}
          {#if row.tools}
            <div class="tools">
              <button type="button" data-testid="tool-fold" aria-expanded={openTools.has(row.key)} onclick={() => toggleTools(row.key)}>
                {toolLabel(row.tools.items)} <span>{openTools.has(row.key) ? 'hide' : 'show'}</span>
              </button>
              {#if openTools.has(row.key)}
                <ul data-testid="tool-lines">
                  {#each row.tools.items as tool (tool.seq)}<li class="mono">{tool.text}</li>{/each}
                </ul>
              {/if}
            </div>
          {:else if row.item}
            {@const item = row.item}
            {#if item.kind === 'turn_end'}
              <div class="turn" data-testid="feed-item"><span>turn {item.text}</span></div>
            {:else if item.kind === 'notice' || item.kind === 'error'}
              <div class={item.kind} data-testid="feed-item">{item.text}</div>
            {:else}
              <article class:you={item.kind === 'you'} data-testid="feed-item">
                <div class="meta">{item.kind === 'you' ? 'You' : 'Orchestrator'} <time>{clock(item.when)}</time></div>
                {#if item.kind === 'said'}<Markdown text={item.text} />{:else}<div class="owner-text">{item.text}</div>{/if}
              </article>
            {/if}
          {/if}
        {:else}
          <p class="dim empty">The transcript has no conversation items yet.</p>
        {/each}
      {/if}
    {/if}
  </div>

  <form class="compose" onsubmit={(e) => { e.preventDefault(); void send(); }}>
    <textarea
      bind:this={composer}
      bind:value={draft}
      oninput={saveDraft}
      onkeydown={composeKey}
      maxlength="8000"
      rows="3"
      data-testid="session-compose"
      aria-label="Write to the orchestrator"
      placeholder="Write to the orchestrator …"
      disabled={!live || $info?.owner.acts !== true}
    ></textarea>
    <div class="compose-bottom">
      <span class="hint">
        {#if looksLikeOwnerAct(draft)}The session's hook records this as an owner act (user prompt).{:else}Nothing leaves the app until you confirm; then you paste it and press Enter in the session.{/if}
      </span>
      <span class="mono dim">{draft.length.toLocaleString()} chars</span>
      <button type="submit" data-testid="session-send" disabled={!canSend}>{sending ? 'Confirming…' : 'Send…'} <kbd>Ctrl+Enter</kbd></button>
    </div>
    {#if result}<p class="result" data-testid="session-result" role="status">{result}</p>{/if}
  </form>
</section>

<style>
  .session { height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 16px; border-bottom: 1px solid var(--line); }
  h1 { margin: 0; font-size: 16px; color: var(--bright); }
  .facts { margin: 3px 0 0; color: var(--dim); }
  .head button, .earlier { background: var(--raise); border: 1px solid var(--line); border-radius: var(--radius); padding: 4px 10px; cursor: pointer; }
  .chat { flex: 1; min-height: 0; overflow-y: auto; padding: 10px 16px; outline-offset: -2px; }
  article { max-width: 82%; margin: 8px 0; }
  article.you { margin-left: auto; padding: 7px 10px; border-radius: var(--radius); background: var(--you-bg); }
  .meta { color: var(--dim); font-size: 12px; margin-bottom: 2px; }
  .meta time { margin-left: 6px; }
  .owner-text { white-space: pre-wrap; }
  .tools { margin: 7px 0; color: var(--dim); }
  .tools button { width: 100%; display: flex; justify-content: space-between; text-align: left; background: var(--raise); color: var(--dim); border: 1px solid var(--line); border-radius: var(--radius); padding: 4px 8px; cursor: pointer; }
  .tools ul { margin: 4px 0; padding-left: 24px; }
  .turn { display: flex; align-items: center; gap: 8px; color: var(--faint); margin: 10px 0; font-size: 12px; }
  .turn::before, .turn::after { content: ''; height: 1px; background: var(--line); flex: 1; }
  .notice, .error { padding: 4px 8px; margin: 5px 0; border-left: 3px solid var(--amber); background: var(--amber-bg); }
  .error { color: var(--red); border-color: var(--red); background: var(--red-bg); }
  .recap { padding: 6px 10px; border: 1px solid var(--line); color: var(--dim); }
  .earlier { display: block; margin: 0 auto 8px; }
  .empty { text-align: center; margin-top: 32px; }
  .compose { border-top: 1px solid var(--line); padding: 8px 16px; background: var(--raise); }
  textarea { width: 100%; resize: vertical; min-height: 58px; max-height: 180px; padding: 7px; color: var(--text); background: var(--bg); border: 1px solid var(--line); border-radius: var(--radius); font: inherit; }
  textarea:disabled { opacity: 0.55; }
  .compose-bottom { display: flex; align-items: center; gap: 12px; margin-top: 5px; }
  .hint { color: var(--dim); font-size: 12px; flex: 1; }
  .compose button { background: var(--sel); border: 1px solid var(--line); border-radius: var(--radius); padding: 4px 9px; cursor: pointer; }
  .compose button:disabled { opacity: 0.5; cursor: default; }
  kbd { color: var(--dim); font-size: 11px; }
  .result { margin: 5px 0 0; color: var(--green); }
  .dim { color: var(--dim); }
</style>
