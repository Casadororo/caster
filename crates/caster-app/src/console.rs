//! Visible consoles for owner-confirmed commands (docs/design/app.md §10.7, §10.8). The closed command enum builds
//! argv in Rust; the native implementation opens it directly and never writes to the child. Tests use
//! [`RecordingConsole`].

use crate::ipc::types::{StartState, StartWord};
use crate::projects::lock;
use crate::state::AppCore;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::EnvFacts;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The launcher `caster executor install` wrote for an executor: `<home>/caster/launch.cmd` (`launch.sh` off
/// Windows), the vendor CLI with the run's environment. Built only by [`crate::executors`] from the project's
/// context (the executor home of its machine entry), never from the webview; the app neither reads nor writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher(PathBuf);

impl Launcher {
    /// `caster_exec::paths::caster_dir(home)` joined with `caster_exec::launcher_name()`: the same two names, which
    /// the app cannot import (it does not depend on caster-exec).
    pub(crate) fn in_home(home: &Path) -> Self {
        let name = if cfg!(windows) { "launch.cmd" } else { "launch.sh" };
        Self(home.join("caster").join(name))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleCommand {
    /// `<caster> up` in the project's main root (D8b).
    Up,
    /// The executor's launcher, with no argument, in its clone (D8c): the owner logs the vendor CLI in there.
    ExecutorLogin(Launcher),
}

impl ConsoleCommand {
    pub fn argv(&self, env: &EnvFacts, exe: Option<&Path>) -> Result<Vec<String>, CasterError> {
        match self {
            ConsoleCommand::Up => {
                let caster = crate::version::find_caster(exe, crate::version::path_var(env))
                    .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no caster CLI beside the app or on PATH"))?;
                Ok(vec![caster.to_string_lossy().into_owned(), "up".into()])
            }
            ConsoleCommand::ExecutorLogin(launcher) => Ok(vec![launcher.0.to_string_lossy().into_owned()]),
        }
    }
}

/// The projects whose orchestrator start is being checked and confirmed (D8b's one start per project): a start of
/// one project never waits for another's.
#[derive(Debug, Default)]
pub struct StartLocks(Mutex<std::collections::BTreeSet<String>>);

/// Held for one project's start; dropping it frees that project.
pub struct StartLock<'a> {
    locks: &'a StartLocks,
    project: String,
}

impl Drop for StartLock<'_> {
    fn drop(&mut self) {
        lock(&self.locks.0).remove(&self.project);
    }
}

impl StartLocks {
    /// Takes `project`, or refuses while a start of that project is being checked or confirmed.
    pub fn take(&self, project: &str) -> Result<StartLock<'_>, CasterError> {
        if !lock(&self.0).insert(project.to_string()) {
            return Err(CasterError::new(
                ErrorCode::LockTimeout,
                "an orchestrator start of this project is being confirmed",
            ));
        }
        Ok(StartLock {
            locks: self,
            project: project.to_string(),
        })
    }
}

pub trait ConsoleChild: Send {
    fn try_wait(&mut self) -> Result<Option<i32>, CasterError>;
}

impl ConsoleChild for Child {
    fn try_wait(&mut self) -> Result<Option<i32>, CasterError> {
        Child::try_wait(self)
            .map(|s| s.and_then(|status| status.code()))
            .map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("the console's exit status could not be read: {e}"),
                )
            })
    }
}

pub trait Console: Send + Sync {
    fn open(&self, argv: &[String], cwd: &Path) -> Result<Box<dyn ConsoleChild>, CasterError>;
    fn changed(&self, _ev: &crate::ipc::types::StartChanged) {}
    /// `executors:changed`, from the login polling (§10.9).
    fn executors_changed(&self, _ev: &crate::ipc::types::ExecutorsChanged) {}
}

pub struct NativeConsole<R: tauri::Runtime> {
    app: tauri::AppHandle<R>,
    core: std::sync::Arc<crate::state::AppCore>,
}

impl<R: tauri::Runtime> NativeConsole<R> {
    pub fn new(app: tauri::AppHandle<R>, core: std::sync::Arc<crate::state::AppCore>) -> Self {
        Self { app, core }
    }
}

