//! Executors from the app (docs/design/app.md §10.8): a project's Executors section, from the registry read
//! `executor.list`, and the steps that add a secondary executor (`kimi`, `codex`) up to a passing smoke.
//!
//! - Each step is one fixed call of [`CliCall`], run in the project's main root, with an executor name taken from
//!   that list (or a preset kind, for allow): never the webview's text. Each is offered when the one before holds.
//! - Allow, configure and install show their plan and plan again before applying; clone, the applies and the login
//!   wait for a native confirm, with the owner check before the dialog and after it. Cancel runs nothing. The plans
//!   and the smoke are reads: no confirm.
//! - The login console runs the launcher `caster executor install` wrote, in the executor's clone; the app types
//!   nothing into it. While it is open the app asks `caster doctor --check EXE002` every 10 s, for at most 15
//!   minutes, then runs the smoke once. The app reads no file of the executor home: the CLI answers whether a
//!   credential file exists, and the screen shows "logged in: yes" or "no".
//! - Every CLI text reaches the webview redacted.

use crate::adopt::{self, CliCall, CliOutput, ExecutorName};
use crate::console::{ConsoleChild, ConsoleCommand, Launcher};
use crate::ipc::types::{ExecutorStepKind, ExecutorSteps, ExecutorsChanged, ExecutorsView, PlanView, StepResult};
use crate::owner;
use crate::projects::{Slot, lock};
use crate::state::AppCore;
use caster_contracts::adopt::{CheckStatus, DoctorReport, InitOutput, SetupOutput, TxnPlan, TxnResult};
use caster_contracts::exec::{ExecutorClone, ExecutorInfo, ExecutorInstall, ExecutorList, SmokeResult};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::Ctx;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The executor kinds the app adds: the presets. A `generic` executor needs a command template and stays in the
/// terminal.
pub const PRESET_KINDS: &[&str] = &["kimi", "codex"];
/// How often the login is asked about while its console is open.
pub const POLL_EVERY: Duration = Duration::from_secs(10);
/// How long the login is followed at most.
pub const POLL_FOR: Duration = Duration::from_secs(15 * 60);
/// What an unsafe smoke (exit 10) says, in red.
pub const UNSAFE: &str = "the guard let a write through: stop and fix the install";

/// One project's executor steps, by executor name.
#[derive(Default)]
pub struct Executors(BTreeMap<String, ExecState>);

#[derive(Default)]
struct ExecState {
    plan: Option<Shown>,
    last: Option<StepResult>,
    logged_in: Option<bool>,
    smoke: Option<SmokeResult>,
    login: Option<Login>,
}

/// The plan shown for a step: applied only while a fresh plan is the same.
struct Shown {
    step: ExecutorStepKind,
    raw: TxnPlan,
    view: PlanView,
}

/// A login console the app opened and follows.
struct Login {
    child: Box<dyn ConsoleChild>,
    opened: Instant,
    next_poll: Instant,
}

/// A step and what must hold before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Allow,
    Configure,
    Clone,
    Install,
    Login,
    Smoke,
}

impl From<ExecutorStepKind> for Step {
    fn from(k: ExecutorStepKind) -> Self {
        match k {
            ExecutorStepKind::Allow => Step::Allow,
            ExecutorStepKind::Configure => Step::Configure,
            ExecutorStepKind::Clone => Step::Clone,
            ExecutorStepKind::Install => Step::Install,
        }
    }
}

fn word(step: ExecutorStepKind) -> &'static str {
    match step {
        ExecutorStepKind::Allow => "allow",
        ExecutorStepKind::Configure => "configure",
        ExecutorStepKind::Clone => "clone",
        ExecutorStepKind::Install => "install",
    }
}

fn project_ctx(core: &AppCore, project: &str) -> Result<(Arc<Slot>, Ctx), CasterError> {
    let slot = core.require_slot(project)?;
    let factory = slot.factory().cloned().ok_or_else(|| {
        slot.error
            .clone()
            .unwrap_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the project's config did not load"))
    })?;
    Ok((slot, factory()?))
}

fn owner_gate(core: &AppCore, ctx: &Ctx) -> Result<(), CasterError> {
    let facts = core.recheck_owner();
    owner::act_refusal(&facts, ctx).map_or(Ok(()), |reason| Err(owner::refused(&reason)))
}

/// The registry read `executor.list` on the project's context (the read allowlist).
fn read_list(core: &AppCore, ctx: &Ctx) -> Result<ExecutorList, CasterError> {
    let v = crate::reads::run_read(core, ctx, "executor.list", serde_json::json!({}))?;
    serde_json::from_value(v).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.executor.list/1 data"))
}

