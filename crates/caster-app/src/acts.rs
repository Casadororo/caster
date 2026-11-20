//! The owner act impls behind the commands of docs/design/app.md §3.4 (D5a's rows): hold, go, sign off, answer,
//! allow protected paths, and the queue note.
//!
//! Every act runs the same steps, in this order:
//!
//! 1. the arguments, before anything else: the project is a slot, the texts are within their caps, the question is
//!    open, the gate is a configured owner gate ready for sign-off, the slice has an open protected request;
//! 2. the owner check of §4.1 ([`crate::owner::act_refusal`]) on a context of the app's surface: refused with
//!    `OWNER_ONLY` and nothing shown when it fails;
//! 3. the secret lint (`caster_formats::secrets::guard`) on every text the owner wrote, before the dialog opens;
//! 4. the native confirm ([`crate::confirm`]), which states what is written and what is handed over. Cancel writes
//!    nothing and hands over nothing;
//! 5. one registry op with the app's context (`Surface::App`), so the ledger records the act once with provenance
//!    `{app:{}}` and source `{app: true}`; `--plan` is never used, and a refused op writes nothing;
//! 6. on "act and tell" only, the act's `[app]` nudge goes to the orchestrator through [`crate::send::tell`]. The act
//!    is already recorded and is the authority; the nudge only reports it, and never matches an owner act form.

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::{ActOutcome, SendResult};
use crate::projects::Slot;
use crate::send::{self, Target};
use crate::state::AppCore;
use crate::worker::Job;
use caster_contracts::owner::{AskAnswer, OwnerActOutput, QueueNote};
use caster_contracts::session::SessionInfo;
use caster_contracts::state::OwnerState;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, Effect};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The longest answer (§3.4 input rules).
pub const ANSWER_MAX: usize = 2000;
/// The longest hold, go or sign-off reason.
pub const REASON_MAX: usize = 200;
/// The longest queue note.
pub const NOTE_MAX: usize = 500;
/// The longest gate name or slice ID.
const NAME_MAX: usize = 64;
/// How much of a free text the dialog shows before it says how much more there is (§2.8).
const SHOWN_MAX: usize = 1500;

/// The registry ops the app may run for the owner: each `Effect::Owner`, except the queue note's `Effect::Ops`.
pub const ACT_OPS: &[&str] = &[
    "hold",
    "go",
    "signoff",
    "ask.answer",
    "allow-protected",
    "attest-private",
    "queue.note",
];

/// The language of a nudge: the project's `owner_language` when it is pt-BR, else English (§3.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    PtBr,
}

impl Lang {
    /// `pt-BR` (and `pt`, `pt_BR`, any case) is pt-BR; every other tag falls back to English.
    pub fn of(owner_language: &str) -> Self {
        match owner_language.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "pt-br" | "pt" => Lang::PtBr,
            _ => Lang::En,
        }
    }
}

/// An act the orchestrator can be told of, with what its nudge reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    Answer { n: u32, answer: String },
    Hold { reason: Option<String> },
    Go,
    Signoff { gate: String },
    AllowProtected { id: String, paths: Vec<String> },
}

/// A text on one line: runs of whitespace, line breaks included, become one space.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The nudge of an act (§3.10): a fixed line that starts with `[app]`, so the UserPromptSubmit hook never reads it
/// as an owner act.
pub fn nudge(act: &Told, lang: Lang) -> String {
    match (act, lang) {
        (Told::Answer { n, answer }, Lang::En) => format!("[app] Q{n} answered: {}", one_line(answer)),
        (Told::Answer { n, answer }, Lang::PtBr) => format!("[app] Q{n} respondida: {}", one_line(answer)),
        (Told::Hold { reason: Some(r) }, Lang::En) => format!("[app] hold recorded: {}", one_line(r)),
        (Told::Hold { reason: Some(r) }, Lang::PtBr) => format!("[app] pausa registrada: {}", one_line(r)),
        (Told::Hold { reason: None }, Lang::En) => "[app] hold recorded".to_string(),
        (Told::Hold { reason: None }, Lang::PtBr) => "[app] pausa registrada".to_string(),
        (Told::Go, Lang::En) => "[app] go recorded".to_string(),
        (Told::Go, Lang::PtBr) => "[app] retomada registrada".to_string(),
        (Told::Signoff { gate }, Lang::En) => format!("[app] gate {gate} signed off"),
        (Told::Signoff { gate }, Lang::PtBr) => format!("[app] gate {gate} aprovado"),
        (Told::AllowProtected { id, paths }, Lang::En) => {
            format!("[app] protected paths allowed for {id}: {}", paths.join(", "))
        }
        (Told::AllowProtected { id, paths }, Lang::PtBr) => {
            format!("[app] caminhos protegidos liberados para {id}: {}", paths.join(", "))
        }
    }
}

