//! The app's state, shared by the commands, the worker and the headless modes (docs/design/app.md §3.2, §3.3).
//! Nothing here depends on Tauri, so tests build it over a fixture world and call the read impls directly.

use crate::confirm::{Confirm, ConfirmSlot};
use crate::geometry::Geometry;
use crate::ipc::types::{AppMode, ModeWord, OwnerCheck, ProjectsView, Settings, SmokePage, Theme};
use crate::owner::{self, OwnerFacts};
use crate::paths::AppPaths;
use crate::projects::{self, LaunchOpts, SharedSessions, Slot, lock};
use crate::send::Deliver;
use crate::worker::{Emit, Job, QUOTA_MIN};
use caster_contracts::config::UserConfig;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{EnvFacts, Registry};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `app.log` is rotated to `app.log.1` past this size (§3.11).
const LOG_MAX: u64 = 1024 * 1024;

/// The app's state.
pub struct AppCore {
    pub launch: LaunchOpts,
    pub env: EnvFacts,
    pub paths: AppPaths,
    pub user: UserConfig,
    pub user_file: Option<PathBuf>,
    pub registry: Registry,
    /// The `caster` CLI's version, read once at start.
    pub cli_version: Option<String>,
    /// Whether the app runs its `--smoke` self-test (D1b).
    pub smoke: bool,
    slots: Mutex<Vec<Arc<Slot>>>,
    /// The session source every slot's context shares.
    pub sessions: Arc<SharedSessions>,
    /// The Session screen's followers, keyed by project.
    pub(crate) feeds: Mutex<crate::feed::Cache>,
    /// The Agents screen's step-stream followers, keyed by project and step (E4).
    pub(crate) steps: Mutex<crate::feed::StepCache>,
    focused: Mutex<Option<String>>,
    /// The facts of the owner check, gathered at start; the CLI's version is read again before every act.
    facts: Mutex<OwnerFacts>,
    owner: Mutex<OwnerCheck>,
    /// Reads the `caster` CLI's version again (before every act); absent in tests and the headless modes.
    cli_probe: Mutex<Option<CliProbe>>,
    /// The fixed-argument adoption CLI; tests always replace it with `FakeCli`.
    pub(crate) cli: Mutex<Option<Arc<dyn crate::adopt::CasterCli>>>,
    /// One CLI call at a time for the whole app.
    pub(crate) cli_call: Mutex<()>,
    pub(crate) adoption: Mutex<Option<crate::adopt::Adoption>>,
    pub(crate) checks: Mutex<std::collections::BTreeMap<String, crate::ipc::types::ChecksView>>,
    pub(crate) starts: Mutex<std::collections::BTreeMap<String, crate::console::Start>>,
    /// The projects whose orchestrator start is between its checks and its console: one at a time per project.
    pub(crate) start_calls: crate::console::StartLocks,
    /// Each project's executor steps, keyed by project then executor name (§10.8).
    pub(crate) executors: Mutex<std::collections::BTreeMap<String, crate::executors::Executors>>,
    pub app_exe: Option<PathBuf>,
    pub(crate) console: Mutex<Option<Arc<dyn crate::console::Console>>>,
    /// The owner's confirm: the native dialog in the window, a scripted one in tests; absent in the headless modes.
    confirm: Mutex<Option<Arc<dyn Confirm>>>,
    /// The orchestrator's terminal, opened on the owner's click (§3.9).
    deliver: Mutex<Option<Arc<dyn Deliver>>>,
    confirm_slot: ConfirmSlot,
    settings: Mutex<Settings>,
    trace: Mutex<crate::trace::Trace>,
    jobs: Mutex<Option<Sender<Job>>>,
    emit: Mutex<Option<Arc<dyn Emit>>>,
    theme_hook: Mutex<Option<ThemeHook>>,
    close_hook: Mutex<Option<WindowHook>>,
    quit_hook: Mutex<Option<WindowHook>>,
    devtools_hook: Mutex<Option<WindowHook>>,
    /// Whether the current window was built with native DevTools.
    window_devtools: AtomicBool,
    /// Held across `settings_set`'s read, apply and write, so two quick patches cannot lose one.
    settings_write: Mutex<()>,
    /// The page's `--smoke` report, until the smoke driver takes it.
    smoke_inbox: Mutex<Option<SmokePage>>,
    open_needs: AtomicBool,
    /// A folder named at launch that needs setup: its flow starts on the first `app_mode` (§11.6).
    pending_setup: Mutex<Option<PathBuf>>,
    /// Why the project named at launch did not open; shown once by the launcher.
    launch_note: Mutex<String>,
    /// Explorer and the Recycle Bin (§11.4); a recording fake in tests.
    shell: Mutex<Option<Arc<dyn crate::shell::Shell>>>,
    /// What follows a switch between the launcher and a project outside the webview: the window's size (§11.1).
    mode_hook: Mutex<Option<ModeHook>>,
}