/// The executor `name` names, as a Rust-held value: the list's own name, or for allow a preset kind not listed
/// yet. Anything else is `USAGE`.
fn checked_name(
    list: &ExecutorList,
    name: &str,
    allow: bool,
) -> Result<(ExecutorName, Option<ExecutorInfo>), CasterError> {
    if let Some(info) = list.executors.iter().find(|e| e.name == name) {
        return Ok((ExecutorName::new(info.name.clone())?, Some(info.clone())));
    }
    if allow && let Some(kind) = PRESET_KINDS.iter().find(|k| **k == name) {
        return Ok((ExecutorName::new(*kind)?, None));
    }
    let shown: String = name.chars().take(64).collect();
    Err(CasterError::new(
        ErrorCode::Usage,
        if allow {
            format!("{shown:?} is neither an executor of this project nor a preset kind (kimi, codex)")
        } else {
            format!("{shown:?} is not an executor of this project")
        },
    ))
}

/// Where an executor lives on this machine, from its `[[executors]]` entry for the project, with the placement
/// rules of `caster_exec::resolve` (absolute paths, apart from the primary's repository, ops dirs and agent home).
struct Machine {
    clone: PathBuf,
    home: PathBuf,
}

fn machine(ctx: &Ctx, name: &str) -> Result<Machine, CasterError> {
    let p = ctx.project()?;
    let entry = ctx
        .user
        .executors
        .iter()
        .find(|e| e.name == name && (e.project.is_empty() || e.project == p.id))
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("executor {name} is not configured on this machine"),
            )
        })?;
    let home_dir = ctx.env.home();
    let path = |what: &str, raw: &str| {
        caster_op::expand_home(raw.trim(), home_dir.as_deref()).ok_or_else(|| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("executor {name}: `{what}` must be an absolute path (or start with ~/)"),
            )
        })
    };
    let m = Machine {
        clone: path("clone", &entry.clone)?,
        home: path("home", &entry.home)?,
    };
    let mut forbidden = vec![
        p.main_root.clone(),
        p.root.clone(),
        p.ops_dir.clone(),
        caster_core::config::ops_root(&ctx.user),
    ];
    forbidden.extend(ctx.claude_home.clone());
    for path in [&m.clone, &m.home] {
        for root in &forbidden {
            if !root.as_os_str().is_empty() && (caster_op::is_within(path, root) || caster_op::is_within(root, path)) {
                return Err(CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!("executor {name}: its clone or home overlaps the primary's files; fix its entry by hand"),
                ));
            }
        }
    }
    if caster_op::is_within(&m.clone, &m.home) || caster_op::is_within(&m.home, &m.clone) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!("executor {name}: the clone and the home must not contain each other; fix its entry by hand"),
        ));
    }
    Ok(m)
}

/// Whether the executor's clone exists (its `.git`): the clone, never the executor home.
fn cloned(ctx: &Ctx, name: &str) -> bool {
    machine(ctx, name).is_ok_and(|m| m.clone.join(".git").exists())
}

/// The first step whose state does not hold. After a smoke whose guard let a write through, the install again.
fn offered(info: &ExecutorInfo, cloned: bool, logged_in: Option<bool>, unsafe_guard: bool) -> &'static str {
    if !info.enabled {
        "allow"
    } else if !info.configured {
        "configure"
    } else if !cloned {
        "clone"
    } else if !info.installed || unsafe_guard {
        "install"
    } else if logged_in != Some(true) {
        "login"
    } else {
        "smoke"
    }
}

/// Refuses a step whose step before does not hold.
fn holds(step: Step, name: &ExecutorName, info: Option<&ExecutorInfo>, cloned: bool) -> Result<(), CasterError> {
    let n = name.as_str();
    let enabled = info.is_some_and(|i| i.enabled);
    let configured = info.is_some_and(|i| i.configured);
    let installed = info.is_some_and(|i| i.installed);
    let missing = match step {
        Step::Allow => None,
        Step::Configure if !enabled => Some(format!("allow {n} in the project first")),
        Step::Clone if !(enabled && configured) => Some(format!("configure {n} on this machine first")),
        Step::Install if !(configured && cloned) => Some(format!("clone {n} first")),
        Step::Login | Step::Smoke if !(installed && cloned) => Some(format!("install {n} first")),
        _ => None,
    };
    missing.map_or(Ok(()), |m| Err(CasterError::new(ErrorCode::Usage, m)))
}

fn redact(text: &str) -> String {
    adopt::redact(text)
}

