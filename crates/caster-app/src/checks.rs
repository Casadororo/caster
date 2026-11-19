//! Doctor checks shown as redacted text (docs/design/app.md §10.6). D8a has no fix buttons.

use crate::adopt::{self, CliCall};
use crate::ipc::types::{CheckView, ChecksView};
use crate::owner;
use crate::projects::lock;
use crate::state::AppCore;
use caster_contracts::adopt::{CheckStatus, DoctorReport};
use caster_contracts::{CasterError, ErrorCode};
use std::path::Path;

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
            CheckView { check, button: None }
        })
        .collect();
    Ok(ChecksView {
        at: chrono::Utc::now(),
        checks,
    })
}

pub fn checks_run(core: &AppCore, project: &str) -> Result<ChecksView, CasterError> {
    let slot = core.require_slot(project)?;
    let factory = slot.factory().cloned().ok_or_else(|| {
        slot.error
            .clone()
            .unwrap_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the project's config did not load"))
    })?;
    let ctx = factory()?;
    let facts = core.recheck_owner();
    if let Some(reason) = owner::act_refusal(&facts, &ctx) {
        return Err(owner::refused(&reason));
    }
    let checks = doctor(core, &slot.repo)?;
    lock(&core.checks).insert(project.to_string(), checks.clone());
    Ok(checks)
}

fn redact(text: &str) -> String {
    caster_formats::secrets::redact(text)
}
