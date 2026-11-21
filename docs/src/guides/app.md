# The desktop app

The desktop app is the owner's surface in a window. It opens on a launcher with your caster projects; open one, and the window shows what needs you in it, where each slice stands, the budget, decisions, and the orchestrator's conversation. It reads the same contracts as the CLI and the [cockpit](cockpit.md), through the same crate functions, so it shows the same truth. The cockpit stays for terminal use. The full design is `docs/design/app.md`; your part in the method is in [The owner](../methodology/10-owner.md).

It is a Tauri 2 app: a Rust core that links caster's crates, and a small Svelte page in the system's WebView2. There is no bundled browser and no Node at runtime. There is no server, no open port and no auto-update.

## What works today, and what comes next

The app is built in slices. This guide describes the whole app as designed and marks each part with the slice that delivers it.

| Part | Status |
|---|---|
| The window, Needs you (read-only), Work map, Budget, Decisions and queue (read-only), live updates | available |
| The launcher: your projects, Create, Open folder, Remove from list, Delete to the Recycle Bin; one open project per window | D9 |
| Packaging: the portable exe, the per-user installer, `cargo xtask install --app` | available |
| Owner acts: answer, sign off, hold, go, allow protected paths, queue notes, each through a native confirm | D5a |
| The Session screen: the orchestrator's conversation and a box to write to it | D5b |
| Tray icon with the count, close to tray, `--hidden`, Settings, notifications (only if you allow them) | available |
| Diagnostics, command-backed Copy diagnostics, and the DevTools setting with F12 | available |
| Set up a folder from the launcher, one step at a time: git init, init and setup plans, Undo init, then doctor checks | D8a, D9 |
| Add a secondary executor from Project: allow, configure, clone, install, log in, smoke | D8c |

Until D5a lands, the app only shows: no button in it writes anything.

## Install

The app is built on your machine from this checkout, like the other caster binaries. Building it needs two things beyond Rust, once per machine:

- **Node.js LTS** (22.12 or later), for the build only: `winget install OpenJS.NodeJS.LTS`, or the `.msi` from nodejs.org with the defaults. Reopen your terminals afterwards. Check with `node --version`. In PowerShell use `npm.cmd`, because the default execution policy blocks `npm.ps1`; `cargo xtask` calls `npm.cmd` itself.
- **The WebView2 runtime**, already present on Windows 11.

Nothing is cargo-installed for the app: the Tauri CLI that builds the installer is a development dependency of `app/`, installed by `npm ci`.

Then pick one of three ways.

**Beside your installed caster** (what `caster app` looks for first):

```sh
cargo xtask install --app
```

It builds the page and `caster-app` in release, installs `caster`, `caster-cockpit` and `caster-guard` as `cargo xtask install` always does, and copies `caster-app.exe` into the same `bin` dir as `caster.exe`. `--install-root DIR` installs into `DIR/bin` instead of cargo's default (`~/.cargo/bin`); `--plan` prints the steps without running them. Without Node it stops before installing anything and says how to get Node.

**From a local release:**

```sh
cargo xtask dist
```

writes `build/dist/caster-<version>-<target>/` with the three CLI binaries, the portable `caster-app.exe` and the installer `caster_<version>_x64-setup.exe`, all listed in `build/dist/sha256sums.txt`. It fails when the portable exe is over 24 MB or the installer over 10 MB (1 MB = 1,000,000 bytes). Without Node it ships the CLI binaries only and says `app: skipped: node not installed`; without the Tauri CLI it ships the portable exe and says `installer: skipped: tauri-cli not installed`. The first installer build downloads the bundler's NSIS toolset once (into the Tauri cache under `%LOCALAPPDATA%`); later builds run offline. Nothing is uploaded or signed.