/// What one act writes and how its dialog reads.
struct Plan {
    op: &'static str,
    input: Value,
    /// The dialog's title, without the project.
    title: String,
    /// The dialog's first lines: what the act is.
    what: String,
    /// What the op writes, one sentence.
    writes: String,
    /// The first word of the buttons: "Answer and tell", "Answer only".
    verb: &'static str,
    /// The nudge of "act and tell"; `None` for the queue note, which tells nobody.
    told: Option<Told>,
    /// Every text the owner wrote, for the secret lint.
    texts: Vec<String>,
}

/// A text argument within `max` characters, trimmed; `USAGE` naming `what` when it is longer.
fn capped(text: &str, max: usize, what: &str) -> Result<String, CasterError> {
    if text.chars().count() > max {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("the {what} is longer than {max} characters"),
        ));
    }
    Ok(text.trim().to_string())
}

/// An optional reason, capped; empty is none.
fn reason(r: Option<&str>) -> Result<Option<String>, CasterError> {
    Ok(r.map(|r| capped(r, REASON_MAX, "reason"))
        .transpose()?
        .filter(|r| !r.is_empty()))
}

/// A text clipped for the dialog: at most [`SHOWN_MAX`] characters, then how many more there are.
fn shown(text: &str) -> String {
    let n = text.chars().count();
    if n <= SHOWN_MAX {
        return text.to_string();
    }
    let head: String = text.chars().take(SHOWN_MAX).collect();
    format!("{head}… (+{} characters)", n - SHOWN_MAX)
}

/// The slot and a context of the app's surface on it: `USAGE` for an unknown project, the config's error for a
/// project whose config did not load.
fn act_ctx(core: &AppCore, project: &str) -> Result<(Arc<Slot>, Ctx), CasterError> {
    let slot = core.require_slot(project)?.clone();
    let factory = slot.factory().cloned().ok_or_else(|| {
        crate::owner::refused(&format!(
            "the project's config did not load (universal rules only){}",
            slot.error
                .as_ref()
                .map(|e| format!(": {}", e.message))
                .unwrap_or_default()
        ))
    })?;
    let ctx = factory()?;
    Ok((slot, ctx))
}

/// The owner check before an act: refused with `OWNER_ONLY` and the reasons.
fn owner_gate(core: &AppCore, ctx: &Ctx) -> Result<(), CasterError> {
    let facts = core.recheck_owner();
    match crate::owner::act_refusal(&facts, ctx) {
        Some(why) => Err(crate::owner::refused(&why)),
        None => Ok(()),
    }
}

/// `owner.state` on the act's context, typed.
fn owner_state(core: &AppCore, ctx: &Ctx) -> Result<OwnerState, CasterError> {
    let v = crate::reads::run_read(core, ctx, "owner.state", json!({}))?;
    serde_json::from_value(v).map_err(|e| CasterError::new(ErrorCode::Internal, e.to_string()))
}

/// The orchestrator session of a project, when one is found and live; else why none can be told.
fn tell_target(slot: &Slot, ctx: &Ctx) -> Result<Target, String> {
    let sessions: Vec<SessionInfo> = ctx
        .providers
        .sessions
        .sessions(false)
        .map_err(|_| "the sessions could not be read".to_string())?;
    let s = caster_claude::orchestrator::pick(&sessions, &slot.orchestrator, &slot.repo)
        .ok_or_else(|| "no orchestrator session was found for this project".to_string())?;
    if !s.live {
        return Err(format!("the orchestrator session {} is not live", s.short_id));
    }
    let cwd = Some(PathBuf::from(&s.cwd))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| slot.repo.clone());
    Ok(Target {
        short: s.short_id.clone(),
        name: s.name.clone(),
        cwd,
    })
}

