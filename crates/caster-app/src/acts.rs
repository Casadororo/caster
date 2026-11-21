//! The owner act impls behind the commands of docs/design/app.md §3.4 (D5a's rows): hold, go, sign off, answer,
//! allow protected paths, and the queue note; and the engine's acts of docs/design/engine.md §9 (E4): Start and
//! Resume engine, Stop, and Send answers.
//!
//! Every act runs the same steps, in this order:
//!
//! 1. the arguments, before anything else: the project is a slot, the texts are within their caps, the question is
//!    open, the gate is a configured owner gate ready for sign-off, the slice has an open protected request;
//! 2. the owner check of §4.1 ([`crate::owner::act_refusal`]) on a context of the app's surface: refused with
//!    `OWNER_ONLY` and nothing shown when it fails;
//! 3. the secret lint (`caster_formats::secrets::guard`) on every text the owner wrote, before the dialog opens;
//! 4. the native confirm ([`crate::confirm`]), which states what is written, with one button and Cancel. Cancel
//!    writes nothing;
//! 5. one registry op with the app's context (`Surface::App`), so the ledger records the act once with provenance
//!    `{app:{}}` and source `{app: true}`; `--plan` is never used, and a refused op writes nothing.
//!
//! An act only records: the app tells no session. The record is the authority, and whoever needs it reads it: the
//! engine resumes a step that waits on an answered question (docs/design/engine.md §7), the orchestrator reads
//! `owner state`.

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::ActOutcome;
use crate::projects::Slot;
use crate::send::Target;
use crate::state::AppCore;
use crate::worker::Job;
use caster_contracts::engine::{EngineStartOutput, EngineStatus, EngineStopOutput, StepKind, StepState};
use caster_contracts::owner::{AskAnswer, AskRelease, OwnerActOutput, QueueNote};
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

/// The registry ops the app may run for the owner: each `Effect::Owner`, except the queue note's `Effect::Ops`. The
/// engine's start (Start and Resume engine), its stop and Send answers joined in E4 (docs/design/engine.md §9).
pub const ACT_OPS: &[&str] = &[
    "hold",
    "go",
    "signoff",
    "ask.answer",
    "allow-protected",
    "attest-private",
    "queue.note",
    "engine.start",
    "engine.stop",
    "ask.release",
];

/// How many steps the engine acts read to word their dialogs.
const ENGINE_STEPS: u32 = 50;

/// A text on one line: runs of whitespace, line breaks included, become one space.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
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
    /// The label of the act's one button: "Answer", "Hold". The queue note's is always "Add".
    verb: &'static str,
    /// The queue note (Add, Cancel), not an owner act (`verb`, Cancel).
    note: bool,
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

/// `engine.status` on the act's context, typed.
fn engine_status(core: &AppCore, ctx: &Ctx) -> Result<EngineStatus, CasterError> {
    let v = crate::reads::run_read(core, ctx, "engine.status", json!({ "limit": ENGINE_STEPS }))?;
    serde_json::from_value(v).map_err(|e| CasterError::new(ErrorCode::Internal, e.to_string()))
}

/// A step as the engine dialogs name it: `<step> (<kind> <slice>)`.
fn step_name(step: &str, kind: StepKind, slice: Option<&str>) -> String {
    let slice = slice.map(|s| format!(" {s}")).unwrap_or_default();
    format!("{step} ({}{slice})", kind.as_str())
}

/// The orchestrator session of a project, when one is found and live; else why none can be opened.
fn session_target(slot: &Slot, ctx: &Ctx) -> Result<Target, String> {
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

/// The display path of a configured project file.
fn file_of(rel: &str) -> String {
    let rel = rel.trim();
    if rel.is_empty() {
        return "the questions file".to_string();
    }
    Path::new(rel).to_string_lossy().replace('\\', "/")
}

/// Runs one act: the owner check, the secret lint, the confirm and the op.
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
    let title = format!("{} · {}", plan.title, slot.id);
    let message = format!("{}\n\n{}", plan.what, plan.writes);
    let request = if plan.note {
        ConfirmRequest::note(title, message)
    } else {
        ConfirmRequest::act(title, message, plan.verb)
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
    Ok(ActOutcome::recorded(recorded))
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
            note: false,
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
            note: false,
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
            note: false,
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
            note: false,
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
            note: false,
            texts: paths.clone(),
        })
    })
}

/// `queue_note`: adds a note to today's queue; its dialog has Add and Cancel.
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
            note: true,
            texts: vec![text.clone()],
        })
    })
}

