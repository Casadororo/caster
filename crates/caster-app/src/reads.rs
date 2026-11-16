//! The read impls behind the commands of docs/design/app.md §3.4 (D1a's rows), and the registry allowlist.
//!
//! Every command validates its arguments here, before anything else: a project is a known slot ID, a settings patch
//! has only the known keys. No argument is a path, a URL, a command or a glob. Registry reads go through
//! [`run_read`], which runs only the ops of [`READ_OPS`], each of them `Effect::Read` (checked by a test).

use crate::ipc::types::{AppInfo, ProjectsView, Settings, SmokePage};
use crate::state::AppCore;
use crate::worker::Job;
use caster_contracts::state::StatusSnapshot;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, Effect};
use serde_json::{Map, Value, json};

/// The registry ops the app may run, all `Effect::Read`. D2 adds the read screens' ops.
pub const READ_OPS: &[&str] = &["quota"];

/// Runs an allowlisted registry read and returns its `data`, exactly what the CLI prints with `--json`.
pub fn run_read(core: &AppCore, ctx: &Ctx, op: &str, input: Value) -> Result<Value, CasterError> {
    let allowed = READ_OPS.contains(&op) && core.registry.get(op).is_some_and(|e| matches!(e.effect, Effect::Read));
    if !allowed {
        return Err(CasterError::new(
            ErrorCode::Internal,
            format!("`{op}` is not one of the app's registry reads"),
        ));
    }
    core.registry.run_json(ctx, op, input).map(|r| r.json)
}

/// `app_info`.
pub fn app_info(core: &AppCore) -> AppInfo {
    AppInfo {
        version: crate::version::APP_VERSION.to_string(),
        caster_cli: core.cli_version.clone(),
        owner: core.owner().clone(),
        settings: core.settings(),
        smoke: core.smoke,
        user_config: core
            .user_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| caster_core::config::user_config_path().map(|p| p.to_string_lossy().into_owned())),
    }
}

/// `projects_list`.
pub fn projects_list(core: &AppCore) -> ProjectsView {
    core.projects_view()
}

/// `focus_project`: focuses the slot and queues its round ahead of the others.
pub fn focus_project(core: &AppCore, project: &str) -> Result<ProjectsView, CasterError> {
    let slot = core.require_slot(project)?;
    core.set_focused(&slot.id);
    core.enqueue(Job::Round {
        project: slot.id.clone(),
        force: false,
    });
    Ok(core.projects_view())
}

/// `project_status`: the slot's last snapshot, else one computed now. A round computed here is announced like the
/// worker's (`projects:changed`, `status:changed`), because the worker's own round for the slot then finds nothing
/// new and stays silent: without it the cards would keep the data from before that round.
pub fn project_status(core: &AppCore, project: &str) -> Result<StatusSnapshot, CasterError> {
    let slot = core.require_slot(project)?;
    if let Some(s) = slot.last() {
        return Ok(s);
    }
    if slot.factory().is_none() {
        return Err(slot
            .error
            .clone()
            .unwrap_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the project's config did not load")));
    }
    let (snap, changed) = slot
        .round(false)
        .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the project has no collector"))?;
    if let Some(emit) = core.emitter() {
        crate::worker::publish(core, emit.as_ref(), &slot.id, &snap, changed, false);
    }
    Ok(snap)
}

/// `project_refresh`: a forced round for one project, or for every project, and a quota read.
pub fn project_refresh(core: &AppCore, project: Option<&str>) -> Result<(), CasterError> {
    let ids: Vec<String> = match project {
        Some(p) => vec![core.require_slot(p)?.id.clone()],
        None => core.slots().iter().map(|s| s.id.clone()).collect(),
    };
    for id in ids {
        core.enqueue(Job::Round {
            project: id,
            force: true,
        });
    }
    core.enqueue(Job::Quota);
    Ok(())
}

/// `settings_get`.
pub fn settings_get(core: &AppCore) -> Settings {
    core.settings()
}

/// `settings_set`: applies the known keys, writes `settings.json` and returns the settings.
pub fn settings_set(core: &AppCore, patch: &Value) -> Result<Settings, CasterError> {
    let patch = crate::settings::parse_patch(patch)?;
    let _write = core.settings_write_lock();
    let next = crate::settings::apply(&core.settings(), &patch);
    crate::settings::save(&core.paths, &next)?;
    core.set_settings(next.clone());
    Ok(next)
}

/// `smoke_report`: the page's self-test report, accepted only in `--smoke` mode (§6.4). Its texts are capped:
/// 50 screens, 200 errors and violations, 500 characters each.
pub fn smoke_report(core: &AppCore, mut report: SmokePage) -> Result<(), CasterError> {
    if !core.smoke {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "smoke_report is accepted only in --smoke mode",
        ));
    }
    let cap = |v: &mut Vec<String>| {
        v.truncate(200);
        for s in v.iter_mut() {
            *s = s.chars().take(500).collect();
        }
    };
    report.screens.truncate(50);
    for s in &mut report.screens {
        s.name = s.name.chars().take(40).collect();
    }
    cap(&mut report.errors);
    cap(&mut report.csp_violations);
    core.smoke_put(report);
    Ok(())
}

/// `--dump-ipc`: every read command's answer, with one round per project first. Keys are the command names;
/// `project_status` maps each project ID to its `caster.status/1` (or `caster.error/1` when it has none).
pub fn dump(core: &AppCore) -> Value {
    for s in core.slots() {
        let _ = s.round(false);
    }
    let mut status = Map::new();
    for s in core.slots() {
        let v = match project_status(core, &s.id) {
            Ok(snap) => serde_json::to_value(snap).unwrap_or(Value::Null),
            Err(e) => json!({ "error": e }),
        };
        status.insert(s.id.clone(), v);
    }
    json!({
        "app_info": app_info(core),
        "projects_list": projects_list(core),
        "project_status": status,
        "settings_get": settings_get(core),
    })
}
