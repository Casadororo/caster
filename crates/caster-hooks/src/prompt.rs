//! UserPromptSubmit and SessionStart (architecture §10.4, §10.5): owner acts with provenance, the orchestrator
//! registration, the agent-shell marker, the version handshake and the orchestrator's card.
//!
//! An owner act is recorded only from a prompt the owner typed: never when the environment carries
//! `CASTER_AGENT_SHELL` (a session an agent started), never in a print/SDK session (V5), never when the prompt
//! carries a relay marker of `fixtures/hooks/relay_markers.toml` (V6), and never for a subagent. The trimmed
//! prompt must also be exactly one of the short forms `caster_core::owner::match_owner_act` reads.

use crate::Call;
use crate::facts;
use crate::files;
use crate::util;
use caster_contracts::hook::{HookEvent, HookOutput};
use caster_contracts::ledger::{
    ActKind, Event, OwnerAct, Provenance, Role, RoleVia, SessionRole, Source, UserPromptProvenance,
};
use caster_core::ids::IdGrammar;
use caster_io::opsfs::OpsLock;
use serde::Deserialize;
use std::path::Path;
use std::sync::LazyLock;

/// The slash command of the orchestrator registration.
const ORCHESTRATE: &str = "/caster:orchestrate";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RelayMarkers {
    markers: Vec<String>,
}