/// What follows a theme change outside the webview: the native title bar (`Window::set_theme`, §2.11).
pub type ThemeHook = Box<dyn Fn(Theme) + Send>;
/// What follows a change of what the window shows: its size, and the `mode:changed` event.
pub type ModeHook = Box<dyn Fn(&AppMode) + Send>;
pub type WindowHook = Box<dyn Fn() + Send>;

/// Reads the `caster` CLI's version (`version::caster_cli`).
pub type CliProbe = Box<dyn Fn() -> Option<String> + Send + Sync>;

impl AppCore {
    /// Loads the user config, the project the launch names when it is ready, and the settings, and computes the owner
    /// check from `facts`. Nothing is written. Without a ready project the window opens on the launcher (§11.1).
    pub fn new(launch: LaunchOpts, env: EnvFacts, paths: AppPaths, facts: &OwnerFacts) -> Result<Self, CasterError> {
        let list = projects::load(&launch, &env)?;
        let focused = list.launch_slot.clone();
        let settings = crate::settings::load(&paths);
        Ok(Self {
            launch,
            env,
            user: list.user,
            user_file: list.user_file,
            registry: caster::registry(),
            cli_version: facts.cli_version.clone(),
            smoke: false,
            slots: Mutex::new(list.slots),
            sessions: list.sessions,
            feeds: Mutex::new(crate::feed::Cache::default()),
            steps: Mutex::new(crate::feed::StepCache::default()),
            focused: Mutex::new(focused),
            facts: Mutex::new(facts.clone()),
            owner: Mutex::new(owner::check(facts)),
            cli_probe: Mutex::new(None),
            cli: Mutex::new(None),
            cli_call: Mutex::new(()),
            adoption: Mutex::new(None),
            checks: Mutex::new(std::collections::BTreeMap::new()),
            starts: Mutex::new(std::collections::BTreeMap::new()),
            start_calls: crate::console::StartLocks::default(),
            executors: Mutex::new(std::collections::BTreeMap::new()),
            app_exe: None,
            console: Mutex::new(None),
            confirm: Mutex::new(None),
            deliver: Mutex::new(None),
            confirm_slot: ConfirmSlot::default(),
            settings: Mutex::new(settings),
            trace: Mutex::new(crate::trace::Trace::default()),
            jobs: Mutex::new(None),
            emit: Mutex::new(None),
            theme_hook: Mutex::new(None),
            close_hook: Mutex::new(None),
            quit_hook: Mutex::new(None),
            devtools_hook: Mutex::new(None),
            window_devtools: AtomicBool::new(false),
            settings_write: Mutex::new(()),
            smoke_inbox: Mutex::new(None),
            open_needs: AtomicBool::new(false),
            pending_setup: Mutex::new(list.pending_setup),
            launch_note: Mutex::new(list.note),
            shell: Mutex::new(None),
            mode_hook: Mutex::new(None),
            paths,
        })
    }

    /// Every slot, in the order they were loaded or added by a second launch.
    pub fn slots(&self) -> Vec<Arc<Slot>> {
        lock(&self.slots).clone()
    }

    /// The slot named `id`.
    pub fn slot(&self, id: &str) -> Option<Arc<Slot>> {
        lock(&self.slots).iter().find(|s| s.id == id).cloned()
    }

    /// The slot named by a webview argument: `USAGE` when no slot has that ID (§3.4 input rules).
    pub fn require_slot(&self, id: &str) -> Result<Arc<Slot>, CasterError> {
        self.slot(id).ok_or_else(|| {
            let shown: String = id.chars().take(64).collect();
            CasterError::new(ErrorCode::Usage, format!("no project {shown:?} in this app"))
        })
    }

    /// Makes `slot` the app's only slot and the focused project (§11.4): the previous project's slot, followers,
    /// starts, executor steps and checks go, and the window switches to the project view.
    pub fn open_slot(&self, slot: Slot) {
        let id = slot.id.clone();
        self.forget_project_state();
        *lock(&self.slots) = vec![Arc::new(slot)];
        *lock(&self.focused) = Some(id.clone());
        *lock(&self.adoption) = None;
        self.enqueue(Job::Round {
            project: id,
            force: false,
        });
        self.mode_changed();
        if let Some(e) = self.emitter() {
            e.projects_changed(self);
        }
    }

