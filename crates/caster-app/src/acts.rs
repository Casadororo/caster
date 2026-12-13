//! The owner act impls behind the commands of docs/design/app.md §3.4 (D5a's rows): hold, go, sign off, answer,
//! allow protected paths, and the queue note; the engine's acts of docs/design/engine.md §9 (E4): Start and
//! Resume engine, Stop, and Send answers; the request box's three (docs/design/specialists.md §5.1, §9.5): ask a
//! specialist by name, cancel a request (open, or with its quote held), and the go of a held quote; and Release the
//! machine on Needs you (docs/design/specialists.md §8), bound to the jobs its card showed.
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
//! The accept of a rebaseline on Needs you (docs/design/specialists.md §6.5, SP19.f) is bound like the Allow to the
//! commit its card showed, and to the proof whose candidates it showed: before the dialog and again after the
//! confirm, `owner state` is read afresh and the act refused, writing nothing, when the slice's rebaseline is no longer
//! that commit and that proof. The accept of the environment's re-measure (§6.5, SP19.e) is bound the same way to the
//! re-measured head and the proof step its card showed (`owner state`'s `remeasure` row).
//!
//! An approval act (`caster_core::owner::APPROVAL_ACTS`: allow protected paths, accept a rebaseline) is refused while
//! a proof job runs (docs/design/specialists.md §7.9: lane-built code runs then and can synthesize input into the
//! owner's windows), with `RUN_ACTIVE` and the wait in the owner's words: before its dialog, after the owner check, and
//! again by the op right before it records, so a job that starts while the dialog is open still refuses it.
//!
//! The machine act releases work and approves nothing, so a running proof job does not refuse it. It lets go every
//! job the engine queued by the time it is recorded, so the app binds it to the jobs its card showed: before the dialog
//! and again after the confirm, it computes the project's state afresh and refuses, writing nothing, when a job waits
//! that the card (then the dialog) did not show.
//!
//! An act only records: the app tells no session. The record is the authority, and whoever needs it reads it: the
//! engine resumes a step that waits on an answered question (docs/design/engine.md §7), the orchestrator reads
//! `owner state`.

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::ActOutcome;
use crate::projects::Slot;
use crate::state::AppCore;
use crate::worker::Job;
use caster_contracts::engine::{EngineStartOutput, EngineStatus, EngineStopOutput, StepKind, StepState};
use caster_contracts::ledger::{ActKind, AppProvenance, Provenance};
use caster_contracts::owner::{AskAnswer, AskRelease, OwnerActOutput, QueueNote};
use caster_contracts::state::{MachineCard, OwnerRequest, OwnerState, RequestQuote};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, Effect};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

/// The longest answer (§3.4 input rules).
pub const ANSWER_MAX: usize = 2000;
/// The longest hold, go or sign-off reason.
pub const REASON_MAX: usize = 200;
/// The longest queue note.
pub const NOTE_MAX: usize = 500;
/// The longest request text (§5.1): well inside one ledger line, which the op refuses past 4096 bytes.
pub const REQUEST_MAX: usize = 1000;
/// The longest request text in bytes, so the op's ledger line (4096 bytes) never refuses what the dialog showed.
const REQUEST_BYTES_MAX: usize = 2500;
/// The longest specialist name or ID in a request.
pub const SPECIALIST_MAX: usize = 64;
/// The longest request ID: `R` and the ten digits of a `u32`.
pub const REQUEST_ID_MAX: usize = 11;
/// The longest commit name an Allow may carry: a full sha-256 commit, 64 hex digits.
pub const SHA_MAX: usize = 64;
/// The longest gate name or slice ID.
const NAME_MAX: usize = 64;
/// The longest list of proof jobs a machine card names, `<slice>@<since>` each, separated by spaces: some thirty jobs.
pub const MACHINE_JOBS_MAX: usize = 4000;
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
    "baseline.accept",
    "attest-private",
    "queue.note",
    "engine.start",
    "engine.stop",
    "ask.release",
    "request",
    "cancel",
    "machine",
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