/// The relay markers, lowercased (`fixtures/hooks/relay_markers.toml`).
static RELAY_MARKERS: LazyLock<Vec<String>> = LazyLock::new(|| {
    toml::from_str::<RelayMarkers>(include_str!("../../../fixtures/hooks/relay_markers.toml"))
        .map(|m| {
            m.markers
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
});

/// Entrypoints of sessions nobody types into: print mode and the SDKs (V5).
fn is_print_entrypoint(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    v.starts_with("sdk") || v.contains("print") || v == "headless" || v.contains("github-action") || v == "mcp"
}

/// Why a prompt cannot carry an owner act, or `None` when it can.
pub(crate) fn refusal(c: &Call, prompt: &str) -> Option<&'static str> {
    if c.agent_id().is_some() || crate::role::is_subagent(c.role) {
        return Some("the prompt comes from a subagent");
    }
    if c.ctx
        .env
        .get("CASTER_AGENT_SHELL")
        .is_some_and(|v| !v.trim().is_empty())
    {
        return Some("the session was started from an agent's shell (CASTER_AGENT_SHELL)");
    }
    let entry_env = c.ctx.env.get("CLAUDE_CODE_ENTRYPOINT").unwrap_or("");
    let entry_input = c.input.extra.get("entrypoint").and_then(|v| v.as_str()).unwrap_or("");
    if is_print_entrypoint(entry_env) || is_print_entrypoint(entry_input) {
        return Some("the session runs in print or SDK mode");
    }
    let lower = prompt.to_ascii_lowercase();
    if RELAY_MARKERS.iter().any(|m| lower.contains(m.as_str())) {
        return Some("the prompt carries a relayed message");
    }
    None
}

/// The UserPromptSubmit handler.
pub(crate) fn user_prompt(c: &Call) -> HookOutput {
    let prompt = c.input.prompt.as_deref().unwrap_or("");
    let Some(ops) = c.ops() else {
        return HookOutput::default();
    };
    let mut lines: Vec<String> = Vec::new();
    let p = prompt.trim();
    if let Some(rest) = p.strip_prefix(ORCHESTRATE)
        && (rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        lines.push(orchestrate(c, ops, prompt, rest.trim()));
    } else if let Some(act) = owner_act(c, p) {
        match refusal(c, prompt) {
            Some(why) => lines.push(format!("Not recorded as an owner act: {why}.")),
            None => lines.push(record_act(c, ops, prompt, act)),
        }
    }
    if let Some(h) = facts::hold_sentence(&files::hold(ops)) {
        lines.push(h);
    }
    if lines.is_empty() {
        return HookOutput::default();
    }
    HookOutput::context(HookEvent::UserPrompt, lines.join("\n"))
}

/// The owner act a trimmed prompt is (the locale's and `[owner]`'s words).
fn owner_act(c: &Call, p: &str) -> Option<OwnerAct> {
    let cfg = &c.project.config;
    let loc = caster_core::locale::resolve(cfg);
    caster_core::owner::match_owner_act(p, &loc, &cfg.owner)
}

/// The registration of `/caster:orchestrate [<nonce>]`: with a nonce, through the up token (the fallback when the
/// session's environment does not reach the hooks, V12); bare, as an owner act typed under the owner-prompt
/// conditions.
fn orchestrate(c: &Call, ops: &Path, prompt: &str, nonce: &str) -> String {
    let session = c.session();
    if session.is_empty() {
        return "Orchestrator not registered: the prompt carries no session ID.".into();
    }
    if !nonce.is_empty() {
        if nonce.split_whitespace().count() != 1
            || c.agent_id().is_some()
            || crate::role::is_subagent(c.role)
            || crate::role::engine_step(&c.ctx.env).is_some()
        {
            return "Orchestrator not registered: the prompt is not `/caster:orchestrate <nonce>`.".into();
        }
        let now = c.now();
        let r = files::lock(ops).and_then(|lock| {
            if !files::consume_up_token(ops, &lock, nonce, now) {
                return Ok(false);
            }
            register(c, ops, &lock, RoleVia::UpToken)?;
            Ok(true)
        });
        return match files::logged(ops, now, "user-prompt", c.role, r) {
            Some(true) => format!("This session is the orchestrator of {} (up token).", c.project.id),
            Some(false) => "Orchestrator not registered: the up token is missing, used or expired.".into(),
            None => "Orchestrator not registered: the ops dir could not be written.".into(),
        };
    }
    if let Some(why) = refusal(c, prompt) {
        return format!("Orchestrator not registered: {why}.");
    }
    let now = c.now();
    let r = files::lock(ops).and_then(|lock| {
        register(c, ops, &lock, RoleVia::UserPrompt)?;
        let mut a = OwnerAct::default();
        a.act = ActKind::ClaimOrchestrator;
        append_act(c, ops, &lock, prompt, a)
    });
    match files::logged(ops, now, "user-prompt", c.role, r) {
        Some(()) => format!("This session is the orchestrator of {} (owner prompt).", c.project.id),
        None => "Orchestrator not registered: the ops dir could not be written.".into(),
    }
}

/// Registers this session as the orchestrator in `sessions.json` and the ledger.
fn register(c: &Call, ops: &Path, lock: &OpsLock, via: RoleVia) -> Result<(), caster_contracts::CasterError> {
    let now = c.now();
    let session = c.session();
    files::update_sessions(ops, lock, |f| f.register_orchestrator(session, via, now))?;
    let mut ev = SessionRole::default();
    ev.session_id = session.to_string();
    ev.role = Role::Orchestrator;
    ev.via = via;
    files::append(ops, lock, now, &source(c), Event::SessionRole(ev))
}

fn source(c: &Call) -> Source {
    Source::hook(HookEvent::UserPrompt.event_name(), c.session(), None)
}

/// Appends an owner act with its `user_prompt` provenance.
fn append_act(
    c: &Call,
    ops: &Path,
    lock: &OpsLock,
    prompt: &str,
    mut a: OwnerAct,
) -> Result<(), caster_contracts::CasterError> {
    let mut prov = UserPromptProvenance::default();
    prov.session_id = c.session().to_string();
    prov.prompt_sha = util::sha256(prompt.as_bytes());
    a.provenance = Some(Provenance::UserPrompt(prov));
    a.session_id = Some(c.session().to_string()).filter(|s| !s.is_empty());
    files::append(ops, lock, c.now(), &source(c), Event::OwnerAct(a))
}

/// Records an owner act, after the checks of its kind; returns the fact sentence.
fn record_act(c: &Call, ops: &Path, prompt: &str, mut a: OwnerAct) -> String {
    let cfg = &c.project.config;
    let kind = a.act;
    let now = c.now();
    match kind {
        ActKind::Signoff => {
            let gate = a.gate.clone().unwrap_or_default();
            if !cfg.owner_gates.iter().any(|g| g.name == gate) {
                return format!("Sign-off not recorded: `{gate}` is not an owner gate of this project.");
            }
        }
        ActKind::AllowProtected => {
            let id = a.id.clone().unwrap_or_default();
            if IdGrammar::from_cfg(&cfg.ids).unwrap_or_default().parse(&id).is_none() {
                return format!(
                    "allow-protected not recorded: `{}` is not a slice ID.",
                    caster_io::text::one_line(&id, 40)
                );
            }
        }
        ActKind::AttestPrivate => {
            let remote = cfg.git.remote.trim();
            let remote = if remote.is_empty() { "origin" } else { remote };
            let url = caster_io::gitx::Git::open_with(&c.project.main_root, util::git_env(&c.ctx.env))
                .and_then(|g| g.remote_url(remote, false));
            match url {
                Ok(u) if !u.trim().is_empty() => a.remote_url = Some(caster_io::gitx::scrub_urls(u.trim())),
                _ => return format!("attest-private not recorded: the remote `{remote}` has no URL."),
            }
        }
        ActKind::Answer => {
            let text = a.answer.clone().unwrap_or_default();
            if let Some(hit) = caster_formats::secrets::scan(&text).first() {
                return format!("answer not recorded: it matches the {} pattern", hit.class);
            }
        }
        _ => {}
    }
    let r = files::lock(ops).and_then(|lock| {
        if kind == ActKind::Answer {
            write_answer(c, &a)?;
        }
        append_act(c, ops, &lock, prompt, a.clone())
    });
    match r {
        Ok(()) => act_fact(&a),
        Err(e) => {
            files::log_error(ops, now, "user-prompt", c.role, &format!("{}: {}", e.code, e.message));
            let what = match kind {
                ActKind::Answer => "answer",
                _ => "owner act",
            };
            format!(
                "{} not recorded: {}.",
                capitalized(what),
                util::one_line_redacted(&e.message, 160).trim_end_matches('.')
            )
        }
    }
}

fn capitalized(s: &str) -> String {
    let mut ch = s.chars();
    match ch.next() {
        Some(f) => f.to_uppercase().chain(ch).collect(),
        None => String::new(),
    }
}

/// Writes an answer into the questions file (under the held ops lock).
fn write_answer(c: &Call, a: &OwnerAct) -> Result<(), caster_contracts::CasterError> {
    use caster_contracts::{CasterError, ErrorCode};
    let p = c.project;
    let n = a.question.unwrap_or(0);
    let text = a.answer.as_deref().unwrap_or("");
    let loc = caster_core::locale::resolve(&p.config);
    let path = util::project_path(p, &p.config.paths.questions);
    let current = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("there is no question {n}"),
            ));
        }
    };
    let new_text =
        caster_formats::questions::answer(&current, n, text, &loc).map_err(|e| e.into_error(ErrorCode::Usage))?;
    caster_io::fsx::atomic_write(&path, new_text.as_bytes())
}