    /// Closes the open project (§11.4): no slot is left, and the window shows the launcher. Nothing on disk changes.
    pub fn close_project(&self) {
        self.forget_project_state();
        lock(&self.slots).clear();
        *lock(&self.focused) = None;
        // A plan the project's Checks opened goes with it.
        *lock(&self.adoption) = None;
        self.mode_changed();
        if let Some(e) = self.emitter() {
            e.projects_changed(self);
        }
    }

    fn forget_project_state(&self) {
        *lock(&self.feeds) = crate::feed::Cache::default();
        lock(&self.checks).clear();
        lock(&self.starts).clear();
        lock(&self.executors).clear();
    }

    /// The open project's folder.
    pub fn open_folder(&self) -> Option<PathBuf> {
        lock(&self.slots).first().map(|s| s.repo.clone())
    }

    /// What the window shows: the open project, else the setup flow, else the launcher.
    pub fn mode(&self) -> AppMode {
        let mut m = AppMode::default();
        if let Some(id) = self.focused().filter(|id| self.slot(id).is_some()) {
            m.mode = ModeWord::Project;
            m.project = Some(id);
        } else if lock(&self.adoption).is_some() {
            m.mode = ModeWord::Setup;
            m.setup = Some(crate::adopt::adopt_view(self));
        }
        m.note = lock(&self.launch_note).clone();
        m
    }

    /// Whether the window shows the project view, the setup flow or the launcher.
    pub fn mode_word(&self) -> ModeWord {
        if self.focused().is_some_and(|id| self.slot(&id).is_some()) {
            ModeWord::Project
        } else if lock(&self.adoption).is_some() {
            ModeWord::Setup
        } else {
            ModeWord::Launcher
        }
    }

    /// Clears the launch note once the launcher showed it.
    pub fn clear_launch_note(&self) {
        lock(&self.launch_note).clear();
    }

    /// Tells the window what it shows now (its size, and `mode:changed`).
    pub fn mode_changed(&self) {
        let hook = lock(&self.mode_hook).take();
        if let Some(h) = hook {
            let m = self.mode();
            h(&m);
            let mut slot = lock(&self.mode_hook);
            if slot.is_none() {
                *slot = Some(h);
            }
        }
    }

    pub fn set_mode_hook(&self, hook: ModeHook) {
        *lock(&self.mode_hook) = Some(hook);
    }

    /// The folder named at launch that waits for its setup flow, taken.
    pub fn take_pending_setup(&self) -> Option<PathBuf> {
        lock(&self.pending_setup).take()
    }

    /// Keeps a note for the launcher (why a project did not open).
    pub fn set_launch_note(&self, note: &str) {
        *lock(&self.launch_note) = note.to_string();
    }

    /// Connects Explorer and the Recycle Bin.
    pub fn set_shell(&self, shell: Arc<dyn crate::shell::Shell>) {
        *lock(&self.shell) = Some(shell);
    }