/// The refusal of an approval act of `kind` while a proof job runs, before its dialog
/// ([`caster_state::engine::approval_refusal`] for the app's provenance): `RUN_ACTIVE` with the wait in the owner's
/// words.
fn proof_gate(ctx: &Ctx, kind: ActKind) -> Result<(), CasterError> {
    let from = Provenance::App(AppProvenance::default());
    match caster_state::engine::approval_refusal(ctx.project()?, kind, &from, ctx.now()) {
        Some(e) => Err(e),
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

/// A specialist as a dialog names it: `Name (id)` when it has a display name, else its ID.
fn named(ctx: &Ctx, id: &str) -> String {
    let name = ctx
        .project()
        .ok()
        .and_then(|p| p.config.specialists.get(id))
        .map(|s| one_line(&s.name))
        .filter(|n| !n.is_empty());
    match name {
        Some(n) => format!("{n} ({id})"),
        None => id.to_string(),
    }
}

/// The request `id` of `owner state`: one the owner can still act on (open, or with its quote held).
fn listed<'a>(state: &'a OwnerState, id: &str) -> Option<&'a OwnerRequest> {
    state.requests.iter().find(|r| r.id == id)
}

/// A request and its quote, for a dialog: `R3, asked of Name (id):` and the owner's words, then the quote when
/// there is one: `Its quote: 22 tasks, ~9 h (from 20 merged slices), over quote_hold_over (15).`
fn request_lines(ctx: &Ctx, r: &OwnerRequest) -> String {
    let who: Vec<String> = r.to.iter().map(|id| named(ctx, id)).collect();
    let mut text = format!("{}, asked of {}:\n{}", r.id, who.join(" and "), shown(&r.text));
    if let Some(q) = &r.quote {
        text.push_str(&format!(
            "\nIts quote: {}, over quote_hold_over ({}).",
            quote_words(&r.id, q),
            q.hold_over
        ));
    }
    text
}

/// A quote in words, as the engine words it ([`caster_core::owner::Quote::line`]) without the request's ID:
/// `22 tasks, ~9 h (from 20 merged slices)`.
fn quote_words(id: &str, q: &RequestQuote) -> String {
    let mut quote = caster_core::owner::Quote::default();
    quote.request = id.to_string();
    quote.tasks = q.tasks;
    quote.eta_min = q.eta_min;
    quote.eta_sample = q.eta_sample;
    let line = quote.line();
    line.strip_prefix(&format!("{id}: ")).unwrap_or(&line).to_string()
}

/// A request ID argument, capped and canonical (`r012` is `R12`); `USAGE` for anything else.
fn request_arg(request: &str) -> Result<String, CasterError> {
    let request = capped(request, REQUEST_ID_MAX, "request ID")?;
    caster_core::owner::request_number(&request)
        .map(caster_core::owner::request_id)
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "a request ID looks like R12"))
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
    run_checked(core, project, plan, |_, _| Ok(()))
}