/// The view of a project's executors from a list read on `ctx`.
fn view_of(core: &AppCore, project: &str, ctx: &Ctx, mut list: ExecutorList) -> ExecutorsView {
    let states = lock(&core.executors);
    let mine = states.get(project);
    let state = |name: &str| mine.and_then(|m| m.0.get(name));
    let steps_of = |offered: &str, st: Option<&ExecState>| ExecutorSteps {
        offered: Some(offered.to_string()),
        plan: st.and_then(|s| s.plan.as_ref().map(|p| p.view.clone())),
        last: st.and_then(|s| s.last.clone()),
        logged_in: st.and_then(|s| s.logged_in),
        login_open: st.is_some_and(|s| s.login.is_some()),
        smoke: st.and_then(|s| s.smoke.clone()),
    };
    let mut steps = BTreeMap::new();
    for info in &list.executors {
        let st = state(&info.name);
        let unsafe_guard = st.and_then(|s| s.smoke.as_ref()).is_some_and(|r| !r.ok);
        let offered = offered(
            info,
            cloned(ctx, &info.name),
            st.and_then(|s| s.logged_in),
            unsafe_guard,
        );
        steps.insert(info.name.clone(), steps_of(offered, st));
    }
    // A preset kind not listed yet whose allow plan or result is shown.
    if let Some(m) = mine {
        for (name, st) in &m.0 {
            if !steps.contains_key(name) && (st.plan.is_some() || st.last.is_some()) {
                steps.insert(name.clone(), steps_of("allow", Some(st)));
            }
        }
    }
    let add = PRESET_KINDS
        .iter()
        .filter(|k| !list.executors.iter().any(|e| e.name == **k))
        .map(|k| (*k).to_string())
        .collect();
    for e in &mut list.executors {
        e.clone = e.clone.as_deref().map(redact);
        e.home = e.home.as_deref().map(redact);
        e.running = e.running.as_deref().map(redact);
    }
    ExecutorsView { list, add, steps }
}

fn view_now(core: &AppCore, project: &str, ctx: &Ctx) -> Result<ExecutorsView, CasterError> {
    let list = read_list(core, ctx)?;
    Ok(view_of(core, project, ctx, list))
}

/// Runs `f` on the state of one executor of a project, creating it.
fn with_state<T>(core: &AppCore, project: &str, name: &ExecutorName, f: impl FnOnce(&mut ExecState) -> T) -> T {
    let mut states = lock(&core.executors);
    let st = states
        .entry(project.to_string())
        .or_default()
        .0
        .entry(name.as_str().to_string())
        .or_default();
    f(st)
}

fn emit(core: &AppCore, project: &str, view: &ExecutorsView) {
    if let Some(console) = lock(&core.console).clone() {
        console.executors_changed(&ExecutorsChanged {
            project: project.to_string(),
            view: view.clone(),
        });
    }
}

/// `executors_list`: the registry read and each executor's last step. A read: no owner check, no CLI call.
pub fn executors_list(core: &AppCore, project: &str) -> Result<ExecutorsView, CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    view_now(core, &slot.id, &ctx)
}

/// The data of a CLI answer, or its error (redacted).
fn data(out: CliOutput) -> Result<Value, CasterError> {
    match out.error {
        Some(e) => Err(adopt::redact_error(e)),
        None => Ok(out.data),
    }
}

fn plan_call(core: &AppCore, root: &Path, step: ExecutorStepKind, n: &ExecutorName) -> Result<TxnPlan, CasterError> {
    let invalid = |c: &str| CasterError::new(ErrorCode::Internal, format!("invalid {c} data"));
    match step {
        ExecutorStepKind::Allow => {
            let v = data(adopt::run(core, CliCall::AllowExecutorPlan(n.clone()), root)?)?;
            serde_json::from_value::<InitOutput>(v)
                .map(|o| o.plan)
                .map_err(|_| invalid("caster.init/1"))
        }
        ExecutorStepKind::Configure => {
            let v = data(adopt::run(core, CliCall::ConfigureExecutorPlan(n.clone()), root)?)?;
            serde_json::from_value::<SetupOutput>(v)
                .map(|o| o.plan)
                .map_err(|_| invalid("caster.setup/1"))
        }
        ExecutorStepKind::Install => {
            let v = data(adopt::run(core, CliCall::ExecutorInstallPlan(n.clone()), root)?)?;
            serde_json::from_value::<ExecutorInstall>(v)
                .map(|o| o.plan)
                .map_err(|_| invalid("caster.executor.install/1"))
        }
        ExecutorStepKind::Clone => Err(CasterError::new(
            ErrorCode::Usage,
            "clone has no plan: it waits for a confirm",
        )),
    }
}

