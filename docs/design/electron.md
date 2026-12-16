# The desktop app on Electron: the plan and the Tauri inventory

Status: design note, 2026-12-15, decided by an agent as the owner's stand-in. It adapts the owner's briefing "Migrar o caster do Tauri para Electron" (kept outside the repository) to caster: §2 is the briefing's step 0, the inventory of the app as it is; §3 decides each point where the briefing assumes something caster does not have, with the reason; §4 is the plan. Where the briefing and caster's rules conflict, the rules win, as the briefing itself asks. This is the note AGENTS.md step 2 asks for: the migration adds a crate, a binary, a protocol and npm packages. app.md and ui.md stay the reference for what they cover; each change of §4 edits the sections it makes untrue.

## 1. Decisions

- **Electron with today's interface.** The interface is already React 19, TypeScript and Vite (ui.md §2) and moves as it is. Every call already goes through one module, so the switch in the interface is about twenty lines.
- **The core is a binary of its own, `caster-app-core`, in the root workspace.** It talks to the Electron main process in JSON lines over stdin and stdout: no port, no token, no async runtime (§3.1).
- **The TypeScript types keep caster's generator** (schemars, `ipc.json`, `cargo xtask app gen`, drift finding APP001), not ts-rs (§3.2).
- **Headless on Windows** means a window that is never shown, no tray, toast or dialog in headless mode, the core started with `windowsHide`, CDP only behind its flag, and agents run the app only on the demo world (§3.3).
- **Installers:** the per-user NSIS installer from this machine first, as today; deb and AppImage from the release workflow (§3.4).
- **No hosted CI:** the core's tests join the commit and full gates; the interface and the Electron end-to-end test become gate steps. The release is a hosted workflow started by hand, the repository's first (§3.5).
- **One Rust dependency** joins the root lock: `notify` (§3.6).

## 2. Inventory

### 2.1 Commands

The 61 commands of `crates/caster-app/src/command_list.rs`, in its order. Arguments are camelCase in TypeScript; each one is a checked input (a project id, a slice id, a row key, an enum, a capped text) and none is a path, a URL, a command or a glob (app.md §3.4, test `app_ipc_takes_no_paths`). "Confirm" marks the 23 commands that open a native dialog (a confirm, or the folder picker) before they write. "Caller" names the file under `app/src/` that calls the command's generated wrapper in `src/lib/gen/ipc.ts` (modules under `lib/` without that prefix, screens and components by name); the fixture IPC of `src/lib/ipc.ts` also answers every read.

| Command | Arguments | Returns | Confirm | Caller |
|---|---|---|---|---|
| app_info |  | AppInfo |  | stores/app |
| projects_list |  | ProjectsView |  | stores/app |
| project_status | project | `caster.status/1` |  | stores/app |
| project_refresh | project? | - |  | stores/app |
| settings_get |  | Settings |  | none (the settings come with `app_info`) |
| settings_set | patch | Settings |  | stores/app, Launcher, Settings |
| window_close |  | - |  | App |
| app_quit |  | - |  | App |
| smoke_report | report | - |  | smoke |
| owner_state | project | `caster.owner.state/1` |  | stores/reads |
| questions | project | `caster.ask.list/1` |  | stores/reads |
| slice_show | project, id | SliceDetail |  | stores/reads |
| slice_explain | project, id | `caster.slice.explain/1` |  | stores/reads |
| review_show | project, id | ReviewShow |  | stores/reads |
| budget | project | `caster.budget/1` |  | stores/reads |
| quota | project, history | `caster.quota/1` |  | stores/reads |
| decisions | project | `caster.decision.list/1` |  | stores/reads |
| queue_show | project, date? | `caster.queue.show/1` |  | stores/reads |
| next_actions | project | `caster.next/1` |  | stores/reads |
| act_hold | project, reason? | ActOutcomeOwnerAct | yes | acts |
| act_go | project, reason? | ActOutcomeOwnerAct | yes | acts |
| act_signoff | project, gate, reason? | ActOutcomeOwnerAct | yes | acts |
| act_answer | project, n, answer | ActOutcomeAskAnswer | yes | acts |
| act_allow_protected | project, id, sha | ActOutcomeOwnerAct | yes | acts |
| act_baseline_accept | project, id, sha, step | ActOutcomeOwnerAct | yes | acts |
| act_remeasure_accept | project, sha, step | ActOutcomeOwnerAct | yes | acts |
| queue_note | project, text | ActOutcomeQueueNote | yes | acts |
| adopt_view |  | AdoptView |  | none (the flow comes with `app_mode`) |
| adopt_plan | step, lang?, verify? | AdoptView |  | SetupFlow |
| adopt_apply | step, lang?, verify?, origin? | AdoptView | yes | SetupFlow |
| adopt_undo |  | AdoptView | yes | SetupFlow |
| adopt_close |  | AdoptView |  | SetupFlow |
| checks_run | project | ChecksView |  | Overview |
| checks_fix | project, check | ChecksView | yes | Overview |
| app_mode |  | AppMode |  | SetupFlow, stores/app |
| launcher_list |  | LauncherView |  | Launcher |
| launcher_open | key | AppMode |  | Launcher |
| launcher_open_folder |  | AppMode | yes | Launcher |
| launcher_create | name | AppMode | yes | Launcher |
| launcher_reveal | key | - |  | Launcher |
| launcher_remove | key | LauncherView | yes | Launcher |
| launcher_delete | key | LauncherView | yes | Launcher |
| project_close |  | AppMode |  | stores/app |
| setup_checks |  | AdoptView |  | SetupFlow |
| setup_fix | check | AdoptView | yes | SetupFlow |
| setup_open |  | AppMode |  | SetupFlow |
| diagnostics_get |  | Diagnostics |  | Diagnostics |
| diagnostics_copy |  | - |  | CopyDiagnosticsButton |
| devtools_open |  | - |  | App |
| engine_status | project | `caster.engine.status/1` |  | engine |
| step_feed | project, step, before? | `caster.session.feed/1` |  | EnginePanel, Agents |
| act_engine_start | project | ActOutcomeEngineStart | yes | engine |
| act_engine_stop | project | ActOutcomeEngineStop | yes | engine |
| act_release | project | ActOutcomeAskRelease | yes | engine |
| act_request | project, to, text | ActOutcomeOwnerAct | yes | acts |
| act_cancel | project, request | ActOutcomeOwnerAct | yes | acts |
| act_go_request | project, request | ActOutcomeOwnerAct | yes | acts |
| act_machine | project, jobs | ActOutcomeOwnerAct | yes | engine |
| frontend_error | screen, name, message, stack, components | - |  | ErrorBoundary |
| proof_show | project, id | `caster.proof.show/1` |  | AcceptCard, stores/reads |
| evidence_file | project, id, receipt, subject, run, entry | `caster.evidence.file/1` |  | Evidence |