/// A session as the dialog names it: `main (a3f9c2)`.
fn named(t: &Target) -> String {
    if t.name.trim().is_empty() {
        t.short.clone()
    } else {
        format!("{} ({})", t.name, t.short)
    }
}

/// The display path of a configured project file.
fn file_of(rel: &str) -> String {
    let rel = rel.trim();
    if rel.is_empty() {
        return "the questions file".to_string();
    }
    Path::new(rel).to_string_lossy().replace('\\', "/")
}

/// Runs one act: the owner check, the secret lint, the confirm, the op and, on "act and tell", the nudge.
fn run<T: DeserializeOwned>(
    core: &AppCore,
    project: &str,
    plan: impl FnOnce(&Slot, &Ctx) -> Result<Plan, CasterError>,
) -> Result<ActOutcome<T>, CasterError> {
    let (slot, ctx) = act_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    let plan = plan(&slot, &ctx)?;
    for t in &plan.texts {
        caster_formats::secrets::guard(t)?;
    }
    let p = ctx.project()?;
    let lang = Lang::of(&p.config.project.owner_language);
    let nudge_text = plan.told.as_ref().map(|t| nudge(t, lang));
    let target = nudge_text.as_ref().map(|_| tell_target(&slot, &ctx));

    let mut message = format!("{}\n\n{}", plan.what, plan.writes);
    let request = match (&nudge_text, &target) {
        (Some(line), Some(Ok(t))) => {
            message.push_str(&format!(
                "\n\n\"{} and tell\" also copies this line and opens session {} in a terminal, where you paste it \
                 and press Enter:\n    {}",
                plan.verb,
                named(t),
                shown(line)
            ));
            ConfirmRequest::act(format!("{} · {}", plan.title, slot.id), message, plan.verb, true)
        }
        (Some(_), Some(Err(why))) => {
            message.push_str(&format!("\n\nNo session can be told: {why}."));
            ConfirmRequest::act(format!("{} · {}", plan.title, slot.id), message, plan.verb, false)
        }
        _ => ConfirmRequest::note(format!("{} · {}", plan.title, slot.id), message),
    };

    let confirm = core.confirm()?;
    let choice = {
        let _open = core.confirm_slot().take()?;
        confirm.ask(&request)
    };
    if choice == Choice::Cancel {
        return Ok(ActOutcome::cancelled());
    }

    let data = run_act(core, &ctx, plan.op, plan.input)?;
    core.enqueue(Job::Round {
        project: slot.id.clone(),
        force: true,
    });
    let recorded: T = serde_json::from_value(data).map_err(|e| CasterError::new(ErrorCode::Internal, e.to_string()))?;
    let told = match (choice, nudge_text, target) {
        (Choice::ActAndTell, Some(line), Some(Ok(before))) => Some(tell_after(core, &slot, &ctx, &before, &line)),
        _ => None,
    };
    Ok(ActOutcome::recorded(recorded, told))
}

/// "Tell", after the act is recorded: to the session the dialog named, resolved again after the click (§4.3).
fn tell_after(core: &AppCore, slot: &Slot, ctx: &Ctx, before: &Target, line: &str) -> SendResult {
    core.sessions.invalidate();
    let now = tell_target(slot, ctx);
    let mut refused = SendResult::to(&before.short, line.chars().count());
    match (now, core.deliver()) {
        (Ok(t), Some(d)) if t.short == before.short => {
            let (loc, owner) = ctx
                .project
                .as_ref()
                .map(|p| (caster_core::locale::resolve(&p.config), p.config.owner.clone()))
                .unwrap_or_default();
            send::tell(d.as_ref(), &ctx.user.claude.cli, &t, line, &loc, &owner)
        }
        (Ok(_), Some(_)) | (Err(_), Some(_)) => {
            refused.note = "Nothing was handed over: the orchestrator session changed.".to_string();
            refused
        }
        (_, None) => {
            refused.note = "Nothing was handed over: this mode has no hand-off.".to_string();
            refused
        }
    }
}

