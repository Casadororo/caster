//! UserPromptSubmit and SessionStart (architecture §10.4, §10.5): owner acts with provenance, engine-step
//! registration, the agent-shell marker, the version handshake and a legacy orchestrator's card.
//!
//! An owner act is recorded only from a prompt the owner typed: never when the environment carries
//! `CASTER_AGENT_SHELL` (a session an agent started), never in a print/SDK session (V5), never when the prompt
//! carries a relay marker of `fixtures/hooks/relay_markers.toml` (V6), and never for a subagent. The trimmed
//! prompt must also be exactly one of the short forms `caster_core::owner::match_owner_act` reads, or, in a trusted
//! config that declares specialists, `hold <Name>` or `go <Name>` (`caster_core::owner::match_specialist_act`,
//! R-SPEC-05), which holds or lets go that one specialist and leaves the hold on all work as it is.
//!
//! `allow-protected <ID> <sha8> --path <glob>... [--loosen <item>.<field>=<value>]...` (specialists §9.3) passes the
//! terminal's checks (`owner::allow_shape`), then, under the ops lock, its digits resolve against the slice's open
//! protected refusal (`owner::refused_commit`), and the act records that commit in full, or nothing with the reason.
//! It takes the same gates as 0.2's form: the binding to the refused commit, not the session, is what it adds. 0.2's
//! `allow-protected <ID> [--path <glob>]...` records as it did, and its reply also says when the slice's open
//! refusal names paths it cannot cover. `accept <ID> <sha8>` (or `aceito`, the locale's accept words, specialists
//! §6.5) resolves its digits the same way against the slice's open `REBASELINE_PENDING` refusal
//! (`owner::refused_commit_of`), under the ops lock, and records that commit in full or nothing with the reason. An
//! approval act (`caster_core::owner::APPROVAL_ACTS`) is not recorded while a proof job runs (specialists §7.9:
//! lane-built code runs then and can type into the owner's windows): the reply says why, with the wait in the owner's
//! words, and that the terminal's form does not wait.
//!
//! A request to the specialists by name (the vocative `<Name>, <text>`) and its `cancela R12` (specialists §5.1)
//! are read only when `[owner] vocative` is on in the trusted config of a project that declares specialists, and
//! recorded only from an entrypoint on an allowlist ([`INTERACTIVE_ENTRYPOINTS`]), never from the print denylist.
//! Such a prompt is blocked, recorded or not, with the outcome as the reason, so the model does not act on it too
//! (fact U1 is unconfirmed: hence the default off).