/// `executor_plan`: reads the plan of allow, configure or install; writes nothing.
pub fn executor_plan(
    core: &AppCore,
    project: &str,
    name: &str,
    step: ExecutorStepKind,
) -> Result<ExecutorsView, CasterError> {
    if step == ExecutorStepKind::Clone {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "clone has no plan: it waits for a confirm",
        ));
    }
    let (slot, ctx) = project_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    let list = read_list(core, &ctx)?;
    let (n, info) = checked_name(&list, name, step == ExecutorStepKind::Allow)?;
    holds(step.into(), &n, info.as_ref(), cloned(&ctx, n.as_str()))?;
    let plan = plan_call(core, &slot.repo, step, &n);
    with_state(core, &slot.id, &n, |st| match plan {
        Ok(raw) => {
            st.plan = Some(Shown {
                step,
                view: adopt::plan_view(word(step), &raw, None, &[], false),
                raw,
            });
        }
        Err(e) => {
            st.plan = None;
            st.last = Some(adopt::failure(e, None, false));
        }
    });
    view_now(core, &slot.id, &ctx)
}

/// One summary line of a plan: how many paths it creates and changes.
fn summary(plan: &TxnPlan) -> String {
    let (refused, writes): (Vec<_>, Vec<_>) = plan.steps.iter().partition(|s| s.diff.starts_with("refused:"));
    let refused = refused.len();
    let creates = writes
        .iter()
        .filter(|s| matches!(s.action, caster_contracts::adopt::TxnAction::Create))
        .count();
    let mut text = format!(
        "{} step(s) in one transaction: creates {creates}, changes {}",
        writes.len(),
        writes.len() - creates
    );
    if refused > 0 {
        text.push_str(&format!("; {refused} left as they are"));
    }
    text
}

/// The confirm of a step: title, plain-text message and the button's verb.
fn confirm_text(
    step: ExecutorStepKind,
    n: &ExecutorName,
    slot: &Slot,
    ctx: &Ctx,
    plan: Option<&TxnPlan>,
) -> (String, String, &'static str) {
    let root = slot.repo.display();
    let summary = plan.map(summary).unwrap_or_default();
    let n = n.as_str();
    let (title, message, label) = match step {
        ExecutorStepKind::Allow => (
            format!("Allow {n} in the project"),
            format!(
                "Runs `caster init --executor {n} --yes` in {root}. Adds [executors.{n}] to caster.toml ({summary}). \
                 The change stays uncommitted, like the adoption: the orchestrator commits it."
            ),
            "Allow",
        ),
        ExecutorStepKind::Configure => {
            let id = ctx.project.as_ref().map(|p| p.id.clone()).unwrap_or_default();
            let clone = slot
                .repo
                .parent()
                .map(|p| p.join(format!("{id}-{n}")).display().to_string())
                .unwrap_or_default();
            (
                format!("Configure {n} on this machine"),
                format!(
                    "Runs `caster setup --executor {n} --yes` in {root}. Adds the [[executors]] entry of {n} to the user \
                     config: its clone at {clone}, its home at ~/.{n}-{id} ({summary}). `caster uninstall --scope \
                     machine` removes it."
                ),
                "Configure",
            )
        }
        ExecutorStepKind::Clone => {
            let clone = machine(ctx, n)
                .map(|m| m.clone.display().to_string())
                .unwrap_or_else(|_| "its configured clone".into());
            (
                format!("Clone the repository for {n}"),
                format!(
                    "Runs `caster executor clone {n}` in {root}: a separate sparse clone at {clone}, its push URL \
                     disabled and the primary's process files hidden. It can take several minutes."
                ),
                "Clone",
            )
        }
        ExecutorStepKind::Install => {
            let home = machine(ctx, n)
                .map(|m| m.home.display().to_string())
                .unwrap_or_else(|_| "its executor home".into());
            (
                format!("Install the guard for {n}"),
                format!(
                    "Runs `caster executor install {n} --yes` in {root}: the guard, its policy, the PATH shim and the \
                     launcher in the executor home {home}, and the guard's block in the vendor config ({summary})."
                ),
                "Install",
            )
        }
    };
    (title, redact(&message), label)
}

fn applied(result: &TxnResult, note: String) -> StepResult {
    StepResult {
        ok: true,
        txn: Some(redact(&result.id)),
        applied: result.applied.iter().map(|p| redact(p)).collect(),
        rolled_back: result.rolled_back,
        note,
        ..StepResult::default()
    }
}

