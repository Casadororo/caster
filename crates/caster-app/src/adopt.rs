//! Adoption through fixed CLI argument lists (docs/design/app.md §10.3 to §10.5). The picked folder and the init
//! transaction ID stay in Rust; every CLI string is redacted when converted to an IPC view.

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::{
    AdoptStep, AdoptStepKind, AdoptView, ChecksView, DiffLine, FolderView, LineKind, OwnerLanguage, PlanFile, PlanView,
    StepResult, StepState,
};
use crate::projects::lock;
use crate::state::AppCore;
use caster_contracts::adopt::{InitOutput, RollbackOutput, SetupOutput, TxnAction, TxnPlan, TxnResult};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::EnvFacts;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const STDOUT_MAX: usize = 8 * 1024 * 1024;
const FILE_LINES: usize = 400;
const PLAN_LINES: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionId(String);

impl TransactionId {
    pub fn new(id: impl Into<String>) -> Result<Self, CasterError> {
        let id = id.into();
        let valid = !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        if valid {
            Ok(Self(id))
        } else {
            Err(CasterError::new(
                ErrorCode::Usage,
                "the CLI returned an invalid transaction ID",
            ))
        }
    }
}

/// Every process call D8a can make. No webview string becomes an argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCall {
    GitInit,
    InitPlan(OwnerLanguage),
    InitApply(OwnerLanguage),
    SetupPlan,
    SetupApply,
    Rollback(TransactionId),
    Doctor,
}

