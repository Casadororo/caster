//! `diagnostics_get` and `diagnostics_copy` (docs/design/ui.md §5).

use crate::ipc::types::{DiagnosticPaths, DiagnosticVersions, Diagnostics, OwnerFact};
use crate::state::AppCore;
use caster_contracts::{CasterError, ErrorCode};
use std::fmt::Write;

pub fn get(core: &AppCore) -> Diagnostics {
    let facts = core.owner_facts();
    let owner = core.owner();
    let cli_ok = facts
        .cli_version
        .as_deref()
        .is_some_and(|cli| crate::version::same_major_minor(&facts.app_version, cli));
    let launch_reason = facts.launch.reason();
    let owner_facts = vec![
        OwnerFact {
            name: "agent_markers".into(),
            ok: facts.agent_markers.is_empty(),
            detail: if facts.agent_markers.is_empty() {
                "none".into()
            } else {
                facts.agent_markers.join(", ")
            },
        },
        OwnerFact {
            name: "agent_ancestor".into(),
            ok: facts.agent_ancestor.is_none(),
            detail: facts.agent_ancestor.clone().unwrap_or_else(|| "none".into()),
        },
        OwnerFact {
            name: "confined".into(),
            ok: !facts.confined,
            detail: if facts.confined { "confined" } else { "not confined" }.into(),
        },
        OwnerFact {
            name: "cli_version".into(),
            ok: cli_ok,
            detail: facts.cli_version.clone().unwrap_or_else(|| "not found".into()),
        },
        OwnerFact {
            name: "launch".into(),
            ok: facts.launch.holds(),
            detail: launch_reason
                .map(str::to_string)
                .unwrap_or_else(|| facts.launch.word().to_string()),
        },
    ];
    let ops_dir = core
        .focused()
        .and_then(|id| core.slot(&id))
        .and_then(|slot| slot.factory().cloned())
        .and_then(|factory| factory().ok())
        .and_then(|ctx| ctx.project.map(|p| p.ops_dir));
    let app_log = std::fs::read_to_string(core.paths.log())
        .map(|text| {
            let mut lines: Vec<String> = text
                .lines()
                .rev()
                .take(50)
                .map(caster_formats::secrets::redact)
                .collect();
            lines.reverse();
            lines
        })
        .unwrap_or_default();
    Diagnostics {
        versions: DiagnosticVersions {
            app: crate::version::APP_VERSION.into(),
            cli: core.cli_version.clone(),
            plugin_tree: caster_adopt::plugin_tree_hash(),
        },
        paths: DiagnosticPaths {
            data_dir: core.paths.root.display().to_string(),
            user_config: core.user_file.as_ref().map(|p| p.display().to_string()),
            ops_dir: ops_dir.as_ref().map(|p| p.display().to_string()),
        },
        owner,
        owner_facts,
        trace: core.recent_trace(200),
        app_log,
    }
}

/// The same report as plain text. The final redaction covers paths and log lines as well as IPC arguments.
pub fn text(core: &AppCore) -> String {
    let d = get(core);
    let mut out = String::new();
    let _ = writeln!(out, "caster diagnostics");
    let _ = writeln!(out, "app: {}", d.versions.app);
    let _ = writeln!(out, "CLI: {}", d.versions.cli.as_deref().unwrap_or("not found"));
    let _ = writeln!(out, "plugin tree: {}", d.versions.plugin_tree);
    let _ = writeln!(out, "data dir: {}", d.paths.data_dir);
    let _ = writeln!(
        out,
        "user config: {}",
        d.paths.user_config.as_deref().unwrap_or("default")
    );
    let _ = writeln!(
        out,
        "ops dir: {}",
        d.paths.ops_dir.as_deref().unwrap_or("no open project")
    );
    let _ = writeln!(out, "owner acts: {}", d.owner.acts);
    for reason in &d.owner.reasons {
        let _ = writeln!(out, "owner reason: {reason}");
    }
    for fact in &d.owner_facts {
        let _ = writeln!(out, "owner {}: {} ({})", fact.name, fact.ok, fact.detail);
    }
    out.push_str("IPC trace:\n");
    for entry in &d.trace {
        let _ = writeln!(
            out,
            "{} {} {} {}ms {}{}",
            entry.at.to_rfc3339(),
            if entry.event { "event" } else { "command" },
            entry.command,
            entry.duration_ms,
            if entry.ok { "ok" } else { "error" },
            entry.error.as_ref().map(|e| format!(" {e}")).unwrap_or_default()
        );
        if !entry.event {
            let _ = writeln!(out, "  args: {}", entry.args);
        }
    }
    out.push_str("app.log:\n");
    for line in &d.app_log {
        let _ = writeln!(out, "{line}");
    }
    caster_formats::secrets::redact(&out)
}

pub fn copy(core: &AppCore) -> Result<(), CasterError> {
    let deliver = core
        .deliver()
        .ok_or_else(|| CasterError::new(ErrorCode::Io, "the copy service is not available in this mode"))?;
    deliver.copy(&text(core))
}