/// The result of an apply's answer.
fn result_of(step: ExecutorStepKind, out: CliOutput, shown: Option<&TxnPlan>) -> StepResult {
    let exit = out.exit;
    let v = match data(out) {
        Ok(v) => v,
        Err(e) => return adopt::failure(e, exit, false),
    };
    let invalid = |c: &str| {
        adopt::failure(
            CasterError::new(ErrorCode::Internal, format!("invalid {c} data")),
            exit,
            false,
        )
    };
    let differs = |plan: &TxnPlan| shown.is_some_and(|s| !adopt::same_plan(s, plan));
    let warn = |mut note: String, plan: &TxnPlan| {
        if differs(plan) {
            note.push_str("; the apply's plan differed from the plan shown: review the result");
        }
        note
    };
    match step {
        ExecutorStepKind::Allow => match serde_json::from_value::<InitOutput>(v) {
            Ok(o) => match &o.result {
                Some(r) => applied(
                    r,
                    warn(
                        "allowed in caster.toml, uncommitted: the orchestrator commits it".into(),
                        &o.plan,
                    ),
                ),
                None => StepResult {
                    ok: true,
                    note: "already allowed: nothing to change".into(),
                    ..StepResult::default()
                },
            },
            Err(_) => invalid("caster.init/1"),
        },
        ExecutorStepKind::Configure => match serde_json::from_value::<SetupOutput>(v) {
            Ok(o) => match &o.result {
                Some(r) => applied(r, warn("configured on this machine".into(), &o.plan)),
                None => StepResult {
                    ok: true,
                    note: "the machine entry was already there: nothing written".into(),
                    ..StepResult::default()
                },
            },
            Err(_) => invalid("caster.setup/1"),
        },
        ExecutorStepKind::Clone => match serde_json::from_value::<ExecutorClone>(v) {
            Ok(o) => {
                let mut note = format!(
                    "cloned at {}; {} sparse pattern(s) hide the primary's files",
                    o.clone,
                    o.sparse.len()
                );
                if o.leaks.is_empty() {
                    note.push_str("; the visible tree passes the leak lint");
                } else {
                    let first: Vec<String> = o.leaks.iter().take(5).map(|f| f.message.clone()).collect();
                    note.push_str(&format!("; {} leak finding(s): {}", o.leaks.len(), first.join("; ")));
                }
                StepResult {
                    ok: o.leaks.is_empty(),
                    exit,
                    note: redact(&note),
                    ..StepResult::default()
                }
            }
            Err(_) => invalid("caster.executor.clone/1"),
        },
        ExecutorStepKind::Install => match serde_json::from_value::<ExecutorInstall>(v) {
            Ok(o) => {
                let mut note = format!("installed; PATH shim: {}", o.shim.join(", "));
                for extra in &o.notes {
                    note.push_str(&format!("; {extra}"));
                }
                let note = redact(&warn(note, &o.plan));
                match &o.result {
                    Some(r) => applied(r, note),
                    None => StepResult {
                        ok: true,
                        note,
                        ..StepResult::default()
                    },
                }
            }
            Err(_) => invalid("caster.executor.install/1"),
        },
    }
}

/// `executor_apply`: the owner check; the plan again, compared with the one shown (not for clone); the native
/// confirm; the owner check again; the step's one call.
pub fn executor_apply(
    core: &AppCore,
    project: &str,
    name: &str,
    step: ExecutorStepKind,
) -> Result<ExecutorsView, CasterError> {
    apply(core, project, name, step).map(|(view, _)| view)
}

/// [`executor_apply`], with whether the step's call ran.
fn apply(
    core: &AppCore,
    project: &str,
    name: &str,
    step: ExecutorStepKind,
) -> Result<(ExecutorsView, bool), CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    let list = read_list(core, &ctx)?;
    let (n, info) = checked_name(&list, name, step == ExecutorStepKind::Allow)?;
    holds(step.into(), &n, info.as_ref(), cloned(&ctx, n.as_str()))?;
    let fresh = if step == ExecutorStepKind::Clone {
        None
    } else {
        let shown = with_state(core, &slot.id, &n, |st| {
            st.plan.as_ref().filter(|p| p.step == step).map(|p| p.raw.clone())
        })
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "read the current plan before applying it"))?;
        let fresh = plan_call(core, &slot.repo, step, &n)?;
        if !adopt::same_plan(&shown, &fresh) {
            with_state(core, &slot.id, &n, |st| {
                st.plan = Some(Shown {
                    step,
                    view: adopt::plan_view(word(step), &fresh, None, &[], false),
                    raw: fresh,
                });
                st.last = Some(StepResult {
                    ok: false,
                    note: "the plan changed since you read it; read it again: nothing was applied".into(),
                    ..StepResult::default()
                });
            });
            return Ok((view_now(core, &slot.id, &ctx)?, false));
        }
        Some(fresh)
    };
    let (title, message, label) = confirm_text(step, &n, &slot, &ctx, fresh.as_ref());
    if !adopt::confirm_run(core, &title, message, label)? {
        return Ok((view_now(core, &slot.id, &ctx)?, false));
    }
    owner_gate(core, &ctx)?;
    let call = match step {
        ExecutorStepKind::Allow => CliCall::AllowExecutor(n.clone()),
        ExecutorStepKind::Configure => CliCall::ConfigureExecutor(n.clone()),
        ExecutorStepKind::Clone => CliCall::ExecutorClone(n.clone()),
        ExecutorStepKind::Install => CliCall::ExecutorInstall(n.clone()),
    };
    let last = match adopt::run(core, call, &slot.repo) {
        Ok(out) => result_of(step, out, fresh.as_ref()),
        Err(e) => adopt::failure(e, None, false),
    };
    with_state(core, &slot.id, &n, |st| {
        st.plan = None;
        st.last = Some(last);
    });
    Ok((view_now(core, &slot.id, &ctx)?, true))
}