/// Runs one of [`ACT_OPS`] with the app's context and returns its `data`, exactly what the CLI prints with
/// `--json`. Never with `--plan`.
pub fn run_act(core: &AppCore, ctx: &Ctx, op: &str, input: Value) -> Result<Value, CasterError> {
    let allowed = ACT_OPS.contains(&op)
        && core
            .registry
            .get(op)
            .is_some_and(|e| matches!(e.effect, Effect::Owner | Effect::Ops));
    if !allowed || ctx.plan_only() {
        return Err(CasterError::new(
            ErrorCode::Internal,
            format!("`{op}` is not one of the app's owner acts"),
        ));
    }
    core.registry.run_json(ctx, op, input).map(|r| r.json)
}

/// `act_hold`: puts work on hold.
pub fn act_hold(core: &AppCore, project: &str, why: Option<&str>) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let why = reason(why)?;
    run(core, project, |_, _| {
        Ok(Plan {
            op: "hold",
            input: json!({ "reason": why }),
            title: "Hold".into(),
            what: format!(
                "Hold: nothing new starts until you say go.{}",
                why.as_deref()
                    .map(|r| format!("\nReason: {}", shown(r)))
                    .unwrap_or_default()
            ),
            writes: "Records the hold in the ledger (provenance: app).".into(),
            verb: "Hold",
            told: Some(Told::Hold { reason: why.clone() }),
            texts: why.iter().cloned().collect(),
        })
    })
}

/// `act_go`: lifts the hold.
pub fn act_go(core: &AppCore, project: &str, why: Option<&str>) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let why = reason(why)?;
    run(core, project, |_, _| {
        Ok(Plan {
            op: "go",
            input: json!({ "reason": why }),
            title: "Go".into(),
            what: format!(
                "Go: the hold is lifted.{}",
                why.as_deref()
                    .map(|r| format!("\nReason: {}", shown(r)))
                    .unwrap_or_default()
            ),
            writes: "Records the go in the ledger (provenance: app).".into(),
            verb: "Go",
            told: Some(Told::Go),
            texts: why.iter().cloned().collect(),
        })
    })
}

/// `act_signoff`: signs off an owner gate that is ready (every slice it covers merged, not signed off yet).
pub fn act_signoff(
    core: &AppCore,
    project: &str,
    gate: &str,
    why: Option<&str>,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let gate = capped(gate, NAME_MAX, "gate name")?;
    let why = reason(why)?;
    run(core, project, |_, ctx| {
        let p = ctx.project()?;
        let shown_gate: String = gate.chars().take(NAME_MAX).collect();
        if !p.config.owner_gates.iter().any(|g| g.name.trim() == gate) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{shown_gate:?} is not an owner gate of this project"),
            ));
        }
        let state = owner_state(core, ctx)?;
        let g = state.gates.iter().find(|g| g.name.trim() == gate);
        match g {
            Some(g) if g.signed_off => {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!("gate {gate} is already signed off"),
                ));
            }
            Some(g) if !g.waiting_on.is_empty() => {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!("gate {gate} is not ready: {} not merged yet", g.waiting_on.join(", ")),
                ));
            }
            Some(_) => {}
            None => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("gate {gate} is not in the owner state"),
                ));
            }
        }
        let covers = g.map(|g| g.covers.join(", ")).unwrap_or_default();
        Ok(Plan {
            op: "signoff",
            input: json!({ "gate": gate, "reason": why }),
            title: format!("Sign off gate {gate}"),
            what: format!(
                "Gate {gate} covers {covers}; every covered slice is merged.{}",
                why.as_deref()
                    .map(|r| format!("\nReason: {}", shown(r)))
                    .unwrap_or_default()
            ),
            writes: "Records the sign-off in the ledger (provenance: app).".into(),
            verb: "Sign off",
            told: Some(Told::Signoff { gate: gate.clone() }),
            texts: std::iter::once(gate.clone()).chain(why.iter().cloned()).collect(),
        })
    })
}

