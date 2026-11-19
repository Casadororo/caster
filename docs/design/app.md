# caster desktop app

> **Direction (owner, 2026-11-15).** The owner wants a real desktop app in place of the terminal for daily use: "Electron-style, maybe better than Electron". The approved direction is Tauri 2 with a Svelte + Vite + TypeScript frontend and a Rust backend that links caster's crates directly, over the same `caster.status/1` contract the cockpit uses. The cockpit TUI stays for terminal use. caster is private and never published; there is no hosted CI. Node is a build-time dependency only. The machine is short on memory, so the app must be light.

Status: design for app v1, dated 2026-11-15. It extends `docs/design/architecture.md` (cited as **A§n**) and `docs/design/build-plan.md` (cited as **BP§n**); where this document and the architecture disagree on the app, this document wins, and the slices of §7 carry the matching edits into the architecture. Section numbers here are stable: later material is added as new subsections, never by renumbering. Facts marked **verify** are listed in §8 with a method and a fallback; owner questions are in §9, each with the default used until it is answered.

## 1. Goals and non-goals

**Goals (v1).**

- **G1. The owner's surface.** One window shows what needs the owner across every caster project on the machine, lets the owner act on it (answer, sign off, hold, go, allow protected paths), and shows the orchestrator's conversation with a box to write to it.
- **G2. Same truth as the CLI.** Every screen reads the caster contracts (`caster.status/1`, `caster.owner.state/1`, `caster.ask.list/1` …) through the same crate functions and registry ops the CLI and the cockpit use. The app adds no state of its own beyond window and UI preferences.
- **G3. Same safety model.** Owner acts keep caster's provenance model (A§10.5). The app is the owner's process; nothing reaches a session without the owner's click, confirmed in a native dialog (§4).
- **G4. Light.** A native webview (WebView2), not a bundled browser: an installer of 10 MB or less, a portable exe of 24 MB or less, and about 200 MB of memory with the window open, 60 MB or less closed to the tray (§5.9). No Node at runtime.
- **G5. Live.** Changes on disk (ledger, ops files, git refs, the orchestrator's transcript) appear within about a second, with a slow periodic refresh as the backstop (§3.8).
- **G6. Calm.** A tray icon with a count of what needs the owner and, if the owner allows it (§9 Q-A1), Windows notifications that state facts only.

**Non-goals (v1).**

- No network service: no HTTP server, no open port, no remote API, no sync between machines. The only network traffic is caster's existing quota reader to its pinned host (A§2, R-CRED-01), governed by the user config `[quota]` as in the cockpit.
- No auto-update, no updater plugin, no telemetry, no crash upload, no analytics.
- No remote content in the webview: no CDN, no remote fonts, no remote images, no link navigation.
- Single user, local machine, one window. No multi-window, no multi-user, no accounts.
- No work actions: the app never launches lanes, merges, pushes, reviews, edits code, writes a repository file other than through caster's owner ops, or starts an orchestrator (`caster up` stays in the terminal in v1, §9 Q-A9). Those remain the orchestrator's (A§3.1) or the CLI's.
- No replacement of the cockpit: `caster cockpit` keeps every feature of A§14.
- Windows first. The code stays portable (Tauri runs on Linux and macOS), but v1 is built, tested and measured on Windows 11 only; Windows-only features (taskbar overlay, console attach window) are behind `cfg(windows)`.
- No code signing and no publication: `cargo xtask dist` writes local files only (§5.7).

## 2. UX

### 2.1 Window, navigation and the frame

One window, native title bar (no custom chrome, so no window permissions are needed). A left rail switches screens; a top bar shows the focused project. The minimum size is 960×600; the designed sizes are 1280×800 and 1600×1000.

```
+------------------------------------------------------------------------------------------------+
| caster | acme-api v | foundation 4be1c07 +2 -0 | HOLD off | orch: working 12m | 14:02:11  (R)  |
+----------------+-------------------------------------------------------------------------------+
| (!) Needs you 3|                                                                               |
|     Projects   |                                                                               |
|     Session    |                          the selected screen                                  |
|     Work map   |                                                                               |
|     Budget     |                                                                               |
|     Decisions  |                                                                               |
|                |                                                                               |
| owner acts: on |                                                                               |
| settings       |                                                                               |
+----------------+-------------------------------------------------------------------------------+
```

- **Project switcher** (`acme-api v`, Ctrl+K): every project of the user config (§3.3), each with its needs-you count. The focused project drives Needs you, Session, Work map, Budget and Decisions; Projects shows all of them.
- **Top bar facts**: integration branch, short head, ahead/behind; the hold state (a red `HOLD since 14:05 (reason)` pill when active); the orchestrator session's state; the time of the last snapshot; refresh (F5).
- **Rail footer**: `owner acts: on`, or `owner acts: off` with the reason on hover and in Needs you (§4.1). Owner-act buttons are hidden, not just disabled, while acts are off, and the screen says why once.
- **Errors** from the snapshot (`StatusSnapshot.errors`) show as a thin amber strip under the top bar, one line each, never as dialogs.

### 2.2 Needs you

Everything that waits on the owner in the focused project, in this order: the hold, questions (blocking groups first), gates ready for sign-off, protected-path requests, sessions waiting for input, the budget verdict when it is `slow` or `hold`, rejected slices without a diagnosis.

```
+-- Needs you . acme-api ----------------------------------------------------- 4 open -----+
| HOLD  off                                                          [ Hold... ]  H        |
|------------------------------------------------------------------------------------------|
| A. Blocks the milestone                                                                  |
| Q3  Retry policy                                        blocks G2-S4 . docs/design ~120  |
|     How should the client retry failed webhook calls?                                    |
|     Context: the provider times out under load; we have no idempotency key yet.          |
|      1 ( ) a  Fixed delay, 3 tries                                     <- default        |
|      2 (o) b  Exponential backoff, 5 tries                                               |
|     note [ optional, added after the option ........................................ ]   |
|                                         [ Take default (a) ]   [ Answer b... ]  A        |
|------------------------------------------------------------------------------------------|
| Gate  release-1    covers G1-*    ready: every covered slice is merged   [ Sign off... ] |
| Gate  milestone-2  covers G2-*    waiting on G2-S4, G2-S6 (not merged yet)               |
|------------------------------------------------------------------------------------------|
| Protected  G2-S6 changes caster.toml, docs/process/plan.toml                             |
|            merge stage refused at 14:05 (PROTECTED_PATH_TOUCHED)          [ Allow... ]   |
|------------------------------------------------------------------------------------------|
| Session   main (a3f9c2) waits for input in its terminal             [ Open in terminal ] |
| Budget    slow: projected 79 % at reset with one big lane                     [ Budget ] |
| Rejected  G1-S3 accepted: no; no diagnosis planned                    [ Open slice ]     |
+------------------------------------------------------------------------------------------+
```

- **Questions** come from `caster.ask.list/1` (open only). Number keys 1 to 9 pick an option of the focused question; the default is marked. "Take default" answers with the default option spelled out (`a (Fixed delay, 3 tries)`); "Answer…" answers with the picked options and the note, joined on one line (the cockpit's `answer_text` convention, A§14). A question without options shows only the note field.
- **Gates** come from `caster.owner.state/1` `gates`. `GateState.waiting_on` lists the covered slices that are not merged yet; "Sign off…" shows only when it is empty and the gate is not signed off; otherwise the line names those slices.
- **Protected requests** come from `owner.state` `protected` (added by D3, §3.10): a `merge stage` refusal with `PROTECTED_PATH_TOUCHED` that no later `allow_protected` act covers and that has not merged. "Allow…" allows exactly the refused paths, never typed globs.
- **Hold and go**: "Hold…" when no hold is active; "Go…" (G) when one is. The hold reason is a one-line field in the confirm flow.
- **Sessions waiting**: any session of this repository whose state says it needs input (`SessionInfo.state`, `needs`). Claude Code permission prompts cannot be answered from the chat, so the action opens the session in a terminal (§3.9).
- **Before D5a** the screen is read-only: the items show, the buttons do not (D2).
- Every action button opens the native confirm of §2.8. Nothing is written before it.

### 2.3 Projects

Every project listed in the user config `[projects.<id>]` (A§4.2), plus the project given with `-C` at launch when it is not listed, side by side as cards. Cards sort by needs-you count, then by name. A click (or Enter) focuses the project and opens Needs you.

```
+-- Projects (3) -----------------------------------------------------------------------------+
| +-- acme-api ------------------+  +-- billing-ui ----------------+  +-- docs-site -------+  |
| | Acme API -> first light       |  | Billing UI -> 0.2             |  | Docs              | |
| | (!) 4 need you    HOLD        |  | ok                            |  | config invalid    | |
| | foundation 4be1c07 +2 -0      |  | main 91c2aa0 +0 -0  dirty 3   |  | CONFIG_INVALID    | |
| | running 2  merge 1  review 1  |  | running 0  brief 2            |  | caster.toml:14    | |
| | budget go  41 %  resets 2h12m |  | budget go  41 %               |  | universal rules   | |
| | orch main: working 12m        |  | orch: none found              |  |   only            | |
| | updated 14:02:11              |  | updated 14:01:58              |  |                   | |
| +-------------------------------+  +-------------------------------+  +-------------------+ |
+---------------------------------------------------------------------------------------------+
```

- A card is a `ProjectEntry` (§3.6): the project's `caster.status.card/1` plus badges computed from it. A project whose config is missing or invalid shows the error code and file, and is read-only.
- With no projects configured, the screen says where the user config is and how to add one: run `caster setup` in a project, or start the app with `caster app -C <repo>`.
- D1a ships this screen plus a **project overview** below the cards for the focused project: the whole StatusCard laid out (integration, hold, running items, ready sets, owner summary, budget summary, executors, `next` actions with their `why`, warnings). The `do` payloads of `next` are shown as text for the owner's information; the app never runs them.

### 2.4 Session

The orchestrator's conversation, rendered as chat, with a compose box. The session is the one `caster_claude::orchestrator::pick` selects for the project (`[projects.<id>] orchestrator`, A§4.2).

```
+-- Session . acme-api . main (a3f9c2) . working . opus . context 82k -- [ Open in terminal ] -+
|                                                                           You  13:58         |
|                                          Merge G1-S4 when the review is decided, then G2-S1. |
| Orchestrator  13:59                                                                          |
| G1-S4 review: **3 findings**, 2 fixed, 1 later.                                              |
|   - `src/retry.rs:42` backoff cap is applied after the jitter                                |
|   - the fixture clock ...                                                                    |
| > 4 tool calls: Bash x3, Agent                                                     [ show ]  |
| ---------------------------------------------------------------------- turn 2m14s ---------  |
| [notice] lane G2-S3 reported: accepted yes (9c1e2d4)                                         |
| [error]  usage limit reached; resets 16:00                                                   |
+----------------------------------------------------------------------------------------------+
| [ Write to the orchestrator ...                                                           ]  |
| [                                                                                         ]  |
| Nothing leaves the app until you confirm; then you paste it and press Enter in the session.   |
|                                                         1,204 chars   [ Send... ] Ctrl+Enter |
+----------------------------------------------------------------------------------------------+
```

- Items come from `caster.session.feed/1` (§3.4): the owner's messages (right), the orchestrator's (left, Markdown, §4.5), tool calls folded into one line per run of calls ("show" expands their one-line descriptions), notices from agents, turn ends as separators with the duration, API errors as red lines.
- The view keeps at most 300 items in the DOM; "Load earlier" asks for older items. It follows the newest item unless the owner has scrolled up; End jumps back.
- The header shows the session's name, short ID, state, model and context size, and "Open in terminal" (§3.9), which opens a console window with `claude attach <short>` for anything the chat cannot do (permission prompts, slash commands).
- **Compose.** A multi-line text box. "Send…" (Ctrl+Enter) runs the secret lint, then opens the native confirm showing the exact text and the target session (§2.8). Only the confirm hands the text over, by the **default delivery** of §3.9: the sanitised text goes on the clipboard and the session opens in a terminal window, where the owner pastes it and presses Enter. The app never presses Enter for the owner unless the owner answers Q-A2 yes (§9), which enables the optional delivery of §3.9 in a later slice (D7). A draft survives screen changes and app restarts (kept in the app's settings dir, §3.11), unless the secret lint matches it: such a draft stays in memory only and is never written to disk (the Rust side enforces this, §3.4). Line breaks are kept in the clipboard text; Claude Code receives a multi-line paste as one prompt.
- When the text is itself an owner act form (`go`, `hold …`, `signoff <gate>`, `Q<n>: …`, checked with `caster_core::owner::match_owner_act`), the confirm says so: "the session's hook records this as an owner act (user prompt)". The owner can use the Needs you buttons instead.
- When no orchestrator session is found, or it is not live, the screen says so and offers nothing to send. Starting one is `caster up` in a terminal (§9 Q-A9).

### 2.5 Work map

Slices by stage, lanes, reviews, merges and executor runs for the focused project, from `caster.status/1`.

```
+-- Work map . acme-api ------------------------------ [ all stages v ] [ all areas v ] [ / find ] -+
| planned 4 | briefed 2 | building 2 | built 1 | reviewed 1 | merged 3 | pushed 12 | signed off 5   |
|                                                                                                   |
| core   [S1 pushed][S2 pushed][S3 rejected !][S4 reviewed 2/3][S5 building 74m]                    |
| tools  [S1 briefed][S2 planned][S3 building stalled !]                                            |
|                                                                                                   |
| Lanes (2)                    | Reviews to decide (1)    | Merges ready (1)| Executor runs (1)     |
| G2-S3 agent 74m stalled      | G2-S1 2 of 3 undecided   | G1-S4           | kimi G2-S7 running 22%|
| G1-S5 agent 12m working      |                          |                 |                       |
+---------------------------------------------------------------------------------------------------+
| G1-S4 . reviewed . review 47/60 merge_with_fixes . 3 findings (2 fix, 1 later)          [ close ] |
| evidence: planned (plan.toml) > briefed (2c1e9a0) > built (lane.reported 9c1e2d4) > reviewed      |
| brief goal: ... . report: Accepted yes; Numbers p95 41 ms (bar 50); Gate passed full 3m12s        |
+---------------------------------------------------------------------------------------------------+
```

- Tiles are grouped by the project's `[[areas]]` (A§4.1) and coloured by stage, with the cockpit's stage colours and flags (A§3.3: `held`, `rejected`, `stalled`, `cut`, `undecided`, `stale_review`, `gate_missing`, `run_dead`) as badges.
- Selecting a tile opens a drawer with `caster.slice.show/1` (evidence, review, brief summary) and, on demand, `caster.slice.explain/1` and `caster.review.show/1`. The drawer is read-only.

### 2.6 Budget

```
+-- Budget . acme-api --------------------------------------------------------------------------+
| Verdict  SLOW   projected 79 % at reset with one big lane                                     |
|                                                                                               |
| claude  5h window   [###########...............]  41 %   resets in 2h12m   pace ahead         |
| claude  week        [#####.....................]  22 %   resets Fri 09:00                     |
| kimi    5h window   [####......................]  18 %                                        |
|                                                                                               |
| burn rate 14 %/h over the last 90 min      calibration n=7 r2=0.81 (calibrated)               |
|  %                                                                                            |
| 100|                                                          . . . projection to reset       |
|  50|                 ___/----                                                                 |
|   0+------------------------------------------------------> last 5 h        | reset           |
| readings: claude 13:58 (fresh), kimi 13:40 (cached: http 429)                                 |
+-----------------------------------------------------------------------------------------------+
```

- Gauges and the verdict come from `caster.budget/1`; the history line from `caster.quota/1` with `history = 24h` (or 7d). The chart is plain SVG drawn by the frontend, no chart library.
- Quota readings are machine-wide; the screen says which reading is stale and why (`Usage.note`, `stale`).

### 2.7 Decisions and queue

```
+-- Decisions . acme-api -------------------------------+-- Queue . 2026-11-15 (< >) -------------+
| 2026-11-15  Q3 Retry policy                           | 14:05 rerun the bench after G2-S3       |
|   Decision: b - exponential backoff, 5 tries.         | 13:10 ask about the webhook timeout     |
|   Source: owner prompt (session 1a2b...). Affects     |                                         |
|   G2-S4.                                              |                                         |
| 2026-11-14  Q2 Logging format                         |                                         |
|   ...                                                 | [ add a note ....................... ]  |
|                                                       |                          [ Add... ]     |
+-------------------------------------------------------+-----------------------------------------+
```

- Decisions come from `caster.decision.list/1`, newest first, read-only (decisions are recorded by the orchestrator or the CLI, A§6.6).
- The queue comes from `caster.queue.show/1` for the chosen date. "Add…" writes a queue note (`queue.note`, effect Ops) after the native confirm, with the secret lint (D5a).

### 2.8 Confirm dialogs

Every write the owner starts goes through one **native** dialog shown by the Rust side (tauri-plugin-dialog, parented to the window, §4.3). The webview cannot open, answer or skip it. The dialog states exactly what will be written and what will be sent:

```
+-- Answer question 3 . acme-api -----------------------------------------------+
|  Q3 Retry policy                                                              |
|  Answer: b (Exponential backoff, 5 tries)                                     |
|                                                                               |
|  Records the answer in questions.md and the ledger (provenance: app).         |
|  "Answer and tell" also copies this line and opens session main (a3f9c2)      |
|  in a terminal, where you paste it and press Enter:                           |
|    [app] Q3 answered: b (Exponential backoff, 5 tries)                        |
|                                                                               |
|          [ Answer and tell ]      [ Answer only ]      [ Cancel ]             |
+-------------------------------------------------------------------------------+
```

- Owner acts (answer, sign off, hold, go, allow protected) offer three buttons: act and tell the orchestrator, act only, cancel. "Tell" hands the act's **nudge** line (§3.10) to the orchestrator through the delivery of §3.9 (by default: clipboard and terminal, the owner presses Enter); the act itself is already recorded and is the authority.
- A session message offers two buttons: "Copy and open session" (or "Send" once D7 exists, §3.9), Cancel. The dialog shows the text (up to 1,500 characters, then "… (+N characters)") and the target session.
- A queue note offers Add, Cancel.
- The Rust side reads which button was pressed with tauri-plugin-dialog's `blocking_show_with_result()`, which returns a `MessageDialogResult` (`Yes`, `No`, `Ok`, `Cancel` or `Custom(label)`); `blocking_show()` returns only a `bool` and cannot tell "act only" from "act and tell", so it is never used (§4.3).
- Closing the dialog cancels. Only one dialog is open at a time; a second request while one is open is refused ("another confirmation is open").
- If no session can be told (none found, not live), the "tell" button is absent and the dialog says why.

### 2.9 Tray, taskbar and notifications (D6)

- **Tray icon** with the total needs-you count of all projects drawn on it (1 to 9, then 9+), and the tooltip `caster: 4 need you (acme-api 4)`. Left click opens or focuses the window; the menu lists each project with its count, then Open, Notifications on/off, Quit.
- **Taskbar**: the same count as an overlay icon on the window's taskbar button (Windows, verify VA3).
- **Opening from the tray** (left click, the Open item, a project item, a second launch, a toast click) recreates the destroyed window; it is never built inside the handler itself, because building a window synchronously from a menu, tray or single-instance callback deadlocks on Windows (Tauri docs, `WebviewWindowBuilder` known issues). The handler only calls `tauri::async_runtime::spawn` with the creation (§3.2).
- **Close** hides to the tray and destroys the webview to free its memory (§3.2); the Rust core keeps watching. Quit (tray menu, Ctrl+Q) ends the app. The first close shows a one-time in-app note that the app keeps running in the tray (§9 Q-A7).
- **Notifications** (only if Q-A1 allows them; switch in Settings): one toast when something **enters** Needs you in a project: a new open question, a gate becoming ready, a new protected request, a session starting to wait for input, the budget verdict turning `hold`, a slice turning `rejected`. At most one toast per project per 2 minutes; several changes coalesce ("acme-api: 3 new things need you: Q7, gate release-1, G2-S6 protected"). No toast at app start (the first snapshot is the baseline) and none while the window is focused on that project. Text is facts only: project, IDs, question number and its title clipped to 80 characters; never answers, messages or transcript text. Clicking a toast opens the app on Needs you (verify VA4).

### 2.10 Keyboard shortcuts

| Keys | Action | Where |
|---|---|---|
| Ctrl+1 … Ctrl+6 | Needs you, Projects, Session, Work map, Budget, Decisions | anywhere |
| Ctrl+K | project switcher (type to filter, Enter to focus) | anywhere |
| Alt+Up / Alt+Down | previous / next project | anywhere |
| F5 or Ctrl+R | refresh now | anywhere |
| Ctrl+Shift+L | cycle theme: system, dark, light | anywhere |
| Ctrl+, | settings | anywhere |
| ? | shortcut help | outside text fields |
| Up/Down or j/k | move in a list; Enter opens; Esc closes a drawer or leaves a field | lists |
| 1 … 9 | pick an option of the focused question | Needs you |
| D | take the default of the focused question (opens the confirm) | Needs you |
| A | answer the focused question with the picked options (opens the confirm) | Needs you |
| S | sign off the focused gate (opens the confirm) | Needs you |
| H / G | hold / go (opens the confirm) | Needs you, Session |
| Ctrl+L | focus the compose box | Session |
| Ctrl+Enter | Send… (opens the confirm) | Session compose |
| Ctrl+T | show or fold every tool call | Session |
| End | jump to the newest item | Session |
| / | find a slice | Work map |
| Ctrl+W | close to the tray | anywhere |
| Ctrl+Q | quit | anywhere |

Single letters never act inside a text field. The letters mirror the cockpit's keys (A§14: `a`, `s`, `g`, `H`); every one of them only opens a confirm.

### 2.11 Themes and look

- Dark and light themes, following Windows (`prefers-color-scheme`) unless the owner picks one; the native title bar follows through `Window::set_theme`.
- Colours are CSS custom properties in one `theme.css`; both themes meet WCAG AA contrast for text. Stage colours match the cockpit's (`crates/caster-cockpit/src/ui/theme.rs`) so the two surfaces read alike.
- System fonts only: `Segoe UI Variable, system-ui` for text and `Cascadia Mono, Consolas, monospace` for code, IDs and SHAs. No font files.
- No animation beyond 120 ms opacity changes; `prefers-reduced-motion` turns them off. Icons are inline SVG components.
- Focus rings are always visible; lists have ARIA roles; every action is reachable by keyboard.

### 2.12 Empty, refused and error states

| State | What the app shows |
|---|---|
| No user config or no projects | Projects explains where the config lives (`caster config paths`) and how to add a project |
| Project config invalid | the card shows the error code and file; the project is read-only ("universal rules only") |
| Owner acts off | the rail footer and a Needs you banner name the reason (§4.1); act buttons are hidden |
| No orchestrator session | Session says none was found for the repository and how the owner starts one (`caster up`) |
| Quota unreadable | Budget marks the reading stale with its fixed-string reason |
| A read failed | an amber strip with the op and `CasterError.message`; the last good data stays visible |

## 3. Architecture

### 3.1 Layout

```
crates/caster-app/              the Tauri backend: package and binary `caster-app` (tier 4)
  Cargo.toml  Cargo.lock        its own [workspace] (below); path dependencies on caster's crates
  deny.toml                     the app's cargo-deny config (§5.8)
  build.rs                      checks app/dist exists, then tauri_build with AppManifest::commands
  tauri.conf.json               §4.4
  capabilities/main.json        §4.4
  icons/                        icon.svg (source) and the generated .ico/.png set, committed (tauri-build
                                needs icons/icon.ico on Windows; generated once by D1a with `npx tauri icon`, §5.1)
  ipc.json                      generated: the IPC manifest and the app's own schemas (committed)
  src/
    main.rs                     arguments and modes (window, --smoke, --write-ipc, --dump-ipc)
    lib.rs                      run(): plugins, state, setup
    window.rs                   open_main(): the only WebviewWindowBuilder use (§3.2, §4.4)
    launch.rs                   the launch handshake with `caster app` (§4.1)
    paths.rs                    the app data dir and its --data-dir override (§3.11)
    command_list.rs             const COMMANDS: &[&str], included by build.rs and lib.rs
    commands.rs                 thin #[tauri::command] wrappers over the impls below
    reads.rs                    read impls: the registry allowlist and the collectors
    acts.rs                     owner act impls (D5a)
    send.rs                     session send (D5b); the only code that delivers (§3.9)
    confirm.rs                  trait Confirm: NativeConfirm (dialog plugin), FakeConfirm (tests)
    owner.rs                    the owner check (§4.1)
    projects.rs                 project slots, contexts, the shared session cache
    worker.rs                   the job queue, collectors, quota tick
    watch.rs                    file watching and debounce
    feed.rs                     the orchestrator feed follower (D5b)
    tray.rs  badge.rs  notify.rs   tray icon, count drawing, notifications (D6)
    settings.rs  geometry.rs    app settings and window geometry files
    version.rs                  `caster version --json` beside the app or on PATH
    ipc/types.rs  ipc/manifest.rs  the app's IPC types (schemars) and the manifest
    smoke.rs                    the --smoke self-test
  tests/                        reads.rs, acts.rs, send.rs, ipc.rs, security.rs, snapshots/
app/                            the frontend: Svelte 5 + Vite + TypeScript
  package.json  package-lock.json  .npmrc  tsconfig.json  vite.config.ts  svelte.config.js  index.html
  src/main.ts  src/App.svelte
  src/lib/ipc.ts                invoke/listen behind one module (real, fixture and test implementations)
  src/lib/gen/                  generated TypeScript (§3.7), committed
  src/lib/stores/  src/lib/markdown.ts  src/lib/keys.ts  src/styles/theme.css
  src/screens/                  NeedsYou, Projects, Session, WorkMap, Budget, Decisions (.svelte)
  src/components/
  test/                         vitest unit and component tests
  fixture/                      the fixture-mode entry for screenshots (§6.5)
  e2e/smoke.mjs                 optional WebDriver smoke (§6.4)
  dist/                         Vite output, embedded by the Rust build (gitignored)
```

**A separate cargo workspace.** `crates/caster-app` has its own `[workspace]` and `Cargo.lock`, and the root `Cargo.toml` excludes it (`exclude = ["crates/caster-app"]`). Reasons:

- Tauri depends on tokio. caster forbids an async runtime anywhere (A§2, CAP003 checks the root `Cargo.lock`; `deny.toml` bans tokio). Keeping the app out of the root workspace keeps every other binary sync and the root lock tokio-free, and the app's own deny config allows tokio only below Tauri (§5.8).
- The commit gate and `cargo test --workspace` never compile Tauri (hundreds of crates, a lot of memory on this machine). The app has its own steps (§5.6).
- caster's crates are path dependencies; each resolves its `workspace = true` keys against the root workspace, as any path dependency does. Feature unification is per build, as for the guard (A§2).

The crate is tier 4 in spirit (it may take anything below, including the `caster` lib, like the cockpit), and `xtask capabilities` checks it as an extra member with the app rules of §4.8.

**What the app's own `Cargo.toml` must carry**, because a separate workspace inherits nothing from the root one:

- **The `custom-protocol` feature.** `[features] default = []` and `custom-protocol = ["tauri/custom-protocol"]`. Without `tauri/custom-protocol`, tauri-build treats the build as a development build and the exe loads `build.devUrl` (http://127.0.0.1:5173) instead of the embedded `dist/`; only `cargo tauri build` turns it on by itself. So every build that is run or shipped, `xtask app build`, `app run`, `app smoke`, `--dump-ipc`, `xtask dist` and `xtask install --app`, passes `--features custom-protocol`. `cargo xtask app dev` is the only build without it. The smoke asserts that the page origin is `http://tauri.localhost` and never `127.0.0.1` (§6.4).
- **The release profile.** The root `[profile.release]` does not apply to another workspace, so the app repeats it: `lto = "thin"`, `strip = true`, `codegen-units = 1`, `opt-level = "s"` if the size budget needs it (§5.9). `panic` stays `unwind`, so a panic in one command body is caught by the async runtime and does not take the app down.
- **A lock seeded from the root lock.** Before its first resolve, D1a copies the root `Cargo.lock` to `crates/caster-app/Cargo.lock` and then builds without `--locked` once, so cargo adds only the Tauri side and keeps every pin caster already has (sysinfo 0.40.1 for the MSRV, A§20 Q4, and the rest). From then on every app command uses `--locked`. A test (`app_lock_matches_root_pins`, D1b) checks that every package present in both locks has the same version.
- `rust-version` equal to the workspace's.

**Frontend stack.** Svelte 5 (compiled, no virtual DOM, a small runtime), Vite, TypeScript in strict mode, `@tauri-apps/api` v2 (`invoke`, `listen`), and `markdown-it` for Markdown. No router library (a screen store and hash routes), no UI kit, no chart library, no CSS framework. Shipped JavaScript should stay under 150 KB gzipped (§5.9).

### 3.2 Processes and threads

```
caster-app.exe (Rust core, always running while the app runs)
  main thread ........ Tauri event loop: window, tray, IPC dispatch, dialogs' parent
  worker thread ...... one job queue, run serially: collector rounds, registry reads that are queued,
                       quota tick; the focused project's jobs go first
  watch thread ....... `notify` (ReadDirectoryChangesW): marks projects dirty, debounces, enqueues
  feed thread ........ follows the focused orchestrator transcript (D5b)
  blocking pool ...... tauri::async_runtime::spawn_blocking for on-demand command bodies and dialogs
msedgewebview2.exe tree (only while the window exists)
```

- **Commands are `async fn` that move their body into `tauri::async_runtime::spawn_blocking`.** A Tauri command without `async` runs on the main thread (Tauri docs, "Calling Rust"); every caster call is blocking I/O (git, files), so none may run there. The app's own code never uses tokio APIs other than `spawn_blocking` through `tauri::async_runtime`.
- **One worker, serial.** Collector rounds spawn git; running them one at a time bounds CPU and memory. Background projects never delay the focused one: the queue is ordered by (focused first, then age).
- **The webview lives only while the window is shown.** Closing to the tray destroys the window (and its WebView2 processes); opening it again creates a new one, which reads the cached snapshots at once. This is the main memory lever (§5.9).
- **Window creation never happens in a synchronous handler.** On Windows, `WebviewWindowBuilder::build` deadlocks when called from a synchronous command or event handler (Tauri docs, known issues). The first window is built in `setup`; every later creation (tray click, tray menu, single-instance callback, notification click) goes through one function, `window::open_main(app)`, which only calls `tauri::async_runtime::spawn` and builds the window inside that task. A capability rule (§4.8) confines `WebviewWindowBuilder` to `src/window.rs`.
- `RunEvent::ExitRequested` is prevented while the tray exists (D6); before D6, closing the window quits.

### 3.3 Projects and contexts

- **The list**: `[projects.<id>]` of the user config (`caster_core::config::load_user`, honouring `--user-config` and `CASTER_CONFIG` as the cockpit does), plus the `-C <dir>` project when not listed. The list is re-read when the user config file changes (it is watched).
- **A slot per project** holds: the id and repo, a `CtxFactory` (`caster::context` with `GlobalOpts.project = repo`, then the app's adjustments below), a `caster_state::Collector` built with `Collector::new` (never `spawn`: the app drives rounds itself), the last `StatusSnapshot`, its dirty flag and timers, and (focused project only) the feed follower.
- **The app's context adjustments**, applied in the factory:
  - `providers.sessions` is replaced by one **shared caching** `SessionSource` for all projects (a 20 s TTL around `ClaudeSessions`), because `claude agents --json` is a Node process and the sessions are machine-wide; without it five projects would spawn it five times per round.
  - From D3 on: `env.agent_ancestor` is always computed (`caster_io::proc::agent_ancestor`), `caps` comes from `Capabilities::compute_desktop`, and `ctx.surface = Surface::App` (§3.10, §4.1).
- **Webview inputs name projects by id only.** Every command checks the id against the slot map; the webview never passes a path (§4.4).

### 3.4 IPC: commands

Every command is listed in `command_list.rs`; `build.rs` passes the list to `tauri_build::AppManifest::commands`, so each command needs an explicit permission, and `capabilities/main.json` grants exactly these (§4.4). Arguments are camelCase in TypeScript and snake_case in Rust, as Tauri maps them. Every error is a `CasterError` (`caster.error`), so the frontend has one error type. "Registry op" means `caster::registry().run_json(&ctx, "<op>", input)`, whose `json` is exactly the `data` the CLI prints with `--json`; reads are limited to an allowlist whose ops all have `Effect::Read` (checked by a test).

| Command | Arguments | Calls | Returns | Confirm | Slice |
|---|---|---|---|---|---|
| `app_info` | none | `owner::check`, `version::caster_cli`, `settings::load` | `AppInfo` (app) | no | D1a |
| `projects_list` | none | the slot map; each slot's last snapshot card | `ProjectsView` (app; embeds `caster.status.card/1`) | no | D1a |
| `focus_project` | `project` | sets the focused slot; enqueues its round first | `ProjectsView` | no | D1a |
| `project_status` | `project` | the slot's last snapshot, else `Collector::snapshot()` now | `caster.status/1` | no | D1a |
| `project_refresh` | `project?` | enqueues a forced round (all projects when absent) and a quota read | nothing | no | D1a |
| `settings_get` / `settings_set` | `patch` | `settings.rs` (caps and secret guard below) | `Settings` (app) | no | D1a (D5b adds drafts, D6 adds keys) |
| `owner_state` | `project` | registry op `owner.state` | `caster.owner.state/1` | no | D2 |
| `questions` | `project`, `open` | registry op `ask.list` (`open`, limit 200) | `caster.ask.list/1` | no | D2 |
| `slice_show` | `project`, `id` | registry op `slice.show` with `include = evidence,review,brief` | `caster.slice.show/1` | no | D2 |
| `slice_explain` | `project`, `id` | registry op `slice.explain` | `caster.slice.explain/1` | no | D2 |
| `review_show` | `project`, `id` | registry op `review.show` | `caster.review.show/1` | no | D2 |
| `budget` | `project` | registry op `budget` | `caster.budget/1` | no | D2 |
| `quota` | `project`, `history` (`90m`, `24h`, `7d`) | registry op `quota` | `caster.quota/1` | no | D2 |
| `decisions` | `project` | registry op `decision.list` | `caster.decision.list/1` | no | D2 |
| `queue_show` | `project`, `date?` (`YYYY-MM-DD`) | registry op `queue.show` | `caster.queue.show/1` | no | D2 |
| `next_actions` | `project` | registry op `next` (limit 10) | `caster.next/1` | no | D2 |
| `session_feed` | `project`, `before?` (item seq) | `feed.rs` over `caster_claude::feed::FeedFollower` (D4) | `caster.session.feed/1` | no | D5b |
| `session_open_terminal` | `project` | `caster_claude::attach::open_terminal` (D4) | nothing | no | D5b |
| `act_hold` | `project`, `reason?` | owner check, secret lint, confirm; registry op `hold` with the app surface; then, on "act and tell", `send::tell` (§3.9) | `ActOutcome` wrapping `caster.owner.act/1` | native | D5a |
| `act_go` | `project`, `reason?` | same, registry op `go` | `ActOutcome` wrapping `caster.owner.act/1` | native | D5a |
| `act_signoff` | `project`, `gate`, `reason?` | same, registry op `signoff` (the gate must be in `owner.state` gates, ready) | `ActOutcome` wrapping `caster.owner.act/1` | native | D5a |
| `act_answer` | `project`, `n`, `answer` | same, registry op `ask.answer` | `ActOutcome` wrapping `caster.ask.answer/1` | native | D5a |
| `act_allow_protected` | `project`, `id` | same, registry op `allow-protected` with the paths of the open request for `id` | `ActOutcome` wrapping `caster.owner.act/1` | native | D5a |
| `queue_note` | `project`, `text` | secret lint, confirm; registry op `queue.note` | `ActOutcome` wrapping `caster.queue.note/1` | native | D5a |
| `session_send` | `project`, `text` | owner check, secret lint, confirm; `send::handoff` (clipboard, then `caster_claude::attach::open_terminal`), §3.9 | `SendResult` (app) | native | D5b |
| `smoke_report` | `report` | accepted only in `--smoke` mode | nothing | no | D1b |

**Input rules** (checked in Rust, before anything else): `project` is a known slot id; `id` parses with the project's `IdGrammar` and is a known ID (`Ids::contains`); `n` is a question that exists and is open; `gate` is a configured owner gate; `date` matches `YYYY-MM-DD`; `history` is one of three spans; text lengths are capped (answers 2,000 characters, reasons 200, queue notes 500, messages 8,000). No argument is a path, a URL, a command or a glob.

**`settings_set`** accepts only the known keys with their enums (theme, notifications, close to tray) and drafts keyed by a known project id. Each draft is capped at 8,000 characters and all drafts together at 64 KB (over the cap: `INPUT_INVALID`, nothing saved). Before writing `settings.json`, Rust runs `caster_formats::secrets::guard` on every draft and leaves out each one that matches: it stays in the app's memory for the session and never reaches disk, whatever the webview asked (test `app_settings_never_persist_secret_drafts`, D5b). The webview cannot decide what is persisted.

### 3.5 IPC: events

Rust emits to the main window only (`emit_to("main", …)`). The frontend never emits events to Rust; every request is a command.

| Event | Payload | When |
|---|---|---|
| `projects:changed` | `ProjectsView` | any project's card changed (after its debounced round) |
| `status:changed` | `{ project, status: caster.status/1 }` | the focused project's snapshot changed |
| `feed:appended` | `{ project, feed: caster.session.feed/1 }` (new items only) | the focused orchestrator transcript grew (D5b) |
| `owner:changed` | `OwnerCheck` | the owner check result changed (§4.1) |
| `app:notice` | `{ level: "info" \| "warn" \| "error", text }` | a background job failed, a delivery finished, a refresh was skipped |
| `smoke:run` | `{}` | `--smoke` only: the frontend runs its self-test (§6.4) |

### 3.6 The app's own types

Defined in `crates/caster-app/src/ipc/types.rs` with serde and schemars, following the contract rules (A§7: `Default`, `#[serde(default)]`, `#[non_exhaustive]`), and emitted into `ipc.json` (§3.7).

```rust
pub struct AppInfo { pub version: String, pub caster_cli: Option<String> /* version of `caster` beside or on PATH */,
    pub owner: OwnerCheck, pub settings: Settings, pub smoke: bool, pub user_config: Option<String> }
pub struct OwnerCheck { pub acts: bool, pub reasons: Vec<String> }       // §4.1; reasons are fixed strings
pub struct ProjectsView { pub at: DateTime<Utc>, pub focused: Option<String>, pub projects: Vec<ProjectEntry> }
pub struct ProjectEntry { pub id: String, pub name: String, pub repo: String, pub config: ConfigState /* ok|missing|invalid */,
    pub error: Option<CasterError>, pub card: Option<StatusCard>, pub badges: Badges, pub milestone: String }
pub struct Badges { pub needs_you: u32, pub questions: u32, pub gates: u32, pub protected: u32, pub hold: bool,
    pub running: u32, pub merge: u32, pub review: u32, pub decide: u32, pub verdict: Verdict,
    pub session: Option<String> /* the orchestrator's state word */, pub errors: u32 }
pub struct ActOutcome<T> { pub cancelled: bool, pub recorded: Option<T>, pub told: Option<SendResult> }
pub struct SendResult { pub session: String /* short id */, pub chars: u32, pub route: SendRoute /* handoff|enter (D7) */,
    pub copied: bool, pub terminal_opened: bool, pub entered: bool /* always false before D7 */,
    pub seen_at: Option<DateTime<Utc>> /* when the transcript showed it */, pub note: String }
pub struct Settings { pub theme: Theme /* system|dark|light */, pub notifications: bool, pub close_to_tray: bool,
    pub drafts: BTreeMap<String, String> /* project id -> compose draft */ }
pub struct SmokeReport { pub screens: Vec<SmokeScreen>, pub errors: Vec<String>, pub origin: String,
    pub csp_violations: Vec<String>, pub written: Vec<String> /* filled by Rust: every file the app opened for writing */,
    pub memory: Option<SmokeMemory> /* --measure: working set of the process tree, window open and in the tray */ }
```

`ActOutcome<T>` is emitted as one schema per use (`ActOutcomeOwnerAct`, `ActOutcomeAskAnswer`, `ActOutcomeQueueNote`).

### 3.7 TypeScript types: generated, never hand-written

Two inputs, one generator, committed output:

1. **caster contracts**: `schemas/v1/<contract>.json`, which `cargo xtask schemas` already generates from `caster_contracts::schemas()` (draft 2020-12, schemars).
2. **The app's IPC**: `crates/caster-app/ipc.json`, written by `caster-app --write-ipc <file>` (a dev flag; it opens no window). It holds the command table (name, argument schemas, the contract or app type returned, whether it confirms) and the events, generated from the same Rust table as `command_list.rs`, plus the JSON Schemas of the app types of §3.6.

**The generator is `cargo xtask app gen`** (`xtask/src/tsgen.rs`, Rust, no Node): it reads the schemas of the contracts that `ipc.json` references and the app schemas, and writes:

- `app/src/lib/gen/contracts.ts`: one `export interface`/`export type` per definition, named by its schemars title; identical definitions shared by several contracts (StatusCard in `caster.status` and `caster.status.card`) are emitted once; two different definitions with one name fail the generator;
- `app/src/lib/gen/ipc.ts`: a typed wrapper per command (`export function projectStatus(project: string): Promise<StatusSnapshot>`) over `lib/ipc.ts`, and a typed `listen` per event.

It supports exactly the schemars constructs present in the committed schemas (objects, `$ref`/`$defs`, `oneOf`/`anyOf` for enums and `Option`, `const`, string enums, `prefixItems` tuples such as `QuotaPoint.windows`, `additionalProperties` maps, `format: date-time` as `string`, integers as `number`); a test runs it over every file in `schemas/v1/` and fails on any construct it does not know. `cargo xtask app gen --check` writes nothing and fails on drift (finding `APP001`).

Why a Rust generator rather than an npm tool: it runs without Node, so the drift check can run wherever caster builds; it is deterministic; and it keeps A§1 D3 (one registry, generated surfaces) true for the app.

**Sequence**: `cargo xtask app build` builds the frontend (Vite does not type-check, so stale types never block it), builds the crate, runs `--write-ipc`, runs the generator, then `svelte-check`. On a fresh clone the committed generated files are already current.

### 3.8 Live updates

- **Watched paths** per project (`notify`, non-recursive unless marked):
  - the ops dir, recursive (`ledger.jsonl`, `questions.md`, `sessions.json`, `lanes.json`, `reviews/`, `queue/`, and in `runs/<executor>/` only `<ID>.summary.json` and `<ID>.lock`, whose creation and removal mark a run's start and end). **Ignored**, because caster's own reads and running executors write them all the time: `snapshot.json` (the `status`, `card` and `next` ops store it on every call, `caster_state::snapshot::store`), `runs/**/*.jsonl` (an executor's growing stream), `hooks.log`, and everything under `txn/`. Without these exclusions every read the app makes, and every second of an executor run, would start another round;
  - the git common dir: `HEAD`, `packed-refs`, `refs/` (recursive), `worktrees/*/HEAD`, and `caster/gate.log`;
  - the main root's process folder (`docs/process/` by default: plan, briefs, STATUS, DECISIONS), recursive;
  - the user config file;
  - the focused orchestrator's transcript, by its parent directory filtered to that one file name (D5b). The path is the `SessionInfo.transcript` that caster-claude returns; the app watches it but never reads it: reads go through caster-claude (CAP006, §4.8).
- **Debounce**: a change marks the project dirty; a round runs after 300 ms of quiet for the focused project (2 s for others), and at the latest 2 s (10 s) after the first change.
- **Slow refresh**: every 60 s for the focused project and every 5 min for the others, a round runs even without a change (the collector recomputes at least once a minute, `FULL_EVERY`). Quotas: the registry op `quota` (which reads live when the cache is older than `[quota] refresh_secs`, else the cache) once per `[quota] refresh_secs` for the whole app, on the focused project's context.
- **Rounds** call the slot's `Collector::snapshot()` (which computes without storing `snapshot.json`); when the result differs from the last one (ignoring `card.at`), the app emits `projects:changed` and, for the focused project, `status:changed`.
- **No read loops.** The frontend never calls a registry read (`next_actions`, `owner_state`, `budget` …) from a `status:changed` handler unconditionally: it re-reads only when the field that read depends on changed in the new snapshot (for example `next_actions` when `card.integration.head` or the slice stages changed), and at most once per round. The test `app_read_ops_do_not_mark_dirty` (D1b) runs every read command of the allowlist against a watched world and asserts that no project became dirty.
- **Watcher failure** (too many handles, a path that vanished) falls back to polling every 5 s for that project and is reported once as an `app:notice`.

### 3.9 Delivering a message to a session

**What the cockpit does today, and the rule that binds it.** The cockpit (A§14, `crates/caster-cockpit/src/ui/embed.rs`) runs `claude attach <short>` in a pane the owner sees, pastes the sanitised text there after the owner's y/n, and **never writes the Enter**: the owner reads the pasted text in the session's own input and presses Enter. A§1 D8 and R-SEND-01 (hard) say tools send no keypresses and no Enter. The app keeps exactly that model by default.

**Default delivery: hand-off (D5b).** After the native confirm, `send::handoff`:

1. sanitises the text with `caster_claude::attach::sanitize(text, keep_newlines = true)` (D4: the cockpit's `paste_bytes` rules without the bracketed-paste wrapper: control characters removed except tab and line feed, `ESC` removed, carriage returns removed);
2. puts it on the clipboard from Rust (`tauri-plugin-clipboard-manager`, used from Rust only, no webview permission);
3. opens the session with `caster_claude::attach::open_terminal(cli, job_short, cwd)`: a new, visible console window running `claude attach <short>` (`CREATE_NEW_CONSOLE` on Windows; the argv is built by a pure function so tests do not spawn it); if a console for that session opened by the app is still alive, it is brought to the front instead of opening a second one;
4. shows "Copied. Paste it in the session window (Ctrl+V or right click) and press Enter." in the app;
5. watches the session's transcript (through caster-claude's feed, §3.4 `session_feed`) for a user message equal to the text, at most 10 minutes, and records `seen_at` when it appears. Nothing else happens if it never does.

The owner does the paste and the Enter, in the session's own input, as with the cockpit. The app writes no keystroke, no paste and no Enter into any process. Why not a hidden attach that pastes without Enter: the pasted text would sit in an input nobody can see, and killing the attach process afterwards would lose it; a visible window is the only place where "paste, the owner presses Enter" works. Whether a multi-line clipboard paste into `claude attach` in a Windows console stays one prompt is fact VA6; its fallback joins line breaks with spaces before copying, as the cockpit does without bracketed paste.

`open_terminal` is also the "Open in terminal" button (Session header, Needs you sessions), for permission prompts and slash commands. It is always an owner click, never automatic.

**Optional delivery with Enter (D7, only if the owner answers Q-A2 yes).** If the owner decides that the app may press Enter after the native confirm, a later slice D7 adds `caster_claude::attach::deliver(cli, job_short, cwd, text, opts) -> Result<Delivery, CasterError>`:

1. spawn `claude attach <short>` in a ConPTY (portable-pty) with the session's working directory, 120×40, no visible window;
2. feed the PTY output to a vt100 parser on a reader thread; answer the cursor-position query (`ESC[6n`) as the cockpit does;
3. wait until the screen has drawn and the program has turned bracketed paste on (`Embed::drawn` logic, at most 20 s; else fail with `PROVIDER_UNAVAILABLE` "the session's input did not open", nothing pasted);
4. write `paste_bytes(text, bracketed = true, keep_newlines = true)`, wrapped in `ESC[200~ … ESC[201~`;
5. wait until the pasted text's first 40 characters appear on the screen (at most 3 s);
6. write one `\r` (`opts.enter`, which the app sets only after the owner pressed the confirm's button, §4.3);
7. watch the transcript for the user message, at most 30 s, and record `seen_at`;
8. kill the attach process (the background session keeps running).

D7 also amends R-SEND-01's text and A§1 D8 by an owner note citing the owner's answer, adds the `SendRoute::Enter` setting (off by default, switched on in Settings by the owner), and the tests `attach_deliver_waits_for_bracketed_paste` and `attach_deliver_writes_one_cr_only_with_enter`. Until then no code path in caster can write an Enter to a session, and the app ships without `deliver`.

### 3.10 Owner acts from the app

Two things happen on an act, and they are separate:

1. **The act is recorded** in the ledger as an `owner.act` with provenance `{app:{}}` and source `{app: true}`, through the same registry ops as the CLI (`hold`, `go`, `signoff`, `allow-protected`, `ask.answer`), run with the app's context. The ops choose provenance and source from `ctx.surface`: `Surface::Cli` keeps today's `tty` provenance and `cli` source, `Surface::App` writes `app`. The capability check stays the op's own (`Effect::Owner` needs `caps.owner_act`), and the app's context computes it with `Capabilities::compute_desktop` (§4.1). This is the authority: hooks, `next`, the merge and the cockpit read it.
2. **The orchestrator may be told**, when the owner picks the "and tell" button: the app delivers a **nudge**, a fixed line that reports the recorded act, through §3.9. Nudges start with `[app]` so that they never match an owner act form in the UserPromptSubmit hook (A§10.4: go and hold words with an optional reason, `signoff`, `Q<n>:`), which would record the act a second time with `user_prompt` provenance. The test `app_nudge_is_never_an_owner_act` checks every nudge of every act kind, in every locale preset, with `caster_core::owner::match_owner_act`.

| Act | Nudge (en) | Nudge (pt-BR) |
|---|---|---|
| answer | `[app] Q3 answered: b (Exponential backoff, 5 tries)` | `[app] Q3 respondida: b (…)` |
| hold | `[app] hold recorded: <reason>` | `[app] pausa registrada: <motivo>` |
| go | `[app] go recorded` | `[app] retomada registrada` |
| signoff | `[app] gate release-1 signed off` | `[app] gate release-1 aprovado` |
| allow-protected | `[app] protected paths allowed for G2-S6: caster.toml, docs/process/plan.toml` | `[app] caminhos protegidos liberados para G2-S6: …` |

The nudge language follows the project's `owner_language` (en, pt-BR; any other falls back to en). D5a adds one paragraph to the plugin's owner reference (`plugin/skills/caster/references/owner.md`): a prompt that starts with `[app]` reports an owner act already recorded by the app; the orchestrator reads `caster owner state` and continues, and never records it again.

**Protected requests** (D3): `merge stage` appends a ledger event `merge.refused {id, code, paths}` when it refuses with `PROTECTED_PATH_TOUCHED`, before returning the error. `owner.state` gains `protected: [{id, paths, at, code}]`: refusals with no later `allow_protected` act for that ID covering those paths and no `merged` event for the ID. The StatusCard's `owner` gains `protected_waiting: [ID]`, and `needs_owner` counts it.

### 3.11 Settings and files the app writes

| Location | Contents |
|---|---|
| `<data_local_dir>/caster/app/settings.json` | theme, notifications on/off, close to tray, compose drafts per project |
| `<data_local_dir>/caster/app/window.json` | window position, size, maximised, last screen and project |
| `<data_local_dir>/caster/app/webview2/` | the WebView2 user data folder (`WebviewWindowBuilder::data_directory`; the webview runs `incognito`, so it holds no browsing data) |
| `<data_local_dir>/caster/app/app.log` | errors only (op, code, fixed message), never message text, answers or transcript text; rotated at 1 MiB |
| caster's quota cache (`caster_state::paths::quota_dir`: `<data_local_dir>/caster/quota`, or `<ops.root>/.quota`) | the quota readings the registry op `quota` stores on the app's quota tick (§3.8); the CLI's own cache, shared with the CLI and the cockpit, so it stays where they read it and does not move with the app data dir |
| the project's ops dir | owner acts, answers and queue notes, through caster's ops and their locks (A§5) |

Window geometry is saved by the app itself rather than by the window-state plugin, which writes under the Tauri identifier's config dir; this keeps the app inside caster's write locations (A§8.1). D6 adds these rows to A§5.

**The app data dir and its override** (`paths.rs`, D1a). `<data_local_dir>` comes from the `dirs` crate, which on Windows asks the known-folder API and **ignores** the `LOCALAPPDATA` variable, so an emptied or redirected environment does not move it. Every file of the table above (settings, geometry, log, the WebView2 `data_directory`) is therefore placed under one root, `paths::app_data()`, which is `--data-dir <dir>` when given, else `CASTER_APP_DATA` when set, else `<data_local_dir>/caster/app`. Nothing in the app calls `dirs`, Tauri's path resolver or `app_data_dir()` directly (a capability rule, §4.8). `app smoke`, `--dump-ipc` for the screenshots and every test pass `--data-dir` inside their scratch dir, so they never touch the owner's real profile; the smoke report lists every file the app opened for writing (`SmokeReport.written`) and xtask fails when one lies outside the scratch dir.

### 3.12 Launching

- **`caster app [args]`** is an adapter-level command like `caster cockpit` (A§8.2): the `caster` binary finds `caster-app` next to its own executable, then on PATH, and **starts it detached** (it does not wait for the app to end, so the terminal is free), passing the arguments and the environment. Before it returns it runs the **launch handshake** of §4.1. It exits 0 after the spawn, or 4 with "caster-app not found; build it with `cargo xtask app build` or install it with `cargo xtask install --app`".
- **Arguments**: `-C <dir>` (add or focus this project), `--project <id>`, `--user-config <file>`, `--data-dir <dir>` (§3.11), `--hidden` (start in the tray, D6). Dev flags: `--write-ipc <file>`, `--dump-ipc <file> [--feed-from <transcript.jsonl>]` (writes every read command's answer for the screenshots, §6.5), `--smoke <report.json>` (§6.4). `caster app --help` is printed by the `caster` adapter, because a GUI-subsystem binary has no console.
- **Single instance** (tauri-plugin-single-instance, registered first): a second launch passes its arguments to the running app and exits. The plugin is keyed by the app identifier, so with the owner's real app running a smoke run would hand off to it and exit 0 having tested nothing: in `--smoke`, `--dump-ipc` and `--write-ipc` modes the plugin is **not registered**, and those modes also require `--data-dir`. The running app accepts only `--project <id>` and `-C <dir>` from a second launch (focus or add that project, shown read-only until the next start if it is new) and ignores everything else; a second launch never triggers an act.
- **Start menu** (installer, D6): "caster" opens the app on the configured projects.

## 4. Safety

### 4.1 The app is the owner's process

The app may record owner acts and send to sessions only while the **owner check** passes. It is evaluated at start, and again before every act (the environment cannot change, but the version and config can):

- no agent or executor marker in the app's own environment (`CLAUDECODE`, `CASTER_AGENT_SHELL`, `CASTER_SANDBOX`, executor markers: `EnvFacts::agent_markers`);
- no agent host among the app's ancestors (`caster_io::proc::agent_ancestor`, always computed for the app, since it has no TTY to gate it);
- not confined: not in a sandbox, and its working directory not under a configured executor clone (A§7.2);
- the `caster` CLI beside the app or on PATH, when present, has the app's major.minor version; a different version could not read the app's `{app:{}}` provenance (an older ledger reader skips lines it cannot parse), so a hold written by the app would be invisible to its hooks;
- the project's config loaded (not "universal rules only");
- **launch proof**: the app was started either through `caster app`, which passed the full owner check, or by Windows Explorer (Start menu, a shortcut or a double click), as the launch handshake below establishes.

D3 adds this to caster-op as `Capabilities::compute_desktop(env, cwd, user)`: the same as `compute` for every capability, except that `owner_act` requires `EnvFacts.ancestry_checked` (the ancestor walk ran) instead of a TTY on stdin and stdout. `caster_op::desktop_refusal(env, cwd, user) -> Option<String>` gives the banner text. The version and config conditions are the app's own (`owner.rs`).

When the check fails, the app is a read-only viewer: Needs you shows the reason, act buttons are hidden, and every act command refuses with `OWNER_ONLY` and the reason, even if called directly.

**Launch handshake** (D1a for both sides, enforced for acts by D5a; `launch.rs` and `crates/caster/src/app.rs`). The TTY condition that guards the CLI's owner ops cannot apply to a GUI process, so the app asks for proof of how it was started:

- `caster app` first runs the CLI's full owner check (`Capabilities::compute`: TTY on stdin and stdout, no agent marker, no agent ancestor, not confined). It then spawns `caster-app` with a piped stdin and stdout, writes one line `{"launch":"caster","owner":<true|false>,"nonce":"<random>"}`, and **waits** (at most 10 s) for the app's echo of the nonce before it exits 0. While it waits (so the parent pid cannot be reused yet), the app checks that its parent process, by the parent pid Windows reports, is alive and is the `caster` executable found beside `caster-app` or on PATH; only then does it accept `owner`. The launch proof holds when `owner` is true.
- Started by Explorer (no handshake line within 1 s and the parent process is `explorer.exe`), the launch proof holds too: that is the Start menu or a double click.
- Any other start (a shell, a script, a scheduler, `--hidden` from an autostart entry that is not Explorer's) gives a read-only app with the reason "started outside `caster app` and the Start menu".
- Test `app_refuses_acts_without_launch_proof` (D5a) drives the check with fake process facts; `caster_app_handshake_passes_owner_flag` (D1a) covers the launcher side.

Two more layers keep an agent from driving the app:

- **R-OWN-01** (D3): the PreToolUse policy denies agent launches of `caster app`, `caster-app` and `caster-app.exe` by any path, and the indirect forms that name it: `Start-Process`, `start` (`cmd /c start`), `explorer.exe`, `rundll32` and `powershell -Command` lines that mention `caster-app` (an `-EncodedCommand` argument is decoded first), and running a script file whose text names it when the policy can read it (A§10.5). New rows in `fixtures/policy` for each.
- **Native confirms**: every act and send waits for a click in a dialog drawn by Rust, so a script in the webview cannot act (§4.3).

**Residual risk, stated plainly.** These layers stop a script in the webview and an agent that launches the app in the ordinary ways. They do not stop an agent that has a general shell on the owner's desktop session and sets out to defeat them: it could start the exe through a route the policy does not recognise so that Explorer appears as the parent, and then press the native dialog's button with UI Automation or `SendInput`. Nothing inside a user-mode app can tell such synthetic input from the owner's. This is the same exposure as the owner's own terminal and the cockpit, which such an agent could type into; caster's model (A§15) relies on agents running under the PreToolUse policy and without input-injection tools, and the app does not weaken that. The app adds no new way in: no port, no URL scheme, no command-line act, and a second launch never acts (§3.12).

### 4.2 Owner acts and provenance

- Provenance `app` joins `user_prompt`, `tty` and `cockpit_key` (A§6.5, A§10.5): `{"provenance":{"app":{}}}`, source `{"app":true}`. It means "the owner clicked this in the desktop app and confirmed it in a native dialog".
- The act's free text (reason, answer, gate, paths) passes `formats::secrets::guard` before the dialog opens and again in the op (A§6.6, R-SECRET-01).
- Each act is one registry op call; `--plan` is never used; a refused op (for example a gate that is not ready, a question already answered) returns its `CasterError` to the screen and writes nothing.
- `hold_state`, `signed_off`, `allowed_protected` and `attested_private` (caster-core) require a provenance but accept any kind of it, so app acts take effect everywhere at once; D3 adds `hold_state_counts_app_acts` to prove it. A reader built before D3 cannot parse the `app` variant and skips the line (`Ledger::read_from` skips unparsable lines), hence the version condition of §4.1.

### 4.3 Nothing reaches a session without the owner's click

- The only code that delivers to a session is `send.rs`, and every path into it goes through `confirm::ask` first; the dialog is native, opened by Rust and parented to the window. A script in the webview (ours or an injected one) can call `session_send`, but cannot press the dialog's button.
- `trait Confirm { fn ask(&self, req: &ConfirmRequest) -> Choice }` with `enum Choice { ActAndTell, ActOnly, Send, Add, Cancel }`. `NativeConfirm` builds a tauri-plugin-dialog `MessageDialogBuilder` (title, message, `.parent(&window)`, `.buttons(…)`) and calls **`blocking_show_with_result()`** on the blocking pool (the plugin documents both blocking calls as not for the main thread). `blocking_show()` is never used: it returns a `bool` (true for OK or Yes) and would collapse "act and tell" and "act only". Acts use `MessageDialogButtons::YesNoCancelCustom("Answer and tell", "Answer only", "Cancel")` (labels per act), sends `OkCancelCustom("Copy and open session", "Cancel")`, queue notes `OkCancelCustom("Add", "Cancel")`. The result maps by an exhaustive function, `choice_from(kind, MessageDialogResult) -> Choice`: `Yes` or `Custom(<first label>)` is the first button, `No` or `Custom(<second label>)` the second, `Ok` or `Custom(<ok label>)` the confirm of a two-button dialog, and everything else (`Cancel`, a closed dialog, an unknown label) is `Cancel` (which variant Windows returns for custom labels is VA5; the function accepts both).
- `FakeConfirm` answers a scripted `Choice`. Tests per button and per dialog kind: `app_act_cancel_writes_nothing`, `app_act_only_records_and_sends_nothing`, `app_act_and_tell_records_once_and_hands_off_once`, `app_send_cancel_delivers_nothing`, and `confirm_maps_every_dialog_result` over every `MessageDialogResult` variant, including `Custom` with a foreign label.
- No timer, file change, event or notification ever calls `send.rs`; a capability check (§4.8) confines the clipboard write and `attach::open_terminal` (and, with D7, `attach::deliver`) to `src/send.rs` and the "Open in terminal" command.
- Text handed over is sanitised (§3.9): no `ESC`, no carriage return, no control character but tab and line feed. By default the app writes nothing into the session at all: the owner pastes and presses Enter. Only D7, after Q-A2, could write the one `\r`, separately, and only with `opts.enter`.
- The dialog shows the target session's name and short ID and the text; the hand-off goes to that session, resolved again after the click (if the orchestrator changed meanwhile, it is refused, "the orchestrator session changed").

### 4.4 Webview hardening

**Capabilities.** One capability file, `capabilities/main.json`, for the window labelled `main`, local only (no `remote` URLs):

```json
{
  "identifier": "main",
  "description": "The caster window: its own commands and event listening, nothing else.",
  "windows": ["main"],
  "permissions": [
    "core:event:allow-listen",
    "core:event:allow-unlisten",
    "allow-app-info", "allow-projects-list", "allow-focus-project", "allow-project-status", "...one per command of §3.4"
  ]
}
```

- No `core:default` (it would grant app, window, webview, path, image, resources, menu and tray APIs to the webview). No plugin permission at all: dialog, notification, single-instance and clipboard (the hand-off of §3.9) are used from Rust only, and the shell, fs, http, opener, process and updater plugins are not dependencies.
- `AppManifest::commands` makes each app command require its `allow-<command>` permission (the exact identifier form is checked at build, VA2). The test `app_capability_grants_only_app_commands` asserts that the capability's permission list is exactly the two event permissions plus one per entry of `COMMANDS`, and that `COMMANDS` equals the commands in `generate_handler!`.

**`tauri.conf.json`** (the parts that matter):

```json
{
  "productName": "caster",
  "mainBinaryName": "caster-app",
  "identifier": "local.caster.desktop",
  "build": { "frontendDist": "../../app/dist", "devUrl": "http://127.0.0.1:5173" },
  "app": {
    "withGlobalTauri": false,
    "windows": [],
    "security": {
      "csp": {
        "default-src": "'self'", "script-src": "'self'", "style-src": "'self'", "img-src": "'self'",
        "font-src": "'self'", "connect-src": "ipc: http://ipc.localhost", "object-src": "'none'",
        "base-uri": "'none'", "form-action": "'none'", "frame-src": "'none'", "worker-src": "'none'",
        "media-src": "'none'", "manifest-src": "'none'"
      },
      "devCsp": { "...": "the same, plus http://127.0.0.1:5173 and ws://127.0.0.1:5173 for Vite's dev server" },
      "freezePrototype": true,
      "dangerousDisableAssetCspModification": false,
      "assetProtocol": { "enable": false },
      "capabilities": ["main"]
    }
  },
  "bundle": { "targets": ["nsis"], "createUpdaterArtifacts": false,
    "windows": { "nsis": { "installMode": "currentUser" },
                 "webviewInstallMode": { "type": "downloadBootstrapper", "silent": true } } }
}
```

- **CSP**: Tauri appends its own hashes and nonces to the policy for the bundled scripts and styles (Tauri docs, CSP). There is no `unsafe-inline`, no `unsafe-eval`, no remote source. Consequences for the frontend: no inline `<script>`, no `style="…"` attribute in markup (Svelte's `style:` directive sets properties through the CSSOM, which the policy allows; static styles go in classes), no `eval`. The vitest check `app_no_inline_style_attributes` scans every `.svelte` file, `app_csp_is_strict` checks the config, and the smoke report carries every `securitypolicyviolation` event the page saw (verify VA12).
- **The window is created in Rust** (`windows: []`, `window::open_main`, §3.2), so that it can carry: `.data_directory(paths::app_data()/webview2)` (§3.11), `.incognito(true)`, `.devtools(cfg!(debug_assertions))`, `.on_navigation(|url| url is the app's own origin)`, and `.on_new_window(|…| deny)`. A navigation away from the bundled app is impossible even if a link slipped through.
- **No remote content**: the frontend loads only bundled files; Markdown never produces links or images (§4.5); `connect-src` allows only Tauri's IPC.
- **No localhost server and no open port**: assets are served by Tauri's custom protocol inside WebView2 (`http://tauri.localhost` on Windows is a protocol handler, not a socket). Vite's dev server (127.0.0.1:5173) exists only under `cargo xtask app dev` for debug builds, which are never shipped. This holds only because every run or shipped build enables the `custom-protocol` feature (§3.1); without it the exe would try to load `devUrl`. The smoke checks the origin (§6.4); tauri-driver's port exists only while the optional e2e test runs (§6.4).
- **The isolation pattern is not used.** It intercepts IPC messages in a sandboxed iframe and can validate them, which helps when the frontend calls broad APIs such as file paths (Tauri docs). This app's IPC takes no paths, URLs or commands (§3.4), its writes are gated by native dialogs, and an injected script would run in the main frame with the same reach as the app's own code, which isolation does not change. On Windows it also requires inlining scripts because ES modules do not load in the sandboxed iframe, and it adds encryption on every message. Revisit if the app ever loads third-party code or exposes a broad API.
- **The IPC takes no paths** (`app_ipc_takes_no_paths`): a test walks every argument schema in `ipc.json` and fails on a field named like a path, file, dir, url, cmd or glob, or a free string other than the capped texts of §3.4.

### 4.5 Rendering untrusted content

The orchestrator's messages, question texts, review findings and briefs are written by agents and may quote anything. They are rendered as follows:

- Markdown through `markdown-it` with `html: false` (raw HTML is escaped, not rendered), `linkify: false`, the default `validateLink`, and renderer rules that turn links into plain text (`text (url)`) and images into their alt text. Code blocks are plain `<pre><code>` with no highlighting. Tables, lists, emphasis and inline code render.
- The rendered HTML is the only `{@html}` use in the frontend, in one component (`Markdown.svelte`); everything else is text interpolation, which Svelte escapes.
- Plain-text fields (titles, IDs, paths, notices) are never parsed as Markdown.
- `app_markdown_renders_no_html` (vitest) feeds hostile inputs (script tags, `onerror` attributes, `javascript:` links, `<img src=http…>`, `<style>`, an iframe) and asserts the output has no element outside the allowed set and no attribute other than `class`.
- The strict CSP is the second layer: even escaped-HTML mistakes cannot run inline script.

### 4.6 Secrets and logs

- **Secret lint on every text the owner sends or writes**: answers, reasons, queue notes and session messages pass `caster_formats::secrets::guard` before the confirm opens; a hit refuses with `SECRET_DETECTED`, naming only the pattern class (A§6.6). The cockpit lints only its hold reason today; the app lints everything, and D4 makes the shared `paste_bytes` path available for the cockpit to do the same later.
- Error messages reaching the webview pass caster's error redactor (`caster_op::set_error_redactor`, installed by `caster::context`).
- `app.log` holds op names, error codes and fixed messages; never message text, answers, transcript text or environment values.
- The app reads no credential and never opens a file under the Claude home itself; quota and sessions go through caster-claude (R-CRED-01, CAP006).

### 4.7 Notifications and rule R-SEND-01

A§1 D8 says tools never initiate contact and send no notifications, and R-SEND-01 says tools never send anything to the orchestrator **or owner** by themselves. A Windows toast is the app contacting the owner by itself, so notifications need the owner's decision (§9 Q-A1). The design keeps them within the rule's purpose:

- local only (the OS notification centre on the owner's own desktop), never to a session, an agent or the network;
- facts only, from the derived state (§2.9), coalesced and rate-limited, switchable in Settings;
- only `src/notify.rs` may call the notification plugin (capability rule, §4.8), and `app_notifications_are_facts_only` checks that each toast text is built from IDs, counts, gate names and question titles alone.

Until Q-A1 is answered yes, D6 builds them **switched off, with the Settings switch hidden**, so nothing can turn them on before the rule allows it. If the owner allows them, D6 also amends R-SEND-01's text ("… except the desktop app's local notifications to the owner, §4.7 of app.md") and D8 by an owner note. The tray count is a passive display, like the cockpit's screen, and needs no exception.

### 4.8 Rule and capability changes

| Item | Change | Slice |
|---|---|---|
| A§6.5, A§10.5 provenance | add `app` (`{app:{}}`), source `{app: true}` | D3 |
| A§6.5 ledger kinds | add `merge.refused {id, code, paths}` | D3 |
| R-OWN-01 | PreToolUse also denies agent launches of `caster app` and `caster-app`, directly or through `Start-Process`, `start`, `explorer.exe`, `rundll32`, encoded PowerShell or a script naming it (§4.1); new rows in `fixtures/policy` | D3 |
| R-OWN-02 | provenance list adds `app`; enforcement text adds "the desktop app: no agent marker, no agent host among its ancestors, a launch proof (`caster app`'s owner check or Explorer), a native confirm per act"; tests `desktop_owner_check_*` (D3), `app_owner_acts_refused_*`, `app_refuses_acts_without_launch_proof`, `app_act_records_app_provenance` (D5a) | D3 (text), D5a (tests) |
| R-SEND-01 | **text unchanged in v1**: the app's default hand-off (clipboard and a visible terminal after a native confirm) writes no message, keystroke or Enter into any session, so it needs no exception. Tests added: `app_send_cancel_delivers_nothing` (D5b), `app_nudge_is_never_an_owner_act` (D5a). The text changes only on the owner's answers: the Enter exception if Q-A2 is yes (D7), the notification exception if Q-A1 is yes (D6) | D5a, D5b (tests); D6, D7 (conditional text) |
| CAP003, `deny.toml` | unchanged for the root workspace; the app's own `deny.toml` allows tokio only below Tauri crates | D1b |
| CAP004 | `portable-pty` and `vt100` also allowed in caster-claude, file `src/attach.rs` only | D7 only (conditional) |
| CAP006 | the app crate follows it: no reads of the Claude home and no `claude` spawn outside caster-claude | D1b |
| CAP008 and app rules | the app crate: spawn sites listed (`src/version.rs` only; `open_terminal` spawns in caster-claude); `WebviewWindowBuilder` only in `src/window.rs`; `dirs`, Tauri's path resolver and `app_data_dir` only in `src/paths.rs`; the clipboard and `attach::open_terminal` only in `src/send.rs` and the open-terminal command; notifications only in `src/notify.rs` | D1b, D5b, D6 |
| A§2 tiers | `caster-app` tier 4, outside the root workspace | D1b |
| A§5, A§8.1 | the app's files of §3.11 | D6 |
| A§8.2 | row `app [args]`: adapter-level command, starts `caster-app` detached after the launch handshake | D6 |

## 5. Build, packaging and CI

### 5.1 Prerequisites

Once per machine, for building the app only (no other caster binary needs them):

- **Node.js LTS** (22.12 or later; the current LTS is fine). Steps on Windows:
  1. Download the Windows Installer (`.msi`, x64) of the version marked LTS from nodejs.org, or run `winget install OpenJS.NodeJS.LTS`.
  2. Run it with the defaults: install path `C:\Program Files\nodejs\`, "Add to PATH" selected. The "Automatically install the necessary tools" box can stay unchecked: the app needs no native npm modules, and the MSVC build tools are already present for Rust.
  3. Close and reopen every terminal (Git Bash, PowerShell), so the new PATH is read.
  4. Check: `node --version` prints v22.12 or later and `npm --version` prints a version; in Git Bash, `command -v node` prints `/c/Program Files/nodejs/node`. In PowerShell, `npm --version` may fail with "running scripts is disabled on this system": the default execution policy blocks `npm.ps1`. Use `npm.cmd --version` there (or Git Bash); no policy change is needed, and `cargo xtask` is unaffected because it calls `npm.cmd` directly.
  5. Then `cargo xtask app build`.
- **WebView2 runtime**: present on Windows 11 (version 157 on this machine).
- **Tauri CLI 2 for the icons**: `@tauri-apps/cli` 2 is an `app/` devDependency (pinned in `app/package-lock.json`, installed by `npm ci`); D1a ran `npx tauri icon` once on the generic SVG monogram `crates/caster-app/icons/icon.svg` and committed the rendered set, because tauri-build requires `icons/icon.ico` on Windows. Nothing is cargo-installed for the icons. `tauri-cli` 2 (`cargo install tauri-cli --version "^2" --locked`) is needed only for the NSIS installer (§5.7); every other build works without it.
- **Optional**: `tauri-driver` and an `msedgedriver` matching the installed WebView2 for the WebDriver e2e (§6.4).

xtask finds `node` and `npm` on PATH, then in `C:\Program Files\nodejs\` on Windows (calling `npm.cmd` there), and checks the Node version against `engines.node`.

### 5.2 npm

- `app/package.json` pins exact versions; `app/package-lock.json` is committed; installs use `npm ci` only (never `npm install` in xtask). `engines.node = ">=22.12"`.
- `app/.npmrc`: `engine-strict=true`, `ignore-scripts=true` (no dependency lifecycle scripts run; esbuild's platform binary arrives as an optional dependency, verify VA11), `fund=false`, `audit=false`, `update-notifier=false`.
- **Shipped dependencies** (`dependencies`, bundled into `dist/`): `svelte`, `@tauri-apps/api`, `markdown-it`. **Build and test tools** (`devDependencies`): `vite`, `@sveltejs/vite-plugin-svelte`, `typescript`, `svelte-check`, `vitest`, `jsdom`, `@testing-library/svelte`, `@types/markdown-it`, `rollup-plugin-license`, `vite-plugin-singlefile` (the fixture build only). A new dependency is a reviewed change with its licence named.
- Scripts: `build` (vite build to `dist/`), `build:fixture` (§6.5), `check` (svelte-check, which type-checks TypeScript too), `test` (vitest run), `dev` (vite on 127.0.0.1:5173, debug only).
- `node_modules/` and `dist/` are gitignored. `xtask` reruns `npm ci` only when `package-lock.json` changed since the last install (a stamp in `node_modules/.caster-lock-sha`).

### 5.3 How cargo builds the frontend

- **xtask builds the frontend; `build.rs` never runs npm.** A build script that installs packages would reach the network during `cargo build` and rerun unpredictably.
- `crates/caster-app/build.rs` checks that `../../app/dist/index.html` exists and otherwise fails with: "app/dist is missing: run `cargo xtask app build` (it needs Node LTS, see docs/design/app.md §5.1)". It prints `cargo:rerun-if-changed=../../app/dist` and calls `tauri_build::try_build` with `AppManifest::commands(COMMANDS)`, `COMMANDS` coming from `include!("src/command_list.rs")`.
- Tauri embeds `dist/` into the binary at compile time (compressed), so the exe is self-contained, **when the `custom-protocol` feature is on** (§3.1). xtask passes `--features custom-protocol` to every app build except `app dev`; the smoke fails if the page origin is not `http://tauri.localhost`.
- The app always builds into `target/app` (`--target-dir target/app`, or `CARGO_TARGET_DIR` for `cargo tauri`), so it never invalidates the main workspace's fingerprints.

### 5.4 `cargo xtask app`

| Subcommand | Does |
|---|---|
| `app build [--release]` | `npm ci` if needed, `npm run build`, `cargo build --features custom-protocol` of the app, `--write-ipc`, `app gen`, `npm run check` |
| `app gen [--check]` | the TypeScript generator of §3.7; `--check` fails on drift (APP001) |
| `app check` | `app gen --check`, `npm run check`, `npm test`, `cargo fmt --check`, `cargo clippy --all-targets -D warnings` and `cargo test` of the app, the app capability rules, `cargo deny` with the app's config when installed |
| `app gate` | for the commit gate: returns at once when no staged path is under `app/` or `crates/caster-app/`; otherwise runs `app check` without the deny step |
| `app smoke [--measure]` | builds the demo project with `scripts/screenshots-demo.sh` into `build/app/demo/`, runs the release app (with `custom-protocol`) on it with `--smoke --data-dir build/app/demo/app-data`, fails on a bad report (§6.4); `--measure` adds `--measure-tray` and records size and memory (§5.9). Needs an interactive desktop session |
| `app e2e` | the WebDriver smoke of §6.4, when `tauri-driver` and `msedgedriver` are installed |
| `app dev` | Vite's dev server on 127.0.0.1:5173 and the debug app pointed at it (the only build without `custom-protocol`), for frontend work with hot reload |
| `app run` | builds if needed and starts the debug app |

Every subcommand that needs Node fails without it, with the message of §5.5.

### 5.5 Without Node

- `cargo xtask app <anything that needs Node>`: exit 2 with "Node.js not found: the desktop app needs Node LTS at build time (C:\Program Files\nodejs). Install it (docs/design/app.md §5.1), then run `cargo xtask app build`." `app gen --check` needs no Node and still runs.
- `cargo xtask ci`: every app step is reported `skipped: node not installed` and does not fail the run, like the other optional tools (A§18).
- `cargo xtask dist`: the app is reported `skipped: node not installed`; the other binaries ship as before.
- `cargo xtask install`: unchanged (no app); `cargo xtask install --app` fails with the message above.
- The commit gate's `app gate` step: when app paths are staged and Node is missing, it prints the skip reason and passes; the slice acceptance and `xtask ci` remain the authority for app changes.
- Nothing else in caster changes: the workspace, its tests and its binaries never need Node.

### 5.6 `cargo xtask ci` and the commit gate

- **`cargo xtask ci`** gains, after the existing steps: `app-gen` (`app gen --check`, no Node), `app-npm` (`npm ci` when needed), `app-check` (svelte-check), `app-test` (vitest), `app-build` (release build of the frontend and the crate), `app-clippy`, `app-cargo-test`, `app-deny` (when cargo-deny is installed), `app-audit` (`cargo audit -f crates/caster-app/Cargo.lock`, when installed), `app-smoke` (§6.4), `app-e2e` (when tauri-driver is installed). Each Node step is skipped with its reason without Node.
- **The commit gate**: `caster.toml [gate] verify` gains one step, `cargo run -q -p xtask --locked -- app gate`. `caster.toml` is a protected path, so D1b needs the owner's `allow-protected D1b --path caster.toml` (§9 Q-A8).

### 5.7 `cargo xtask dist` and install

- `cargo xtask dist` adds, when Node is present:
  - the frontend release build, then `caster-app.exe` built in release with `--features custom-protocol` (the **portable exe**: one file, WebView2 from the system), copied into `build/dist/caster-<version>-<host target>/` with the other binaries and listed in `sha256sums.txt`;
  - when `cargo tauri` (tauri-cli 2) is installed: `cargo tauri build --bundles nsis` in `crates/caster-app` with `CARGO_TARGET_DIR=target/app`, giving the per-user **NSIS installer** (`caster_<version>_x64-setup.exe`, installs to `%LOCALAPPDATA%` without administrator rights, adds a Start menu entry); copied into the same folder and summed. Without tauri-cli: `skipped: tauri-cli not installed`.
  - the size checks of §5.9 on what it built; over budget fails the dist.
- No upload, no signing, no updater artifacts, no MSI (WiX needs the VBSCRIPT feature and adds nothing here). The bundler may fetch its NSIS toolset on first use (verify VA10); after that, dist runs offline.
- `cargo xtask install --app` builds the app (release, `custom-protocol`) and copies `caster-app.exe` next to the installed `caster.exe`, so `caster app` finds it. Notifications from a portable exe show under a generic identity (Tauri docs: notifications only fully work for installed apps); the installer gives them the app's name and icon (§9 Q-A4).
- Version sync: `xtask manifests` keeps the app's `Cargo.toml` version, `tauri.conf.json` `version` and `app/package.json` `version` equal to the workspace version (D1b).

### 5.8 Dependencies and licensing

- **Rust**: `crates/caster-app/deny.toml` copies the root policy (licence allow list, sources, `wildcards = "deny"`, `[licenses.private] ignore = true`) and changes bans: tokio is allowed only with wrappers `tauri`, `tauri-runtime`, `tauri-runtime-wry`, `tauri-plugin-*` and their direct dependencies that need it; `reqwest`, `hyper`, `curl` and `ureq` outside caster-claude and caster-exec stay banned. A licence that is not in the allow list stops the slice and goes to the owner; it is never added silently.
- Rust dependencies of the app: `tauri` 2 (features `tray-icon`, `image-png`), `tauri-build` 2, `tauri-plugin-single-instance` (D1a), `notify` (D1b), `tauri-plugin-dialog` (D5a), `tauri-plugin-clipboard-manager` (D5b, the hand-off of §3.9), `tauri-plugin-notification` (D6), `sysinfo` (D1a: the parent process for the launch handshake, later `--measure` process-tree discovery; at the root lock's version), Windows-only `windows-sys` (D6: direct private-working-set reads), `serde`, `serde_json`, `schemars`, `chrono`, and caster's crates by path; dev: `tauri` with feature `test`, `insta`, `tempfile`, `caster-testkit`. Every plugin is used from Rust only; none is granted to the webview.
- **JavaScript**: `rollup-plugin-license` writes `dist/THIRD-PARTY.txt` from exactly the modules bundled into `dist/`, and fails the build on a licence outside the same allow list. Dev-only tools are not shipped and are listed for information by `npm ls --omit=dev --all` in `app check`.
- caster's crates are private and carry no licence (A§20 Q1); the app is the same.

### 5.9 Size and memory budget

| Measure | Budget | Checked by |
|---|---|---|
| portable `caster-app.exe` (release with the app's own profile of §3.1: LTO thin, stripped, one codegen unit) | 24 MB or less (the cockpit is 14.6 MB with the same crates; Tauri adds about 5 MB) | `xtask dist`, `app smoke --measure` |
| NSIS installer | 10 MB or less | `xtask dist` |
| `app/dist/` | 400 KB or less on disk; shipped JS 150 KB or less gzipped | `app build` |
| memory, window open, three projects, idle on Needs you | 200 MB or less of private working set for the whole process tree (Rust core 50 MB or less; WebView2 the rest) | `app smoke --measure` (direct Win32 private-working-set reads, summed over the tree and recorded in `build/app/budget.tsv`; the working-set sum is recorded beside it, with shared pages counted once per process) |
| memory, closed to the tray | 60 MB or less of private working set (the webview is destroyed) | `app smoke --measure` (D6): `--measure-tray` closes the window through the same path as Ctrl+W, waits 10 s, samples the tree's private working set, then quits |
| CPU, idle | under 1 % average over a minute | `app smoke --measure` |
| first paint after launch (warm) | 1.5 s or less | smoke report timestamps |

For comparison, an Electron app ships its own Chromium and Node: installers of 80 MB and more and 150 to 300 MB of memory at idle. Over-budget numbers fail `dist`; memory and CPU are reported by `--measure` and fail only when 25 % over, since the machine's load varies.

## 6. Testing

### 6.1 Rust tests against the cockpit's fixtures

- D1a copies the cockpit golden world (`crates/caster-cockpit/tests/frame.rs`, `World`: the demo `caster.toml` with two areas and an owner gate, slices G1-S1 … G2-S1 planned, briefed, merged and pushed, an isolated machine with an empty Claude home and quotas off) into `caster_testkit::worlds::status_demo()`, unchanged; the cockpit's own test keeps its local copy, so no cockpit file changes.
- **Every command has a test** that builds the app state over that world (the impl functions of `reads.rs`, `acts.rs` and `send.rs`, not the Tauri wrappers) and snapshots its JSON with insta (timestamps, temp paths and versions redacted, A§17).
- **Parity** (`app_reads_match_cli_data`): for each read command, the app's output equals the `data` of the same registry op run with a CLI context on the same world (`card.at` aside). `project_status` equals `caster cockpit --json`'s `caster.status/1`.
- **Wiring**: one test per command goes through `tauri::test::mock_builder` and `get_ipc_response`. The mock app is built with `tauri::generate_context!()` on the real `tauri.conf.json` and capabilities, not with `mock_context(noop_assets())`, which carries no generated ACL and would allow every command whatever the capability says. With the real context, the test checks the handler, the argument names and the permission together, and `app_ipc_denies_unlisted_commands` calls a command that is registered but not granted and expects a denial (VA9). If the mock runtime cannot apply the generated ACL, these tests check handler and argument names only, and the permission check rests on `app_capability_grants_only_app_commands` and the smoke.
- **Acts**: with `FakeConfirm` answering each button, and a recording fake for the hand-off (clipboard and terminal): cancel writes and hands off nothing; "act only" writes one `owner.act` with `{app:{}}` and hands off nothing; "act and tell" writes once and hands off one nudge; refused under agent markers, an agent ancestor, a version skew or an invalid config.
- Tests never touch the process environment: they build `EnvFacts::from_vars` (A§2, A§17).

### 6.2 Mandated test names

Each slice writes its names; the ones that prove a rule are added to that rule's `tests` in `methodology/rules.toml` by the slice that writes them, never earlier, because `xtask rules` (RUL001) fails on a mapped name that does not exist yet. The mapping: R-OWN-01 keeps `policy_table_r_own_01` (D3 adds rows); R-OWN-02 gains `desktop_owner_check_*`, `owner_act_app_provenance_roundtrip` (D3), `app_owner_acts_refused_*`, `app_refuses_acts_without_launch_proof` and `app_act_records_app_provenance` (D5a); R-SEND-01 gains `app_nudge_is_never_an_owner_act` (D5a), `app_send_cancel_delivers_nothing` (D5b) and, only after the owner's answers, `app_notifications_are_facts_only` (D6, Q-A1) and `attach_deliver_writes_one_cr_only_with_enter` (D7, Q-A2); R-SECRET-01 gains `app_act_refuses_secrets` (D5a), `app_send_refuses_secrets` and `app_settings_never_persist_secret_drafts` (D5b). D1b teaches `xtask rules` to scan the app's tests: the `#[test]` functions of `crates/caster-app` and the `test(…)`/`it(…)` names of `app/test/`, since neither is in the workspace's `cargo test --list`.

| Slice | Tests |
|---|---|
| D1a | `app_reads_match_cli_data`, `app_ipc_takes_no_paths`, `caster_app_handshake_passes_owner_flag`, `app_data_dir_override_moves_every_file`, `tsgen_covers_every_committed_schema` |
| D1b | `app_capability_grants_only_app_commands`, `app_ipc_denies_unlisted_commands`, `app_csp_is_strict`, `app_no_inline_style_attributes`, `app_read_ops_do_not_mark_dirty`, `app_lock_matches_root_pins`, `ci_app_steps_skip_without_node` |
| D3 | `desktop_owner_check_*`, `owner_act_app_provenance_roundtrip`, `hold_state_counts_app_acts`, `merge_stage_records_refusal`, new rows in `policy_table_r_own_01` |
| D4 | `attach_sanitize_has_no_control_characters`, `open_terminal_argv_is_attach_short`, `session_feed_contract_roundtrip`, `feed_follower_pages_and_deltas` |
| D5a | `app_owner_acts_refused_under_agent_markers`, `app_owner_acts_refused_on_version_skew`, `app_refuses_acts_without_launch_proof`, `app_act_cancel_writes_nothing`, `app_act_only_records_and_sends_nothing`, `app_act_and_tell_records_once_and_hands_off_once`, `app_act_records_app_provenance`, `app_act_refuses_secrets`, `app_nudge_is_never_an_owner_act`, `confirm_maps_every_dialog_result` |
| D5b | `app_send_cancel_delivers_nothing`, `app_send_refuses_secrets`, `app_settings_never_persist_secret_drafts`, `app_markdown_renders_no_html` |
| D6 | `app_notifications_are_facts_only`, `app_second_instance_never_acts`, `app_window_reopens_from_tray` (smoke step) |
| D7 (conditional) | `attach_deliver_waits_for_bracketed_paste`, `attach_deliver_writes_one_cr_only_with_enter` |

The cockpit's tracked names (`fixtures/cockpit-tests.txt`) stay exactly once, in the cockpit; no app or caster-claude test reuses one (BP§1.6).

### 6.3 Frontend tests

- **vitest** in jsdom. `lib/ipc.ts` has a test implementation that answers commands from the Rust insta snapshots (`crates/caster-app/tests/snapshots/*.snap`, the JSON after the insta header), so both sides test against one set of data.
- **Unit**: formatters (durations, percentages, SHAs), the answer text builder, the keyboard map, the Markdown renderer (`app_markdown_renders_no_html`), the inline-style scan (`app_no_inline_style_attributes`).
- **Component** (`@testing-library/svelte`): each screen renders its fixture; Needs you shows options, the default and the hidden acts when `owner.acts` is false; Session folds tool calls and keeps 300 items; the project switcher filters; both themes render.

### 6.4 End-to-end smoke

- **Primary: `caster-app --smoke <report.json>`**, run by `cargo xtask app smoke` (and `app-smoke` in `xtask ci`). xtask builds the README demo project with `scripts/screenshots-demo.sh` into `build/app/demo/` (a real repository driven by the real `caster`, with every home and data dir inside it), then starts the **built release app** (with `custom-protocol`, §3.1) with `--smoke <report> --data-dir build/app/demo/app-data` and an emptied environment (system variables only, HOME, APPDATA, LOCALAPPDATA, `CASTER_CONFIG` and `CLAUDE_CONFIG_DIR` pointing into the demo dir). The environment isolates caster's reads; `--data-dir` isolates the app's own files and the WebView2 profile, which the environment alone would not move (§3.11); in smoke mode the single-instance plugin is not registered, so a running copy of the owner's app cannot swallow the run (§3.12). The app opens its window normally; once the frontend is ready, Rust emits `smoke:run`; the frontend visits every screen, waits for its data, counts its `data-testid` landmarks, collects `window.onerror` and unhandled rejections, and calls `smoke_report`. Rust adds the page origin, the CSP violations the page reported, and every file the app opened for writing. The app writes the report and exits 0 when every screen rendered its landmarks with no error, else 1; a 60 s timeout fails. xtask then also fails when the origin is not `http://tauri.localhost` (a build without `custom-protocol` would show `http://127.0.0.1:5173`), when any CSP violation was reported, or when a written file lies outside `build/app/demo/`. With `--measure-tray` (D6) the smoke then closes the window through the Ctrl+W path, waits 10 s, records the process tree's private working set through direct Win32 reads (and its working-set sum, with shared pages counted once per process), reopens the window through `window::open_main` as the tray menu does, checks that it shows (`app_window_reopens_from_tray`), and quits. `--smoke` never runs an act (it has no confirm to answer) and `smoke_report` refuses outside smoke mode. It needs an interactive desktop session.
- **Optional: WebDriver.** On Windows, `tauri-driver` drives the app through Microsoft Edge Driver (`msedgedriver.exe` on PATH, matching the installed WebView2 version, or the suite hangs; Tauri docs). `app/e2e/smoke.mjs` speaks the W3C WebDriver protocol with Node's built-in `fetch` (no WebDriver library): new session with `tauri:options.application` set to the built exe, click through the rail, assert landmarks, take one screenshot, end the session. `cargo xtask app e2e` runs it when both drivers are installed, else reports `skipped: tauri-driver not installed`. WebView2 updates itself, so the driver version drifts; that is why the self-test above is the primary smoke (verify VA13).

### 6.5 Screenshots for the README

`cargo xtask screenshots` adds `docs/assets/app-*.png` beside the cockpit and CLI images. D2 adds the mechanism and the four images its screens can draw; D5b adds the Session image, because the feed, its contract and the Session screen exist only from D3, D4 and D5b on:

1. Run `caster-app --dump-ipc build/app/fixture-ipc.json --data-dir build/app/fixture-data` against the demo project of §6.4: every read command's real answer. From D5b on, also `--feed-from fixtures/transcripts/orchestrator.jsonl` (the generic fixture transcript D4 adds), which stores a session feed parsed by caster-claude.
2. `npm run build:fixture`: Vite in mode `fixture` swaps `lib/ipc.ts` for an implementation that answers from that JSON, and `vite-plugin-singlefile` inlines everything into `build/app/fixture/index.html` (a single file needs no server and loads over `file://`).
3. Render with headless Edge (the same Chromium as WebView2): `msedge --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 --window-size=1280,800 --screenshot=<png> "file:///…/index.html#/needs?theme=dark"`, once per image: `app-needs.png`, `app-projects.png`, `app-work.png` (dark) and `app-budget-light.png` (light) from D2; `app-session.png` (dark) from D5b. The list lives in `docs/assets/app-shots.json`, so D5b adds an entry rather than code paths. Each must be 200 KB or less (SHOT002).
4. `docs/assets/app-shots.json` records the SHA-256 of the fixture JSON and of the fixture build. PNG bytes vary with Edge versions, so `--check` does not compare pixels: it fails when an image is missing or too large, or when the recorded input hashes differ from a fresh fixture build (SHOT003: "the app screenshots are stale; run `cargo xtask screenshots`").

Without Node or Edge, the app images are reported `skipped` and the rest of `screenshots` runs. If headless Edge cannot screenshot a `file://` page, the fallback is msedgedriver's screenshot endpoint (verify VA14).

## 7. Slices

The work is wave 5 of the build plan, in its §3 format. The rules of BP§1 apply (owner paths, no commits by builders, per-slice target dirs, `--locked`, no `cargo update` except where a slice creates a lock, no slice over 4 hours). Three additions for this wave:

- The app crate has its own `Cargo.toml` and `Cargo.lock`. D1a creates them (the lock seeded from the root lock, §3.1); later D slices may add dependencies to them (named in their owner paths and work), and nobody else touches them. Every app cargo command uses `--manifest-path crates/caster-app/Cargo.toml --target-dir build/<SLICE>/target-app --locked`, and every build that runs the app adds `--features custom-protocol` (§3.1).
- App slices need Node (§5.1). D3 and D4 do not.
- **Generated TypeScript after a contract change.** D3 changes contracts the app reads (`caster.status/1`, `caster.owner.state/1`, the new `caster.session.feed/1`). D1b depends on D3 and regenerates `app/src/lib/gen/`, `crates/caster-app/ipc.json` and the app's insta snapshots as its first work item; every later app slice owns `app/**` and `crates/caster-app/**`, so the app slice in flight always owns the regeneration. No contract slice merges while an app slice that predates it is still open, which the dependencies below guarantee. Any later contract change outside this wave follows the same rule: the next app slice regenerates, and `app gen --check` in its acceptance proves it.

**Why eight slices.** The brief asked for four to six. Honest estimates of the work (a Tauri crate with a hardened window, project slots, a watcher, a TypeScript generator, xtask and CI integration, four read screens, five owner acts, a chat screen, tray, notifications and packaging) come to about 28 agent hours, and BP§1 caps a slice at 4 hours. So the six numbered slices keep their numbers and two of them are split by a letter suffix, as the build plan does for B0a/B0b and I1a/I1b: D1a/D1b and D5a/D5b. A seventh numbered slice, D7, exists only if the owner answers Q-A2 yes.

```
D1a app crate, Projects --> D1b live updates, smoke, CI --> D2 read screens --> D5a owner acts --> D5b Session --> D6 tray, packaging
                                ^                                                ^    ^                                      |
D3 core owner surface ----------+------------------------------------------------+    |                                      v
   \--> D4 caster-claude: sanitize, open_terminal, feed ------------------------------+                      D7 Enter after the confirm
                                                                                                             (only if Q-A2 = yes)
```

- D1a and D3 start together (no shared crate or file). D4 starts when D3 is merged and runs alongside D1b and D2 (no shared crate).
- Every slice that owns `crates/caster-app/**` or `app/**` runs alone in that crate: D1a, D1b, D2, D5a, D5b, D6 (and D7) are sequential (BP§1.3).
- Critical path: D1a 4 h, D1b 3.5 h, D2 3.5 h, D5a 3.5 h, D5b 3.5 h, D6 4 h: about 22 agent hours. Total about 28 hours (D3 3.5 h and D4 2.5 h run beside the path), plus 2.5 h for D7 if it runs.

#### D1a. App crate and the Projects screen: read-only status of every project
- **Owner paths:**
  - `crates/caster-app/**` (new), including its own `Cargo.toml` (with the `custom-protocol` feature and the release profile of §3.1) and `Cargo.lock` (seeded from the root lock)
  - `app/**` (new)
  - `xtask/src/app.rs` and `xtask/src/tsgen.rs` (new); in `xtask/src/main.rs` the `app` subcommand only
  - `crates/caster/src/app.rs` (new), the `app` arm of `crates/caster/src/main.rs` and its re-export in `crates/caster/src/lib.rs`
  - `crates/caster-testkit/src/worlds.rs` (new) and its `pub mod` line
  - root `Cargo.toml`: the `exclude = ["crates/caster-app"]` line only; `.gitignore`: the app lines only (`app/node_modules/`, `app/dist/`, `crates/caster-app/gen/`)
- **Depends:** no slice (runs alongside D3). Node installed (§5.1); the one-time icon generation uses the `@tauri-apps/cli` 2 devDependency (§5.1). The README and screenshot work in flight on 2026-11-15 committed first (it edits `xtask/src/main.rs`).
- **Sections:** app.md §1, §2.1, §2.3, §2.10 to §2.12, §3.1 to §3.4 (D1a rows), §3.5 to §3.7, §3.8 (rounds and slow refresh only), §3.11, §3.12, §4.1 (launch handshake; markers and ancestors shown), §4.4, §5.1 to §5.5, §6.1, §6.3.
- **Work:**
  - The Tauri 2 crate: `Cargo.toml` per §3.1, `tauri.conf.json`, `capabilities/main.json`, `build.rs` (dist check, `AppManifest::commands`), `window.rs` with the window built in Rust and hardened per §4.4, `paths.rs` with `--data-dir` and `CASTER_APP_DATA` (§3.11), single instance (not registered in the dev modes), theme, geometry and settings files; icons drawn as a generic SVG monogram, rendered once with `npx tauri icon` and committed.
  - Commands `app_info`, `projects_list`, `focus_project`, `project_status`, `project_refresh`, `settings_get`, `settings_set` (without drafts); events `projects:changed`, `status:changed`, `app:notice`.
  - Project slots and the worker (§3.3), rounds with the slow refresh of §3.8 and F5 (file watching comes in D1b), the quota tick. The owner check is computed and shown (markers, ancestors, launch handshake); no command writes anything.
  - The frontend: the frame of §2.1, Projects with the project overview (§2.3), the project switcher, themes, the shortcuts that apply, the empty and error states; `lib/ipc.ts` with real, test and fixture implementations.
  - `--write-ipc`, `--dump-ipc`, `ipc.json`, the TypeScript generator, the generated `app/src/lib/gen/`.
  - `xtask app build|gen|run` (§5.4), each failing with the message of §5.5 without Node.
  - `caster app` with the launch handshake (detached start; exit 4 when not found), with a test like the cockpit's `cockpit_is_found_beside_the_executable_before_path` and `caster_app_handshake_passes_owner_flag`.
  - `caster_testkit::worlds::status_demo()`; the Rust tests of §6.1 for D1a's commands and the D1a names of §6.2; vitest for the Projects screen.
- **Acceptance:**
  - `cargo run -p xtask --locked -- app build` exits 0
  - `CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1a/target-app --locked`, including every D1a name of §6.2
  - `cargo clippy --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1a/target-app --all-targets --locked -- -D warnings`
  - `cargo fmt --manifest-path crates/caster-app/Cargo.toml -- --check`
  - `npm --prefix app run check` and `npm --prefix app test`
  - `cargo run -p xtask --locked -- app gen --check`
  - the built app run as `caster-app --dump-ipc build/D1a/ipc.json --data-dir build/D1a/app-data -C .` exits 0 and the file holds a `caster.status/1` for this repository (no window opens in this mode)
  - `cargo test -p caster -p xtask -p caster-testkit --locked` (the launcher tests, `tsgen_covers_every_committed_schema`)
  - `cargo clippy -p caster -p xtask -p caster-testkit --all-targets --locked -- -D warnings`
  - `cargo run -p xtask --locked -- capabilities` and `-- check`
  - `git diff --exit-code -- Cargo.lock` (the root lock gains nothing, so no tokio)
  - by hand, recorded in the report: `caster app` from a terminal opens the window on the configured projects
- **Model:** opus, xhigh. **Estimate:** 4 h.

#### D1b. Live updates, smoke, CI and the app's rules
- **Owner paths:** `crates/caster-app/**`, including its `Cargo.toml` and `Cargo.lock` to add `notify` only; `app/**`; `xtask/src/app.rs`; in `xtask/src/capabilities.rs` the app member rules; in `xtask/src/ci.rs` the app steps; in `xtask/src/manifests.rs` the app version sync; in `xtask/src/rules.rs` the scan of the app's test names (§6.2); in `docs/design/architecture.md` the §2 addition only (the app crate outside the root workspace, tier 4); `caster.toml`: the `app gate` step only, with the owner's `allow-protected D1b --path caster.toml` (§9 Q-A8)
- **Depends:** D1a and D3.
- **Sections:** app.md §3.3 (shared session cache), §3.8, §4.4, §4.8 (D1b rows), §5.4 to §5.6, §5.8, §6.2, §6.4.
- **Work:**
  - First: regenerate `ipc.json`, `app/src/lib/gen/` and the app's insta snapshots on D3's schemas; `protected_waiting` appears in the overview's owner summary.
  - The watcher with its exclusions and debounce, the shared caching session source, the polling fallback (§3.3, §3.8); `app_read_ops_do_not_mark_dirty`.
  - `--smoke` with `smoke:run`, `smoke_report`, the origin, CSP-violation and written-file checks (§6.4); `xtask app smoke`.
  - `xtask app check|gate|dev`, the `xtask ci` app steps with their skip reasons, `cargo deny` with the app's config, the app capability rules of §4.8, the rules scan, the version sync, `app_lock_matches_root_pins`.
  - The D1b tests of §6.2 (capability, ACL denial, CSP, inline styles).
- **Acceptance:**
  - `CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D1b/target-app --locked`, including every D1b name of §6.2
  - the clippy and fmt lines of D1a for the app crate
  - `npm --prefix app run check` and `npm --prefix app test`
  - `cargo run -p xtask --locked -- app gen --check`
  - `cargo run -p xtask --locked -- app smoke` exits 0 (interactive desktop session required), and its report lists the Projects screen with at least one card for the demo project, origin `http://tauri.localhost`, no CSP violation, and no written file outside `build/app/demo/`
  - `cargo test -p xtask --locked` (including `ci_app_steps_skip_without_node`) and `cargo clippy -p xtask --all-targets --locked -- -D warnings`
  - `cargo run -p xtask --locked -- capabilities`, `-- rules` and `-- check`
  - `cargo deny --manifest-path crates/caster-app/Cargo.toml check` when cargo-deny is installed
  - `git diff --exit-code -- Cargo.lock`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### D2. Read screens: Needs you, Work map, Budget, Decisions and queue; app screenshots
- **Owner paths:** `crates/caster-app/**` except `Cargo.toml` and `Cargo.lock`; `app/**`; in `xtask/src/screenshots.rs` the app images only; `docs/assets/app-needs.png`, `app-projects.png`, `app-work.png`, `app-budget-light.png` and `docs/assets/app-shots.json` (new)
- **Depends:** D1b; and the README and screenshot work in flight on 2026-11-15 committed first (it owns `xtask/src/screenshots.rs` and `docs/assets/` until then).
- **Sections:** app.md §2.2 (read-only: no act buttons yet), §2.5, §2.6, §2.7 (read-only), §3.4 (D2 rows), §3.8 (no read loops), §6.1, §6.3, §6.5 (D2 images).
- **Work:**
  - Commands `owner_state`, `questions`, `slice_show`, `slice_explain`, `review_show`, `budget`, `quota`, `decisions`, `queue_show`, `next_actions`, each through the read allowlist, with tests and snapshots; the frontend re-reads them only on relevant changes (§3.8).
  - Screens Needs you (the items of §2.2 shown, without act buttons; protected requests rendered from `owner.state`), Work map with the drawer, Budget with gauges and the SVG history chart, Decisions and queue (read-only). Component tests for each.
  - The fixture build and the app part of `cargo xtask screenshots` (§6.5) for the four D2 images, committed, with `app-shots.json`.
- **Acceptance:**
  - `CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D2/target-app --locked`
  - the clippy and fmt lines of D1a for the app crate
  - `npm --prefix app run check` and `npm --prefix app test`
  - `cargo run -p xtask --locked -- app gen --check`
  - `cargo run -p xtask --locked -- app smoke` exits 0 with every D2 screen in the report
  - `cargo run -p xtask --locked -- screenshots --check` (the four app images present, 200 KB or less, inputs current)
  - `cargo clippy -p xtask --all-targets --locked -- -D warnings` and `cargo test -p xtask --locked`
- **Model:** opus, high. **Estimate:** 3.5 h.

#### D3. Owner surface in the core crates
- **Owner paths:** `crates/caster-contracts/**`, `crates/caster-op/**`, `crates/caster-state/**`, `crates/caster-merge/**`, `crates/caster-policy/**`, `fixtures/policy/**` (R-OWN-01 rows), `methodology/rules.toml` and the files it generates (`methodology/14-safety.md`, the generated rules blocks), `schemas/v1/**`, `docs/src/reference/**` (regenerated), and in `docs/design/architecture.md` additions to §6.5, §10.5 and §15 only
- **Depends:** none (runs alongside D1a); the AGENTS.md work in flight on 2026-11-15 committed first (the rules blocks are generated into it).
- **Sections:** app.md §3.10, §4.1, §4.2, §4.8 (D3 rows); A§6.5, A§7.2, A§10.5, A§15.
- **Work:**
  - contracts: `Provenance::App(AppProvenance {})` (`{app:{}}`); `Source.app: Option<bool>` and `Source::app()`; event `merge.refused` (`MergeRefused {id, code, paths}`); `OwnerState.protected: Vec<ProtectedRequest {id, paths, at, code}>`; `OwnerSummary.protected_waiting: Vec<String>`; the session feed contract `caster.session.feed/1` (`SessionFeed {session: FeedSession {short_id, name, state, live, busy, needs, model, context}, items: [FeedItem {seq, when, kind, text}], recap, truncated}`, `FeedKind` = you, said, tool, notice, turn_end, error) in `schemas()`; all additive and built to grow (A§7).
  - caster-op: `Surface {Cli (default), App}` and `Ctx.surface`; `EnvFacts.ancestry_checked`; `Capabilities::compute_desktop` and `desktop_refusal` (§4.1).
  - caster-state: `record_act` and `ask_answer` take provenance and source from `ctx.surface`; `owner_state` computes `protected`; the card fills `protected_waiting` and counts it in `needs_owner`, staying within `card_under_1500_chars`.
  - caster-merge: `merge stage` appends `merge.refused` on `PROTECTED_PATH_TOUCHED`, under the ops lock, before returning the error.
  - caster-policy: R-OWN-01 denies agent launches of `caster app`, `caster-app` and `caster-app.exe` by any path, and the indirect forms of §4.1; at least 6 deny and 3 allow rows.
  - rules.toml and A§15: the R-OWN-01 and R-OWN-02 text of §4.8 (R-SEND-01's text stays unchanged) and D3's own test names in their `tests` (§6.2; D5a, D5b and D6 add theirs); A§6.5 and A§10.5 gain `app` and `merge.refused`.
  - Tests: `owner_act_app_provenance_roundtrip` in caster-contracts, `desktop_owner_check_*` in caster-op, `hold_state_counts_app_acts` and the `protected` derivation in caster-state's tests, `merge_stage_records_refusal` in caster-merge, the R-OWN-01 rows under `fixtures/policy/`.
  - `cargo xtask schemas` and `cargo xtask reference` regenerated. D3 does not touch the app's generated files: D1b regenerates them (§7, third rule).
- **Acceptance:**
  - `cargo build --workspace --locked`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `CI=true cargo test --workspace --locked --features caster-claude/canary-endpoint,caster-exec/canary-endpoint`, including `desktop_owner_check_*`, `owner_act_app_provenance_roundtrip`, `hold_state_counts_app_acts`, `merge_stage_records_refusal`, `policy_table_r_own_01`, `card_under_1500_chars`, `owner_ops_refuse_agent_env`
  - `cargo run -p xtask --locked -- schemas`, then `git diff --exit-code -- schemas/` against the slice's own regenerated files (no drift left)
  - `cargo run -p xtask --locked -- reference --check` and `-- check` (rules mapped to tests)
  - `cargo fmt --all -- --check`
- **Model:** opus, xhigh. **Estimate:** 3.5 h.

#### D4. Text hand-off helpers and the conversation feed in caster-claude
- **Owner paths:** `crates/caster-claude/**` except `Cargo.toml` (no new dependency); in `crates/caster-cockpit/src/ui/embed.rs` only `paste_bytes`, which becomes a call to caster-claude's; `fixtures/transcripts/orchestrator.jsonl` (new, generic content)
- **Depends:** D3 (the feed contract).
- **Sections:** app.md §3.9 (default delivery), §4.3, §4.6; A§2 (only caster-claude spawns `claude`), A§7.7, A§14.
- **Work:**
  - `attach.rs`: `sanitize(text, keep_newlines)` and `paste_bytes(text, bracketed, keep_newlines)` (the cockpit's rules); `open_terminal(cli, job_short, cwd)` (a new console on Windows with `CREATE_NEW_CONSOLE` from std; the argv built by a pure function so tests do not spawn it); no PTY code.
  - `feed.rs`: `FeedFollower` over `TranscriptReader`, producing `caster.session.feed/1` with stable `seq` numbers, deltas after a `seq`, and older pages before one; `fixtures/transcripts/orchestrator.jsonl` (an invented, generic orchestrator conversation: owner messages, answers with Markdown, tool calls, a notice, a turn end).
  - The cockpit's `embed::paste_bytes` delegates to `caster_claude::attach::paste_bytes(s, bracketed, false)`; its tracked test `a_paste_carries_no_control_characters` stays in the cockpit and passes unchanged.
- **Acceptance:**
  - `CI=true cargo test -p caster-claude --locked --features caster-claude/canary-endpoint`, including every D4 name of §6.2
  - `CI=true cargo test -p caster-cockpit --locked` (the 77 tracked names pass, each once)
  - `cargo clippy -p caster-claude -p caster-cockpit --all-targets --locked -- -D warnings`, `cargo fmt -p caster-claude -p caster-cockpit -- --check`
  - `cargo run -p xtask --locked -- capabilities`
  - `git diff --exit-code -- Cargo.lock`
- **Model:** opus, high. **Estimate:** 2.5 h.

#### D5a. Owner acts from the app
- **Owner paths:** `crates/caster-app/**`, including its `Cargo.toml` and `Cargo.lock` to add `tauri-plugin-dialog` and `tauri-plugin-clipboard-manager`; `app/**`; `plugin/skills/caster/references/owner.md` (the `[app]` paragraph); in `methodology/rules.toml` the `tests` of R-OWN-02, R-SEND-01 and R-SECRET-01 only (§6.2), and `methodology/14-safety.md` as `xtask rules` regenerates it
- **Depends:** D2, D3, D4.
- **Sections:** app.md §2.2 (acts), §2.7 (queue note), §2.8, §3.4 (D5a rows), §3.9 (hand-off), §3.10, §4.1 to §4.3, §4.6.
- **Work:**
  - `confirm.rs` (native with `blocking_show_with_result`, fake, `choice_from`), `owner.rs` on `compute_desktop` plus the version, config and launch-proof conditions, `version.rs`, `acts.rs` (hold, go, signoff, answer, allow-protected, queue note) with the app surface, the nudge texts in en and pt-BR, `send.rs` with `handoff` and `tell` (clipboard from Rust, `attach::open_terminal`), `owner:changed`.
  - Commands `act_hold`, `act_go`, `act_signoff`, `act_answer`, `act_allow_protected`, `queue_note`.
  - Frontend: the act buttons and keys of Needs you, the queue note box, the owner-acts banner.
  - The owner reference paragraph on `[app]` nudges.
  - The tests of §6.1 (acts) and the D5a row of §6.2.
- **Acceptance:**
  - `CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D5a/target-app --locked`, including every D5a name of §6.2
  - the clippy and fmt lines of D1a for the app crate
  - `npm --prefix app run check` and `npm --prefix app test`
  - `cargo run -p xtask --locked -- app gen --check` and `-- app smoke`
  - `cargo run -p xtask --locked -- capabilities` (clipboard and terminal confinement), `-- rules` and `-- budgets` (the owner reference stays within its token budget)
  - by hand, with the owner present (VA5): in a scratch project, answer a question with each of the three buttons and see the act recorded once with provenance `app` (or not at all on Cancel), and, for "Answer and tell", the nudge on the clipboard and the session's terminal open
- **Model:** opus, xhigh. **Estimate:** 3.5 h.

#### D5b. The Session screen
- **Owner paths:** `crates/caster-app/**` except `Cargo.toml` and `Cargo.lock`; `app/**`; in `xtask/src/screenshots.rs` the app images only; `docs/assets/app-session.png` (new) and its entry in `docs/assets/app-shots.json`; in `methodology/rules.toml` the `tests` of R-SEND-01 and R-SECRET-01 only, and `methodology/14-safety.md` as `xtask rules` regenerates it
- **Depends:** D5a.
- **Sections:** app.md §2.4, §2.8 (send), §3.4 (D5b rows), §3.5 (`feed:appended`), §3.8 (transcript watch), §3.9, §4.3, §4.5, §6.5 (the Session image).
- **Work:**
  - `feed.rs` over `caster_claude::feed::FeedFollower`, the transcript watch, the `feed:appended` event; commands `session_feed`, `session_send` (hand-off, `seen_at` from the feed), `session_open_terminal`.
  - Drafts in `settings_set` with the caps and the Rust-side secret guard (§3.4).
  - Frontend: the Session screen (chat, `Markdown.svelte` with the rules of §4.5, folding, paging, compose with drafts and the owner-act hint).
  - `--feed-from` in `--dump-ipc`, the `app-session.png` screenshot and its `app-shots.json` entry.
  - The D5b tests of §6.2; vitest for Markdown and the Session screen.
- **Acceptance:**
  - `CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D5b/target-app --locked`, including every D5b name of §6.2
  - the clippy and fmt lines of D1a for the app crate
  - `npm --prefix app run check` and `npm --prefix app test` (including `app_markdown_renders_no_html`)
  - `cargo run -p xtask --locked -- app gen --check` and `-- app smoke` (the Session screen in the report)
  - `cargo run -p xtask --locked -- screenshots --check` (all five app images)
  - `cargo run -p xtask --locked -- capabilities` and `-- rules`
  - by hand, with the owner present (VA6): send a two-line message to a scratch session through the hand-off and see it arrive as one prompt after the owner pastes and presses Enter
- **Model:** opus, high. **Estimate:** 3.5 h.

#### D6. Tray, notifications, packaging and the guide
- **Owner paths:** `crates/caster-app/**`, including its `Cargo.toml` and `Cargo.lock` to add `tauri-plugin-notification`; `app/**` (Settings); `xtask/src/dist.rs`, `xtask/src/install.rs`, `xtask/src/app.rs`; `docs/src/guides/app.md` (new) and its line in `docs/src/SUMMARY.md`; in `docs/design/architecture.md` the A§5, A§8.1 and A§8.2 additions only; `CHANGELOG.md` (one entry); only if the owner allows notifications (Q-A1): the R-SEND-01 text and test in `methodology/rules.toml` (with `methodology/14-safety.md` regenerated) and A§15, and an owner note for A§1 D8
- **Depends:** D5b.
- **Sections:** app.md §2.9, §3.2 (webview lifecycle, window creation off the handler), §3.11, §3.12 (`--hidden`, Start menu), §4.7, §5.7, §5.9, §6.4 (`--measure-tray`).
- **Work:**
  - Tray with the drawn count (a built-in bitmap digit font, no font crate), tooltip and menu; the taskbar overlay (VA3); close to tray destroying the window; reopening through `window::open_main` from every handler (§3.2); `--hidden`; exit only from Quit.
  - Notifications in `src/notify.rs` per §2.9, off and with the switch hidden until Q-A1 is answered yes; the Settings screen (theme, notifications when allowed, close to tray).
  - `xtask dist` (portable exe, NSIS installer when tauri-cli is present, sizes), `xtask install --app`, `app smoke --measure` with `--measure-tray` and the budget of §5.9 recorded.
  - The owner guide `docs/src/guides/app.md` (install, launch, screens, keys, what the app never does, the residual risk of §4.1), the architecture rows of §4.8 (D6), the CHANGELOG entry.
- **Acceptance:**
  - `CI=true cargo test --manifest-path crates/caster-app/Cargo.toml --target-dir build/D6/target-app --locked`, including `app_notifications_are_facts_only` and `app_second_instance_never_acts`
  - the clippy and fmt lines of D1a for the app crate; `npm --prefix app run check` and `npm --prefix app test`
  - `cargo run -p xtask --locked -- app smoke --measure` (interactive desktop session): within the budgets of §5.9 with the window open and closed to the tray, and `app_window_reopens_from_tray` passed
  - `cargo run -p xtask --locked -- dist`: `build/dist/…/caster-app.exe` (and the NSIS installer when tauri-cli is installed) present, listed in `sha256sums.txt`, within the size budgets
  - `cargo test -p xtask --locked`, `cargo clippy -p xtask --all-targets --locked -- -D warnings`
  - `mdbook build docs` when mdbook is installed
- **Model:** opus, high. **Estimate:** 4 h.

#### D7. Send with Enter after the confirm (only if the owner answers Q-A2 yes)
- **Owner paths:** `crates/caster-claude/src/attach.rs`, `crates/caster-claude/Cargo.toml` (the workspace dependencies `portable-pty` and `vt100`, already in the root lock through the cockpit) and a PTY test shim under `crates/caster-claude/examples/`; `crates/caster-app/**` except `Cargo.toml` and `Cargo.lock`; `app/**` (the Settings switch); in `xtask/src/capabilities.rs` the CAP004 entry for caster-claude `src/attach.rs`; the R-SEND-01 text and tests in `methodology/rules.toml` (with `methodology/14-safety.md` regenerated), A§15, and an owner note for A§1 D8 citing the owner's answer
- **Depends:** D6, and the owner's recorded answer to Q-A2.
- **Sections:** app.md §3.9 (optional delivery), §4.3.
- **Work:** `attach::deliver` with the steps of §3.9 and `DeliverOpts {enter, wait_drawn, wait_seen}`; the shim (draws a prompt, turns bracketed paste on, records the bytes it receives); `SendRoute::Enter` in Settings, off by default, switched on by the owner; `send.rs` calls `deliver` only on that route and only after the confirm; the rule texts.
- **Acceptance:**
  - `CI=true cargo test -p caster-claude --locked --features caster-claude/canary-endpoint`, including the D7 names of §6.2
  - the app crate's test, clippy and fmt lines
  - `cargo run -p xtask --locked -- capabilities` and `-- rules`
  - `git diff --exit-code -- Cargo.lock`
  - by hand with the owner's go (VA15): a background session receives the text as one prompt after one confirm, with no console window flashing
- **Model:** opus, high. **Estimate:** 2.5 h.

## 8. Verify at build

Each fact is checked by the slice that relies on it and recorded in `fixtures/claude-code-facts/<SLICE>.toml` for Claude Code facts, or in the slice report for Tauri and Windows facts.

| ID | Fact | Slice | Method | Fallback |
|---|---|---|---|---|
| VA1 | Tauri's macros (`generate_context!`, `generate_handler!`, `#[tauri::command]`) compile with unsafe denied; D6's direct Win32 memory sampler has the app's only scoped unsafe allowance | D1a, D6 | build and `xtask capabilities` | `deny(unsafe_code)` at crate level with a scoped `allow` on `src/smoke.rs`'s memory read only; the app capability rule fails on unsafe anywhere else |
| VA2 | the permission identifier `AppManifest::commands` generates for a command (`allow-<command>` with dashes) | D1a | build: the generated `gen/schemas` | use the identifiers the schema shows; the capability test reads them from there |
| VA3 | `set_overlay_icon` on Windows (added in Tauri 2.2) and its Rust signature | D6 | docs.rs and build | tray count only |
| VA4 | toasts from the portable exe and from the installed app, and whether clicking one starts or focuses the app through single instance | D6 | by hand | toasts without a click action; the installer recommended for notifications |
| VA5 | `MessageDialogBuilder::blocking_show_with_result` from the blocking pool with `YesNoCancelCustom` and `OkCancelCustom` on Windows: whether a custom-labelled button comes back as `Yes`/`No`/`Ok` or as `Custom(label)` (`choice_from` accepts both), and which button has the default focus | D5a | build, `confirm_maps_every_dialog_result`, and by hand | two-button dialogs (act and tell, then a second dialog for act only); if the default focus is the act button, the dialog title says so |
| VA6 | a multi-line text pasted (Ctrl+V or right click) into `claude attach <short>` in a console window opened by a GUI process with `CREATE_NEW_CONSOLE` arrives as one prompt when the owner presses Enter | D5b | by hand, with the owner present | the hand-off joins line breaks with spaces before copying, as the cockpit does without bracketed paste |
| VA7 | `on_navigation` and `on_new_window` stop every navigation away from the app | D1a | test with a crafted link in a fixture | the Markdown renderer emits no anchors at all (already the design) |
| VA8 | `data_directory(paths::app_data()/webview2)` places the WebView2 profile there, also under `--data-dir` | D1a | `app_data_dir_override_moves_every_file`, and the smoke's written-file list | document Tauri's default location in A§5 and point `WEBVIEW2_USER_DATA_FOLDER` at the same dir in smoke runs |
| VA9 | `tauri::test::mock_builder` with `generate_context!()` applies the generated ACL, so a granted command answers through `get_ipc_response` and an ungranted one is denied | D1b | `app_ipc_denies_unlisted_commands` | test handler and argument names only; the permission check rests on `app_capability_grants_only_app_commands` and the smoke |
| VA10 | the bundler fetches its NSIS toolset on first use and runs offline afterwards | D6 | first `xtask dist` | portable exe only; NSIS installed by hand |
| VA11 | `npm ci` with `ignore-scripts=true` gives a working Vite and esbuild | D1a | build | `npm rebuild esbuild` after `npm ci` in xtask |
| VA12 | Svelte 5 output and Tauri's injected nonces work under the CSP of §4.4 with no `unsafe-inline` | D1b | smoke (no CSP violation in the report: the frontend listens for `securitypolicyviolation`) | move any offending style to a class; never relax the CSP |
| VA13 | tauri-driver with WebView2 157 and the matching msedgedriver | D1b or later | by hand when installed | the `--smoke` self-test (primary anyway) |
| VA14 | headless Edge `--screenshot` of the single-file fixture build over `file://` | D2 | by hand | msedgedriver's screenshot endpoint, or capturing in `--smoke` mode |
| VA15 | (D7 only) `claude attach` in a hidden ConPTY started by a GUI process accepts a bracketed paste and one CR as the owner's prompt in the background session, with no console window flashing | D7 | live, with the owner's go | D7 is dropped; the hand-off stays the only delivery |
| VA16 | a release build with `--features custom-protocol` loads the embedded `dist/` from `http://tauri.localhost`, and one without the feature loads `devUrl` | D1a (by hand), D1b (smoke) | the smoke's origin check | none needed: the check is the guard; `xtask` refuses to build a release without the feature |
| VA17 | the parent process of an app started from the Start menu or a double click is `explorer.exe`, and of one started by `caster app` is `caster.exe` while it waits for the handshake echo | D1a | by hand, recorded | Explorer-started apps are read-only until the owner restarts through `caster app`; the banner says so |

## 9. Owner questions

| Q | Question | Recommended | Default until answered |
|---|---|---|---|
| Q-A1 | May the app show Windows notifications? They are local, facts only, rate-limited and switchable, but they are the app contacting the owner by itself, which A§1 D8 and R-SEND-01 forbid today (§4.7). | Yes, on by default | built, switched off, the switch hidden; R-SEND-01 unchanged |
| Q-A2 | Should the app press Enter for the owner after the native confirm (D7: a hidden attach pastes and submits; needs an exception to the hard rule R-SEND-01 and to A§1 D8), or keep the hand-off: the text on the clipboard and the session opened in a terminal, where the owner pastes and presses Enter (the cockpit's model, one more keystroke)? | Keep the hand-off for v1; revisit after a few weeks of use | the hand-off; D7 is not built; R-SEND-01 unchanged |
| Q-A3 | When an owner act is confirmed, should "act and tell the orchestrator" be the first button? | Yes | yes |
| Q-A4 | Distribution: the per-user NSIS installer (needed for notifications with the app's own name, a Start menu entry) and the portable exe, or the portable exe only? | Both | both when tauri-cli is installed, else portable only |
| Q-A5 | UI language: English (as the cockpit and the docs), with nudges in the project's language? | English | English |
| Q-A6 | Start the app with Windows (in the tray)? An autostart entry is normally started by Explorer, so it would pass the launch proof (§4.1). | No | no |
| Q-A7 | Closing the window: keep running in the tray (notifications and the count keep working), or quit? | Tray | tray (D6); before D6, closing quits |
| Q-A8 | Add the `app gate` step to the protected `caster.toml` `[gate] verify` (it does nothing unless app files are staged, and skips without Node)? Needs `allow-protected D1b --path caster.toml`. | Yes | D1b leaves `caster.toml` alone and reports the step under Open |
| Q-A9 | Start an orchestrator (`caster up`, an owner act) from the app? | Later, not in v1 | not in v1 |
| Q-A10 | An app started from the Start menu or by a double click may record owner acts (launch proof by Explorer, §4.1). Accept that, or require `caster app` from a terminal for acts (the Start menu app then only views)? | Accept | accept |