### 2.2 Events

Rust emits to the main window only (`trace::emit`, `emit_to("main", …)`); the interface never emits to Rust.

| Event | Payload | Producer | Consumer |
|---|---|---|---|
| `projects:changed` | `ProjectsView` | a worker round (`worker.rs`), opening or closing a project (`state.rs`) | `stores/app` |
| `status:changed` | `StatusChanged` | a worker round of the open project | `stores/app` |
| `app:notice` | `Notice` | a failed background job (`worker.rs`), the watcher's fall back to polling (`watch.rs`) | `stores/app` |
| `owner:changed` | `OwnerCheck` | the owner check read again before an act changed (`state.rs`) | `stores/app` |
| `mode:changed` | `AppMode` | launcher, setup flow and project switches (`state.rs`, `adopt.rs`, a second launch in `lib.rs`) | `stores/app` |
| `app:open-needs` | none | a toast click reopening the window (`window.rs`) | `stores/app` |
| `smoke:run` | none | `--smoke`, once the page is ready (`smoke.rs`) | `smoke.ts` |

### 2.3 Tauri pieces and their equivalents

| Tauri piece (file) | What it does in caster | Electron equivalent | Where |
|---|---|---|---|
| IPC: `generate_handler!`, the per-command ACL (`capabilities/main.json`, `permissions/`, `build.rs`), `spawn_blocking` (`commands.rs`, `trace.rs`) | 61 commands, each granted by its own permission; every body off the main thread; every call logged | `contextBridge` exposes `invoke` and `listen` only; main relays to the core; the core's dispatch table is `COMMANDS` and refuses anything else (`USAGE`); one thread per call | preload, main.cjs, core |
| events, `emit_to` (`trace.rs`) | the 7 events of §2.2 | core writes an event line; main calls `webContents.send` when the window exists | core, main.cjs |
| window (`window.rs`) | one window built in Rust: size per mode, saved geometry, close to tray destroys the webview, theme, DevTools behind a setting, navigation and new windows denied, its own incognito WebView2 profile | `BrowserWindow`; `will-navigate` and `setWindowOpenHandler` deny; an in-memory `session.fromPartition`; `userData` under the app data dir; `nativeTheme.themeSource`; `webContents.openDevTools()` | main.cjs draws, the core decides (sizes, geometry, settings) |
| `tray-icon`, `image-png` (`tray.rs`) | tray icon with a count badge drawn in Rust, tooltip, Open and Quit; the taskbar overlay | `Tray`, `Menu`, `nativeImage.createFromBitmap`, `win.setOverlayIcon` | main.cjs shows the RGBA badge the core draws |
| `tauri-plugin-single-instance` (`lib.rs`) | a second launch hands its `-C` or `--project` to the running app; never registered in the dev modes | `app.requestSingleInstanceLock()` and `second-instance`; not taken in headless or demo | main.cjs relays, the core decides (`second_launch_target`) |
| `tauri-plugin-dialog`, message (`confirm.rs`) | the native confirm of every write, one verb and Cancel | `dialog.showMessageBox(win, {buttons: [verb, "Cancel"], cancelId: 1, noLink: true})` | main.cjs, asked by the core (§3.8) |
| `tauri-plugin-dialog`, folder (`confirm.rs`) | Open folder and Create; the path goes to Rust only | `dialog.showOpenDialog(win, {properties: ["openDirectory"]})` | main.cjs; the path goes to the core only |
| `tauri-plugin-fs` | none (a dependency of the dialog plugin) | none | |
| `tauri-plugin-notification` (`notify.rs`) | local toasts of facts, rate-limited, off unless the setting is on; a click shows Needs you | `Notification` with `app.setAppUserModelId("local.caster.desktop")` | main.cjs shows, the core decides (`Tracker`) |
| `tauri-plugin-clipboard-manager` (`send.rs`) | Copy diagnostics | `clipboard.writeText` | main.cjs |
| `custom-protocol`, CSP, `freezePrototype` (`tauri.conf.json`) | the embedded `app/dist` at `http://tauri.localhost`, a strict CSP, no localhost server | `protocol.handle("app", …)` serving `app/dist` with the CSP header; `contextIsolation`, `sandbox`, no `nodeIntegration`; fuses | main.cjs, electron-builder |
| NSIS bundle (`tauri.conf.json`) | per-user installer with the WebView2 bootstrapper | electron-builder `nsis`, `oneClick`, `perMachine: false` | electron-builder |
| Win32 through `windows-sys` with `unsafe` (`shell.rs`, `smoke.rs`; not Tauri) | the Recycle Bin of Delete, Explorer's reveal, the private working set of `--measure` | `shell.trashItem`, `shell.showItemInFolder`, `app.getAppMetrics()` (and `sysinfo` for the core) | main.cjs: the root workspace forbids `unsafe` |