- **The installer** installs for you alone, without administrator rights, into `%LOCALAPPDATA%\caster\`, and adds a Start menu entry named "caster". Its last page offers to start the app and to add a desktop shortcut. Uninstall it from Settings > Apps; the uninstaller removes the exe, its own uninstaller and the shortcuts, and leaves caster's data (the app's settings under `%LOCALAPPDATA%\caster\app\`, the quota cache, the marketplace) in place. That folder is also where caster keeps its data: the Tauri 2 NSIS template fixes the per-user install dir as `%LOCALAPPDATA%\<productName>` and has no setting for it. The installer writes only its own two files there and the uninstaller deletes only them (its folder removal is not recursive), so nothing of caster's is lost. The installed app is not on `PATH`, so `caster app` does not find it: use the Start menu, or install the portable exe beside `caster` as well.
- **The portable exe** is one file. Put it next to `caster.exe` (or anywhere on `PATH`) and `caster app` starts it.

`scripts/install.sh --dist` and `install.ps1 -Dist` install the three CLI binaries from a dist dir; they do not install the app.

## Launch

```sh
caster app
caster app -C path/to/repo
caster app --project acme-api
```

`caster app` finds `caster-app` next to its own executable, then on `PATH`, starts it detached and returns once the app has confirmed its start, so your terminal stays free. When the app is missing it says so with exit code 4 and names the two ways to get it (`cargo xtask app build`, `cargo xtask install --app`).

| Argument | What it does |
|---|---|
| `-C <dir>` | open the project in this directory, or its setup flow when it is not set up on this machine yet |
| `--project <id>` | open a project the user config lists |
| `--user-config <file>` | the user config file (else `CASTER_CONFIG`, else the default location) |
| `--data-dir <dir>` | where the app keeps its settings, window state, log and WebView2 profile |
| `--hidden` | start in the tray (D6b) |

`caster app --help` prints these; the app itself has no console. The Start menu entry and a double click on the exe start the app too, on the launcher. A project whose `caster.toml` does not load, a missing folder or an unknown ID opens the launcher with the reason in one line.

**Only you can act through the app.** The app records owner acts only while its owner check passes (from D5a): no agent marker in its environment, no agent host among its ancestors, not in a sandbox or an executor clone, a `caster` CLI with the same major.minor version beside it or on `PATH`, the project's config loaded, and a launch proof. The launch proof holds when the app was started by `caster app` from your own terminal (which runs the CLI's full owner check first and hands the result over a one-line handshake) or by Windows Explorer (the Start menu, a shortcut, a double click). Started any other way, by a script, a scheduler, another program or a terminal an agent opened, the app is a read-only viewer: the rail footer says `owner acts: off`, the act buttons are hidden, and Needs you, Project and Session name the reason where the buttons would be (Project and Session also say how to reopen the app so it acts). Restart it from the Start menu or with `caster app` to act. Agents are denied launching the app at all (R-OWN-01).

A second launch while the app runs hands only `--project` and `-C` to the running app, which switches to that project (or its setup flow); it never acts.

## The launcher

The app opens on the launcher, a small window (about 900×600) with your projects on the left and, on the right, the caster mark and version, **Create new project**, **Open folder as project** and the **owner language**.

- **The list** holds the projects of your user config (`[projects.<id>]`) and the folders you opened or created here, last opened first. A row shows the name and the folder and, when the project is not ready, why: **needs setup** (no `caster.toml`, or not set up on this machine yet), **config error** (the file and line where `caster.toml` does not load; the project does not open until you fix it), or **folder missing**. A click or Enter opens the project, or continues its setup.
- **The ⋮ menu** of a row: Open, Show in Explorer, Remove from list…, Delete….
- **Create new project.** Type a name (letters, digits, `.`, `_` and `-`, at most 64 characters, not a name Windows reserves such as `con`), click Create, pick the location in the folder picker (it starts at the last one), and confirm "Create <name> in <location>". The app creates that folder, which must not exist yet, runs `git init` in it, and continues with the setup flow at Adopt.
- **Open folder as project.** Pick a folder. A project set up on this machine opens; a folder with a `caster.toml` that this machine does not list yet goes to "Set up on this machine"; a folder without `caster.toml` goes to Git or Adopt. A folder inside another repository (a subfolder of a project, say) gets its own repository first: the Git step says which repository it is in.
- **Owner language** (English, Português (Brasil)): the default language of a new project's `caster init --lang`, which decides the language of caster's nudges. The app's own text stays English.
- **Remove from list…** runs `caster uninstall --scope machine` in the project: its plan in a native confirm, then the uninstall. It takes away what `caster setup` added on this machine: the user config's entry and the plugin installation (the shared marketplace stays while another project uses it). Your files are untouched. When the CLI cannot do it (the folder is gone, or setup did not write that entry), the app says why and names the command to run in a terminal; it never edits your user config itself. A folder whose setup you only started just leaves the list.
- **Delete…** is Remove from list, then the folder goes to the Windows Recycle Bin, after one confirm that names it. Nothing is deleted permanently: you can restore the folder from the Recycle Bin. Delete refuses a drive root, your home folder, a folder that holds another project of the list, a folder inside another repository or project, and a folder that is not a project's own: one with no `.git` and no `caster.toml` that the app did not create (a `Documents` you opened as a folder).
- Without a `caster` CLI beside the app or on `PATH`, or while owner acts are off, one line says why, and Create, Open, Remove and Delete are not offered.

### The setup flow

One step is on screen at a time, with one main button. **Back to projects** leaves without changing anything, and the folder stays in the list as needs setup, so you can come back to it.

1. **Folder**: its name and path.
2. **Git**, only when the folder is not a repository: **Initialise git…**.
3. **Adopt**: a summary of what `caster init` writes, the owner language, and **Apply…**. "Show what changes (N files)" opens the plain-text diff.
4. **Set up on this machine**: what `caster setup` writes, and **Run setup…**.
5. **Check**: `caster doctor`, which runs only now, after setup. A failing check keeps its fix button (Review init, Run setup, Install the hooks, Attest), working on this folder. Once setup has listed the project, **Open project** is always there: the failures with no button here show as warnings, which the orchestrator or a terminal handles once the project is open.

Each apply shows a native confirm, reads the plan again and refuses if it changed; a failed transaction says nothing changed. A step that fails shows its error and **Try again**. **Undo init…** rolls back only the init the app applied, and only before setup.

## The window

An open project fills the window with a left rail and a top bar. The top bar shows the project's name and **Close project** (Ctrl+Shift+W), which goes back to the launcher, then its integration branch, head and ahead/behind counts, the hold state (a red pill while a hold is active), the orchestrator session's state, the time of the last snapshot, and refresh (F5). One project is open at a time: opening another, from the launcher or with a second launch, replaces it. The rail switches screens and shows the Needs you count; its footer shows whether owner acts are on. Read errors show as thin amber lines under the top bar, never as dialogs, and the last good data stays on screen.

Changes on disk (the ledger, the ops files, git refs, the orchestrator's transcript) show within about a second; a slow periodic refresh backs that up. The quota is read on the same schedule as the cockpit's, under the user config's `[quota]`.

## The screens

**Needs you.** Everything that waits on you in the open project, in this order: the hold, open questions (blocking groups first), gates ready for sign-off, protected-path requests from refused merges, sessions waiting for input, the budget verdict when it is `slow` or `hold`, and rejected slices without a diagnosis. From D5a each item has its action: take a question's default or answer it with the picked options and a note; sign off a gate whose covered slices are all merged; hold or go; allow exactly the refused paths of a protected request (never typed globs); open a waiting session in a terminal. Each action opens a native confirm, and nothing is written before you confirm.

**Project.** The open project: a summary line (needs you, hold, branch, what is running, the budget, the orchestrator's state), then an overview with its status card, the `next` actions with their reasons (shown for your information; the app never runs them), and warnings. Below, **Checks**: **Run checks** shows doctor's findings with their status, evidence and fix as text, and D8b adds buttons only for the fixes in its closed table, each behind a native confirm.

From D8c, the project's **Executors** section lists each secondary executor with its state (allowed, configured, cloned, installed, logged in, running) and offers the next step only when the one before holds. **Add an executor…** offers the preset kinds not listed yet (`kimi`, then `codex`); a `generic` executor needs its command template and stays in the terminal ([Adding an executor](adding-an-executor.md)). The steps, each a fixed `caster` command in the project's main root:

- **Allow**: `caster init --executor <N>`, its plan shown first, then a native confirm. The `[executors.<N>]` block stays uncommitted, like the adoption; the orchestrator commits it.
- **Configure**: `caster setup --executor <N>`, the same way. It writes the machine entry: the clone beside the main root (`<project id>-<N>`) and the home `~/.<N>-<project id>`.
- **Clone**: `caster executor clone <N>` after a native confirm; the result names its sparse patterns and any leak finding.
- **Install**: `caster executor install <N>`, its plan, then a native confirm; the result keeps the vendor's notes (Codex: its hook fails open).
- **Log in**: after a native confirm, a terminal window runs the launcher `executor install` wrote, in the executor's clone. You log the vendor CLI in there (Kimi: its device code), then quit it. The app types nothing into that window and reads nothing of the executor home: every 10 s, for at most 15 minutes, it asks `caster doctor --check EXE002` whether a login exists, shows "logged in: yes" or "no", then runs the smoke once.
- **Smoke**: `caster executor smoke <N>`, a read with no confirm. Exit 10 shows in red: the guard let a write through, so stop and fix the install.

The checks' **Executors** button (a clone or install fix) now runs that executor's step: the clone with its confirm, or the install plan to review in this section.

**Session** (D5b). The orchestrator's conversation as a chat: your messages, its answers rendered as Markdown (no raw HTML, links shown as text), tool calls folded into one line per run, notices, turn ends and API errors. When no orchestrator is live, **Start orchestrator…** (also on the Project screen) shows a native confirm, then opens a terminal running `caster up` in the project's main root. The app types nothing into it, prevents a second start, and follows the start until the conversation appears or the terminal exits. The header names the session and has "Open in terminal", which opens `claude attach <short>` in a console window for whatever the chat cannot do (permission prompts, slash commands). The app hands no text to the session (since E2): to talk to the orchestrator, use "Open in terminal". The compose box keeps its draft, which survives restarts, except a draft the secret check matches, which stays in memory only; its "Send…" no longer reaches a session until the Agents screen replaces Session.

**Work map.** Slices by stage, grouped by the project's `[[areas]]` and coloured like the cockpit, with flags (held, rejected, stalled, cut, undecided, stale review, missing gate, dead run); lanes, reviews to decide, merges ready and executor runs. Selecting a slice opens a read-only drawer with its evidence, review and brief summary.

**Budget.** The verdict, a gauge per provider and window with time to reset, the burn rate, the calibration, and a chart of recent readings with the projection to reset. A stale reading says why.

**Decisions and queue.** Decisions, newest first, read-only. The queue of a chosen date; from D5a, "Add…" writes a queue note after a confirm.

**Settings** (D6b, Ctrl+,). Theme, close to tray, and notifications when you have allowed them. Developer contains **Allow DevTools (F12)**, off by default and applied to windows opened after the change, and a link to **Diagnostics**.

**Diagnostics** (U3) shows the app, CLI and plugin-tree versions; the data, user-config and ops paths; every owner-check fact with its reason and the launch proof; the last 200 IPC calls, errors first, with arguments, duration and outcome; and the last `app.log` lines. **Refresh** reads the package again. **Copy diagnostics**, there and in a screen's error panel, asks the Rust side to put the redacted report on the clipboard; the page never uses a clipboard API.

## Owner acts and confirms (D5a)

Every write you start goes through one native dialog drawn by the Rust side; the page cannot open, answer or skip it. It states exactly what will be written. Owner acts (answer, sign off, hold, go, allow protected paths) offer two buttons:

- **the act** ("Answer", "Sign off", "Hold", "Go", "Allow"): records the act and tells no session. An agent of the engine that waits on your answer is resumed by the engine with it; `caster ask release` resumes the waiting steps at once, unanswered questions with their defaults;
- **Cancel** (or closing the dialog): writes nothing.

An act is recorded through the same operations as the CLI, with the provenance `app`, so hooks, `next`, the merge and the cockpit see it at once. Every reason, answer and note passes the secret check before the dialog opens.

## Tray and notifications

A tray icon shows the count of what needs you in the open project (1 to 9, then 9+), with a tooltip naming the project and its count, or "no project open"; the Windows taskbar overlay matches. Its menu has Open and Quit, and a click opens or focuses the window. Only the open project notifies. `caster app --hidden` starts the core and tray without creating a window or WebView2.

Close to tray is on by default. Closing the window or pressing Ctrl+W saves its geometry, shows a one-time note, and destroys the window and webview while the core keeps watching. Open recreates them. Change this under Settings (Ctrl+,), which also sets the theme. Quit in the tray menu or Ctrl+Q ends the app.

Windows notifications stay off and no notification switch is shown while owner question Q-A1 in `docs/design/app.md` is unanswered. If you later allow them, they state facts only (project, IDs, a question's title), at most one per project every two minutes, none at start and none for the project you are looking at. They show under the app's own name and icon only for the installed app.

## Keys

Single letters never act inside a text field, and every key that would act only opens a confirm. The keys below work in an open project; the launcher and the setup flow use Tab, Enter and Esc.

| Keys | Action | From |
|---|---|---|
| Ctrl+1 … Ctrl+6 | Needs you, Project, Session, Work map, Budget, Decisions | now (Session: D5b) |
| Ctrl+Shift+W | close the project and go back to the launcher | D9 |
| F5 or Ctrl+R | refresh now | now |
| F12 | open DevTools when allowed; otherwise explain why | U3 |
| Ctrl+Shift+L | cycle the theme: system, dark, light | now |
| ? | shortcut help | now |
| Up/Down or j/k, Enter, Esc | move in a list, open, close a drawer or leave a field | now |
| 1 … 9 | pick an option of the focused question | D5a |
| D / A | take the default / answer the focused question | D5a |
| S | sign off the focused gate | D5a |
| H / G | hold / go | D5a |
| Ctrl+L, Ctrl+Enter, Ctrl+T, End | focus the compose box, Send…, fold tool calls, jump to the newest item | D5b |
| / | find a slice | Work map |
| Ctrl+, | settings | D6b |
| Ctrl+W | close to the tray | D6b |
| Ctrl+Q | quit | D6b |

## Files it writes

| Location | Contents |
|---|---|
| `%LOCALAPPDATA%\caster\app\settings.json` | theme, close to tray, notifications, DevTools permission, the owner language, compose drafts |
| `%LOCALAPPDATA%\caster\app\window.json` | the project window's position and size, the last screen and project |
| `%LOCALAPPDATA%\caster\app\launcher.json` | the launcher's recent folders (unfinished setups among them) and Create's last location |
| `%LOCALAPPDATA%\caster\app\webview2\` | the WebView2 profile (the page runs private, so it keeps no browsing data) |
| `%LOCALAPPDATA%\caster\app\app.log` | errors only: operation, code, a fixed message; never your text |
| the project's ops dir | owner acts, answers and queue notes, through caster's own operations (from D5a) |

`--data-dir <dir>` or `CASTER_APP_DATA` moves the first five. Creating a project makes its folder and runs `git init`; the setup steps, Remove from list and Delete run the `caster` CLI, which writes what the same command writes from a terminal; Delete moves the folder to the Recycle Bin. The quota cache stays where the CLI and the cockpit read it.

## What it never does

- It never sends a message, a keypress or an Enter into a session, and its page never writes the clipboard: an act only records (R-SEND-01). Only a click on Copy diagnostics asks the Rust side to copy its redacted report. "Open in terminal" opens a session's console on your click, with no text.
- It never launches lanes, merges, pushes, reviews or edits code, and never runs the `do` of a `next` action. Starting an orchestrator opens a visible terminal for `caster up` only after your native confirm; the app types nothing into it.
- It opens no port, serves nothing, registers no URL scheme, and accepts no act from the command line or from a second launch.
- It loads no remote content: no CDN, fonts or images from the network, and no link navigation. Agent-written text is rendered without HTML, under a strict content security policy.
- It has no auto-update, telemetry, crash upload or analytics. Its only network traffic is caster's existing quota reader, to its pinned host.
- It never reads a credential or opens a file under the Claude home itself, and never writes a secret to disk. An executor's login happens in the vendor's own terminal; the app only asks the CLI whether a credential file exists.

## The residual risk, stated plainly

These layers stop a script in the page and an agent that launches the app in the ordinary ways. They do not stop an agent that has a general shell on your desktop session and sets out to defeat them: it could start the exe through a route the policy does not recognise so that Explorer appears as its parent, and then press the native dialog's button with UI Automation or synthetic input. Nothing inside a user-mode app can tell such input from yours. This is the same exposure as your own terminal and the cockpit, which such an agent could type into; caster's model relies on agents running under the PreToolUse policy and without input-injection tools, and the app does not weaken it. It adds no new way in: no port, no URL scheme, no command-line act, and a second launch never acts.

## Checks only you can do

Some facts can only be confirmed by hand on your desktop. Until you have done these, treat the parts they cover as unconfirmed.

| Check | When | How |
|---|---|---|
| The window | now | Start the app from the Start menu (after running the installer) and from `caster app` in your own terminal. The window opens on the launcher with your projects; open one, and the rail footer says `owner acts: on` for both starts, and `off` with a reason when started from a script. |
| The installer | now | Run `caster_<version>_x64-setup.exe` from `build/dist/`: no administrator prompt, the app under `%LOCALAPPDATA%\caster\`, a "caster" Start menu entry; then uninstall it from Settings > Apps. |
| VA5, the confirm dialogs | after D5a | In a scratch project, answer a question with each button. The act is recorded once with provenance `app` (or not at all on Cancel), and nothing reaches the clipboard or a session. Note which button has the default focus. |
| VA4, notifications | after D6b, if you allow them | A toast from the installed app and from the portable exe, and what clicking one does. |
| VA20, the executor login | after D8c | In a scratch project, add Kimi from the Executors section up to a passing smoke. The launcher's terminal shows Kimi Code, its device-code login works there, and the section says "logged in: yes" without your typing anything into the app. Cancel at each confirm runs nothing. |

## When something goes wrong

| Symptom | Cause and fix |
|---|---|
| `caster-app not found` (exit 4) | Neither beside `caster` nor on `PATH`. Run `cargo xtask install --app`, or copy the portable exe next to `caster.exe`. |
| `owner acts: off`, "started outside `caster app` and the Start menu" | Restart the app from the Start menu or with `caster app` in your terminal. |
| `owner acts: off`, a version reason | The `caster` CLI beside the app or on `PATH` has another version. Reinstall both from the same checkout (`cargo xtask install --app`). |
| `Node.js not found` while building | Install Node LTS (above), reopen the terminal, and run the command again. |
| The launcher shows a user config error | Your user config does not parse: fix the file and line it names. Until then the app runs with no project. |
| A launcher row says config error | Fix the file and line it names; `caster config validate` in that project shows the details. The project opens once its `caster.toml` loads. |
| Remove from list says the CLI cannot do it | The folder is gone, or setup did not write that entry: run the command it names in a terminal, or remove the `[projects.<id>]` entry from your user config by hand. |