/// `act_answer`: answers an open question.
pub fn act_answer(core: &AppCore, project: &str, n: u32, answer: &str) -> Result<ActOutcome<AskAnswer>, CasterError> {
    core.require_slot(project)?;
    let answer = capped(answer, ANSWER_MAX, "answer")?;
    if n == 0 || answer.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a question number and an answer are required",
        ));
    }
    run(core, project, |_, ctx| {
        let state = owner_state(core, ctx)?;
        if !state.open_questions.contains(&n) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("Q{n} is not an open question of this project"),
            ));
        }
        let title = question_title(core, ctx, n);
        let p = ctx.project()?;
        Ok(Plan {
            op: "ask.answer",
            input: json!({ "n": n, "text": answer }),
            title: format!("Answer question {n}"),
            what: format!(
                "Q{n}{}\nAnswer: {}",
                title.map(|t| format!(" {t}")).unwrap_or_default(),
                shown(&answer)
            ),
            writes: format!(
                "Records the answer in {} and the ledger (provenance: app).",
                file_of(&p.config.paths.questions)
            ),
            verb: "Answer",
            told: Some(Told::Answer {
                n,
                answer: answer.clone(),
            }),
            texts: vec![answer.clone()],
        })
    })
}

/// The title of open question `n`, for the dialog.
fn question_title(core: &AppCore, ctx: &Ctx, n: u32) -> Option<String> {
    let v = crate::reads::run_read(core, ctx, "ask.list", json!({"open": true, "limit": 200})).ok()?;
    v.get("questions")?
        .as_array()?
        .iter()
        .find(|q| q.get("n").and_then(Value::as_u64) == Some(u64::from(n)))
        .and_then(|q| q.get("title")?.as_str().map(one_line))
        .filter(|t| !t.is_empty())
}

/// `act_allow_protected`: allows exactly the paths of the open protected request of slice `id`, never typed globs.
pub fn act_allow_protected(core: &AppCore, project: &str, id: &str) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let ctx = crate::reads::slice_ctx(core, project, id)?;
    drop(ctx);
    let id = id.to_string();
    run(core, project, |_, ctx| {
        let state = owner_state(core, ctx)?;
        let mut paths: Vec<String> = state
            .protected
            .iter()
            .filter(|r| r.id == id)
            .flat_map(|r| r.paths.iter().cloned())
            .collect();
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{id} has no open protected request"),
            ));
        }
        Ok(Plan {
            op: "allow-protected",
            input: json!({ "id": id, "paths": paths }),
            title: format!("Allow protected paths for {id}"),
            what: format!(
                "{id}: merge stage refused its change of protected paths:\n    {}",
                shown(&paths.join(", "))
            ),
            writes: "Records the allowance of exactly these paths in the ledger (provenance: app).".into(),
            verb: "Allow",
            told: Some(Told::AllowProtected {
                id: id.clone(),
                paths: paths.clone(),
            }),
            texts: paths.clone(),
        })
    })
}

/// `queue_note`: adds a note to today's queue. It tells nobody, so its dialog has Add and Cancel only.
pub fn queue_note(core: &AppCore, project: &str, text: &str) -> Result<ActOutcome<QueueNote>, CasterError> {
    core.require_slot(project)?;
    let text = capped(text, NOTE_MAX, "note")?;
    if text.is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "the note text is required"));
    }
    run(core, project, |_, _| {
        Ok(Plan {
            op: "queue.note",
            input: json!({ "text": text }),
            title: "Add a queue note".into(),
            what: format!("Note: {}", shown(&text)),
            writes: "Adds the note to today's queue.".into(),
            verb: "Add",
            told: None,
            texts: vec![text.clone()],
        })
    })
}

/// The longest session message (§3.4 input rules).
pub const MESSAGE_MAX: usize = 8_000;

