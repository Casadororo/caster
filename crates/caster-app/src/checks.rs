//! Doctor checks and the closed fix-button table (docs/design/app.md §10.6).

use crate::adopt::{self, CliCall};
use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::{AdoptStepKind, CheckView, ChecksView};
use crate::owner;
use crate::projects::lock;
use crate::state::AppCore;
use caster_contracts::adopt::{CheckStatus, DoctorReport};
use caster_contracts::flow::GateInstallOutput;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::Ctx;
use std::path::Path;

/// The fixes with a button (§10.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FixKind {
    Init,
    Setup,
    Gate,
    Executors,
    Attest,
}

pub(crate) fn fix_kind(fix: &str) -> Option<FixKind> {
    let fix = fix.trim();
    match fix {
        "caster init --plan" => Some(FixKind::Init),
        "caster setup --yes" => Some(FixKind::Setup),
        "caster gate install" => Some(FixKind::Gate),
        _ if fix.starts_with("caster attest-private --remote ") => Some(FixKind::Attest),
        _ if fix.starts_with("caster executor clone ") || fix.starts_with("caster executor install ") => {
            Some(FixKind::Executors)
        }
        _ => None,
    }
}

fn button(fix: Option<&str>) -> Option<String> {
    let label = match fix_kind(fix?)? {
        FixKind::Init => "Review init…",
        FixKind::Setup => "Run setup…",
        FixKind::Gate => "Install the hooks…",
        FixKind::Executors => "Executors",
        FixKind::Attest => "Attest…",
    };
    Some(label.into())
}

pub(crate) fn doctor(core: &AppCore, cwd: &Path) -> Result<ChecksView, CasterError> {
    let out = adopt::run(core, CliCall::Doctor, cwd)?;
    if let Some(e) = out.error {
        return Err(adopt::redact_error(e));
    }
    let mut report: DoctorReport = serde_json::from_value(out.data)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.doctor/1 data"))?;
    report.checks.sort_by_key(|c| match c.status {
        CheckStatus::Fail => 0,
        CheckStatus::Warn => 1,
        CheckStatus::Pass | CheckStatus::Skip => 2,
        _ => 3,
    });
    let checks = report
        .checks
        .into_iter()
        .map(|mut check| {
            check.id = redact(&check.id);
            check.family = redact(&check.family);
            check.message = redact(&check.message);
            check.evidence = check.evidence.iter().map(|e| redact(e)).take(5).collect();
            check.fix = check.fix.as_ref().map(|f| redact(f));
            let button = button(check.fix.as_deref());
            CheckView { check, button }
        })
        .collect();
    Ok(ChecksView {
        at: chrono::Utc::now(),
        checks,
    })
}

fn project_ctx(core: &AppCore, project: &str) -> Result<(std::sync::Arc<crate::projects::Slot>, Ctx), CasterError> {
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

pub fn checks_run(core: &AppCore, project: &str) -> Result<ChecksView, CasterError> {
    let (slot, ctx) = project_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    let checks = doctor(core, &slot.repo)?;
    lock(&core.checks).insert(project.to_string(), checks.clone());
    Ok(checks)
}

fn confirm(core: &AppCore, title: &str, message: String, label: &str) -> Result<bool, CasterError> {
    let dialog = core.confirm()?;
    let _slot = core.confirm_slot().take()?;
    Ok(dialog.ask(&ConfirmRequest::run(title, message, label)) == Choice::Run)
}

fn gate_output(core: &AppCore, cwd: &Path, plan: bool) -> Result<GateInstallOutput, CasterError> {
    let call = if plan {
        CliCall::GateInstallPlan
    } else {
        CliCall::GateInstall
    };
    let out = adopt::run(core, call, cwd)?;
    if let Some(e) = out.error {
        return Err(adopt::redact_error(e));
    }
    serde_json::from_value(out.data)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.gate.install/1 data"))
}

pub fn checks_fix(core: &AppCore, project: &str, check: &str) -> Result<ChecksView, CasterError> {
    let current = lock(&core.checks)
        .get(project)
        .cloned()
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "run the project's checks first"))?;
    let found = current
        .checks
        .iter()
        .find(|c| c.check.id == check)
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "the check is not in the project's last run"))?;
    let kind = fix_kind(found.check.fix.as_deref().unwrap_or(""))
        .filter(|_| found.button.is_some())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "this check has no fix button"))?;
    let (slot, ctx) = project_ctx(core, project)?;
    owner_gate(core, &ctx)?;

    if matches!(kind, FixKind::Gate) {
        if !gate_fix(core, &slot.repo, &|| owner_gate(core, &ctx))? {
            return Ok(current);
        }
        return checks_run(core, project);
    }

    if matches!(kind, FixKind::Executors) {
        // The executor's real step (D8c): the clone with its own confirm, or the install plan to review; the name is
        // the one the fix names, kept in Rust, and must be an executor `executor.list` shows for the project.
        let fix = found.check.fix.clone().unwrap_or_default();
        if !crate::executors::fix(core, project, &fix)? {
            return Ok(current);
        }
        return checks_run(core, project);
    }

    let (title, message, label) = match kind {
        FixKind::Init => (
            "Review caster init",
            format!(
                "Reads caster init's plan in {}; nothing is applied by this button.",
                slot.repo.display()
            ),
            "Review init",
        ),
        FixKind::Setup => (
            "Review caster setup",
            format!(
                "Reads caster setup's plan in {}; nothing is applied by this button.",
                slot.repo.display()
            ),
            "Review setup",
        ),
        FixKind::Attest => {
            if !attest_fix(core, &ctx, &slot.repo)? {
                return Ok(current);
            }
            return checks_run(core, project);
        }
        FixKind::Gate | FixKind::Executors => unreachable!(),
    };
    if !confirm(core, title, message, label)? {
        return Ok(current);
    }
    owner_gate(core, &ctx)?;
    match kind {
        FixKind::Init | FixKind::Setup => {
            let step = if kind == FixKind::Init {
                AdoptStepKind::Init
            } else {
                AdoptStepKind::Setup
            };
            adopt::project_plan(core, slot.repo.clone(), project, step)?;
        }
        FixKind::Gate | FixKind::Executors | FixKind::Attest => unreachable!(),
    }
    checks_run(core, project)
}