/// Runs the smoke once and keeps its result: exit 10 (`ok: false`) is unsafe; `PROVIDER_AUTH` is "not logged in".
fn run_smoke(core: &AppCore, project: &str, root: &Path, n: &ExecutorName) {
    let answer = adopt::run(core, CliCall::ExecutorSmoke(n.clone()), root);
    with_state(core, project, n, |st| match answer {
        Err(e) => st.last = Some(adopt::failure(e, None, false)),
        Ok(out) => {
            let exit = out.exit;
            match data(out) {
                Err(e) => {
                    if e.code == ErrorCode::ProviderAuth {
                        st.logged_in = Some(false);
                    }
                    st.smoke = None;
                    st.last = Some(adopt::failure(e, exit, false));
                }
                Ok(v) => match serde_json::from_value::<SmokeResult>(v) {
                    Ok(mut r) => {
                        r.name = redact(&r.name);
                        r.findings = r.findings.iter().map(|f| redact(f)).collect();
                        let unsafe_guard = !r.ok || exit == Some(10);
                        st.logged_in = Some(r.logged_in);
                        st.last = Some(StepResult {
                            ok: !unsafe_guard,
                            exit,
                            note: if unsafe_guard {
                                UNSAFE.into()
                            } else {
                                "the smoke passed: logged in, and the guard blocks a write outside the clone".into()
                            },
                            ..StepResult::default()
                        });
                        st.smoke = Some(r);
                    }
                    Err(_) => {
                        st.last = Some(adopt::failure(
                            CasterError::new(ErrorCode::Internal, "invalid caster.executor.smoke/1 data"),
                            exit,
                            false,
                        ));
                    }
                },
            }
        }
    });
}

/// `executor_smoke`: a read, no confirm.
pub fn executor_smoke(core: &AppCore, project: &str, name: &str) -> Result<ExecutorsView, CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    let list = read_list(core, &ctx)?;
    let (n, info) = checked_name(&list, name, false)?;
    holds(Step::Smoke, &n, info.as_ref(), cloned(&ctx, n.as_str()))?;
    run_smoke(core, &slot.id, &slot.repo, &n);
    view_now(core, &slot.id, &ctx)
}

fn login_open(core: &AppCore, project: &str, n: &ExecutorName) -> bool {
    lock(&core.executors)
        .get(project)
        .and_then(|m| m.0.get(n.as_str()))
        .is_some_and(|s| s.login.is_some())
}

/// The launcher of a listed, installed executor of the project, computed in Rust from its machine entry.
pub fn launcher(core: &AppCore, project: &str, name: &str) -> Result<Launcher, CasterError> {
    let (_, ctx) = project_ctx(core, project)?;
    let list = read_list(core, &ctx)?;
    let (n, _) = checked_name(&list, name, false)?;
    Ok(Launcher::in_home(&machine(&ctx, n.as_str())?.home))
}