/// [`run`], with `recheck` run after the owner confirmed and before the op: a refusal there writes nothing.
fn run_checked<T: DeserializeOwned>(
    core: &AppCore,
    project: &str,
    plan: impl FnOnce(&Slot, &Ctx) -> Result<Plan, CasterError>,
    recheck: impl FnOnce(&Slot, &Ctx) -> Result<(), CasterError>,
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

    recheck(&slot, &ctx)?;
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
///
/// `sha` is the full commit the card showed (`ProtectedRequest.sha`, empty when the refusal recorded none). It is
/// never forwarded: the act re-reads the open request and refuses when its commit is not the one the card showed
/// (the lane moved and was refused again between render and click). What the op records is the commit of that
/// re-read, which the op checks again against the ledger ([`caster_core::owner::refused_commit`]). A refusal that
/// recorded no commit records an Allow without one, as 0.2 did.
pub fn act_allow_protected(
    core: &AppCore,
    project: &str,
    id: &str,
    sha: &str,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let shown_sha = capped(sha, SHA_MAX, "commit")?;
    let ctx = crate::reads::slice_ctx(core, project, id)?;
    drop(ctx);
    let id = id.to_string();
    run(core, project, |_, ctx| {
        proof_gate(ctx, ActKind::AllowProtected)?;
        let state = owner_state(core, ctx)?;
        // The latest request of the slice is the open refusal: the card's one row, oldest first.
        let Some(open) = state.protected.iter().rev().find(|r| r.id == id) else {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{id} has no open protected request"),
            ));
        };
        let recorded = open.sha.trim().to_ascii_lowercase();
        if !shown_sha.eq_ignore_ascii_case(&recorded) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the protected refusal of {id} changed since the card was drawn; look at it again"),
            )
            .with_run("caster owner state"));
        }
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
        let (input, commit, writes) = if recorded.is_empty() {
            (
                json!({ "id": id, "paths": paths }),
                String::new(),
                "Records the allowance of exactly these paths in the ledger (provenance: app).".to_string(),
            )
        } else {
            let sha8: String = recorded.chars().take(8).collect();
            (
                json!({ "id": id, "paths": paths, "sha": recorded }),
                format!("\nCommit refused: {sha8}"),
                format!(
                    "Records the allowance of exactly these paths for commit {sha8} in the ledger (provenance: app). A specialist's directory or an instrument path is allowed only at that commit."
                ),
            )
        };
        Ok(Plan {
            op: "allow-protected",
            input,
            title: format!("Allow protected paths for {id}"),
            what: format!(
                "{id}: merge stage refused its change of protected paths:\n    {}{commit}",
                shown(&paths.join(", "))
            ),
            writes,
            verb: "Allow",
            note: false,
            texts: paths.clone(),
        })
    })
}

/// `act_baseline_accept`: Accept… on a rebaseline card of Needs you (docs/design/specialists.md §6.5): the owner
/// accepts the candidate goldens slice `id`'s proof kept for the items its plan entry rebaselines.
///
/// `sha` is the full refused commit and `step` the proof step whose receipt the card showed, both as `owner state`'s
/// `rebaseline` row gave them. Neither is forwarded: before the dialog the act reads that row again and refuses when
/// it is gone (accepted, merged, or a new lane commit) or names another commit or another proof (a proof job ran again
/// and its candidates were refused anew), since the accept would bind candidates the card did not show; after the
/// confirm it reads it again, so a change while the dialog was open writes nothing. What the op records is the commit
/// of that read, which it checks once more against the ledger ([`caster_core::owner::refused_commit_of`]). An
/// approval act: refused while a proof job runs, before the dialog and by the op.
pub fn act_baseline_accept(
    core: &AppCore,
    project: &str,
    id: &str,
    sha: &str,
    step: &str,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let shown_sha = capped(sha, SHA_MAX, "commit")?.to_ascii_lowercase();
    let shown_step = capped(step, crate::feed::STEP_ID_MAX, "proof step")?;
    if shown_sha.is_empty() || shown_step.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "the card's commit and proof step are required",
        ));
    }
    let ctx = crate::reads::slice_ctx(core, project, id)?;
    drop(ctx);
    let id = id.to_string();
    // The slice's rebaseline as `owner state` reads it now, when it is still the one the card showed.
    let current = |ctx: &Ctx| -> Result<caster_contracts::state::RebaselineRequest, CasterError> {
        let state = owner_state(core, ctx)?;
        let Some(w) = state.rebaseline.into_iter().find(|w| w.id == id) else {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{id} has no rebaseline waiting for your accept now; nothing was written"),
            )
            .with_run("caster owner state"));
        };
        if w.sha != shown_sha || w.step != shown_step {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "the rebaseline of {id} changed since the card was drawn (another commit, or a proof that ran \
                     again); nothing was written: look at its candidates again"
                ),
            )
            .with_run("caster owner state"));
        }
        Ok(w)
    };
    run_checked(
        core,
        project,
        |_, ctx| {
            proof_gate(ctx, ActKind::Accept)?;
            let w = current(ctx)?;
            let sha8: String = w.sha.chars().take(8).collect();
            let subject8: String = w.subject.chars().take(8).collect();
            let items = one_line(&w.items.join(", "));
            let measured = if subject8.is_empty() {
                format!("proof {}", w.step)
            } else {
                format!("proof {}, which measured commit {subject8}", w.step)
            };
            Ok(Plan {
                op: "baseline.accept",
                input: json!({ "id": id, "sha": w.sha }),
                title: format!("Accept the new baseline of {id}"),
                what: format!(
                    "{id} rebaselines {}: the candidate goldens its {measured} kept become the goldens of these \
                     items when it merges. A specialist with no record of its proof environment yet gets one from \
                     that proof's fingerprint (its proof/env.toml).\nCommit refused: {sha8}",
                    shown(&items)
                ),
                writes: format!(
                    "Records your accept of commit {sha8} in the ledger (provenance: app). It binds that commit and \
                     that proof only: a new lane commit, or a proof that runs again, needs a new accept."
                ),
                verb: "Accept",
                note: false,
                texts: Vec::new(),
            })
        },
        |_, ctx| current(ctx).map(drop),
    )
}