/// `session_send`: lint and confirm first, then hand the sanitised text to the same orchestrator the dialog named.
/// No clipboard or terminal is touched on Cancel. `seen_at` comes only from a matching owner item in the feed.
pub fn session_send(core: &AppCore, project: &str, text: &str) -> Result<SendResult, CasterError> {
    core.require_slot(project)?;
    if text.chars().count() > MESSAGE_MAX {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("the message is longer than {MESSAGE_MAX} characters"),
        ));
    }
    let (slot, ctx) = act_ctx(core, project)?;
    owner_gate(core, &ctx)?;
    caster_formats::secrets::guard(text)?;
    let clean = caster_claude::attach::sanitize(text, true);
    if clean.trim().is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "the message text is required"));
    }
    let before = tell_target(&slot, &ctx).map_err(|why| CasterError::new(ErrorCode::NotFound, why))?;
    let p = ctx.project()?;
    let loc = caster_core::locale::resolve(&p.config);
    let owner_act = caster_core::owner::match_owner_act(&clean, &loc, &p.config.owner).is_some();
    let mut message = format!(
        "Copy this message and open session {} in a terminal, where you paste it and press Enter:\n\n{}",
        named(&before),
        shown(&clean)
    );
    if owner_act {
        message.push_str("\n\nThe session's hook records this as an owner act (user prompt).");
    }
    let request = ConfirmRequest::session(format!("Write to the orchestrator · {}", slot.id), message);
    let confirm = core.confirm()?;
    let choice = {
        let _open = core.confirm_slot().take()?;
        confirm.ask(&request)
    };
    if choice != Choice::Send {
        let mut r = SendResult::to(&before.short, clean.chars().count());
        r.note = "Cancelled. Nothing was copied and no terminal was opened.".into();
        return Ok(r);
    }

    core.sessions.invalidate();
    let now = tell_target(&slot, &ctx).map_err(|why| CasterError::new(ErrorCode::NotFound, why))?;
    if now.short != before.short {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "the orchestrator session changed; nothing was handed over",
        ));
    }
    let deliver = core
        .deliver()
        .ok_or_else(|| CasterError::new(ErrorCode::ProviderUnavailable, "this mode has no hand-off"))?;
    let mut result = send::handoff(deliver.as_ref(), &ctx.user.claude.cli, &now, &clean);
    if result.copied {
        result.seen_at = crate::feed::wait_seen(core, project, &clean, crate::feed::SEEN_WAIT);
    }
    Ok(result)
}

/// `session_open_terminal`: the Session header's explicit click, with no confirm and no text handed over.
pub fn session_open_terminal(core: &AppCore, project: &str) -> Result<(), CasterError> {
    let (slot, ctx) = act_ctx(core, project)?;
    let target = tell_target(&slot, &ctx).map_err(|why| CasterError::new(ErrorCode::NotFound, why))?;
    let deliver = core
        .deliver()
        .ok_or_else(|| CasterError::new(ErrorCode::ProviderUnavailable, "this mode has no terminal hand-off"))?;
    deliver
        .open(&ctx.user.claude.cli, &target.short, &target.cwd)
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudge_texts_are_one_line_in_both_languages() {
        let a = Told::Answer {
            n: 3,
            answer: "b (Exponential\nbackoff, 5 tries)".into(),
        };
        assert_eq!(
            nudge(&a, Lang::En),
            "[app] Q3 answered: b (Exponential backoff, 5 tries)"
        );
        assert_eq!(
            nudge(&a, Lang::PtBr),
            "[app] Q3 respondida: b (Exponential backoff, 5 tries)"
        );
        let p = Told::AllowProtected {
            id: "G2-S6".into(),
            paths: vec!["caster.toml".into(), "docs/process/plan.toml".into()],
        };
        assert_eq!(
            nudge(&p, Lang::En),
            "[app] protected paths allowed for G2-S6: caster.toml, docs/process/plan.toml"
        );
        assert_eq!(nudge(&Told::Go, Lang::PtBr), "[app] retomada registrada");
        assert_eq!(Lang::of("pt_BR"), Lang::PtBr);
        assert_eq!(Lang::of("legacy"), Lang::En, "any other tag falls back to English");
        assert_eq!(
            shown(&"x".repeat(1502)).chars().count(),
            1500 + "… (+2 characters)".chars().count()
        );
    }
}