/// The fact sentence of a recorded act.
fn act_fact(a: &OwnerAct) -> String {
    let reason = a
        .reason
        .as_deref()
        .map(|r| format!(" ({})", caster_io::text::one_line(r, 120)))
        .unwrap_or_default();
    match a.act {
        ActKind::Hold => format!("Owner act recorded: hold{reason}."),
        ActKind::Go => format!("Owner act recorded: go{reason}."),
        ActKind::Signoff => format!(
            "Owner act recorded: sign-off of {}{reason}.",
            a.gate.as_deref().unwrap_or("")
        ),
        ActKind::Answer => format!("Owner act recorded: answer to Q{}.", a.question.unwrap_or(0)),
        ActKind::AllowProtected => {
            let paths = if a.paths.is_empty() {
                "its protected paths".to_string()
            } else {
                a.paths.join(", ")
            };
            format!(
                "Owner act recorded: {} may change {paths}.",
                a.id.as_deref().unwrap_or("")
            )
        }
        ActKind::AttestPrivate => format!(
            "Owner act recorded: the remote {} is attested private.",
            a.remote_url.as_deref().unwrap_or("")
        ),
        _ => "Owner act recorded.".to_string(),
    }
}

/// The SessionStart handler.
pub(crate) fn session_start(c: &Call) -> HookOutput {
    let mut out = HookOutput::default();
    let mut lines: Vec<String> = Vec::new();
    if let Some(skew) = version_skew(c) {
        out.system_message = Some(skew);
    }
    write_env_file(c);
    let session = c.session().to_string();
    let mut orchestrator = c.role == Role::Orchestrator;
    if let Some(ops) = c.ops()
        && !session.is_empty()
        && c.agent_id().is_none()
    {
        let now = c.now();
        let source = c.input.source.clone();
        let cwd = util::display(&c.cwd);
        let up_token = c
            .ctx
            .env
            .get("CASTER_UP_TOKEN")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        let step_token = c
            .ctx
            .env
            .get("CASTER_STEP_TOKEN")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        let engine_step = crate::role::engine_step(&c.ctx.env).map(str::to_string);
        let r = files::lock(ops).and_then(|lock| {
            files::update_sessions(ops, &lock, |f| f.seen(&session, now, source.as_deref(), Some(&cwd)))?;
            let src = Source::hook(HookEvent::SessionStart.event_name(), &session, None);
            let mut ev = SessionRole::default();
            ev.session_id = session.clone();
            if let Some(t) = step_token.as_deref() {
                // A step token never falls back to the up token: a spent or wrong one leaves the session
                // unregistered, which its `CASTER_ENGINE_STEP` confines (`role::resolve_role`).
                let consumed =
                    files::consume_step_token(ops, &lock, t, engine_step.as_deref(), &session, source.as_deref(), now);
                let Some(step) = consumed else {
                    files::log_error(
                        ops,
                        now,
                        "session-start",
                        c.role,
                        "the step token is missing, used, expired, for another step or session, or a resume token \
                         outside a resume of its step's session: the session stays unregistered, confined as an \
                         unregistered engine step",
                    );
                    return Ok(false);
                };
                let mut registered = false;
                files::update_sessions(ops, &lock, |f| registered = f.register_step(&session, &step, now))?;
                if !registered {
                    files::log_error(
                        ops,
                        now,
                        "session-start",
                        c.role,
                        "the step token's session is registered another way or for another step: nothing was \
                         registered, and the session stays as it was",
                    );
                    return Ok(false);
                }
                ev.role = step.role;
                ev.via = RoleVia::StepToken;
                ev.step = Some(step.step);
                ev.slice = Some(step.slice);
                files::append(ops, &lock, now, &src, Event::SessionRole(ev))?;
                return Ok(false);
            }
            // An engine step's session never registers as the orchestrator, whatever token its environment holds.
            if engine_step.is_some() {
                return Ok(false);
            }
            if let Some(t) = up_token.as_deref()
                && files::consume_up_token(ops, &lock, t, now)
            {
                files::update_sessions(ops, &lock, |f| f.register_orchestrator(&session, RoleVia::UpToken, now))?;
                ev.role = Role::Orchestrator;
                ev.via = RoleVia::UpToken;
                files::append(ops, &lock, now, &src, Event::SessionRole(ev))?;
                return Ok(true);
            }
            Ok(false)
        });
        if files::logged(ops, now, "session-start", c.role, r) == Some(true) {
            orchestrator = true;
            lines.push(format!(
                "This session is the orchestrator of {} (up token).",
                c.project.id
            ));
        }
    }
    if c.degraded.is_none()
        && orchestrator
        && let Some(ops) = c.ops()
    {
        let recovery = recovery_facts(ops);
        match (c.deps.card)(c.ctx) {
            Ok(card) => lines.push(facts::card_text(&card, &recovery)),
            Err(e) => {
                files::log_error(
                    ops,
                    c.now(),
                    "session-start",
                    c.role,
                    &format!("the card failed: {}", e.code),
                );
                lines.push(format!("The status card could not be computed ({}).", e.code));
                lines.extend(recovery);
                if let Some(h) = facts::hold_sentence(&files::hold(ops)) {
                    lines.push(h);
                }
            }
        }
    } else if let Some(ops) = c.ops()
        && let Some(h) = facts::hold_sentence(&files::hold(ops))
    {
        lines.push(h);
    }
    if !lines.is_empty() {
        let ctx = HookOutput::context(HookEvent::SessionStart, lines.join("\n"));
        out.hook_specific_output = ctx.hook_specific_output;
    }
    out
}