/// `act_remeasure_accept`: Accept… on the re-measure card of Needs you (docs/design/specialists.md §6.5): the owner
/// accepts the goldens and noise floors the engine's re-measure captured again under a new proof environment
/// (`caster baseline accept --env`).
///
/// `sha` is the re-measured integration head in full and `step` the proof step whose receipt the card showed, both as
/// `owner state`'s `remeasure` row gave them. Neither is forwarded: before the dialog the act reads that row again and
/// refuses when none waits (accepted, or no longer due) or it names another head or another proof (a newer re-measure
/// ran), since the accept would bind captures the card did not show; after the confirm it reads it again, so a change
/// while the dialog was open writes nothing. What the op records is the head of that read, which it resolves once more
/// against the done re-measure steps. An approval act: refused while a proof job runs, before the dialog and by the
/// op.
pub fn act_remeasure_accept(
    core: &AppCore,
    project: &str,
    sha: &str,
    step: &str,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let shown_sha = capped(sha, SHA_MAX, "commit")?.to_ascii_lowercase();
    let shown_step = capped(step, crate::feed::STEP_ID_MAX, "proof step")?;
    if shown_sha.is_empty() || shown_step.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "the card's commit and proof step are required",
        ));
    }
    // The re-measure as `owner state` reads it now, when it is still the one the card showed.
    let current = |ctx: &Ctx| -> Result<caster_contracts::state::RemeasureRequest, CasterError> {
        let state = owner_state(core, ctx)?;
        let Some(w) = state.remeasure.into_iter().next() else {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "no re-measure waits for your accept now; nothing was written",
            )
            .with_run("caster owner state"));
        };
        if w.sha != shown_sha || w.step != shown_step {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "the re-measure changed since the card was drawn (another head, or a re-measure that ran again); \
                 nothing was written: look at what it captured again",
            )
            .with_run("caster owner state"));
        }
        Ok(w)
    };
    run_checked(
        core,
        project,
        |_, ctx| {
            proof_gate(ctx, ActKind::Accept)?;
            let w = current(ctx)?;
            let sha8: String = w.sha.chars().take(8).collect();
            let captured: Vec<&str> = w
                .goldens
                .iter()
                .filter(|g| g.kept.is_empty())
                .map(|g| g.dir.as_str())
                .collect();
            let goldens = if captured.is_empty() {
                "no golden directory".to_string()
            } else {
                one_line(&captured.join(", "))
            };
            Ok(Plan {
                op: "baseline.accept",
                input: json!({ "env": w.sha }),
                title: format!("Accept the re-measure at {sha8}"),
                what: format!(
                    "The proof environment changed ({}). The engine's re-measure {} on integration head {sha8} \
                     captured {} again; on your accept the engine commits them, with each re-measured specialist's \
                     record of the environment, and the noise floors that varied cite it. Thresholds never move.",
                    shown(&one_line(&w.changes.join("; "))),
                    w.step,
                    shown(&goldens)
                ),
                writes: format!(
                    "Records your accept of the re-measure at {sha8} in the ledger (provenance: app). It binds that \
                     head only: a re-measure that runs again needs a new accept."
                ),
                verb: "Accept",
                note: false,
                texts: Vec::new(),
            })
        },
        |_, ctx| current(ctx).map(drop),
    )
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