impl<R: tauri::Runtime> Console for NativeConsole<R> {
    fn open(&self, argv: &[String], cwd: &Path) -> Result<Box<dyn ConsoleChild>, CasterError> {
        caster_claude::attach::open_console(argv, cwd).map(|c| Box::new(c) as Box<dyn ConsoleChild>)
    }

    fn changed(&self, ev: &crate::ipc::types::StartChanged) {
        use tauri::Emitter;
        self.core.trace_event("start:changed");
        let _ = self.app.emit_to(crate::window::MAIN, "start:changed", ev);
    }

    fn executors_changed(&self, ev: &crate::ipc::types::ExecutorsChanged) {
        use tauri::Emitter;
        self.core.trace_event("executors:changed");
        let _ = self.app.emit_to(crate::window::MAIN, "executors:changed", ev);
    }
}

pub(crate) struct Start {
    pub view: StartState,
    pub child: Box<dyn ConsoleChild>,
    pub invalidated: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleRecord {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

#[derive(Default)]
pub struct RecordingConsole {
    calls: Mutex<Vec<ConsoleRecord>>,
    exits: Mutex<VecDeque<i32>>,
    children: Mutex<Vec<Arc<Mutex<Option<i32>>>>>,
    events: Mutex<Vec<crate::ipc::types::StartChanged>>,
    executor_events: Mutex<Vec<crate::ipc::types::ExecutorsChanged>>,
}

impl RecordingConsole {
    pub fn with_exits(exits: impl IntoIterator<Item = i32>) -> Self {
        Self {
            exits: Mutex::new(exits.into_iter().collect()),
            ..Self::default()
        }
    }

    pub fn calls(&self) -> Vec<ConsoleRecord> {
        lock(&self.calls).clone()
    }

    /// Every `start:changed` event so far.
    pub fn events(&self) -> Vec<crate::ipc::types::StartChanged> {
        lock(&self.events).clone()
    }

    /// Every `executors:changed` event so far.
    pub fn executor_events(&self) -> Vec<crate::ipc::types::ExecutorsChanged> {
        lock(&self.executor_events).clone()
    }

    pub fn exit(&self, index: usize, code: i32) {
        *lock(&lock(&self.children)[index]) = Some(code);
    }

    fn next_exit(&self) -> Option<i32> {
        lock(&self.exits).pop_front()
    }
}

struct RecordingChild {
    status: Arc<Mutex<Option<i32>>>,
}

impl ConsoleChild for RecordingChild {
    fn try_wait(&mut self) -> Result<Option<i32>, CasterError> {
        Ok(*lock(&self.status))
    }
}

impl Console for RecordingConsole {
    fn open(&self, argv: &[String], cwd: &Path) -> Result<Box<dyn ConsoleChild>, CasterError> {
        lock(&self.calls).push(ConsoleRecord {
            argv: argv.to_vec(),
            cwd: cwd.to_path_buf(),
        });
        let status = Arc::new(Mutex::new(self.next_exit()));
        lock(&self.children).push(status.clone());
        Ok(Box::new(RecordingChild { status }))
    }

    fn changed(&self, ev: &crate::ipc::types::StartChanged) {
        lock(&self.events).push(ev.clone());
    }

    fn executors_changed(&self, ev: &crate::ipc::types::ExecutorsChanged) {
        lock(&self.executor_events).push(ev.clone());
    }
}

use caster_contracts::session::SessionInfo;
use caster_op::Ctx;
use chrono::Utc;
use std::sync::Arc as SyncArc;

fn project_ctx(core: &AppCore, project: &str) -> Result<(SyncArc<crate::projects::Slot>, Ctx), CasterError> {
    let slot = core.require_slot(project)?;
    let factory = slot.factory().cloned().ok_or_else(|| {
        slot.error
            .clone()
            .unwrap_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the project's config did not load"))
    })?;
    Ok((slot, factory()?))
}

fn live(slot: &crate::projects::Slot, ctx: &Ctx) -> Result<Option<SessionInfo>, CasterError> {
    let sessions = ctx.providers.sessions.sessions(false)?;
    Ok(
        caster_claude::orchestrator::pick(&sessions, &slot.orchestrator, &slot.repo)
            .filter(|s| s.live)
            .cloned(),
    )
}

fn named(session: &SessionInfo) -> String {
    if session.name.trim().is_empty() {
        session.short_id.clone()
    } else {
        format!("{} ({})", session.name, session.short_id)
    }
}

fn exit_note(code: i32) -> String {
    let meaning = match code {
        4 => "the caster CLI or project was not found",
        6 => "the terminal's owner check refused",
        7 => "Claude Code was not available",
        _ => "caster up failed",
    };
    format!("`caster up` exited {code}: {meaning}. Run `caster up` in a terminal to read its message.")
}

fn emit(core: &AppCore, project: &str, state: &StartState) {
    if let Some(console) = lock(&core.console).clone() {
        console.changed(&crate::ipc::types::StartChanged {
            project: project.to_string(),
            state: state.clone(),
        });
    }
}

/// Emits `start:changed` for a start the app follows, when its state changed; a project with no start of the app's
/// emits nothing (its screens read the state themselves).
fn emit_if_changed(core: &AppCore, project: &str, before: Option<StartState>, after: &StartState) {
    if before.as_ref().is_some_and(|b| b != after) {
        emit(core, project, after);
    }
}

fn no_start() -> StartState {
    StartState {
        state: StartWord::None,
        note: "No live orchestrator was found.".into(),
        ..StartState::default()
    }
}

/// Follows every start of the app that is not failed, from the worker (§10.7): the console's exit, the session
/// cache invalidated every 5 s while starting, and `start:changed`, whichever screen is open.
pub fn follow(core: &AppCore) {
    let projects: Vec<String> = lock(&core.starts)
        .iter()
        .filter(|(_, s)| s.view.state != StartWord::Failed)
        .map(|(id, _)| id.clone())
        .collect();
    for project in projects {
        if let Err(e) = session_start_state(core, &project) {
            core.log_error("start", &e);
        }
    }
}

pub fn session_start_state(core: &AppCore, project: &str) -> Result<StartState, CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    if let Some(session) = live(&slot, &ctx)? {
        let before = lock(&core.starts).get(project).map(|s| s.view.clone());
        let mut state = StartState {
            state: StartWord::Running,
            session: Some(named(&session)),
            note: format!("Orchestrator {} is live.", named(&session)),
            ..StartState::default()
        };
        state.since = before.as_ref().and_then(|s| s.since);
        if let Some(start) = lock(&core.starts).get_mut(project) {
            start.view = state.clone();
        }
        emit_if_changed(core, project, before, &state);
        return Ok(state);
    }

    let before = lock(&core.starts).get(project).map(|s| s.view.clone());
    // A start whose session registered and has since ended is over: Start is offered again.
    if before.as_ref().is_some_and(|s| s.state == StartWord::Running) {
        lock(&core.starts).remove(project);
        let state = no_start();
        emit_if_changed(core, project, before, &state);
        return Ok(state);
    }
    let mut invalidate = false;
    let state = {
        let mut starts = lock(&core.starts);
        if let Some(start) = starts.get_mut(project) {
            let status = start.child.try_wait()?;
            let since = start.view.since.unwrap_or_else(Utc::now);
            let age = Utc::now().signed_duration_since(since);
            start.view = match status {
                None => StartState {
                    state: StartWord::Starting,
                    since: Some(since),
                    note: "Starting: a terminal window runs `caster up`. The conversation appears here when the session registers.".into(),
                    ..StartState::default()
                },
                Some(0) if age.num_seconds() < 600 => StartState {
                    state: StartWord::Starting,
                    since: Some(since),
                    note: "The terminal exited successfully; waiting for the orchestrator to register.".into(),
                    ..StartState::default()
                },
                Some(code) => StartState {
                    state: StartWord::Failed,
                    since: Some(since),
                    exit: Some(code),
                    note: if code == 0 {
                        "The orchestrator did not register within 10 minutes; run `caster up` in a terminal.".into()
                    } else {
                        exit_note(code)
                    },
                    ..StartState::default()
                },
            };
            invalidate = start.view.state == StartWord::Starting
                && start.invalidated.elapsed() >= std::time::Duration::from_secs(5);
            if invalidate {
                start.invalidated = Instant::now();
            }
            start.view.clone()
        } else {
            no_start()
        }
    };
    if invalidate {
        core.sessions.invalidate();
    }
    emit_if_changed(core, project, before, &state);
    Ok(state)
}

pub fn session_start(core: &AppCore, project: &str) -> Result<StartState, CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    // One start per project between its checks and its console; another project's start does not wait for it.
    let _one = core.start_calls.take(&slot.id)?;
    let facts = core.recheck_owner();
    if let Some(reason) = crate::owner::act_refusal(&facts, &ctx) {
        return Err(crate::owner::refused(&reason));
    }
    let state = session_start_state(core, project)?;
    match state.state {
        StartWord::Running => {
            return Err(CasterError::new(
                ErrorCode::RunActive,
                format!(
                    "an orchestrator is already running: {}",
                    state.session.unwrap_or_default()
                ),
            ));
        }
        StartWord::Starting => {
            return Err(CasterError::new(
                ErrorCode::RunActive,
                "an orchestrator start is already in flight for this project",
            ));
        }
        _ => {}
    }
    let mut argv = ConsoleCommand::Up.argv(&core.env, core.app_exe.as_deref())?;
    // The app on a user config of its own: `caster up` reads the same one (§11.5).
    if let Some(file) = core.cli_config() {
        argv.push("--config".into());
        argv.push(crate::paths::plain(&file).to_string_lossy().into_owned());
    }
    let console = lock(&core.console)
        .clone()
        .ok_or_else(|| CasterError::new(ErrorCode::ProviderUnavailable, "this mode cannot open a console"))?;
    let message = format!(
        "Start the orchestrator of {}. Opens a terminal window in {} running `caster up`: caster starts a background Claude Code session with a one-time token, then the window closes. The app types nothing into it.",
        slot.name,
        slot.repo.display()
    );
    let confirm = core.confirm()?;
    let choice = {
        let _dialog = core.confirm_slot().take()?;
        confirm.ask(&crate::confirm::ConfirmRequest::run(
            "Start orchestrator",
            message,
            "Open terminal and start",
        ))
    };
    if choice != crate::confirm::Choice::Run {
        return Ok(state);
    }
    let facts = core.recheck_owner();
    if let Some(reason) = crate::owner::act_refusal(&facts, &ctx) {
        return Err(crate::owner::refused(&reason));
    }
    core.sessions.invalidate();
    let state = session_start_state(core, project)?;
    if state.state == StartWord::Running {
        return Err(CasterError::new(
            ErrorCode::RunActive,
            format!(
                "an orchestrator is already running: {}",
                state.session.unwrap_or_default()
            ),
        ));
    }
    if state.state == StartWord::Starting {
        return Err(CasterError::new(
            ErrorCode::RunActive,
            "an orchestrator start is already in flight for this project",
        ));
    }
    let child = console.open(&argv, &slot.repo)?;
    core.sessions.invalidate();
    let state = StartState {
        state: StartWord::Starting,
        since: Some(Utc::now()),
        note: "Starting: a terminal window runs `caster up`. The conversation appears here when the session registers."
            .into(),
        ..StartState::default()
    };
    lock(&core.starts).insert(
        project.to_string(),
        Start {
            view: state.clone(),
            child,
            invalidated: Instant::now(),
        },
    );
    emit(core, project, &state);
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_locks_are_per_project() {
        let locks = StartLocks::default();
        let a = locks.take("a").expect("the first start of a");
        assert_eq!(locks.take("a").err().map(|e| e.code), Some(ErrorCode::LockTimeout));
        let b = locks.take("b").expect("a start of b does not wait for a's");
        drop(a);
        assert!(locks.take("a").is_ok(), "free again once a's start ended");
        drop(b);
    }
}