### 2.4 How much the Rust depends on Tauri

Little. 9 of the crate's 32 source files touch Tauri (2,653 of 13,611 lines): `commands.rs` (`State<Arc<AppCore>>`, the 61 wrappers), `trace.rs` (the handler and `emit_to`), `lib.rs` (builder, plugins, setup, run loop), `window.rs`, `tray.rs`, `notify.rs`, `confirm.rs` (`NativeConfirm`), `send.rs` (`NativeDeliver`) and `smoke.rs` (its start). `AppHandle` appears in those files only, `Window` in `window.rs` and `tray.rs`, `Manager` in `lib.rs`, `window.rs`, `confirm.rs`, `smoke.rs` and `tray.rs`. The other 23 (acts, adopt, checks, command_list, diagnostics, feed, geometry, launch, launcher, main, owner, paths, projects, reads, settings, shell, start, state, version, watch, worker, and the IPC types and manifest) are already Tauri-free behind the seams `AppCore` holds: `Emit` (`worker.rs`), `Confirm` (`confirm.rs`), `Deliver` (`send.rs`), `Shell` (`shell.rs`) and the window hooks (`state.rs`). The Tauri-free library is those files, except `main.rs`, which the new binary replaces, plus the pure halves of the 9 (`ConfirmRequest`, `choice_from`, `FakeConfirm`, the toast `Tracker`, the badge drawing, the smoke report checks, the call log). Two more files, `command_list.rs` and `ipc/types.rs`, name Tauri in comments only. The tests: 174 `#[test]`; Tauri's mock (`mock_builder`, `get_ipc_response`) appears in four test files (`acts.rs`, `adopt.rs`, `diagnostics.rs`, `ipc.rs`).

### 2.5 The interface

React 19 with TypeScript in strict mode, Vite 8, zustand 5 and markdown-it (ui.md §2), so it is reused as it is. It reaches Rust through one module, `src/lib/ipc.ts`: `realIpc()` is the only import of `@tauri-apps/api` (`invoke`, `listen`), and `main.tsx` tests `__TAURI_INTERNALS__` to choose between it and the fixture. The 68 generated functions of `src/lib/gen/ipc.ts` (61 commands, 7 listeners) call `ipc()`; screens never import Tauri. `fixtureIpc` answers from the `--dump-ipc` JSON (browser mode, screenshots) and `testIpc` from the Rust snapshots (vitest). `npm run dev` today is the browser mode over the fixture; `npm run e2e` is Playwright on that build in headless Edge.

### 2.6 Measures today

On this machine (Ryzen 9 9950X3D, 16 cores, 31 GB, Windows 11), `CARGO_BUILD_JOBS=8`, Node 26.13. No window was opened, so start-up time and memory are not measured; app.md §5.9's budgets (200 MB with the window, 60 MB in the tray) are the reference.