/// `act_request`: the request box's Ask… (specialists §5.1). One name (an ID or a display name; `head` for the
/// Head) and the owner's text; the op resolves the name, numbers the request `R<n>` and records it. The dialog names
/// the specialist by its label when the project has one. Refused before the dialog for a name nobody answers to.
pub fn act_request(
    core: &AppCore,
    project: &str,
    to: &str,
    text: &str,
) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let to = capped(to, SPECIALIST_MAX, "specialist name")?;
    let text = capped(text, REQUEST_MAX, "request")?;
    caster_formats::secrets::guard(&to)?;
    if text.len() > REQUEST_BYTES_MAX {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("the request is longer than {REQUEST_BYTES_MAX} bytes"),
        ));
    }
    if to.is_empty() || text.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a specialist and the request text are required",
        ));
    }
    run(core, project, |_, ctx| {
        let p = ctx.project()?;
        let shown_to: String = to.chars().take(SPECIALIST_MAX).collect();
        let id = match caster_core::owner::request_target(&p.config, &to) {
            caster_core::owner::RequestTarget::One(id) => id,
            caster_core::owner::RequestTarget::Ambiguous(_) => {
                return Err(CasterError::new(
                    ErrorCode::Usage,
                    format!("more than one specialist is named {shown_to:?}"),
                ));
            }
            _ => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("no specialist is named {shown_to:?}"),
                ));
            }
        };
        let who = named(ctx, &id);
        Ok(Plan {
            op: "request",
            input: json!({ "to": [id], "text": text }),
            title: format!("Ask {who}"),
            what: format!("Ask {who}:
{}", shown(&text)),
            writes: "Records the request in the ledger as your act (provenance: app), with the next request ID; the engine reads it later, and you can cancel it until it is planned, or while its quote waits for your go."
                .into(),
            verb: "Ask",
            note: false,
            texts: vec![text.clone()],
        })
    })
}

/// `act_cancel`: Cancel… on a request of the request box (specialists §5.1): an open request, withdrawn before its
/// intake, or one whose quote waits for the owner's go, whose planned slices are dropped. The request must be one
/// `owner state` lists (`requests`), refused before the dialog otherwise; the dialog shows its words and its quote.
/// The op `cancel` checks it again under the ops-dir lock (a quote let on, or a slice of it started, meanwhile:
/// refused, nothing written).
pub fn act_cancel(core: &AppCore, project: &str, request: &str) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let id = request_arg(request)?;
    run(core, project, |_, ctx| {
        let state = owner_state(core, ctx)?;
        let Some(r) = listed(&state, &id) else {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{id} is not a request you can cancel: it is not open, and no quote of it waits for your go"),
            )
            .with_run("caster owner state"));
        };
        let (what, writes) = match &r.quote {
            Some(_) => (
                format!(
                    "Cancel request {}\nIts slices are dropped from the waiting plan: none of them runs.",
                    request_lines(ctx, r)
                ),
                "Records the cancel in the ledger as your act (provenance: app) and removes the quote's plan from \
                 @ops/engine/plan.json; the next request's intake may run.",
            ),
            None => (
                format!(
                    "Cancel request {}\nIt is withdrawn and nothing reads it again.",
                    request_lines(ctx, r)
                ),
                "Records the cancel in the ledger as your act (provenance: app); intake never takes it in.",
            ),
        };
        Ok(Plan {
            op: "cancel",
            input: json!({ "request": id }),
            title: format!("Cancel request {id}"),
            what,
            writes: writes.into(),
            verb: "Withdraw",
            note: false,
            texts: vec![id.clone()],
        })
    })
}