impl CliCall {
    pub fn argv(&self) -> Vec<String> {
        let lang = |l: &OwnerLanguage| match l {
            OwnerLanguage::En => vec!["--lang".into(), "en".into()],
            OwnerLanguage::PtBr => vec!["--lang".into(), "pt-BR".into()],
        };
        match self {
            CliCall::GitInit => vec!["init".into()],
            CliCall::InitPlan(l) => ["init", "--plan", "--json"]
                .into_iter()
                .map(str::to_string)
                .chain(lang(l))
                .collect(),
            CliCall::InitApply(l) => ["init", "--yes", "--json"]
                .into_iter()
                .map(str::to_string)
                .chain(lang(l))
                .collect(),
            CliCall::SetupPlan => vec!["setup".into(), "--plan".into(), "--json".into()],
            CliCall::SetupApply => vec!["setup".into(), "--yes".into(), "--json".into()],
            CliCall::Rollback(txn) => vec!["rollback".into(), txn.0.clone(), "--yes".into(), "--json".into()],
            CliCall::Doctor => vec!["doctor".into(), "--json".into()],
        }
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(match self {
            CliCall::GitInit => 30,
            CliCall::InitPlan(_) | CliCall::SetupPlan | CliCall::Rollback(_) => 60,
            CliCall::Doctor => 180,
            CliCall::InitApply(_) => 120,
            CliCall::SetupApply => 300,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct CliOutput {
    pub data: Value,
    pub error: Option<CasterError>,
    pub exit: Option<i32>,
}

impl CliOutput {
    pub fn data(data: Value) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    pub fn error(error: CasterError) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

pub trait CasterCli: Send + Sync {
    fn run(&self, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError>;
}

pub struct NativeCli {
    env: EnvFacts,
    exe: Option<PathBuf>,
}

impl NativeCli {
    pub fn new(env: EnvFacts, exe: Option<PathBuf>) -> Self {
        Self { env, exe }
    }
}

impl CasterCli for NativeCli {
    fn run(&self, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError> {
        let git = matches!(call, CliCall::GitInit);
        let program = if git {
            "git".to_string()
        } else {
            crate::version::find_caster(self.exe.as_deref(), crate::version::path_var(&self.env))
                .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no caster CLI beside the app or on PATH"))?
                .to_string_lossy()
                .into_owned()
        };
        let args = call.argv();
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let opts = caster_io::proc::RunOpts {
            cwd: Some(cwd.to_path_buf()),
            timeout: Some(call.timeout()),
            ..Default::default()
        };
        let out = caster_io::proc::run(&program, &refs, &opts)?;
        if out.timed_out {
            return Ok(CliOutput::error(CasterError::new(
                ErrorCode::Io,
                "the step timed out and may not have finished; run `caster rollback --list` in a terminal before retrying",
            )));
        }
        if git {
            return if out.success() {
                Ok(CliOutput::data(Value::Null))
            } else {
                Ok(CliOutput {
                    error: Some(CasterError::new(ErrorCode::GitFailed, redact(first_line(&out.stderr)))),
                    exit: out.code,
                    ..CliOutput::default()
                })
            };
        }
        if out.stdout.len() > STDOUT_MAX {
            return Err(CasterError::new(ErrorCode::Internal, "the CLI's stdout exceeded 8 MiB"));
        }
        let envelope: Value = serde_json::from_str(out.stdout.trim()).map_err(|_| {
            CasterError::new(
                ErrorCode::Internal,
                format!(
                    "the CLI did not return one JSON envelope: {}",
                    redact(first_line(&out.stderr))
                ),
            )
        })?;
        if envelope.get("contract").and_then(Value::as_str) != Some("caster/1") {
            return Err(CasterError::new(
                ErrorCode::Internal,
                "the CLI returned an unsupported envelope",
            ));
        }
        let error = envelope
            .get("error")
            .filter(|e| !e.is_null())
            .map(|e| serde_json::from_value(e.clone()))
            .transpose()
            .map_err(|_| CasterError::new(ErrorCode::Internal, "the CLI returned an invalid error"))?
            .map(redact_error);
        let data = envelope.get("data").cloned().unwrap_or(Value::Null);
        if error.is_none() && data.is_null() {
            return Err(CasterError::new(
                ErrorCode::Internal,
                format!("the CLI returned no data or error: {}", redact(first_line(&out.stderr))),
            ));
        }
        Ok(CliOutput {
            data,
            error,
            exit: out.code,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRecord {
    pub call: CliCall,
    pub cwd: PathBuf,
}

#[derive(Default)]
pub struct FakeCli {
    answers: Mutex<VecDeque<Result<CliOutput, CasterError>>>,
    calls: Mutex<Vec<CliRecord>>,
}

impl FakeCli {
    pub fn new(answers: impl IntoIterator<Item = Result<CliOutput, CasterError>>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn push(&self, answer: Result<CliOutput, CasterError>) {
        lock(&self.answers).push_back(answer);
    }

    pub fn calls(&self) -> Vec<CliRecord> {
        lock(&self.calls).clone()
    }
}

impl CasterCli for FakeCli {
    fn run(&self, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError> {
        lock(&self.calls).push(CliRecord {
            call,
            cwd: cwd.to_path_buf(),
        });
        lock(&self.answers)
            .pop_front()
            .unwrap_or_else(|| Err(CasterError::new(ErrorCode::Internal, "FakeCli has no scripted answer")))
    }
}

/// One call at a time across the app, including fakes.
pub(crate) fn run(core: &AppCore, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError> {
    let _one = core
        .cli_call
        .try_lock()
        .map_err(|_| CasterError::new(ErrorCode::LockTimeout, "another step is running"))?;
    lock(&core.cli)
        .clone()
        .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no caster CLI is connected"))?
        .run(call, cwd)
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("no error output")
}

fn redact(text: &str) -> String {
    caster_formats::secrets::redact(text)
}

pub(crate) fn redact_error(mut error: CasterError) -> CasterError {
    error.message = redact(&error.message);
    if let Some(r) = &mut error.remediation {
        r.command = r.command.as_ref().map(|c| redact(c));
    }
    if let Some(r) = &mut error.recovery {
        match r {
            caster_contracts::Recovery::Run { command } => *command = redact(command),
            caster_contracts::Recovery::AskOwner { question } => *question = redact(question),
            caster_contracts::Recovery::RetryAfter { .. } => {}
            caster_contracts::Recovery::Resume { agent_id } => *agent_id = redact(agent_id),
            _ => {}
        }
    }
    error
}

pub struct Adoption {
    folder: PathBuf,
    project: Option<String>,
    git: AdoptStep,
    init: AdoptStep,
    setup: AdoptStep,
    checks: AdoptStep,
    shown: Option<ShownPlan>,
    checks_view: Option<ChecksView>,
    init_txn: Option<TransactionId>,
    lang: OwnerLanguage,
    busy: Option<String>,
}

#[derive(Clone)]
struct ShownPlan {
    step: AdoptStepKind,
    lang: OwnerLanguage,
    raw: TxnPlan,
    view: PlanView,
}

impl Adoption {
    fn new(folder: PathBuf, project: Option<String>) -> Self {
        let step = |step| AdoptStep {
            step,
            ..AdoptStep::default()
        };
        Self {
            folder,
            project,
            git: step(AdoptStepKind::Git),
            init: step(AdoptStepKind::Init),
            setup: step(AdoptStepKind::Setup),
            checks: step(AdoptStepKind::Checks),
            shown: None,
            checks_view: None,
            init_txn: None,
            lang: OwnerLanguage::En,
            busy: None,
        }
    }

    fn folder_view(&self) -> FolderView {
        FolderView {
            name: self.folder.file_name().map_or_else(
                || self.folder.to_string_lossy().into_owned(),
                |n| n.to_string_lossy().into_owned(),
            ),
            shown: self.folder.to_string_lossy().into_owned(),
            project: self.project.clone(),
        }
    }

    fn view(&self) -> AdoptView {
        AdoptView {
            folder: Some(self.folder_view()),
            steps: vec![
                self.git.clone(),
                self.init.clone(),
                self.setup.clone(),
                self.checks.clone(),
            ],
            plan: self.shown.as_ref().map(|p| p.view.clone()),
            checks: self.checks_view.clone(),
            busy: self.busy.clone(),
        }
    }

    fn step_mut(&mut self, step: AdoptStepKind) -> &mut AdoptStep {
        match step {
            AdoptStepKind::Git => &mut self.git,
            AdoptStepKind::Init => &mut self.init,
            AdoptStepKind::Setup => &mut self.setup,
            AdoptStepKind::Checks => &mut self.checks,
        }
    }
}

pub fn adopt_view(core: &AppCore) -> AdoptView {
    lock(&core.adoption)
        .as_ref()
        .map_or_else(AdoptView::default, Adoption::view)
}

fn folder_check(core: &AppCore, folder: &Path) -> Result<(), CasterError> {
    let facts = core.recheck_owner();
    owner::setup_refusal(&facts, &core.env, folder, &core.user).map_or(Ok(()), |r| Err(owner::refused(&r)))
}

use crate::owner;

fn no_repository(error: &CasterError) -> bool {
    error.code == ErrorCode::NotFound
        && error.remediation.as_ref().and_then(|r| r.command.as_deref()) == Some("git init")
}

fn init_output(core: &AppCore, folder: &Path, lang: OwnerLanguage) -> Result<InitOutput, CasterError> {
    let out = run(core, CliCall::InitPlan(lang), folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.init/1 data"))
}

fn setup_output(core: &AppCore, folder: &Path, apply: bool) -> Result<SetupOutput, CasterError> {
    let call = if apply { CliCall::SetupApply } else { CliCall::SetupPlan };
    let out = run(core, call, folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.setup/1 data"))
}

fn init_apply_output(core: &AppCore, folder: &Path, lang: OwnerLanguage) -> Result<InitOutput, CasterError> {
    let out = run(core, CliCall::InitApply(lang), folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.init/1 data"))
}

fn show_init(a: &mut Adoption, out: InitOutput, lang: OwnerLanguage) {
    a.lang = lang;
    if out.plan.steps.is_empty() {
        a.init.state = StepState::Skipped;
        a.init.note = "already adopted; setup comes next".into();
        a.setup.state = StepState::Todo;
        a.shown = None;
    } else {
        a.init.state = StepState::Todo;
        a.init.note = format!("{} file and git config steps", out.plan.steps.len());
        a.shown = Some(ShownPlan {
            step: AdoptStepKind::Init,
            lang,
            view: plan_view(AdoptStepKind::Init, &out.plan, Some(&out.preset), &out.chained, out.lfs),
            raw: out.plan,
        });
    }
}

fn show_setup(a: &mut Adoption, out: SetupOutput) {
    if out.plan.steps.is_empty() {
        a.setup.state = StepState::Skipped;
        a.setup.note = "already set up on this machine".into();
        a.shown = None;
    } else {
        a.setup.state = StepState::Todo;
        a.setup.note = format!("{} file steps", out.plan.steps.len());
        a.shown = Some(ShownPlan {
            step: AdoptStepKind::Setup,
            lang: a.lang,
            view: plan_view(AdoptStepKind::Setup, &out.plan, None, &[], false),
            raw: out.plan,
        });
    }
}

pub fn adopt_pick(core: &AppCore) -> Result<AdoptView, CasterError> {
    let initial = core
        .launch
        .project_dir
        .clone()
        .unwrap_or_else(|| core.paths.root.clone());
    folder_check(core, &initial)?;
    let confirm = core.confirm()?;
    let folder = {
        let _dialog = core.confirm_slot().take()?;
        confirm.pick_folder()
    };
    let Some(folder) = folder else {
        return Ok(adopt_view(core));
    };
    let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
    folder_check(core, &folder)?;
    let project = core
        .slots()
        .iter()
        .find(|s| caster_op::same_path(&s.repo, &folder))
        .map(|s| s.id.clone());
    if let Some(id) = &project {
        core.set_focused(id);
    }
    let mut a = Adoption::new(folder, project);
    if a.project.is_some() {
        for step in [&mut a.git, &mut a.init, &mut a.setup, &mut a.checks] {
            step.state = StepState::Skipped;
            step.note = "already listed as a project".into();
        }
        *lock(&core.adoption) = Some(a);
        return Ok(adopt_view(core));
    }
    a.git.note = "checking the repository".into();
    match init_output(core, &a.folder, a.lang) {
        Ok(out) => {
            a.git.state = StepState::Skipped;
            a.git.note = "already a git repository".into();
            show_init(&mut a, out, OwnerLanguage::En);
        }
        Err(e) if no_repository(&e) => {
            a.git.note = "not a git repository; initialise it first".into();
            a.init.note = "waits for git init".into();
        }
        Err(e) => {
            a.git.state = StepState::Refused;
            a.git.result = Some(failure(e, None, false));
            a.git.note = "caster init refused this folder".into();
        }
    }
    *lock(&core.adoption) = Some(a);
    Ok(adopt_view(core))
}

pub fn adopt_plan(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    if matches!(step, AdoptStepKind::Git | AdoptStepKind::Checks) {
        return Err(CasterError::new(ErrorCode::Usage, "adopt_plan's step is init or setup"));
    }
    let folder = lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
    folder_check(core, &folder)?;
    let mut guard = lock(&core.adoption);
    let a = guard.as_mut().expect("folder checked");
    match step {
        AdoptStepKind::Init => {
            let lang = lang.unwrap_or(a.lang);
            a.busy = Some("running caster init --plan…".into());
            match init_output(core, &a.folder, lang) {
                Ok(out) => show_init(a, out, lang),
                Err(e) => {
                    a.init.state = StepState::Failed;
                    a.init.result = Some(failure(e, None, false));
                }
            }
        }
        AdoptStepKind::Setup => {
            a.busy = Some("running caster setup --plan…".into());
            match setup_output(core, &a.folder, false) {
                Ok(out) => show_setup(a, out),
                Err(e) => {
                    a.setup.state = StepState::Failed;
                    a.setup.result = Some(failure(e, None, false));
                }
            }
        }
        _ => {}
    }
    a.busy = None;
    Ok(a.view())
}

fn same_plan(a: &TxnPlan, b: &TxnPlan) -> bool {
    a.steps.len() == b.steps.len()
        && a.steps
            .iter()
            .zip(&b.steps)
            .all(|(a, b)| a.path == b.path && a.action == b.action && a.diff == b.diff)
}

fn action(action: TxnAction) -> String {
    format!("{action:?}").to_lowercase()
}

fn line_kind(line: &str) -> LineKind {
    match line.as_bytes().first() {
        Some(b'+') => LineKind::Add,
        Some(b'-') => LineKind::Del,
        Some(b'@') => LineKind::Hunk,
        Some(b' ') | None => LineKind::Ctx,
        _ => LineKind::Meta,
    }
}

fn plan_view(step: AdoptStepKind, plan: &TxnPlan, preset: Option<&str>, chained: &[String], lfs: bool) -> PlanView {
    let mut remaining = PLAN_LINES;
    let mut total_hidden = 0_u32;
    let files = plan
        .steps
        .iter()
        .map(|s| {
            let all: Vec<&str> = s.diff.lines().collect();
            let file_hidden = all.len().saturating_sub(FILE_LINES);
            let take = all.len().min(FILE_LINES).min(remaining);
            remaining = remaining.saturating_sub(take);
            let hidden = all.len().saturating_sub(take);
            total_hidden = total_hidden.saturating_add(u32::try_from(hidden).unwrap_or(u32::MAX));
            PlanFile {
                path: redact(&s.path),
                action: action(s.action),
                lines: all
                    .into_iter()
                    .take(take)
                    .map(|line| DiffLine {
                        kind: line_kind(line),
                        text: redact(line),
                    })
                    .collect(),
                hidden_lines: u32::try_from(file_hidden).unwrap_or(u32::MAX),
            }
        })
        .collect();
    PlanView {
        step: match step {
            AdoptStepKind::Init => "init",
            AdoptStepKind::Setup => "setup",
            _ => "step",
        }
        .into(),
        preset: preset.map(redact),
        chained: chained.iter().map(|s| redact(s)).collect(),
        lfs,
        files,
        hidden_lines: total_hidden,
    }
}

fn failure(error: CasterError, exit: Option<i32>, undo: bool) -> StepResult {
    let transaction = matches!(error.code, ErrorCode::TxnFailed | ErrorCode::TxnConflict);
    StepResult {
        ok: false,
        error: Some(redact_error(error)),
        exit,
        undo,
        note: if transaction {
            "nothing was changed".into()
        } else {
            "the step did not complete".into()
        },
        ..StepResult::default()
    }
}

fn applied(result: &TxnResult, undo: bool) -> StepResult {
    StepResult {
        ok: true,
        txn: Some(redact(&result.id)),
        applied: result.applied.iter().map(|p| redact(p)).collect(),
        rolled_back: result.rolled_back,
        undo,
        note: if undo {
            "the app-applied init was rolled back".into()
        } else {
            "applied as one transaction".into()
        },
        ..StepResult::default()
    }
}

fn summary(plan: &TxnPlan) -> String {
    let creates = plan
        .steps
        .iter()
        .filter(|s| matches!(s.action, TxnAction::Create))
        .count();
    format!(
        "creates {creates} paths and changes {} others; one transaction, Undo restores init before setup",
        plan.steps.len().saturating_sub(creates)
    )
}

fn confirm_run(core: &AppCore, title: &str, message: String, label: &str) -> Result<bool, CasterError> {
    let confirm = core.confirm()?;
    let _dialog = core.confirm_slot().take()?;
    Ok(confirm.ask(&ConfirmRequest::run(title, message, label)) == Choice::Run)
}

pub fn adopt_apply(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    if matches!(step, AdoptStepKind::Checks) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "adopt_apply's step is git, init or setup",
        ));
    }
    let folder = lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
    folder_check(core, &folder)?;
    match step {
        AdoptStepKind::Git => apply_git(core, &folder),
        AdoptStepKind::Init | AdoptStepKind::Setup => apply_plan(core, step, lang),
        _ => unreachable!(),
    }
}

fn apply_git(core: &AppCore, folder: &Path) -> Result<AdoptView, CasterError> {
    let lang = lock(&core.adoption).as_ref().map_or(OwnerLanguage::En, |a| a.lang);
    match init_output(core, folder, lang) {
        Ok(out) => {
            let mut guard = lock(&core.adoption);
            let a = guard.as_mut().expect("folder checked");
            a.git.state = StepState::Skipped;
            a.git.note = "the folder became a git repository".into();
            show_init(a, out, lang);
            return Ok(a.view());
        }
        Err(e) if no_repository(&e) => {}
        Err(e) => return Err(e),
    }
    if !confirm_run(
        core,
        "Initialise repository",
        format!("Runs `git init` in {}. Creates git's metadata only.", folder.display()),
        "Initialise",
    )? {
        return Ok(adopt_view(core));
    }
    folder_check(core, folder)?;
    let out = run(core, CliCall::GitInit, folder)?;
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().expect("folder checked");
        if let Some(e) = out.error {
            a.git.state = StepState::Failed;
            a.git.result = Some(failure(e, out.exit, false));
            return Ok(a.view());
        }
        a.git.state = StepState::Done;
        a.git.note = "initialised".into();
        a.git.result = Some(StepResult {
            ok: true,
            exit: out.exit,
            note: "git repository initialised".into(),
            ..StepResult::default()
        });
        match init_output(core, folder, lang) {
            Ok(out) => show_init(a, out, lang),
            Err(e) => {
                a.init.state = StepState::Failed;
                a.init.result = Some(failure(e, None, false));
            }
        }
    }
    run_checks_after(core, folder);
    Ok(adopt_view(core))
}

fn apply_plan(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    let (folder, shown) = {
        let guard = lock(&core.adoption);
        let a = guard.as_ref().expect("folder checked");
        (a.folder.clone(), a.shown.clone())
    };
    let Some(shown) = shown.filter(|p| p.step == step) else {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "read the current plan before applying it",
        ));
    };
    let lang = lang.unwrap_or(shown.lang);
    let fresh = match step {
        AdoptStepKind::Init => init_output(core, &folder, lang).map(|o| o.plan),
        AdoptStepKind::Setup => setup_output(core, &folder, false).map(|o| o.plan),
        _ => unreachable!(),
    }?;
    if !same_plan(&shown.raw, &fresh) {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().expect("folder checked");
        a.shown = Some(ShownPlan {
            step,
            lang,
            view: plan_view(step, &fresh, None, &[], false),
            raw: fresh,
        });
        let current = a.step_mut(step);
        current.state = StepState::Refused;
        current.note = "the folder changed since you read the plan; read it again".into();
        current.result = None;
        return Ok(a.view());
    }
    let (title, label) = match step {
        AdoptStepKind::Init => ("Apply caster init", "Apply init"),
        AdoptStepKind::Setup => ("Run caster setup", "Run setup"),
        _ => unreachable!(),
    };
    let message = format!(
        "Runs `caster {}` in {}. {}",
        if matches!(step, AdoptStepKind::Init) {
            "init --yes"
        } else {
            "setup --yes"
        },
        folder.display(),
        summary(&fresh)
    );
    if !confirm_run(core, title, message, label)? {
        return Ok(adopt_view(core));
    }
    folder_check(core, &folder)?;
    let answer = match step {
        AdoptStepKind::Init => init_apply_output(core, &folder, lang).map(|o| (o.plan, o.result)),
        AdoptStepKind::Setup => setup_output(core, &folder, true).map(|o| (o.plan, o.result)),
        _ => unreachable!(),
    };
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().expect("folder checked");
        match answer {
            Err(e) => {
                let current = a.step_mut(step);
                current.state = StepState::Failed;
                current.result = Some(failure(e, None, false));
                current.note = "apply failed".into();
            }
            Ok((applied_plan, result)) => {
                let differs = !same_plan(&shown.raw, &applied_plan);
                let Some(result) = result else {
                    let current = a.step_mut(step);
                    current.state = StepState::Failed;
                    current.result = Some(failure(
                        CasterError::new(ErrorCode::Internal, "the apply returned no transaction result"),
                        None,
                        false,
                    ));
                    return Ok(a.view());
                };
                if step == AdoptStepKind::Init {
                    a.init_txn = Some(TransactionId::new(result.id.clone())?);
                }
                let mut view = applied(&result, false);
                if differs {
                    view.note = "applied, but the apply's plan differed from the plan shown; review the result".into();
                }
                let current = a.step_mut(step);
                current.state = StepState::Done;
                current.result = Some(view);
                current.note = if differs {
                    "applied with a changed-plan warning".into()
                } else {
                    "done".into()
                };
                a.shown = None;
            }
        }
    }
    run_checks_after(core, &folder);
    Ok(adopt_view(core))
}

pub fn adopt_undo(core: &AppCore) -> Result<AdoptView, CasterError> {
    let (folder, txn) = {
        let guard = lock(&core.adoption);
        let a = guard
            .as_ref()
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
        if a.setup.state == StepState::Done {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "Undo init is unavailable after setup",
            ));
        }
        let txn = a
            .init_txn
            .clone()
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "the app has applied no init to undo"))?;
        (a.folder.clone(), txn)
    };
    folder_check(core, &folder)?;
    if !confirm_run(
        core,
        "Undo caster init",
        format!("Rolls back only transaction {} in {}.", txn.0, folder.display()),
        "Undo init",
    )? {
        return Ok(adopt_view(core));
    }
    folder_check(core, &folder)?;
    let out = run(core, CliCall::Rollback(txn), &folder)?;
    let mut guard = lock(&core.adoption);
    let a = guard.as_mut().expect("folder checked");
    if let Some(e) = out.error {
        a.init.state = StepState::Failed;
        a.init.result = Some(failure(e, out.exit, true));
        return Ok(a.view());
    }
    let rollback: RollbackOutput = serde_json::from_value(out.data)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.rollback/1 data"))?;
    let result = rollback
        .result
        .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the rollback returned no result"))?;
    a.init.state = StepState::Todo;
    a.init.result = Some(applied(&result, true));
    a.init.note = "undone; plan init again to reapply".into();
    a.init_txn = None;
    Ok(a.view())
}

pub fn adopt_close(core: &AppCore) -> AdoptView {
    *lock(&core.adoption) = None;
    AdoptView::default()
}

fn run_checks_after(core: &AppCore, folder: &Path) {
    let result = crate::checks::doctor(core, folder);
    let mut guard = lock(&core.adoption);
    let Some(a) = guard.as_mut() else { return };
    match result {
        Ok(checks) => {
            a.checks.state = if checks
                .checks
                .iter()
                .any(|c| c.check.status == caster_contracts::adopt::CheckStatus::Fail)
            {
                StepState::Failed
            } else {
                StepState::Done
            };
            a.checks.note = format!("{} checks", checks.checks.len());
            a.checks_view = Some(checks);
        }
        Err(e) => {
            a.checks.state = StepState::Failed;
            a.checks.result = Some(failure(e, None, false));
            a.checks.note = "checks did not run".into();
        }
    }
}
