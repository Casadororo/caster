//! The Tauri commands: thin wrappers over [`crate::reads`] and [`crate::acts`] (docs/design/app.md §3.4).
//!
//! Every command is an `async fn` that moves its body into `tauri::async_runtime::spawn_blocking`: a command
//! without `async` runs on the main thread, and every caster call is blocking I/O (git, files). The app's own code
//! uses no tokio API but `spawn_blocking` through `tauri::async_runtime`. Every error is a `CasterError`.

use crate::acts;
use crate::ipc::types::{ActOutcome, AppInfo, AppMode, HistorySpan, LauncherView, ProjectsView, Settings, SmokePage};
use crate::reads;
use crate::state::AppCore;
use caster_contracts::engine::{EngineStartOutput, EngineStopOutput};
use caster_contracts::owner::{AskAnswer, AskRelease, OwnerActOutput, QueueNote};
use caster_contracts::session::SessionFeed;
use caster_contracts::state::StatusSnapshot;
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;
use std::sync::Arc;
use tauri::State;

/// The app state as Tauri manages it.
pub type Shared = Arc<AppCore>;

/// Runs `f` on the blocking pool; a panic in it becomes an `INTERNAL` error instead of taking the app down.
async fn blocking<T, F>(f: F) -> Result<T, CasterError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CasterError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err(CasterError::new(ErrorCode::Internal, "the command failed unexpectedly")))
}

#[tauri::command]
pub async fn app_info(core: State<'_, Shared>) -> Result<AppInfo, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(reads::app_info(&core))).await
}

#[tauri::command]
pub async fn projects_list(core: State<'_, Shared>) -> Result<ProjectsView, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(reads::projects_list(&core))).await
}

#[tauri::command]
pub async fn project_status(core: State<'_, Shared>, project: String) -> Result<StatusSnapshot, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::project_status(&core, &project)).await
}

#[tauri::command]
pub async fn project_refresh(core: State<'_, Shared>, project: Option<String>) -> Result<(), CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::project_refresh(&core, project.as_deref())).await
}

#[tauri::command]
pub async fn settings_get(core: State<'_, Shared>) -> Result<Settings, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(reads::settings_get(&core))).await
}

#[tauri::command]
pub async fn settings_set(core: State<'_, Shared>, patch: serde_json::Value) -> Result<Settings, CasterError> {
    let core = core.inner().clone();
    let s = blocking({
        let core = core.clone();
        move || reads::settings_set(&core, &patch)
    })
    .await?;
    core.theme_changed(s.theme);
    Ok(s)
}

#[tauri::command]
pub async fn window_close(core: State<'_, Shared>) -> Result<(), CasterError> {
    core.close_window();
    Ok(())
}

#[tauri::command]
pub async fn app_quit(core: State<'_, Shared>) -> Result<(), CasterError> {
    core.quit();
    Ok(())
}

#[tauri::command]
pub async fn smoke_report(core: State<'_, Shared>, report: SmokePage) -> Result<(), CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::smoke_report(&core, report)).await
}

#[tauri::command]
pub async fn owner_state(core: State<'_, Shared>, project: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::owner_state(&core, &project)).await
}

#[tauri::command]
pub async fn questions(core: State<'_, Shared>, project: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::questions(&core, &project)).await
}

#[tauri::command]
pub async fn slice_show(core: State<'_, Shared>, project: String, id: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::slice_show(&core, &project, &id)).await
}

#[tauri::command]
pub async fn slice_explain(core: State<'_, Shared>, project: String, id: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::slice_explain(&core, &project, &id)).await
}

#[tauri::command]
pub async fn review_show(core: State<'_, Shared>, project: String, id: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::review_show(&core, &project, &id)).await
}

#[tauri::command]
pub async fn budget(core: State<'_, Shared>, project: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::budget(&core, &project)).await
}

#[tauri::command]
pub async fn quota(core: State<'_, Shared>, project: String, history: HistorySpan) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::quota(&core, &project, history)).await
}

#[tauri::command]
pub async fn decisions(core: State<'_, Shared>, project: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::decisions(&core, &project)).await
}

#[tauri::command]
pub async fn queue_show(core: State<'_, Shared>, project: String, date: Option<String>) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::queue_show(&core, &project, date.as_deref())).await
}

#[tauri::command]
pub async fn next_actions(core: State<'_, Shared>, project: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::next_actions(&core, &project)).await
}