/// `act_go_request`: Go… on a request whose quote waits for the owner's go (specialists §5.1). The quote must be one
/// `owner state` lists with a go that lets it on, refused before the dialog otherwise; the dialog shows the request
/// and the quote read now. The registry op `go` with the request (`caster go --request`) checks the quote again under
/// the ops-dir lock and records a go that names the request: the engine adds its slices to the plan, and the hold on
/// all work stays as it is.
pub fn act_go_request(core: &AppCore, project: &str, request: &str) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let id = request_arg(request)?;
    run(core, project, |_, ctx| {
        let state = owner_state(core, ctx)?;
        let Some(r) = listed(&state, &id).filter(|r| r.quote.as_ref().is_some_and(|q| q.go)) else {
            return Err(
                CasterError::new(ErrorCode::Usage, format!("no quote of {id} waits for your go"))
                    .with_run("caster owner state"),
            );
        };
        Ok(Plan {
            op: "go",
            input: json!({ "request": id }),
            title: format!("Go for request {id}"),
            what: format!(
                "Go for request {}\nIts slices go into the plan at the engine's next tick; they start unless a hold is \
                 on.",
                request_lines(ctx, r)
            ),
            writes: "Records a go for the request in the ledger as your act (provenance: app); the engine adds its \
                     slices to the plan at its next tick. The hold on all work stays as it is."
                .into(),
            verb: "Go",
            note: false,
            texts: vec![id.clone()],
        })
    })
}

/// A proof job of a machine card: its slice and when the engine queued it.
type MachineKey = (String, DateTime<Utc>);

/// The jobs a machine card showed, as the webview sends them back: `<slice>@<since>` each (`since` as the snapshot
/// gave it, RFC 3339), separated by spaces. `USAGE` for anything else, or for none. They are only compared with the
/// jobs read again, never forwarded.
fn machine_seen(seen: &str) -> Result<BTreeSet<MachineKey>, CasterError> {
    let seen = capped(seen, MACHINE_JOBS_MAX, "list of proof jobs")?;
    let bad = || {
        CasterError::new(
            ErrorCode::Usage,
            "the machine card's jobs look like `G1-S2@2026-01-01T10:00:00Z`, separated by spaces",
        )
    };
    let mut out = BTreeSet::new();
    for job in seen.split_whitespace() {
        let (slice, since) = job.split_once('@').ok_or_else(bad)?;
        if slice.is_empty() || slice.chars().count() > NAME_MAX {
            return Err(bad());
        }
        let since = DateTime::parse_from_rfc3339(since).map_err(|_| bad())?;
        out.insert((slice.to_string(), since.with_timezone(&Utc)));
    }
    if out.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

/// The jobs of a machine card.
fn machine_keys(card: &MachineCard) -> BTreeSet<MachineKey> {
    card.jobs.iter().map(|j| (j.slice.clone(), j.since)).collect()
}

/// The machine card of the project's state computed now: a round of a fresh collector (no cached snapshot), announced
/// to the window like the worker's rounds, so a card that moved since it was drawn is drawn again. `USAGE` when no job
/// waits for the machine (naming the state's first error, if it read with one), the state's error when it could not
/// be computed.
fn machine_now(core: &AppCore, slot: &Slot) -> Result<MachineCard, CasterError> {
    let r = slot
        .round(true)
        .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the project has no collector"))?;
    if let Some(emit) = core.emitter() {
        crate::worker::publish(core, emit.as_ref(), &slot.id, &r.snap, r.changed, r.marks_moved);
    }
    if let Some(e) = r
        .snap
        .errors
        .iter()
        .find(|e| e.starts_with("state: ") || e.starts_with("context: "))
    {
        return Err(CasterError::new(
            ErrorCode::Internal,
            format!("the project's state could not be read now ({e}); nothing was written"),
        ));
    }
    r.snap.machine.ok_or_else(|| {
        let errors = r
            .snap
            .errors
            .first()
            .map(|e| format!(" (the state read with errors: {e})"))
            .unwrap_or_default();
        CasterError::new(
            ErrorCode::Usage,
            format!("no proof job waits for the machine now{errors}"),
        )
        .with_run("caster next")
    })
}

/// The engine's queue as `state.json` lists it now (specialists §8), every entry: a cheap read, unlike [`machine_now`].
/// Empty while there is no `state.json`; one that is there but does not read is read once more, then refused, so an
/// unreadable file never passes for an empty queue.
fn queue_now(ctx: &Ctx) -> Result<BTreeSet<MachineKey>, CasterError> {
    let ops = &ctx.project()?.ops_dir;
    if !caster_state::engine::state_path(ops).exists() {
        return Ok(BTreeSet::new());
    }
    let state = caster_state::engine::read_state(ops)
        .or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            caster_state::engine::read_state(ops)
        })
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::Internal,
                "the engine's state.json could not be read: nothing was written",
            )
        })?;
    Ok(state
        .machine
        .into_iter()
        .filter_map(|w| Some((w.slice, w.since?)))
        .collect())
}