    /// Explorer and the Recycle Bin; absent in the headless modes.
    pub fn shell(&self) -> Result<Arc<dyn crate::shell::Shell>, CasterError> {
        lock(&self.shell)
            .clone()
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "this mode has no desktop shell"))
    }

    /// Whether a caster CLI is there to run: the launcher's Create and Open need one.
    pub fn cli_found(&self) -> bool {
        self.cli_version.is_some() || lock(&self.cli).as_ref().is_some_and(|c| c.available())
    }

    /// The user config file the app runs on when it is not the default one: every CLI call gets it as `--config`.
    pub fn cli_config(&self) -> Option<PathBuf> {
        projects::explicit_user_config(&self.launch, &self.env)
    }

    pub fn focused(&self) -> Option<String> {
        lock(&self.focused).clone()
    }

    pub fn set_focused(&self, id: &str) {
        *lock(&self.focused) = Some(id.to_string());
    }

    pub fn request_needs(&self) {
        self.open_needs.store(true, Ordering::SeqCst);
    }

    pub fn take_open_needs(&self) -> bool {
        self.open_needs.swap(false, Ordering::SeqCst)
    }

    /// The owner check as last computed.
    pub fn owner(&self) -> OwnerCheck {
        lock(&self.owner).clone()
    }

    /// The owner check's facts as last gathered.
    pub fn owner_facts(&self) -> OwnerFacts {
        lock(&self.facts).clone()
    }

    /// Sets how the CLI's version is read again before an act.
    pub fn set_cli_probe(&self, probe: CliProbe) {
        *lock(&self.cli_probe) = Some(probe);
    }

    pub fn set_cli(&self, cli: Arc<dyn crate::adopt::CasterCli>) {
        *lock(&self.cli) = Some(cli);
    }

    pub fn set_console(&self, console: Arc<dyn crate::console::Console>) {
        *lock(&self.console) = Some(console);
    }

    /// The owner check's facts with the CLI's version read again (when a probe is set), before an act (§4.1: the
    /// environment cannot change, but the version can). A changed check is kept and announced (`owner:changed`).
    pub fn recheck_owner(&self) -> OwnerFacts {
        let fresh = lock(&self.cli_probe).as_ref().map(|probe| probe());
        let facts = {
            let mut f = lock(&self.facts);
            if let Some(v) = fresh {
                f.cli_version = v;
            }
            f.clone()
        };
        let now = owner::check(&facts);
        let changed = {
            let mut o = lock(&self.owner);
            let changed = *o != now;
            *o = now.clone();
            changed
        };
        if changed && let Some(e) = self.emitter() {
            e.owner_changed(&now);
        }
        facts
    }

    /// Connects the owner's confirm.
    pub fn set_confirm(&self, c: Arc<dyn Confirm>) {
        *lock(&self.confirm) = Some(c);
    }

    /// The owner's confirm; without one (the headless modes) every act is refused.
    pub fn confirm(&self) -> Result<Arc<dyn Confirm>, CasterError> {
        lock(&self.confirm)
            .clone()
            .ok_or_else(|| CasterError::new(ErrorCode::OwnerOnly, "this mode has no confirm dialog"))
    }

    /// At most one confirm dialog at a time.
    pub fn confirm_slot(&self) -> &ConfirmSlot {
        &self.confirm_slot
    }

    /// Connects diagnostics delivery and the orchestrator's terminal.
    pub fn set_deliver(&self, d: Arc<dyn Deliver>) {
        *lock(&self.deliver) = Some(d);
    }

    /// Diagnostics delivery and the orchestrator's terminal, when connected.
    pub fn deliver(&self) -> Option<Arc<dyn Deliver>> {
        lock(&self.deliver).clone()
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn set_settings(&self, s: Settings) {
        *lock(&self.settings) = s;
    }

    pub fn trace(&self, entry: crate::ipc::types::TraceEntry) {
        crate::trace::record(&self.paths, &self.trace, entry);
    }

    pub fn trace_event(&self, name: &str) {
        self.trace(crate::ipc::types::TraceEntry {
            at: chrono::Utc::now(),
            command: name.to_string(),
            ok: true,
            event: true,
            ..crate::ipc::types::TraceEntry::default()
        });
    }

    pub fn recent_trace(&self, limit: usize) -> Vec<crate::ipc::types::TraceEntry> {
        crate::trace::recent(&self.trace, limit)
    }

    pub fn flush_trace(&self) {
        crate::trace::flush(&self.trace);
    }

    /// Sets what a theme change does to the window.
    pub fn set_theme_hook(&self, hook: ThemeHook) {
        *lock(&self.theme_hook) = Some(hook);
    }

    /// Applies a theme change to the window, when one is connected.
    pub fn theme_changed(&self, t: Theme) {
        if let Some(h) = lock(&self.theme_hook).as_ref() {
            h(t);
        }
    }

    pub fn set_window_hooks(&self, close: WindowHook, quit: WindowHook) {
        *lock(&self.close_hook) = Some(close);
        *lock(&self.quit_hook) = Some(quit);
    }

    pub fn set_devtools_hook(&self, hook: WindowHook) {
        *lock(&self.devtools_hook) = Some(hook);
    }

    pub fn set_window_devtools(&self, enabled: bool) {
        self.window_devtools.store(enabled, Ordering::SeqCst);
    }

    pub fn show_devtools(&self) -> Result<(), CasterError> {
        if !self.settings().devtools {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "DevTools are off; enable them in Settings first",
            ));
        }
        if !self.window_devtools.load(Ordering::SeqCst) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "this window was built without DevTools; reopen the window after enabling them",
            ));
        }
        if let Some(h) = lock(&self.devtools_hook).as_ref() {
            h();
        }
        Ok(())
    }

    pub fn close_window(&self) {
        if let Some(h) = lock(&self.close_hook).as_ref() {
            h();
        }
    }

    pub fn quit(&self) {
        if let Some(h) = lock(&self.quit_hook).as_ref() {
            h();
        }
    }

    /// Connects the window's events: a command that computes a round itself announces it like the worker does.
    pub fn set_emit(&self, emit: Arc<dyn Emit>) {
        *lock(&self.emit) = Some(emit);
    }

    /// The window's events, when connected (not in the headless modes).
    pub fn emitter(&self) -> Option<Arc<dyn Emit>> {
        lock(&self.emit).clone()
    }

    /// Serialises the settings' read, apply and write.
    pub fn settings_write_lock(&self) -> std::sync::MutexGuard<'_, ()> {
        lock(&self.settings_write)
    }

    /// Connects the worker.
    pub fn set_jobs(&self, tx: Sender<Job>) {
        *lock(&self.jobs) = Some(tx);
    }

    /// Queues a job; without a worker (the headless modes) it is dropped.
    pub fn enqueue(&self, job: Job) {
        if let Some(tx) = lock(&self.jobs).as_ref() {
            let _ = tx.send(job);
        }
    }

    /// Keeps the page's smoke report for the smoke driver (§6.4).
    pub fn smoke_put(&self, r: SmokePage) {
        *lock(&self.smoke_inbox) = Some(r);
    }

    /// Whether a smoke report waits.
    pub fn smoke_waiting(&self) -> bool {
        lock(&self.smoke_inbox).is_some()
    }

    /// Takes the waiting smoke report.
    pub fn smoke_take(&self) -> Option<SmokePage> {
        lock(&self.smoke_inbox).take()
    }

    /// The quota period, `None` when no quota is read on this machine.
    pub fn quota_period(&self) -> Option<Duration> {
        let any = self.user.quota.claude || self.user.executors.iter().any(|e| e.quota);
        any.then(|| Duration::from_secs(self.user.quota.refresh_secs).max(QUOTA_MIN))
    }

    /// The registry op `quota` on the focused project's context: it reads live when the cache is older than
    /// `[quota] refresh_secs`, else the cache, so the collectors' cache-only rounds see fresh readings.
    pub fn read_quota(&self) -> Result<(), CasterError> {
        let Some(slot) = self.focused().and_then(|id| self.slot(&id)) else {
            return Ok(());
        };
        let Some(factory) = slot.factory() else {
            return Ok(());
        };
        let ctx = factory()?;
        crate::reads::run_read(self, &ctx, "quota", serde_json::json!({})).map(|_| ())
    }

    /// The open project's card (§11.4: at most one), as the project view and the tray read it.
    pub fn projects_view(&self) -> ProjectsView {
        let mut entries: Vec<_> = self.slots().iter().map(|s| s.entry()).collect();
        entries.sort_by(|a, b| {
            b.badges
                .needs_you
                .cmp(&a.badges.needs_you)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        ProjectsView {
            at: chrono::SubsecRound::trunc_subsecs(chrono::Utc::now(), 0),
            focused: self.focused(),
            projects: entries,
        }
    }

    /// The window state to save: `g` with the open project.
    pub fn geometry_to_save(&self, mut g: Geometry) -> Geometry {
        g.project = self.focused();
        g
    }

    /// Whether the window shows the compact launcher (the launcher or a setup flow) rather than a project.
    pub fn compact(&self) -> bool {
        self.mode_word() != ModeWord::Project
    }

    /// Appends one line to `app.log` ([`append_log`]).
    pub fn log_error(&self, op: &str, e: &CasterError) {
        append_log(&self.paths, op, e);
    }
}

/// Appends one line to `app.log` under `paths`: the op, the error code and the first line of its message, never any
/// text the owner typed (§3.11, §4.6). Rotated once past 1 MiB. Failures to log are ignored.
pub fn append_log(paths: &AppPaths, op: &str, e: &CasterError) {
    append_log_text(
        paths,
        &format!(
            "{} {op} {:?}: {}\n",
            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
            e.code,
            e.message.lines().next().unwrap_or_default()
        ),
    );
}

/// Appends `text` (whole lines, each ending in a line break) to `app.log` under `paths`, rotated once past 1 MiB.
/// The caller has redacted it. Failures to log are ignored.
pub fn append_log_text(paths: &AppPaths, text: &str) {
    let path = paths.log();
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let _ = std::fs::create_dir_all(&paths.root);
    crate::paths::note_written(&path);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(text.as_bytes());
    }
}