/// `executor_login`: the owner check, the native confirm, the owner check again, then the executor's launcher in a
/// visible console in its clone; the worker then follows the login ([`follow`]).
pub fn executor_login(core: &AppCore, project: &str, name: &str) -> Result<ExecutorsView, CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    let list = read_list(core, &ctx)?;
    let (n, info) = checked_name(&list, name, false)?;
    holds(Step::Login, &n, info.as_ref(), cloned(&ctx, n.as_str()))?;
    let open_already = || {
        CasterError::new(
            ErrorCode::RunActive,
            format!("a login console of {} is already open", n.as_str()),
        )
    };
    if login_open(core, &slot.id, &n) {
        return Err(open_already());
    }
    let m = machine(&ctx, n.as_str())?;
    let launcher = Launcher::in_home(&m.home);
    let argv = ConsoleCommand::ExecutorLogin(launcher.clone()).argv(&core.env, core.app_exe.as_deref())?;
    let console = lock(&core.console)
        .clone()
        .ok_or_else(|| CasterError::new(ErrorCode::ProviderUnavailable, "this mode cannot open a console"))?;
    let kind = info.as_ref().map(|i| i.kind.as_str()).unwrap_or_default();
    let what = match kind {
        "kimi" => "log Kimi Code in with its device code, then quit it",
        "codex" => "log Codex CLI in, then quit it",
        _ => "log the CLI in, then quit it",
    };
    let message = format!(
        "Opens a terminal window running the launcher of {}, {}, in its clone {}. In the window, {what}. The app types \
         nothing into it and reads nothing of the executor home: it asks `caster doctor --check EXE002` every 10 s \
         whether a login exists, for at most 15 minutes, then runs the smoke once.",
        n.as_str(),
        launcher.path().display(),
        m.clone.display()
    );
    if !adopt::confirm_run(
        core,
        &format!("Log {} in", n.as_str()),
        redact(&message),
        "Open terminal",
    )? {
        return view_now(core, &slot.id, &ctx);
    }
    owner_gate(core, &ctx)?;
    if login_open(core, &slot.id, &n) {
        return Err(open_already());
    }
    // When no console can open (an app started by `caster app` holds standard handles), the launcher is named to
    // run by hand in a terminal (VA20's fallback).
    let child = console
        .open(&argv, &m.clone)
        .map_err(|e| adopt::redact_error(e.with_run(&launcher.path().display().to_string())))?;
    let now = Instant::now();
    with_state(core, &slot.id, &n, |st| {
        st.login = Some(Login {
            child,
            opened: now,
            next_poll: now + POLL_EVERY,
        });
    });
    let view = view_now(core, &slot.id, &ctx)?;
    emit(core, &slot.id, &view);
    Ok(view)
}

/// Whether `name` is logged in, from `caster doctor --check EXE002`: the check passes for every executor, or names
/// others only. `None` when the answer says nothing (skipped, an error).
fn login_state(out: CliOutput, name: &str) -> Option<bool> {
    let report: DoctorReport = serde_json::from_value(data(out).ok()?).ok()?;
    let c = report.checks.iter().find(|c| c.id == "EXE002")?;
    match c.status {
        CheckStatus::Pass => Some(true),
        CheckStatus::Skip => None,
        _ => {
            let prefix = format!("{name}:");
            let named = format!("executor {name} ");
            Some(!c.evidence.iter().any(|e| e.starts_with(&prefix) || e.contains(&named)))
        }
    }
}

/// Follows the login consoles the app opened, from the worker: `LoginStatus` every 10 s while one is open, then,
/// once logged in, when the console closed, or after 15 minutes, the smoke once, and `executors:changed`.
pub fn follow(core: &AppCore) {
    follow_at(core, Instant::now());
}

/// [`follow`] at `now` (the tests move the clock).
pub fn follow_at(core: &AppCore, now: Instant) {
    let due: Vec<(String, String, bool, bool, bool)> = {
        let mut states = lock(&core.executors);
        let mut due = Vec::new();
        for (project, ex) in states.iter_mut() {
            for (name, st) in ex.0.iter_mut() {
                let Some(login) = st.login.as_mut() else { continue };
                let exited = !matches!(login.child.try_wait(), Ok(None));
                let timed_out = now.saturating_duration_since(login.opened) >= POLL_FOR;
                let poll = now >= login.next_poll;
                if poll || exited || timed_out {
                    due.push((project.clone(), name.clone(), poll, exited, timed_out));
                }
            }
        }
        due
    };
    for (project, name, poll, exited, timed_out) in due {
        let Ok((slot, ctx)) = project_ctx(core, &project) else {
            continue;
        };
        let Ok(n) = ExecutorName::new(name.clone()) else {
            continue;
        };
        let mut logged = None;
        if (poll || exited) && !timed_out {
            match adopt::run(core, CliCall::LoginStatus, &slot.repo) {
                Ok(out) => logged = login_state(out, &name),
                // Another step holds the one CLI call: the next tick asks again.
                Err(e) if e.code == ErrorCode::LockTimeout => continue,
                Err(e) => core.log_error("executor login", &e),
            }
        }
        let done = logged == Some(true) || exited || timed_out;
        let changed = with_state(core, &project, &n, |st| {
            let before = st.logged_in;
            if logged.is_some() {
                st.logged_in = logged;
            }
            if let Some(login) = st.login.as_mut() {
                login.next_poll = now + POLL_EVERY;
            }
            if done {
                st.login = None;
            }
            done || before != st.logged_in
        });
        if done {
            run_smoke(core, &project, &slot.repo, &n);
        }
        if changed && let Ok(view) = view_now(core, &project, &ctx) {
            emit(core, &project, &view);
        }
    }
}

