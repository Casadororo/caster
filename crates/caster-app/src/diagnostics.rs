//! `diagnostics_get` and `diagnostics_copy` (docs/design/ui.md §5), and `frontend_error`, the crash report of a
//! screen's error boundary (§5.5, E4).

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

/// The longest screen name of a crash report.
pub const SCREEN_MAX: usize = 40;
/// The longest error name of a crash report.
pub const CRASH_NAME_MAX: usize = 200;
/// The longest message of a crash report.
pub const CRASH_MESSAGE_MAX: usize = 2000;
/// The longest stack, or component stack, of a crash report.
pub const CRASH_STACK_MAX: usize = 8000;
/// How many lines of a crash's stack, and of its component stack, `app.log` keeps.
const CRASH_LINES: usize = 20;
/// The longest line `app.log` keeps of a crash report.
const CRASH_LINE_MAX: usize = 300;

/// What a screen's error boundary caught (`frontend_error`, docs/design/ui.md §5.5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrashReport {
    /// The screen that threw (`agents`), or `app` for the frame.
    pub screen: String,
    /// The error's name (`TypeError`).
    pub name: String,
    pub message: String,
    /// The error's stack, as the webview gives it.
    pub stack: String,
    /// React's component stack.
    pub component_stack: String,
}

/// Whether `c` would break a crash report's line or change how it reads: a control character, the line and
/// paragraph separators (U+2028, U+2029), or a bidi embedding, override or isolate (U+202A to U+202E, U+2066 to
/// U+2069).
fn crash_blank(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// One line of a crash report as `app.log` keeps it: control, separator and bidi characters as spaces, trimmed,
/// clipped. The caller redacts the whole text first, so a cut never keeps part of a secret.
fn crash_line(s: &str) -> String {
    let s: String = s.chars().map(|c| if crash_blank(c) { ' ' } else { c }).collect();
    let s = s.trim();
    if s.chars().count() <= CRASH_LINE_MAX {
        return s.to_string();
    }
    let head: String = s.chars().take(CRASH_LINE_MAX).collect();
    format!("{head}…")
}

/// The lines of a crash report: a header line `<time> frontend_error <screen>: <name>: <message>`, then the first
/// lines of the stack and of the component stack, indented. The report is secret-linted: each text is redacted whole
/// before it is cut into lines and clipped, so no part of a secret survives a cut, and the report is redacted again
/// as written. A secret is never written, and the rest of the report is still kept.
pub fn crash_report(report: &CrashReport, now: chrono::DateTime<chrono::Utc>) -> String {
    use caster_formats::secrets::redact;
    let screen = Some(crash_line(&redact(&report.screen)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "app".into());
    let name = Some(crash_line(&redact(&report.name)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Error".into());
    let message = redact(&report.message);
    let message = crash_line(message.lines().next().unwrap_or_default());
    let mut out = format!(
        "{} frontend_error {screen}: {name}: {message}\n",
        now.format("%Y-%m-%dT%H:%M:%SZ")
    );
    for (what, text) in [("stack", &report.stack), ("component", &report.component_stack)] {
        let text = redact(text);
        for l in text.lines().map(crash_line).filter(|l| !l.is_empty()).take(CRASH_LINES) {
            let _ = writeln!(out, "  {what}: {l}");
        }
    }
    redact(&out)
}

/// `frontend_error`: writes a screen's crash to `app.log`, where Diagnostics and Copy diagnostics read it. A text
/// over its cap is `USAGE` and nothing is written; the front end clips before it sends.
pub fn frontend_error(core: &AppCore, report: &CrashReport) -> Result<(), CasterError> {
    let fields = [
        ("screen", &report.screen, SCREEN_MAX),
        ("name", &report.name, CRASH_NAME_MAX),
        ("message", &report.message, CRASH_MESSAGE_MAX),
        ("stack", &report.stack, CRASH_STACK_MAX),
        ("component stack", &report.component_stack, CRASH_STACK_MAX),
    ];
    for (what, text, max) in fields {
        if text.chars().count() > max {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the crash report's {what} is longer than {max} characters"),
            ));
        }
    }
    crate::state::append_log_text(&core.paths, &crash_report(report, chrono::Utc::now()));
    Ok(())
}