/// The facts of the last recorded `cut`, unless a recovery followed it.
fn recovery_facts(ops: &Path) -> Vec<String> {
    let (lines, _) = files::ledger_tail(ops);
    let Some(pos) = lines.iter().rposition(|l| matches!(l.event, Event::Cut(_))) else {
        return Vec::new();
    };
    if lines[pos + 1..].iter().any(|l| matches!(l.event, Event::Recovered(_))) {
        return Vec::new();
    }
    let Event::Cut(cut) = &lines[pos].event else {
        return Vec::new();
    };
    let at = lines[pos].ts.format("%Y-%m-%d %H:%M UTC");
    let error = if cut.error.trim().is_empty() {
        "unknown"
    } else {
        cut.error.trim()
    };
    let lanes = if cut.lanes.is_empty() {
        "no lane was running".to_string()
    } else {
        format!("lanes running then: {}", cut.lanes.join(", "))
    };
    vec![format!(
        "A cut was recorded at {at} ({error}); {lanes}; nothing has been recovered since."
    )]
}

/// `VERSION_SKEW` when the binary's major differs from the plugin's, or its minor is lower.
fn version_skew(c: &Call) -> Option<String> {
    let root = c
        .ctx
        .env
        .get("CLAUDE_PLUGIN_ROOT")
        .map(str::trim)
        .filter(|r| !r.is_empty())?;
    let manifest = Path::new(root).join(".claude-plugin").join("plugin.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(manifest).ok()?).ok()?;
    let plugin = v.get("version")?.as_str()?.trim().to_string();
    skew_message(env!("CARGO_PKG_VERSION"), &plugin)
}

fn major_minor(v: &str) -> Option<(u64, u64)> {
    let v = v.trim().trim_start_matches('v');
    let mut parts = v.split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor))
}