/// The Executors fix button of a check (§10.6): `caster executor clone <N>` runs the clone step (its own confirm);
/// `caster executor install <N>` reads the install plan after a confirm, for the Executors section to apply. The
/// name must be listed for the project. Returns whether anything ran.
pub(crate) fn fix(core: &AppCore, project: &str, fix: &str) -> Result<bool, CasterError> {
    let fix = fix.trim();
    let (step, rest) = if let Some(rest) = fix.strip_prefix("caster executor clone ") {
        (ExecutorStepKind::Clone, rest)
    } else if let Some(rest) = fix.strip_prefix("caster executor install ") {
        (ExecutorStepKind::Install, rest)
    } else {
        return Err(CasterError::new(ErrorCode::Usage, "this check has no executor step"));
    };
    let name = rest.split_whitespace().next().unwrap_or_default();
    if step == ExecutorStepKind::Clone {
        return apply(core, project, name, step).map(|(_, ran)| ran);
    }
    let (slot, ctx) = project_ctx(core, project)?;
    let list = read_list(core, &ctx)?;
    let (n, _) = checked_name(&list, name, false)?;
    let message = format!(
        "Reads `caster executor install {} --plan` in {}; nothing is applied by this button. The plan shows in the \
         Executors section, where Install applies it.",
        n.as_str(),
        slot.repo.display()
    );
    if !adopt::confirm_run(core, "Review the executor install", message, "Review install")? {
        return Ok(false);
    }
    executor_plan(core, project, n.as_str(), step)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(enabled: bool, configured: bool, installed: bool) -> ExecutorInfo {
        let mut i = ExecutorInfo::default();
        i.name = "kimi".into();
        i.kind = "kimi".into();
        i.enabled = enabled;
        i.configured = configured;
        i.installed = installed;
        i
    }

    #[test]
    fn executor_steps_are_offered_in_order() {
        assert_eq!(offered(&info(false, false, false), false, None, false), "allow");
        assert_eq!(offered(&info(true, false, false), false, None, false), "configure");
        assert_eq!(offered(&info(true, true, false), false, None, false), "clone");
        assert_eq!(offered(&info(true, true, false), true, None, false), "install");
        assert_eq!(offered(&info(true, true, true), true, Some(false), false), "login");
        assert_eq!(offered(&info(true, true, true), true, Some(true), false), "smoke");
        assert_eq!(offered(&info(true, true, true), true, Some(true), true), "install");
        let n = ExecutorName::new("kimi").unwrap();
        assert!(holds(Step::Configure, &n, Some(&info(false, false, false)), false).is_err());
        assert!(holds(Step::Clone, &n, Some(&info(true, false, false)), false).is_err());
        assert!(holds(Step::Install, &n, Some(&info(true, true, false)), false).is_err());
        assert!(holds(Step::Login, &n, Some(&info(true, true, false)), true).is_err());
        assert!(holds(Step::Smoke, &n, Some(&info(true, true, true)), true).is_ok());
        assert!(holds(Step::Allow, &n, None, false).is_ok());
    }

    #[test]
    fn executor_login_state_reads_the_check_only() {
        let report = |status: CheckStatus, evidence: &[&str]| {
            let mut c = caster_contracts::adopt::CheckResult::new("EXE002", "EXE", status, "m");
            c.evidence = evidence.iter().map(|e| (*e).to_string()).collect();
            let mut r = DoctorReport::default();
            r.checks = vec![c];
            CliOutput::data(serde_json::to_value(r).unwrap())
        };
        assert_eq!(login_state(report(CheckStatus::Pass, &[]), "kimi"), Some(true));
        assert_eq!(login_state(report(CheckStatus::Skip, &[]), "kimi"), None);
        assert_eq!(
            login_state(
                report(
                    CheckStatus::Warn,
                    &["kimi: the CLI has not been logged in with its executor home"]
                ),
                "kimi"
            ),
            Some(false)
        );
        assert_eq!(
            login_state(
                report(
                    CheckStatus::Warn,
                    &["codex: the CLI has not been logged in with its executor home"]
                ),
                "kimi"
            ),
            Some(true)
        );
        assert_eq!(
            login_state(CliOutput::error(CasterError::new(ErrorCode::Io, "x")), "kimi"),
            None
        );
    }
}