use crate::Call;
use crate::facts;
use crate::files;
use crate::util;
use caster_contracts::config::ProjectConfig;
use caster_contracts::hook::{HookEvent, HookOutput};
use caster_contracts::ledger::{
    ActKind, Event, LedgerLine, OwnerAct, Provenance, Role, RoleVia, SessionRole, Source, UserPromptProvenance,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::ids::IdGrammar;
use caster_core::owner::{AllowFault, HEAD, RequestMatch, RequestTarget, SHA_PREFIX_MIN};
use caster_io::ledger::{Filter, Ledger};
use caster_io::opsfs::OpsLock;
use serde::Deserialize;
use std::path::Path;
use std::sync::LazyLock;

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

/// The entrypoints of sessions the owner types into, the only ones a request by name is taken from (specialists
/// §5.1): an allowlist, unlike [`is_print_entrypoint`]. Fact F-ENTRY (which entrypoints the owner's sessions
/// state, and whether `CLAUDE_CODE_ENTRYPOINT` reaches the hooks) is unconfirmed
/// (`fixtures/claude-code-facts/SP7.toml`), so it holds only `cli`, the interactive terminal; an editor's or the
/// desktop's session joins it once confirmed. A session that states no entrypoint is not on it.
pub(crate) const INTERACTIVE_ENTRYPOINTS: &[&str] = &["cli"];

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

/// Why a prompt cannot make a request or a cancel, or `None` when it can: every refusal of an owner act, and an
/// entrypoint off [`INTERACTIVE_ENTRYPOINTS`]. Each entrypoint the session states (the environment's
/// `CLAUDE_CODE_ENTRYPOINT`, the input's `entrypoint`) must be on it, compared whole without case, and one must
/// be stated.
fn vocative_refusal(c: &Call, prompt: &str) -> Option<String> {
    if let Some(why) = refusal(c, prompt) {
        return Some(why.to_string());
    }
    let entry_env = c.ctx.env.get("CLAUDE_CODE_ENTRYPOINT").unwrap_or("");
    let entry_input = c.input.extra.get("entrypoint").and_then(|v| v.as_str()).unwrap_or("");
    let stated: Vec<String> = [entry_env, entry_input]
        .iter()
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty())
        .collect();
    let trusted = INTERACTIVE_ENTRYPOINTS.join("`, `");
    if stated.is_empty() {
        return Some(format!(
            "the session states no entrypoint, and requests by name are taken only from `{trusted}`"
        ));
    }
    if let Some(other) = stated.iter().find(|v| !INTERACTIVE_ENTRYPOINTS.contains(&v.as_str())) {
        return Some(format!(
            "the session's entrypoint `{}` is not one requests by name are taken from (`{trusted}`)",
            util::one_line_redacted(other, 40)
        ));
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
    if let Some(act) = owner_act(c, p) {
        match refusal(c, prompt) {
            Some(why) => lines.push(format!("Not recorded as an owner act: {why}.")),
            None => lines.push(record_act(c, ops, prompt, act)),
        }
    } else if let Some(m) = request_match(c, p) {
        match vocative_refusal(c, prompt) {
            Some(why) => lines.push(format!("Not recorded as a request: {why}.")),
            // Recorded or not, the prompt stays from the model, which would otherwise act on it as well.
            None => {
                let reason = match record_request(c, ops, prompt, m) {
                    Ok(ack) => ack,
                    Err(why) => format!("{why} The prompt was kept from the model too."),
                };
                return HookOutput::block(reason);
            }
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

/// The owner act a trimmed prompt is (the locale's and `[owner]`'s words); else, in a trusted config that declares
/// specialists, the hold or go of one specialist (`hold <Name>`, `go <Name>`, R-SPEC-05).
fn owner_act(c: &Call, p: &str) -> Option<OwnerAct> {
    let cfg = &c.project.config;
    let loc = caster_core::locale::resolve(cfg);
    caster_core::owner::match_owner_act(p, &loc, &cfg.owner).or_else(|| {
        c.degraded
            .is_none()
            .then(|| caster_core::owner::match_specialist_act(p, &loc, cfg))
            .flatten()
    })
}

/// The request or cancel a trimmed prompt is, read only when `[owner] vocative` is on in the trusted config of a
/// project that declares specialists (specialists §5.1).
fn request_match(c: &Call, p: &str) -> Option<RequestMatch> {
    let cfg = &c.project.config;
    if c.degraded.is_some() || !cfg.owner.vocative || cfg.specialists.is_empty() {
        return None;
    }
    caster_core::owner::match_request(p, &caster_core::locale::resolve(cfg), cfg)
}

fn source(c: &Call) -> Source {
    Source::hook(HookEvent::UserPrompt.event_name(), c.session(), None)
}

/// The ledger line of an owner act with its `user_prompt` provenance.
fn act_line(c: &Call, prompt: &str, mut a: OwnerAct) -> LedgerLine {
    let mut prov = UserPromptProvenance::default();
    prov.session_id = c.session().to_string();
    prov.prompt_sha = util::sha256(prompt.as_bytes());
    a.provenance = Some(Provenance::UserPrompt(prov));
    a.session_id = Some(c.session().to_string()).filter(|s| !s.is_empty());
    LedgerLine::new(c.now(), source(c), Event::OwnerAct(a))
}

/// Appends an owner act with its `user_prompt` provenance.
fn append_act(c: &Call, ops: &Path, lock: &OpsLock, prompt: &str, a: OwnerAct) -> Result<(), CasterError> {
    Ledger::open(ops)?.append_line_held(lock, &act_line(c, prompt, a))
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
            if let Err(why) = allow_parts(&a) {
                return format!("allow-protected not recorded: {why}.");
            }
        }
        ActKind::Accept => {
            let id = a.id.clone().unwrap_or_default();
            if IdGrammar::from_cfg(&cfg.ids).unwrap_or_default().parse(&id).is_none() {
                return format!(
                    "accept not recorded: `{}` is not a slice ID.",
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
        // The hold or go of one specialist names it by ID, resolved from the trusted config; its reason is a reason.
        ActKind::Go | ActKind::Hold if caster_core::owner::one_specialist(&a).is_some() => {}
        ActKind::Go | ActKind::Hold => {
            // `go: R3` (or `go: R3 please`) reads as a go of all work with a reason, which is not what the owner
            // meant: a request's quote goes on by `caster go --request` alone (specialists §5.1), never by a prompt.
            // A reason whose first word is a request ID is refused.
            let first = a
                .reason
                .as_deref()
                .and_then(|r| r.split_whitespace().next())
                .map(|w| w.trim_end_matches([',', '.', ';', ':', '!', '?']));
            if let Some(n) = first.and_then(caster_core::owner::request_number) {
                let id = caster_core::owner::request_id(n);
                return match kind {
                    ActKind::Go => format!(
                        "Go not recorded: `{id}` is a request. To let its quote into the plan, run `caster go \
                         --request {id}` in a terminal; to lift the hold on all work, type `go` alone."
                    ),
                    _ => format!(
                        "Hold not recorded: `{id}` is a request, and a hold of one request is not an act. To hold all \
                         work, type `hold` alone; `caster cancel {id}` withdraws it before intake."
                    ),
                };
            }
            // `go: <Name>` reads as a go of all work with a reason, which is not what the owner meant
            // (specialists §9.3): ask instead.
            if let Some(ids) = a.reason.as_deref().and_then(|r| names_specialist(cfg, r)) {
                let (word, all, one) = match kind {
                    ActKind::Go => ("go", "lift the hold on all work", "lift one specialist's hold"),
                    _ => ("hold", "hold all work", "hold one specialist"),
                };
                return format!(
                    "{} not recorded: `{}` is the name of {}. Did you mean to {all}? Then type `{word}` alone, or \
                     give a reason that is no name. To {one}, type `{word} <name>` with no colon.",
                    capitalized(word),
                    caster_io::text::one_line(a.reason.as_deref().unwrap_or(""), 60),
                    ids.join(" and ")
                );
            }
        }
        _ => {}
    }
    // An approval typed in a prompt waits while a proof job runs (specialists §7.9): lane-built code runs then and can
    // type into the owner's windows. The reading is the app's and the owner ops' (`caster_io::proofjob`), each job's
    // worker and item checked by pid and start time; the refusal records nothing.
    if caster_core::owner::waits_for_proof(kind, &Provenance::UserPrompt(UserPromptProvenance::default()))
        && let Some(job) = caster_io::proofjob::running_proof(ops, now)
    {
        let loc = caster_core::locale::resolve(cfg);
        return format!(
            "{} not recorded: {}.",
            caster_core::owner::approval_words(kind).0,
            caster_core::owner::proof_wait_reason(kind, &loc, job.eta_min)
        );
    }
    // The machine act's reply says how many jobs the engine's queue for the machine holds (specialists §8): those the
    // act may let go, if each is still due at the pair it was queued at.
    let mut note = match kind {
        ActKind::Machine => match caster_io::proofjob::machine_queued(ops, now) {
            0 => " The engine lists no proof job queued for the machine now.".to_string(),
            1 => " The engine lists 1 proof job queued for the machine.".to_string(),
            n => format!(" The engine lists {n} proof jobs queued for the machine."),
        },
        _ => String::new(),
    };
    // An Allow's typed digits become the refused commit in full, resolved and appended under one hold of the lock,
    // or the act is refused; an Allow without them reads the slice's open refusal only to say what it leaves out. An
    // accept's digits resolve the same way, against the slice's open `REBASELINE_PENDING` refusal (specialists §6.5).
    let r = files::lock(ops).and_then(|lock| {
        if kind == ActKind::Answer {
            write_answer(c, &a)?;
        }
        if kind == ActKind::Accept {
            let id = a.id.clone().unwrap_or_default();
            let given = a.sha.clone().unwrap_or_default();
            let code = ErrorCode::RebaselinePending;
            match caster_core::owner::refused_commit_of(&refusal_lines(ops)?, &id, &given, code) {
                Ok(full) => a.sha = Some(full),
                Err(why) => return Ok(Some(why)),
            }
        }
        if kind == ActKind::AllowProtected {
            let id = a.id.clone().unwrap_or_default();
            match a.sha.clone() {
                Some(given) => match caster_core::owner::refused_commit(&refusal_lines(ops)?, &id, &given) {
                    Ok(full) => a.sha = Some(full),
                    Err(why) => return Ok(Some(why)),
                },
                None => {
                    if let Ok(events) = refusal_lines(ops) {
                        note = unbound_note(cfg, &events, &id);
                    }
                }
            }
        }
        append_act(c, ops, &lock, prompt, a.clone()).map(|()| None)
    });
    match r {
        Ok(None) => format!("{}{note}", act_fact(&a)),
        Ok(Some(why)) => format!(
            "{} not recorded: {}.",
            caster_core::owner::approval_words(kind).0,
            util::one_line_redacted(&why, 400).trim_end_matches('.')
        ),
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

/// The checks of an Allow's typed parts that the terminal's `allow-protected` makes too
/// ([`caster_core::owner::allow_shape`]), worded for the prompt, then the secret lint of its loosenings and, when it
/// names a commit, of its paths (0.2's form keeps its unlinted globs). The refused commit itself is resolved under
/// the ops lock ([`caster_core::owner::refused_commit`]).
fn allow_parts(a: &OwnerAct) -> Result<(), String> {
    let id = a.id.as_deref().unwrap_or("");
    caster_core::owner::allow_shape(a.sha.as_deref(), &a.paths, &a.loosen).map_err(|fault| match fault {
        AllowFault::Loosen(bad) => format!(
            "`{}` is not a loosening; write --loosen <item>.<field>=<value>",
            util::one_line_redacted(&bad, 80)
        ),
        AllowFault::BlankSha => "the refused commit is blank; type its sha8 after the slice ID".to_string(),
        AllowFault::LoosenWithoutSha => format!(
            "a loosening names the refused commit whose exam it loosens; type `allow-protected {id} <sha8> --path \
             <path> --loosen <item>.<field>=<value>`"
        ),
        AllowFault::ShaWithoutPaths => {
            "an Allow at a refused commit allows only the paths it names; add each refused path with --path".to_string()
        }
    })?;
    let bound_paths = a.sha.as_ref().map(|_| a.paths.as_slice()).unwrap_or_default();
    for (what, text) in a
        .loosen
        .iter()
        .map(|l| ("a loosening", l))
        .chain(bound_paths.iter().map(|p| ("a path", p)))
    {
        if let Some(hit) = caster_formats::secrets::scan(text).first() {
            return Err(format!("{what} matches the {} pattern", hit.class));
        }
    }
    Ok(())
}

/// The `merge.refused` and `merged` lines an Allow's commit is resolved against, rotated files included (read under
/// the held ops lock).
fn refusal_lines(ops: &Path) -> Result<Vec<LedgerLine>, CasterError> {
    let mut f = Filter::default();
    f.kinds = vec!["merge.refused".to_string(), "merged".to_string()];
    Ledger::open(ops)?.read(&f)
}

/// What an Allow without the refused commit leaves out (docs/design/specialists.md §9.3): when the slice's open
/// refusal names a specialist's directory or an instrument path, the sentence that says so and the typed form that
/// allows them at that commit. It counts those paths but does not name them: they are a lane's file names, which do
/// not belong in the owner's session as text. Empty otherwise, so 0.2's reply stays as it was.
fn unbound_note(cfg: &ProjectConfig, events: &[LedgerLine], id: &str) -> String {
    let Some(r) = caster_core::owner::open_refusal(events, id) else {
        return String::new();
    };
    let sha = r.sha.trim();
    let Ok(scope) = caster_core::config::CharterScope::of(cfg) else {
        return String::new();
    };
    let scoped = r.paths.iter().filter(|p| scope.holds(p)).count();
    if scoped == 0 || sha.len() < SHA_PREFIX_MIN || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    format!(
        " It covers none of the {scoped} {} in a specialist's directory or an instrument path the refusal of {id} \
         names, which only an Allow at the refused commit lifts: type `allow-protected {id} {} --path <path>` with \
         each of them (`caster owner state` lists them).",
        if scoped == 1 { "path" } else { "paths" },
        sha[..SHA_PREFIX_MIN].to_ascii_lowercase()
    )
}

/// The specialists a go or hold reason names in full (an ID, a display name or `head`), in a project that declares
/// specialists.
fn names_specialist(cfg: &caster_contracts::config::ProjectConfig, reason: &str) -> Option<Vec<String>> {
    if cfg.specialists.is_empty() {
        return None;
    }
    match caster_core::owner::request_target(cfg, reason) {
        RequestTarget::One(id) => Some(vec![id]),
        RequestTarget::Ambiguous(ids) => Some(ids),
        _ => None,
    }
}

/// Records a request or a cancel a prompt makes (specialists §5.1), after the checks the terminal's `caster
/// request` and `caster cancel` make: every named specialist takes requests, the text passes the secret lint and
/// fits one ledger line, and a cancel names an open request. The request's ID is the ledger's next `R<n>`, read
/// and appended under one hold of the ops-dir lock. Returns the acknowledgement, or the refusal as the error; the
/// handler blocks the prompt with either, and neither echoes the text.
fn record_request(c: &Call, ops: &Path, prompt: &str, m: RequestMatch) -> Result<String, String> {
    let cfg = &c.project.config;
    let loc = caster_core::locale::resolve(cfg);
    let cancel_word = loc.cancel.first().map_or("cancel", String::as_str);
    let r = match m {
        RequestMatch::Request(mut a) => {
            // The Head takes every request; a retired specialist starts nothing (R-SPEC-05), so it takes none.
            let retired: Vec<&str> =
                a.to.iter()
                    .filter(|id| *id != HEAD && cfg.specialists.get(*id).is_some_and(|s| s.paused))
                    .map(String::as_str)
                    .collect();
            if !retired.is_empty() {
                return Err(format!(
                    "Request not recorded: {} is retired (paused = true) and starts nothing; ask the Head instead.",
                    retired.join(" and ")
                ));
            }
            if let Some(hit) = caster_formats::secrets::scan(a.text.as_deref().unwrap_or("")).first() {
                return Err(format!(
                    "Request not recorded: its text matches the {} pattern.",
                    hit.class
                ));
            }
            files::lock(ops).and_then(|lock| {
                let acts = owner_act_lines(ops)?;
                let id = caster_core::owner::next_request_id(&acts).ok_or_else(|| {
                    CasterError::new(ErrorCode::Internal, "the ledger holds the last request ID there is")
                })?;
                a.request = Some(id.clone());
                let to = a.to.join(" and ");
                append_sized(ops, &lock, &act_line(c, prompt, a), "request")?;
                Ok(format!(
                    "Request {id} recorded for {to}. To withdraw it, type `{cancel_word} {id}`."
                ))
            })
        }
        RequestMatch::Cancel(a) => {
            let id = a.request.clone().unwrap_or_default();
            files::lock(ops).and_then(|lock| {
                let acts = owner_act_lines(ops)?;
                if caster_core::owner::request_act(&acts, &id).is_none() {
                    return Err(CasterError::new(
                        ErrorCode::NotFound,
                        format!("there is no request {id}"),
                    ));
                }
                let n = caster_core::owner::request_number(&id);
                let open = caster_core::owner::open_requests(&acts)
                    .iter()
                    .any(|r| r.request.as_deref().and_then(caster_core::owner::request_number) == n);
                if !open {
                    return Err(CasterError::new(
                        ErrorCode::NotFound,
                        format!("request {id} is not open: it was cancelled already, or intake has taken it in"),
                    ));
                }
                append_sized(ops, &lock, &act_line(c, prompt, a), "cancel")?;
                Ok(format!("Request {id} cancelled."))
            })
        }
        RequestMatch::Ambiguous(readings) => {
            let readings: Vec<String> = readings.iter().map(|r| r.join(" and ")).collect();
            return Err(format!(
                "Request not recorded: its names read as {}. Which did you mean? Ask again with names that read one \
                 way, or run `caster request <ID>... \"<text>\"` in a terminal.",
                readings.join(" or as ")
            ));
        }
    };
    r.map_err(|e| {
        if !matches!(e.code, ErrorCode::NotFound | ErrorCode::Usage) {
            files::log_error(
                ops,
                c.now(),
                "user-prompt",
                c.role,
                &format!("{}: {}", e.code, e.message),
            );
        }
        format!(
            "Not recorded: {}.",
            util::one_line_redacted(&e.message, 200).trim_end_matches('.')
        )
    })
}

/// The ledger's owner-act lines and the intake outcomes that close requests, rotated files included (read under
/// the held ops lock).
fn owner_act_lines(ops: &Path) -> Result<Vec<LedgerLine>, CasterError> {
    let mut f = Filter::default();
    f.kinds = caster_core::owner::REQUEST_KINDS
        .iter()
        .map(|k| k.to_string())
        .collect();
    Ledger::open(ops)?.read(&f)
}

/// Appends an act's line under the held lock; one over a ledger line is refused with a hint, never cut.
fn append_sized(ops: &Path, lock: &OpsLock, line: &LedgerLine, what: &str) -> Result<(), CasterError> {
    let bytes = serde_json::to_string(line).map_or(usize::MAX, |s| s.len() + 1);
    if bytes > caster_io::ledger::MAX_LINE_BYTES {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "the {what} is {bytes} bytes as a ledger line, over the {}-byte limit; shorten it, or write the \
                 detail to a file and name the file",
                caster_io::ledger::MAX_LINE_BYTES
            ),
        ));
    }
    Ledger::open(ops)?.append_line_held(lock, line)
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
    if let Some(id) = caster_core::owner::one_specialist(a) {
        return match a.act {
            ActKind::Hold => format!(
                "Owner act recorded: hold of specialist {id}{reason}; it starts nothing until `go {id}`, and the rest \
                 of the work goes on."
            ),
            _ => format!(
                "Owner act recorded: go for specialist {id}{reason}; its steps may start again, and a hold on all \
                 work stays as it is."
            ),
        };
    }
    match a.act {
        ActKind::Hold => format!("Owner act recorded: hold{reason}."),
        ActKind::Go => format!("Owner act recorded: go{reason}."),
        ActKind::Signoff => format!(
            "Owner act recorded: sign-off of {}{reason}.",
            a.gate.as_deref().unwrap_or("")
        ),
        ActKind::Answer => format!("Owner act recorded: answer to Q{}.", a.question.unwrap_or(0)),
        ActKind::AllowProtected => {
            let id = a.id.as_deref().unwrap_or("");
            if let Some(sha) = a.sha.as_deref() {
                // The bound form: its paths at the refused commit's sha8, and what it loosens.
                let loosen = if a.loosen.is_empty() {
                    String::new()
                } else {
                    format!(", loosening {}", caster_io::text::one_line(&a.loosen.join(", "), 300))
                };
                return format!(
                    "Owner act recorded: {id} may change {} at {}{loosen}.",
                    caster_io::text::one_line(&a.paths.join(", "), 300),
                    sha.get(..SHA_PREFIX_MIN).unwrap_or(sha)
                );
            }
            let paths = if a.paths.is_empty() {
                "its protected paths".to_string()
            } else {
                a.paths.join(", ")
            };
            format!("Owner act recorded: {id} may change {paths}.")
        }
        ActKind::Accept => {
            let sha = a.sha.as_deref().unwrap_or("");
            format!(
                "Owner act recorded: accept of the candidate goldens {} rebaselines, at {}.",
                a.id.as_deref().unwrap_or(""),
                sha.get(..SHA_PREFIX_MIN).unwrap_or(sha)
            )
        }
        ActKind::AttestPrivate => format!(
            "Owner act recorded: the remote {} is attested private.",
            a.remote_url.as_deref().unwrap_or("")
        ),
        ActKind::Machine => {
            "Owner act recorded: machine. The proof jobs the engine queued for the machine run now, as \
                             their lease and the proof slot free up; one queued later waits for the night window or a \
                             new act."
                .to_string()
        }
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
    let orchestrator = c.role == Role::Orchestrator;
    if let Some(ops) = c.ops()
        && !session.is_empty()
        && c.agent_id().is_none()
    {
        let now = c.now();
        let source = c.input.source.clone();
        let cwd = util::display(&c.cwd);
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
                // A spent or wrong step token leaves the session unregistered, which its `CASTER_ENGINE_STEP`
                // confines (`role::resolve_role`).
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
                // The charter exemption (specialists §9.3) holds only for the lane or fixer of a charter `S` slice
                // of the trusted config that an owner act opened: its `charter.opened` record and the act it names,
                // as the merge decides it, looked up once here; every registration clears the mark first.
                let charter = if c.degraded.is_none() && matches!(step.role, Role::Lane | Role::Fixer) {
                    caster_core::config::charter_exempt(&c.project.config, &step.slice)
                        .map(|(specialist, _)| specialist.to_string())
                        .filter(|specialist| files::charter_opened(ops, &step.slice, specialist))
                } else {
                    None
                };
                let mut registered = false;
                files::update_sessions(ops, &lock, |f| {
                    registered = f.register_step(&session, &step, now);
                    if registered && let Some(specialist) = &charter {
                        f.mark_charter(&session, specialist);
                    }
                })?;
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
            }
            Ok(false)
        });
        files::logged(ops, now, "session-start", c.role, r);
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