pub(crate) fn skew_message(binary: &str, plugin: &str) -> Option<String> {
    let (bm, bn) = major_minor(binary)?;
    let (pm, pn) = major_minor(plugin)?;
    (bm != pm || bn < pn).then(|| {
        format!(
            "VERSION_SKEW: the caster binary is {binary} and the plugin is {plugin}; install the matching binary, then \
             run `caster setup` to refresh the plugin"
        )
    })
}

/// Writes `CASTER_AGENT_SHELL=1` and `CASTER_SESSION=<id>` to `$CLAUDE_ENV_FILE` (V4), without duplicate lines.
/// Best effort: a file that cannot be written changes no answer.
fn write_env_file(c: &Call) {
    let Some(path) = c
        .ctx
        .env
        .get("CLAUDE_ENV_FILE")
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        return;
    };
    let path = Path::new(path);
    let current = std::fs::read_to_string(path).unwrap_or_default();
    let mut wanted = vec!["export CASTER_AGENT_SHELL=1".to_string()];
    let session = c.session();
    if !session.is_empty() {
        wanted.push(format!("export CASTER_SESSION={}", sh_quote(session)));
    }
    let have: Vec<&str> = current.lines().map(str::trim).collect();
    let missing: Vec<&String> = wanted.iter().filter(|w| !have.contains(&w.as_str())).collect();
    if missing.is_empty() {
        return;
    }
    let mut text = current.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for m in missing {
        text.push_str(m);
        text.push('\n');
    }
    if std::fs::write(path, text).is_err()
        && let Some(ops) = c.ops()
    {
        files::log_error(
            ops,
            c.now(),
            "session-start",
            c.role,
            "CLAUDE_ENV_FILE could not be written",
        );
    }
}

/// A POSIX shell word: bare when it holds only safe characters, else single-quoted.
fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|ch| ch.is_ascii_alphanumeric() || "-_.:".contains(ch)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_markers_load() {
        assert!(
            RELAY_MARKERS.iter().any(|m| m == "<teammate-message"),
            "{:?}",
            *RELAY_MARKERS
        );
        assert!(RELAY_MARKERS.iter().all(|m| m == &m.to_ascii_lowercase()));
    }

    #[test]
    fn version_skew_follows_major_and_minor() {
        assert!(skew_message("1.2.0", "1.2.5").is_none());
        assert!(skew_message("1.3.0", "1.2.0").is_none(), "a newer binary minor is fine");
        assert!(skew_message("1.1.9", "1.2.0").unwrap().starts_with("VERSION_SKEW"));
        assert!(skew_message("2.0.0", "1.9.0").is_some());
        assert!(skew_message("0.1.0", "garbage").is_none());
    }

    #[test]
    fn print_entrypoints_are_told_apart() {
        assert!(is_print_entrypoint("sdk-cli"));
        assert!(is_print_entrypoint("sdk-ts"));
        assert!(!is_print_entrypoint("cli"));
        assert!(!is_print_entrypoint(""));
    }

    #[test]
    fn shell_words_are_quoted_when_needed() {
        assert_eq!(sh_quote("4f1c-aa"), "4f1c-aa");
        assert_eq!(sh_quote("a b'c"), "'a b'\\''c'");
    }
}