/// A refusal when `now` holds a job that `shown` did not: the engine queued it since `when`, and the act would let it
/// go unseen.
fn unseen(now: &BTreeSet<MachineKey>, shown: &BTreeSet<MachineKey>, when: &str) -> Result<(), CasterError> {
    let mut new: Vec<&str> = now.difference(shown).map(|(slice, _)| slice.as_str()).collect();
    new.dedup();
    if new.is_empty() {
        return Ok(());
    }
    Err(CasterError::new(
        ErrorCode::Usage,
        format!(
            "the engine queued {} for the machine {when}: nothing was written; look at the card again",
            new.join(", ")
        ),
    )
    .with_run("caster next"))
}

/// `act_machine`: Release… on the machine card of Needs you (specialists §8): the proof jobs that wait for the machine
/// by day run at the engine's next tick, instead of in the night window. `seen` is the jobs the card showed
/// ([`machine_seen`]). The op records only the act's time and lets go every job queued by then, so the act is bound to
/// what the owner saw: before the dialog, the state is computed afresh and the act refused when no job waits or one
/// waits that the card did not show; the dialog lists the jobs, each specialist by its display name; after the
/// confirm, the state is computed again and the act refused, nothing written, when a job waits that the dialog did not
/// list, or when the engine's queue grew while that was computed. The act approves nothing, so a running proof job
/// does not refuse it (specialists §7.9).
pub fn act_machine(core: &AppCore, project: &str, seen: &str) -> Result<ActOutcome<OwnerActOutput>, CasterError> {
    core.require_slot(project)?;
    let seen = machine_seen(seen)?;
    let dialog: RefCell<BTreeSet<MachineKey>> = RefCell::default();
    run_checked(
        core,
        project,
        |slot, ctx| {
            let card = machine_now(core, slot)?;
            let jobs = machine_keys(&card);
            unseen(&jobs, &seen, "since the card was drawn")?;
            let lines: Vec<String> = card
                .jobs
                .iter()
                .map(|j| {
                    let who: Vec<String> = j.specialists.iter().map(|id| named(ctx, id)).collect();
                    let who = if who.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", who.join(", "))
                    };
                    let at = j.since.with_timezone(&chrono::Local).format("%H:%M");
                    format!("{}{who} (queued at {at})", j.slice)
                })
                .collect();
            let needs = if card.display { "the screen" } else { "the machine idle" };
            let otherwise = match &card.night {
                Some(w) => format!("instead of waiting for the night window, {w}"),
                None => "instead of waiting: `[proof] night` sets no window".to_string(),
            };
            *dialog.borrow_mut() = jobs;
            Ok(Plan {
                op: "machine",
                input: json!({}),
                title: "Release the machine".into(),
                what: format!(
                    "Release the machine: these proof jobs run at the engine's next tick, {otherwise}:\n    {}\nThey \
                     need {needs} for about {} min.",
                    // Every job, never clipped: the act lets go each one listed.
                    lines.join("\n    "),
                    card.minutes
                ),
                writes: "Records the machine act in the ledger (provenance: app). It lets go only these jobs: one the \
                         engine queues after it waits for a new act or the night window. It approves nothing."
                    .into(),
                verb: "Release",
                note: false,
                texts: Vec::new(),
            })
        },
        |slot, ctx| {
            let before = queue_now(ctx)?;
            let card = machine_now(core, slot)?;
            unseen(&machine_keys(&card), &dialog.borrow(), "while the dialog was open")?;
            // Right before the op: an entry the engine wrote while the state was computed is refused too. What it
            // writes between this read and the act's ledger line, milliseconds later, is the act's to let go.
            unseen(&queue_now(ctx)?, &before, "while the dialog was open")
        },
    )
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