| Measure | Value |
|---|---|
| `npm ci --ignore-scripts` (257 packages, `node_modules` 187 MB) | 5 s |
| `npm run build` (Vite itself 109 ms) | 0.54 s; `dist` 509 KB, JS 462 KB, 150 KB gzipped |
| `npm run check` (tsc and ESLint) | 5.5 s |
| `npm test` (vitest, 115 tests) | 6.7 s |
| `cargo build -p caster-app --locked`, debug, cold-ish (lane dir warm from another worktree; 29 crates rebuilt, Tauri among them) | 46 s |
| the same with nothing changed | 0.44 s |
| one-line change in the app's crate (its lib and the link) | 6.2 to 7.3 s (three runs) |
| one-line change in `caster-core` (9 crates) | 7.9 s |
| debug `caster-app.exe` | 70 MB |
| the app's lock / the root lock | 617 / 312 packages |
| the lane's target dir after these builds | 31 GB |
| release `caster-app.exe` (0.1.0, the last one built) | 21.5 MB |
| NSIS installer (0.1.0, the last one built) | 5.75 MB |

## 3. Adapting the briefing to caster

### 3.1 The core and its channel

**Where the core lives.** A new crate, `crates/caster-app-core`, in the root workspace: a library (the Tauri-free code of §2.4) and the binary `caster-app-core`. The Tauri crate lives in a workspace of its own because Tauri needs tokio and caster forbids an async runtime (app.md §3.1, CAP003, `deny.toml`). The core needs none: a reader thread on stdin, a thread per call (as Tauri's `spawn_blocking` did), one writer on stdout behind a lock. Being in the workspace, its tests run in the commit gate and the full gate, which today never build the app.

**Not a subcommand of `caster`.** `caster` is the binary every hook runs, under latency budgets; the core would add the watcher, the worker and the app state to it, and mix the CLI's owner path (a TTY) with the desktop one (launch proof and native confirm). A binary of its own keeps them apart. Its name is covered by R-OWN-01 only in part: `names_app` matches `caster-app-core` inside a wrapper (`Start-Process`, `cmd /c`, a script), but a direct start compares the program name with `caster-app` exactly, so E3 adds the core's name to the policy (§3.8). The Electron executable takes the name `caster-app`, so `caster app` and the existing R-OWN-01 rows keep working; the Tauri crate keeps its name until E11.

**The channel is stdio, not a port.** The briefing has the core listen on `127.0.0.1` with a token passed as `--token`. Three caster rules stand against it: app.md §4.1 promises "no port, no URL scheme", and its residual-risk argument rests on that; CAP008 refuses `TcpListener::bind` in shipped code (R-SEND-01); and a token on a command line is readable by every process of the same user. Instead main.cjs spawns the core with pipes only it holds:

- renderer to main: `window.caster.invoke(cmd, args)` and `window.caster.listen(event, handler)`, the only two functions the preload exposes;
- main to core: `{"t":"call","id":n,"cmd":…,"args":…}`. Main assigns `id` and writes every line, so whatever the renderer sends can only ever become a `call`;
- core to main: `{"t":"reply","id":n,"ok":…}` or `{"t":"reply","id":n,"err":<CasterError>}`; `{"t":"event","name":…,"payload":…}`; and `{"t":"native","id":k,"kind":…}`, a request only main can answer (confirm, folder, clipboard, reveal, trash, toast, tray, window);
- main to core: `{"t":"native_reply","id":k,…}`, accepted only for a request the core issued and still waits on.

What the briefing wanted from the port still holds: the core restarts alone (main restarts it and the core emits `core:ready`, on which the interface reloads its state), and a core change never rebuilds the shell. The cost is a relay of a few lines in main.cjs, which carries no product logic. The core's stdout carries protocol lines only; logs go to `app.log` and stderr.

**Launch proof.** Today the app accepts the handshake of `caster app` when its parent process is `caster`, or a start by Explorer (app.md §4.1). The chain is now one process longer: `caster app` → `caster-app.exe` (Electron main) → `caster-app-core`. Main relays to the core what its stdin gave within 1 s (the handshake line, or nothing) and relays the echo back. The core decides with the same pure `decide()`, given the facts of two processes instead of one:

| Core's parent | Its parent | Line relayed | Launch proof |
|---|---|---|---|
| `<install>/caster-app.exe` (the core being `<install>/resources/caster-app-core.exe`) | `caster`, alive, beside the app or on PATH | `owner: true`, nonce echoed | yes |
| the same | `explorer.exe` | none | yes |
| the same | anything else | any | no |
| anything else (`electron.exe` of `node_modules` in development and tests, a shell, an agent) | any | any | no |

Without a launch proof the core is read-only, as today; so development and test runs are always read-only. E3 extends `app_refuses_acts_without_launch_proof` to every row.

### 3.2 Protocol types

The briefing generates TypeScript with ts-rs. caster already does it with no new dependency: every app type and contract derives schemars; `caster-app --write-ipc` writes `ipc.json` (commands, arguments, returns, events and the app's schemas); `cargo xtask app gen` (Rust, no Node) writes `app/src/lib/gen/contracts.ts` and `ipc.ts`; `app gen --check` fails on drift (APP001), which is the briefing's `git diff --exit-code app/src/protocol`. ts-rs would add a second derive to every type and a dependency for nothing. The files stay in `src/lib/gen/`. What changes: `--write-ipc` moves to `caster-app-core`, and the envelope of §3.1 and `core:ready` join `ipc.json`, so main.cjs and the preload are checked against the same table (a test compares the native kinds main.cjs handles with the Rust enum).

### 3.3 Headless on Windows

The briefing's flags are Linux's (`env -u DISPLAY`, `--ozone-platform=headless`). The rule is the same here, nothing appears on the owner's screen: no window, console, tray icon, toast or dialog. The means differ:

- main.cjs takes `--headless`. Its window is `new BrowserWindow({show: false, skipTaskbar: true, paintWhenInitiallyHidden: true, webPreferences: {backgroundThrottling: false, …}})` and is never shown or focused; the page renders and CDP drives it (VE1). If a hidden window does not render or capture reliably, `webPreferences.offscreen: true` with `app.disableHardwareAcceleration()` is the fallback (VE2). `--ozone-platform=headless --disable-gpu --no-sandbox` are added on Linux only, in the release workflow's tests.
- In headless mode main makes no tray icon and does nothing that opens a window or reaches the desktop: no toast, no dialog (every confirm and folder picker answers Cancel), no Explorer reveal, no Recycle Bin, no DevTools window, no clipboard write. It logs each such request instead, and the e2e reads that log.
- The core is told too. Main passes `--headless`, and `--debug` when CDP or an inspector is on; with either, the core's owner check fails with that reason, as it does under `--demo`. So a run an agent can drive is read-only in Rust, not only in main.cjs, and no dialog ever waits on the screen for a click.
- The core is spawned with `windowsHide: true` (`CREATE_NO_WINDOW`), and every process it starts goes through `caster_io::proc` as today. Electron is a GUI-subsystem program and has no console.
- CDP opens only with `--remote-debugging-port`, which only the `dev`, `test:e2e` and `pictures` scripts pass. Tests pass `0` and read the port from `DevToolsActivePort` in their own user data dir, so runs never collide (VE8); `dev` uses 9222 for the MCP of `.mcp.json`. main.cjs quits at once when `--remote-debugging-port` or `--inspect` comes without `--demo`, in every build, so CDP never reaches the owner's projects. app.md §4.1's "no port" then holds for every run on real data; E4 writes that sentence into §4.1 and §4.4.
- Agents run the app only on the demo world, `--demo <dir>` (§3.7). The owner's projects open only in `dev:window` (a visible window, for the owner) and in the installed app.
- cargo cannot replace a running `target/debug/caster-app-core.exe` on Windows. In development main.cjs runs a copy under `build/app/core-run/` and watches the original; after a build it stops the copy, copies again and starts it (VE4).

The briefing's criteria hold: `npm --prefix app run dev` live in under 1 s after the build; an interface edit visible in under 100 ms; a core edit restarts the core only, in what cargo takes plus about a second (6 to 8 s today for a one-line change of the app's crate with Tauri; the figure without Tauri is measured in E4).

### 3.4 Installers

- **Windows, NSIS, from this machine, first.** electron-builder's `nsis` target, `oneClick` and `perMachine: false` (per user, under `%LOCALAPPDATA%\Programs`, no administrator rights), a Start menu entry, executable `caster-app.exe`, the core in `resources/` (`extraResources`). `cargo xtask dist` builds it beside the other binaries and lists it in `sha256sums.txt`. Unsigned like today's, so SmartScreen names an unknown publisher. Expect roughly 80 to 100 MB instead of 5.75 MB; app.md §5.9's size and memory budgets are reset from the first measures (E8, E9), since choosing Electron accepted its size.
- **Linux, deb and AppImage, from the release workflow** on `ubuntu-22.04`, as the briefing asks (AppImage with the static runtime through `toolsets.appimage`, `homepage` in `package.json`). Not from this machine: electron-builder does not build deb on Windows, and the core would need a Linux linker. WSL2 could do both; developing in WSL2 is already planned for after 0.3. Here, `cargo check --target x86_64-unknown-linux-gnu -p caster-app-core` proves the core compiles for Linux (VE7).
- **Linux launch proof.** Linux has no Explorer. Until the parent of a desktop-menu start is confirmed (VE7), the Linux app has a launch proof only when started by `caster app` from a terminal, and is read-only otherwise: safe by default, and enough for a first Linux package.
- **macOS** is not built: no need yet, and it needs notarization.

### 3.5 Gates and the release, instead of hosted CI

- **The core** is a workspace crate: the commit gate runs its tests when its files are staged and the full gate always. Today `gate.sh` skips `crates/caster-app/` and only `xtask ci` builds the app, so this closes a gap.
- **The interface.** `gate.sh` maps a staged `app/` path (other than a doc) to `cargo xtask app gate`: `app gen --check`, `npm ci` when the lock changed, `npm run check`, `npm test`; about 15 s warm. Without Node it skips with its reason (app.md §5.5).
- **The Electron end-to-end test** (`cargo xtask app e2e`, §3.7) runs in the full gate after the workspace tests, skipped without Node. This is the briefing's "job of the app in CI".
- **`cargo xtask ci`** keeps its app steps, gains `app-e2e` and `app-dist`, and loses with the Tauri crate in E11 the steps the workspace now covers (`app-clippy`, `app-cargo-test`, `app-deny`, `app-audit`).
- **The release** stays a GitHub Actions workflow, as the briefing asks, and is flagged: it is the repository's first hosted workflow, on a private repository (Actions minutes). Two adaptations. It starts by hand (`workflow_dispatch`, run with `gh workflow run release.yml` when the owner says release) rather than on a pushed `v*` tag, because the pre-push hook refuses every ref but `main` and `foundation`, and widening a safety hook for one trigger is not worth it; the workflow refuses to run on a ref other than `main`, or for a version whose tag already exists. It builds the core on `windows-latest` and `ubuntu-22.04`, runs the e2e on each, then `electron-builder --publish always`, which leaves a draft GitHub Release (tag `v<version>`, NSIS, deb, AppImage and the update metadata). Publishing the draft is the owner's click. Only `actions/*` actions, Rust through rustup, Node from the runner. GitHub's default branch is `foundation`, so the workflow can be dispatched once E10 is pushed; its first real run waits for `main` to carry it.
- **Updates.** electron-updater reads GitHub Releases, but the repository is private, so its feed would need a token inside the app; the app reads no credential (app.md §4.6, R-CRED-01) and makes no network contact of its own (§4.4). So the release makes the update metadata (electron-builder does that alone) and the app ships without electron-updater, which would put network code in the package for nothing. It is added, as a change of its own, when the owner gives a feed that needs no token (for example a public repository for releases), and then checks only on the owner's click. The signing key the briefing says recent electron-builder versions require for the update metadata is created at that point, as an Actions secret.

### 3.6 Dependencies

**npm**, from the owner's list (approved): `electron` and `electron-builder` as dev dependencies, `electron-updater` only when updates are turned on (§3.5); exact versions, `package-lock.json` committed, `npm ci --ignore-scripts` (`app/.npmrc` already sets `ignore-scripts=true`). E11 removes `@tauri-apps/api` and `@tauri-apps/cli`. The package's asar holds `dist/`, `main.cjs` and `preload.cjs` only, since Vite bundles the interface's dependencies; `cargo xtask ci` gains `npm audit --omit=dev` and the licence list of the bundled modules (E9), because `cargo deny` and `cargo audit` see Rust only. The packages the app has outside the briefing's list (`zustand`, `markdown-it`, ESLint, vitest, jsdom, Testing Library, the type packages) stay: ui.md §2 chose them, and this migration does not rewrite the interface. `.mcp.json` runs `npx -y chrome-devtools-mcp@1.16.0`, pinned, as the briefing writes it; it is not a dependency of `app/`.

**Rust**, the owner's call (AGENTS.md):

```
DEP caster-app-core notify 8.2.2 [default-features = false] - the file watcher of src/watch.rs (ReadDirectoryChangesW), moved from crates/caster-app, whose lock carries it since D1b; new to the root lock with notify-types and its Linux and macOS backends (inotify, kqueue, mio)
```

Nothing else. `sysinfo` 0.40.1, `chrono`, `dirs`, `schemars`, `serde`, `serde_json` and the dev dependencies are in the root lock at the app's versions. Not needed: a server crate (tokio, hyper, tungstenite, axum: stdio replaces them, `deny.toml` bans tokio and hyper, CAP008 refuses a listener); ts-rs (§3.2); and `windows-sys`, because the root workspace forbids `unsafe`, so the two Win32 calls that need it move to main.cjs: the Recycle Bin (`SHFileOperationW` becomes `shell.trashItem`, after the core's `unsafe_to_delete` check) and the private working set of `--measure` (`app.getAppMetrics()` for Electron's processes, `sysinfo` for the core). Explorer's reveal follows (`shell.showItemInFolder`), which gives Linux both for free.

### 3.7 Tests and pictures

- **Rust.** The app's tests move with their code. The ten that `methodology/rules.toml` maps (R-SEND-01, R-SECRET-01, R-OWN-02) keep their names, so no frozen field changes. The wiring tests on Tauri's mock become tests of the core's dispatcher, and one test spawns the core through `caster_testkit::built_bin("caster-app-core")` and speaks the protocol. A spawned child gets its environment with `Command::env` after `env_clear`, from a fixed map, as `xtask app smoke` does; no test touches the process environment. The move checks the names against `cargo test --workspace -- --list`, so they stay unique in the workspace.
- **`--demo <dir>`.** The core takes its user config, data dir and homes from `<dir>` (an `EnvFacts` built from a fixed map, never the process environment) and opens the demo project `scripts/screenshots-demo.sh` built there (in a lane, the system temp dir, app.md §11.10). Its owner check always fails with the reason "demo", so no act runs; acts stay covered by the Rust tests with `FakeConfirm`.
- **`test:e2e`** (Playwright, `app/e2e/electron.spec.ts`). `cargo xtask app e2e` builds the core and the demo, resolves the core's path by `built_bin`'s rule and passes it and the environment map to Playwright. The spec starts Electron with `--headless --demo <dir> --remote-debugging-port=0`, connects with `chromium.connectOverCDP`, and walks each screen's main path (landmark and `data-ready`), the read-only banner, the page origin (`app://caster`), the absence of CSP violations, and no file written outside the demo dir (the core's record, as today's smoke). It replaces `--smoke` for Electron.
- **`test:fixture`** is today's `npm run e2e` under a new name: Edge over the fixture build, for the states a demo world cannot show (hold, read errors, the setup steps). `dev:browser` is today's `npm run dev`.
- **`pictures`.** The same launch, one PNG per screen at `--force-device-scale-factor=2`, into `$CASTER_PICTURES_DIR` (default `build/app/pictures`), so an agent can look at the real app. The README images stay on `cargo xtask screenshots` (fixture data, SHOT002, SHOT003) until a later change chooses to move them.

### 3.8 Safety: what holds and what changes

What holds (app.md §4): the owner check before each act; one native confirm per write, where Cancel writes nothing; no path, URL, command or glob from the webview; Markdown without HTML; the strict CSP; no port and no URL scheme on real data (§3.3); R-OWN-01 over `caster app` and `caster-app`.

What changes, each in the change that builds it and with the independent review AGENTS.md asks for:

- **The confirm is drawn by main.cjs** and answered over a pipe only main holds (§3.1); the core maps the button with one exhaustive function, as `choice_from` does now. Trust moves from Rust to main.cjs, which ships inside the asar under the integrity fuse.
- **The launch proof gains a level** (§3.1), and `--demo`, `--headless` and `--debug` each make the core read-only (§3.3).
- **Electron's hardening replaces Tauri's** (E7, a test each): `contextIsolation`, `sandbox`, `webSecurity`, no `nodeIntegration`; the interface served at `app://caster` by `protocol.handle`, which resolves every request inside `app/dist` and refuses anything that leaves it, with the CSP as a response header (no `file://`, no server); every `ipcMain` handler checks that the sender frame is `app://caster`; navigation, new windows and `<webview>` (`will-attach-webview`) denied; `setPermissionRequestHandler` denies every permission; an in-memory session with `userData` under the app data dir (today's incognito profile). The fuses `RunAsNode`, `EnableNodeOptionsEnvironmentVariable` and `EnableNodeCliInspectArguments` off, asar integrity and only-load-from-asar on, come with the package (E9, VE6).
- **Confinement.** CAP011 stays for the core. main.cjs is the only file that uses Electron's native modules, and a test asserts that the preload exposes exactly `invoke` and `listen`.
- **R-OWN-01 needs policy code, not only rows.** A direct start of `caster-app-core` is not matched today (§3.1), and the policy knows Tauri's development runs (`tauri dev`, `cargo run` in `crates/caster-app`) but not Electron's. E3 adds the core's name to the binaries the policy matches; E4, which first lets the Electron app reach real data, denies an agent's `npm run dev:window` and an Electron start of `app/` without `--demo`, and allows `dev`, `test:e2e` and `pictures`, which always pass `--demo`. Each comes with rows in `fixtures/policy` under the existing table test `policy_table_r_own_01`, so no frozen field changes. The `tauri dev` rules stay until E11.

## 4. Plan

One change per session, each one commit on `foundation` through the commit gate, the full gate once per batch (AGENTS.md). Tauri stays usable until E11, so the owner always has a working app. The briefing's five PRs map to E1, E2 to E4, E5, E6 to E10, and E11.

| Change | What it does | What proves it | Review |
|---|---|---|---|
| E0 `docs:` | this note | the genericity check | none |
| E1 `app:` the Electron shell | `app/main.cjs`, `app/preload.cjs` and a small `app/scripts/dev.mjs` (no concurrently); `electron` pinned; scripts `dev` (headless, Vite and Electron, CDP 9222), `dev:window`, `dev:browser`, `test:fixture`; the interface on the fixture IPC only (no real data yet); `.mcp.json`; the headless and dependency rules in `.claude/rules/desktop-app.md`, scoped to `app/**` and `crates/caster-app*/**`, with one pointer line in AGENTS.md once the slimming in progress lands | `npm --prefix app run dev` with no window or console on screen; Playwright over CDP finds the launcher landmark; start-up time recorded | none |
| E2 `app:` the core library | `crates/caster-app-core` (lib) in the root workspace with the Tauri-free code and its tests (a move); `crates/caster-app` keeps only the Tauri shell over it; `notify` in the root lock; xtask (the IPC path of `tsgen`, CAP011 paths, the rules scan) and `gate.sh` follow | the commit gate runs the core's tests; the app's `cargo check --locked`, its wiring tests and `cargo deny` with its config still pass; `xtask rules` finds the ten mapped tests; the full gate | none (a move) |
| E3 `app:` the core binary | `caster-app-core`: the protocol, a dispatcher built from the command table, `--write-ipc`, `--dump-ipc`, `--check-launch`, `--demo`, `--headless` and `--debug`, the two-level launch proof; the policy matches the core's name | dispatcher tests; a spawned-binary protocol test; `app_refuses_acts_without_launch_proof` over §3.1's table; policy rows; `app gen --check` | Sonnet: owner check, policy |
| E4 `app:` the Electron client | main.cjs spawns the core (`windowsHide`, copy-then-run), relays, restarts it on rebuild; the preload; `electronIpc()` in `ipc.ts`; the headless suppressions and the CDP refusal of §3.3; the policy for Electron's starts; app.md §4.1 and §4.4 on ports; acts answer "not available yet" | over CDP the launcher lists the demo project and the Overview renders from the real core; the core-edit restart time; policy rows | Sonnet: channel, policy |
| E5 `app:` tests and pictures | `test:e2e`, `pictures`, `xtask app gate` in the commit gate, `xtask app e2e` in the full gate, the `xtask ci` steps | both gates run them; the e2e passes twice in a row; main's headless log shows no window shown and every suppressed request | Sonnet: the gate |
| E6 `app:` owner acts | the confirm and the folder picker through main, the clipboard, reveal and Recycle Bin | the act tests with `FakeConfirm`; a test that a `native_reply` the core did not ask for is refused; the button mapping over every answer | Sonnet: acts |
| E7 `app:` the window and its hardening | sizes and geometry per mode, theme, the DevTools setting, the hardening of §3.8 | an e2e check per hardening item (origin, CSP, path traversal, navigation, new window, webview, permission, sender frame) | Sonnet: hardening |
| E8 `app:` tray, toasts, single instance | tray and overlay with the badge, toasts, single instance and second launch, close to tray (the core stays); memory measured | `app_notifications_are_facts_only`, `app_second_instance_never_acts`; memory recorded and app.md §5.9's budgets reset | Sonnet: second launch, toasts |
| E9 `app:` the package | electron-builder: NSIS per user with the core and the fuses, deb and AppImage settings; the asar's contents; `xtask dist`; `npm audit` and the licence list | NSIS built here (VE5); the e2e on `win-unpacked`; sizes recorded | Sonnet: fuses |
| E10 `app:` the release workflow | `.github/workflows/release.yml` (§3.5); `cargo check --target x86_64-unknown-linux-gnu` of the core | the workflow file's checks pass locally; the full proof (a draft with NSIS, deb and AppImage, e2e green on both runners) is its first run from `main`, after the owner's first release | Sonnet: workflow |
| E11 `app:` Tauri removed | delete the Tauri shell crate, its lock, deny config, `tauri.conf.json`, capabilities and permissions, `@tauri-apps/*`, the Tauri xtask steps and the `tauri dev` policy rules; app.md §3.1, §3.2, §4.4 and §5 rewritten; README with the measures before and after | the full gate, `xtask ci`, the e2e and `xtask dist` | none |

## 5. Verify at build

| Id | Fact | Method | Fallback |
|---|---|---|---|
| VE1 | a never-shown `BrowserWindow` renders and Playwright's visibility checks pass on Windows | E1's CDP check | `webPreferences.offscreen: true` |
| VE2 | a capture of a hidden window at scale 2 is not blank | `pictures` in E5 | offscreen rendering, `app.disableHardwareAcceleration()` |
| VE3 | a packaged Electron main reads `caster app`'s handshake on its inherited stdin | E9 with `win-unpacked` | the core reads the line itself from a pipe handle main passes |
| VE4 | cargo fails to replace a running core exe, and copy-then-run fixes it | E4 | a versioned file name per build |
| VE5 | electron-builder's NSIS builds here without administrator rights or Developer Mode | E9 | `win.signAndEditExecutable: false` |
| VE6 | the pinned electron-builder sets the fuses itself (`electronFuses`) | E9 | `@electron/fuses`, a new npm package with its reason |
| VE7 | the core compiles for Linux; the parent process of a Linux desktop-menu start | E10 (`cargo check --target`), the workflow's first run | Linux stays read-only outside `caster app` |
| VE8 | `--remote-debugging-port=0` writes `DevToolsActivePort` in the user data dir | E5 | a free port picked by the test |
| VE9 | toasts from an unpackaged Electron need the AppUserModelID and a Start menu shortcut | E8 | toasts tested from `win-unpacked` with a shortcut, or the installed app |

## 6. For the owner

Everything above is decided. Two things remain the owner's, and neither blocks E1:

1. **The Rust dependency** of §3.6, `notify` into the root lock, needed by E2.
2. **The release workflow** of §3.5, the repository's first hosted workflow (E10), and later, only to turn updates on, a feed that needs no token.