#[tauri::command]
pub async fn act_hold(
    core: State<'_, Shared>,
    project: String,
    reason: Option<String>,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_hold(&core, &project, reason.as_deref())).await
}

#[tauri::command]
pub async fn act_go(
    core: State<'_, Shared>,
    project: String,
    reason: Option<String>,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_go(&core, &project, reason.as_deref())).await
}

#[tauri::command]
pub async fn act_signoff(
    core: State<'_, Shared>,
    project: String,
    gate: String,
    reason: Option<String>,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_signoff(&core, &project, &gate, reason.as_deref())).await
}

#[tauri::command]
pub async fn act_answer(
    core: State<'_, Shared>,
    project: String,
    n: u32,
    answer: String,
) -> Result<ActOutcome<AskAnswer>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_answer(&core, &project, n, &answer)).await
}

#[tauri::command]
pub async fn act_allow_protected(
    core: State<'_, Shared>,
    project: String,
    id: String,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_allow_protected(&core, &project, &id)).await
}

#[tauri::command]
pub async fn queue_note(
    core: State<'_, Shared>,
    project: String,
    text: String,
) -> Result<ActOutcome<QueueNote>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::queue_note(&core, &project, &text)).await
}

#[tauri::command]
pub async fn session_feed(
    core: State<'_, Shared>,
    project: String,
    before: Option<u64>,
) -> Result<SessionFeed, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::feed::page(&core, &project, before)).await
}

#[tauri::command]
pub async fn session_open_terminal(core: State<'_, Shared>, project: String) -> Result<(), CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::session_open_terminal(&core, &project)).await
}

#[tauri::command]
pub async fn adopt_view(core: State<'_, Shared>) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::adopt::adopt_view(&core))).await
}

#[tauri::command]
pub async fn adopt_plan(
    core: State<'_, Shared>,
    step: crate::ipc::types::AdoptStepKind,
    lang: Option<crate::ipc::types::OwnerLanguage>,
) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::adopt::adopt_plan(&core, step, lang)).await
}

#[tauri::command]
pub async fn adopt_apply(
    core: State<'_, Shared>,
    step: crate::ipc::types::AdoptStepKind,
    lang: Option<crate::ipc::types::OwnerLanguage>,
) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::adopt::adopt_apply(&core, step, lang)).await
}

#[tauri::command]
pub async fn adopt_undo(core: State<'_, Shared>) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::adopt::adopt_undo(&core)).await
}

#[tauri::command]
pub async fn adopt_close(core: State<'_, Shared>) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::adopt::adopt_close(&core))).await
}

#[tauri::command]
pub async fn checks_run(
    core: State<'_, Shared>,
    project: String,
) -> Result<crate::ipc::types::ChecksView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::checks::checks_run(&core, &project)).await
}

#[tauri::command]
pub async fn checks_fix(
    core: State<'_, Shared>,
    project: String,
    check: String,
) -> Result<crate::ipc::types::ChecksView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::checks::checks_fix(&core, &project, &check)).await
}

#[tauri::command]
pub async fn session_start(
    core: State<'_, Shared>,
    project: String,
) -> Result<crate::ipc::types::StartState, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::console::session_start(&core, &project)).await
}

#[tauri::command]
pub async fn session_start_state(
    core: State<'_, Shared>,
    project: String,
) -> Result<crate::ipc::types::StartState, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::console::session_start_state(&core, &project)).await
}

#[tauri::command]
pub async fn executors_list(
    core: State<'_, Shared>,
    project: String,
) -> Result<crate::ipc::types::ExecutorsView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::executors::executors_list(&core, &project)).await
}

#[tauri::command]
pub async fn executor_plan(
    core: State<'_, Shared>,
    project: String,
    name: String,
    step: crate::ipc::types::ExecutorStepKind,
) -> Result<crate::ipc::types::ExecutorsView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::executors::executor_plan(&core, &project, &name, step)).await
}

#[tauri::command]
pub async fn executor_apply(
    core: State<'_, Shared>,
    project: String,
    name: String,
    step: crate::ipc::types::ExecutorStepKind,
) -> Result<crate::ipc::types::ExecutorsView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::executors::executor_apply(&core, &project, &name, step)).await
}

#[tauri::command]
pub async fn executor_smoke(
    core: State<'_, Shared>,
    project: String,
    name: String,
) -> Result<crate::ipc::types::ExecutorsView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::executors::executor_smoke(&core, &project, &name)).await
}