/// `act_engine_start`: Start… on the Engine panel, or Resume engine… when `engine status` says the engine was
/// interrupted (docs/design/engine.md §8, §9). One op either way, `engine.start`: it starts `caster-engine` detached,
/// and the new engine resumes the steps the last one left. Refused before the dialog while an engine runs.
pub fn act_engine_start(core: &AppCore, project: &str) -> Result<ActOutcome<EngineStartOutput>, CasterError> {
    core.require_slot(project)?;
    run(core, project, |slot, ctx| {
        let status = engine_status(core, ctx)?;
        if status.live {
            return Err(CasterError::new(
                ErrorCode::RunActive,
                format!(
                    "the engine of {} is already running (pid {})",
                    slot.id,
                    status.pid.unwrap_or_default()
                ),
            ));
        }
        let (title, verb, what) = if status.interrupted {
            (
                "Resume the engine",
                "Resume",
                format!(
                    "Resume engine: {}.\nThe engine starts again and resumes the steps it left.",
                    status.reason
                ),
            )
        } else {
            (
                "Start the engine",
                "Start",
                "Start engine: it runs the next actions, starting an agent only for a step that needs reasoning, \
                 until you stop it. A usage limit the last engine hit is lifted."
                    .to_string(),
            )
        };
        Ok(Plan {
            op: "engine.start",
            input: json!({}),
            title: title.into(),
            what,
            writes: "Starts caster-engine as a detached process in the main checkout; the engine records \
                     engine.started in the ledger."
                .into(),
            verb,
            note: false,
            texts: Vec::new(),
        })
    })
}

/// `act_engine_stop`: Stop… on the Engine panel. The engine cancels its running agent steps, which stay resumable;
/// the op waits for its lock to go (30 s by default). Refused before the dialog when no engine runs.
pub fn act_engine_stop(core: &AppCore, project: &str) -> Result<ActOutcome<EngineStopOutput>, CasterError> {
    core.require_slot(project)?;
    run(core, project, |slot, ctx| {
        let status = engine_status(core, ctx)?;
        if !status.live {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the engine of {} is not running", slot.id),
            ));
        }
        let running: Vec<String> = status
            .steps
            .iter()
            .filter(|s| s.state == StepState::Running)
            .map(|s| step_name(&s.step, s.kind, s.slice.as_deref()))
            .collect();
        let steps = if running.is_empty() {
            "No step is running.".to_string()
        } else {
            format!(
                "Its running steps are cancelled and stay resumable:\n    {}",
                shown(&running.join("\n    "))
            )
        };
        Ok(Plan {
            op: "engine.stop",
            input: json!({}),
            title: "Stop the engine".into(),
            what: format!("Stop engine (pid {}).\n{steps}", status.pid.unwrap_or_default()),
            writes: "Writes the stop request and waits up to 30 s for the engine to stop; the next start resumes \
                     the cancelled steps."
                .into(),
            verb: "Stop",
            note: false,
            texts: Vec::new(),
        })
    })
}

/// `act_release`: Send answers… on Needs you (docs/design/engine.md §7). The steps that wait on the owner resume at
/// the engine's next tick, each unanswered question with its default, or named for the agent to choose when it has
/// none. Refused before the dialog when no step waits.
pub fn act_release(core: &AppCore, project: &str) -> Result<ActOutcome<AskRelease>, CasterError> {
    core.require_slot(project)?;
    run(core, project, |_, ctx| {
        let status = engine_status(core, ctx)?;
        if status.waiting.is_empty() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "no engine step waits on your answers",
            ));
        }
        let lines: Vec<String> = status
            .waiting
            .iter()
            .map(|w| {
                let on = if w.questions.is_empty() {
                    "its questions".to_string()
                } else {
                    w.questions.join(", ")
                };
                format!("{} on {on}", step_name(&w.step, w.kind, w.slice.as_deref()))
            })
            .collect();
        Ok(Plan {
            op: "ask.release",
            input: json!({}),
            title: "Send answers".into(),
            what: format!(
                "Send answers: the steps waiting on you resume now:\n    {}\nAn unanswered question takes its \
                 default; one without a default is named for the agent to choose.",
                shown(&lines.join("\n    "))
            ),
            writes: "Records the release in the ledger (provenance: app); the engine resumes the steps at its next \
                     tick."
                .into(),
            verb: "Send answers",
            note: false,
            texts: Vec::new(),
        })
    })
}

/// `session_open_terminal`: the Session header's explicit click, with no confirm and no text handed over.
pub fn session_open_terminal(core: &AppCore, project: &str) -> Result<(), CasterError> {
    let (slot, ctx) = act_ctx(core, project)?;
    let target = session_target(&slot, &ctx).map_err(|why| CasterError::new(ErrorCode::NotFound, why))?;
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
    fn shown_texts_say_how_much_more_there_is() {
        assert_eq!(
            shown(&"x".repeat(1502)).chars().count(),
            1500 + "… (+2 characters)".chars().count()
        );
    }
}