/// "Install the hooks…" in `cwd`: the fixed plan, a native confirm, the owner check `recheck` again, then the
/// install. False when the owner cancelled.
pub(crate) fn gate_fix(
    core: &AppCore,
    cwd: &Path,
    recheck: &dyn Fn() -> Result<(), CasterError>,
) -> Result<bool, CasterError> {
    let plan = gate_output(core, cwd, true)?;
    // The plan's names are CLI text: redacted like every CLI text the app shows (§10.10).
    let message = format!(
        "Installs the generated hooks in {}. Hooks: {}. Chained managers: {}. Git LFS: {}.",
        crate::paths::plain(cwd).display(),
        redact(&plan.hooks.join(", ")),
        if plan.chained.is_empty() {
            "none".into()
        } else {
            redact(&plan.chained.join(", "))
        },
        plan.lfs
    );
    if !confirm(core, "Install the hooks", message, "Install the hooks")? {
        return Ok(false);
    }
    recheck()?;
    gate_output(core, cwd, false)?;
    Ok(true)
}

/// "Attest…": the owner act `attest-private` for the project's configured remote, in-process with the app's
/// provenance, after a native confirm that names the remote's URL. False when the owner cancelled.
pub(crate) fn attest_fix(core: &AppCore, ctx: &Ctx, repo: &Path) -> Result<bool, CasterError> {
    let remote = ctx.project()?.config.git.remote.clone();
    let url = caster_io::gitx::Git::open(repo)?.remote_url(&remote, false)?;
    // Credentials in the URL are scrubbed, and the URL and the remote name pass the full secret redaction like every
    // other text a dialog shows (§10.10).
    let url = redact(&caster_io::gitx::scrub_urls(url.trim()));
    if !confirm(
        core,
        "Attest that the private origin is private",
        format!(
            "Records an app-provenance attestation for remote {} at {url}.",
            redact(&remote)
        ),
        "Attest",
    )? {
        return Ok(false);
    }
    owner_gate(core, ctx)?;
    crate::acts::run_act(core, ctx, "attest-private", serde_json::json!({"remote": remote}))?;
    Ok(true)
}

/// The app's context on a folder that setup made a project (the setup flow's Attest): the act's own owner check
/// runs on it.
pub(crate) fn folder_ctx(core: &AppCore, folder: &Path) -> Result<Ctx, CasterError> {
    let mut opts = caster_op::GlobalOpts::default();
    opts.json = true;
    opts.project = Some(folder.to_path_buf());
    opts.config = crate::projects::explicit_user_config(&core.launch, &core.env);
    let mut ctx = caster::app_context(&opts, core.env.clone())?;
    ctx.set_surface(caster_op::Surface::App);
    Ok(ctx)
}

fn redact(text: &str) -> String {
    adopt::redact(text)
}