#[tauri::command]
pub async fn executor_login(
    core: State<'_, Shared>,
    project: String,
    name: String,
) -> Result<crate::ipc::types::ExecutorsView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::executors::executor_login(&core, &project, &name)).await
}

#[tauri::command]
pub async fn app_mode(core: State<'_, Shared>) -> Result<AppMode, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::launcher::app_mode(&core))).await
}

#[tauri::command]
pub async fn launcher_list(core: State<'_, Shared>) -> Result<LauncherView, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::launcher::launcher_view(&core))).await
}

#[tauri::command]
pub async fn launcher_open(core: State<'_, Shared>, key: String) -> Result<AppMode, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::launcher::launcher_open(&core, &key)).await
}

#[tauri::command]
pub async fn launcher_open_folder(core: State<'_, Shared>) -> Result<AppMode, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::launcher::launcher_open_folder(&core)).await
}

#[tauri::command]
pub async fn launcher_create(core: State<'_, Shared>, name: String) -> Result<AppMode, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::launcher::launcher_create(&core, &name)).await
}

#[tauri::command]
pub async fn launcher_reveal(core: State<'_, Shared>, key: String) -> Result<(), CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::launcher::launcher_reveal(&core, &key)).await
}

#[tauri::command]
pub async fn launcher_remove(core: State<'_, Shared>, key: String) -> Result<LauncherView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::launcher::launcher_remove(&core, &key)).await
}

#[tauri::command]
pub async fn launcher_delete(core: State<'_, Shared>, key: String) -> Result<LauncherView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::launcher::launcher_delete(&core, &key)).await
}

#[tauri::command]
pub async fn project_close(core: State<'_, Shared>) -> Result<AppMode, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::launcher::project_close(&core))).await
}

#[tauri::command]
pub async fn setup_checks(core: State<'_, Shared>) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::adopt::setup_checks(&core)).await
}

#[tauri::command]
pub async fn setup_fix(core: State<'_, Shared>, check: String) -> Result<crate::ipc::types::AdoptView, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::adopt::setup_fix(&core, &check)).await
}

#[tauri::command]
pub async fn setup_open(core: State<'_, Shared>) -> Result<AppMode, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::adopt::setup_open(&core)).await
}

#[tauri::command]
pub async fn diagnostics_get(core: State<'_, Shared>) -> Result<crate::ipc::types::Diagnostics, CasterError> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::diagnostics::get(&core))).await
}

#[tauri::command]
pub async fn diagnostics_copy(core: State<'_, Shared>) -> Result<(), CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::diagnostics::copy(&core)).await
}

#[tauri::command]
pub async fn devtools_open(core: State<'_, Shared>) -> Result<(), CasterError> {
    core.show_devtools()
}

#[tauri::command]
pub async fn engine_status(core: State<'_, Shared>, project: String) -> Result<Value, CasterError> {
    let core = core.inner().clone();
    blocking(move || reads::engine_status(&core, &project)).await
}

#[tauri::command]
pub async fn step_feed(
    core: State<'_, Shared>,
    project: String,
    step: String,
    before: Option<u64>,
) -> Result<SessionFeed, CasterError> {
    let core = core.inner().clone();
    blocking(move || crate::feed::step_page(&core, &project, &step, before)).await
}

#[tauri::command]
pub async fn act_engine_start(
    core: State<'_, Shared>,
    project: String,
) -> Result<ActOutcome<EngineStartOutput>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_engine_start(&core, &project)).await
}

#[tauri::command]
pub async fn act_engine_stop(
    core: State<'_, Shared>,
    project: String,
) -> Result<ActOutcome<EngineStopOutput>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_engine_stop(&core, &project)).await
}

#[tauri::command]
pub async fn act_release(core: State<'_, Shared>, project: String) -> Result<ActOutcome<AskRelease>, CasterError> {
    let core = core.inner().clone();
    blocking(move || acts::act_release(&core, &project)).await
}

#[tauri::command]
pub async fn frontend_error(
    core: State<'_, Shared>,
    screen: String,
    name: String,
    message: String,
    stack: String,
    components: String,
) -> Result<(), CasterError> {
    let core = core.inner().clone();
    let report = crate::diagnostics::CrashReport {
        screen,
        name,
        message,
        stack,
        component_stack: components,
    };
    blocking(move || crate::diagnostics::frontend_error(&core, &report)).await
}
