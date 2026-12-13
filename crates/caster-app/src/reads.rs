//! The read impls behind the commands of docs/design/app.md §3.4 (D1a's and D2's rows), and the registry
//! allowlist.
//!
//! Every command validates its arguments here, before anything else: a project is a known slot ID, a slice ID
//! parses with the project's grammar and is a known ID, a date is `YYYY-MM-DD`, a history span is one of three, a
//! settings patch has only the known keys. No argument is a path, a URL, a command or a glob. Registry reads go
//! through [`run_read`], which runs only the ops of [`READ_OPS`], each of them `Effect::Read` (checked by a test).

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::{AppInfo, HistorySpan, ProjectsView, Settings, SmokePage};
use crate::projects::Slot;
use crate::state::AppCore;
use crate::worker::Job;
use caster_contracts::state::StatusSnapshot;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, Effect};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The registry ops the app may run, all `Effect::Read`: the quota tick's, the read screens' (D2), the Engine
/// panel's and the Agents screen's `engine.status` (E4), and the evidence viewer's `proof.show` and `evidence.file`
/// (SP15.e).
pub const READ_OPS: &[&str] = &[
    "quota",
    "owner.state",
    "ask.list",
    "slice.show",
    "slice.explain",
    "review.show",
    "budget",
    "decision.list",
    "queue.show",
    "next",
    "engine.status",
    "proof.show",
    "evidence.file",
];

/// The largest evidence file or golden the viewer reads (32 MiB): its bytes cross the IPC as base64. A larger one is
/// listed with its hash, and `caster evidence file` reads it.
pub const EVIDENCE_VIEW_MAX: u64 = 32 * 1024 * 1024;

/// The longest evidence run name `evidence_file` takes (an evidence directory's name, at most 200 characters).
pub const RUN_MAX: usize = 200;

/// How many questions `questions` lists.
const QUESTIONS_LIMIT: u32 = 200;
/// How many actions `next_actions` lists.
const NEXT_LIMIT: u32 = 10;
/// How many steps `engine_status` lists, newest first.
const STEPS_LIMIT: u32 = 50;
/// The longest slice ID a command takes; the grammar check runs on nothing longer.
const ID_MAX: usize = 64;

/// The slot named `project` and a context on it: `USAGE` for an unknown project, the config's error for a project
/// whose config did not load.
fn slot_ctx(core: &AppCore, project: &str) -> Result<(Arc<Slot>, Ctx), CasterError> {
    let slot = core.require_slot(project)?.clone();
    let factory = slot.factory().cloned().ok_or_else(|| {
        slot.error
            .clone()
            .unwrap_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the project's config did not load"))
    })?;
    let ctx = factory()?;
    Ok((slot, ctx))
}

/// A context on `project`'s slot: `USAGE` for an unknown project, the config's error for a project whose config did
/// not load.
pub(crate) fn project_ctx(core: &AppCore, project: &str) -> Result<Ctx, CasterError> {
    slot_ctx(core, project).map(|(_, ctx)| ctx)
}

/// A registry read on `project`'s context.
fn project_read(core: &AppCore, project: &str, op: &str, input: Value) -> Result<Value, CasterError> {
    let (_, ctx) = slot_ctx(core, project)?;
    run_read(core, &ctx, op, input)
}

/// A slice ID argument: it parses with the project's ID grammar and is a known ID (§3.4 input rules). Anything
/// else is `USAGE`, with the echoed value clipped. The cheap checks (the project is a slot, the ID is not empty and
/// not too long) run before a context is built; the known IDs are those of the slot's last snapshot, and only an ID
/// that snapshot does not have yet costs a gather of its own.
pub(crate) fn slice_ctx(core: &AppCore, project: &str, id: &str) -> Result<Ctx, CasterError> {
    core.require_slot(project)?;
    let shown: String = id.chars().take(ID_MAX).collect();
    let bad = |why: &str| CasterError::new(ErrorCode::Usage, format!("{shown:?} {why}"));
    if id.is_empty() || id.len() > ID_MAX {
        return Err(bad("is not a slice ID"));
    }
    let (slot, ctx) = slot_ctx(core, project)?;
    let p = ctx.project()?;
    let conventions = caster_core::conventions::Conventions::from_project(&p.config)?;
    let grammar = conventions.grammar();
    if grammar.parse(id).is_none() {
        return Err(bad("is not a slice ID of this project"));
    }
    let in_last = slot.last().is_some_and(|s| s.slices.iter().any(|r| r.id == id));
    if !in_last {
        let evidence = caster_state::gather(&ctx)?;
        if !caster_state::known_ids(&evidence, grammar, &conventions).contains(id) {
            return Err(bad("is not a known slice of this project"));
        }
    }
    Ok(ctx)
}

/// The context of a proof read: [`slice_ctx`] for a slice, or the project's for the engine's re-measures of the proof
/// environment (`remeasure`, docs/design/specialists.md §6.5), whose receipts are no slice's.
fn proof_ctx(core: &AppCore, project: &str, id: &str) -> Result<Ctx, CasterError> {
    if id.trim() == caster_state::proof::REMEASURE {
        return slot_ctx(core, project).map(|(_, ctx)| ctx);
    }
    slice_ctx(core, project, id)
}

/// `owner_state`: `caster.owner.state/1`.
pub fn owner_state(core: &AppCore, project: &str) -> Result<Value, CasterError> {
    project_read(core, project, "owner.state", json!({}))
}

/// `questions`: the open questions, `caster.ask.list/1` (at most 200).
pub fn questions(core: &AppCore, project: &str) -> Result<Value, CasterError> {
    project_read(
        core,
        project,
        "ask.list",
        json!({"open": true, "limit": QUESTIONS_LIMIT}),
    )
}

/// `slice_show`: one slice with its evidence, review and brief, `caster.slice.show/1`.
pub fn slice_show(core: &AppCore, project: &str, id: &str) -> Result<Value, CasterError> {
    let ctx = slice_ctx(core, project, id)?;
    run_read(
        core,
        &ctx,
        "slice.show",
        json!({"id": id, "include": ["evidence", "review", "brief"]}),
    )
}

/// `slice_explain`: the evidence chain behind a slice's stage, `caster.slice.explain/1`.
pub fn slice_explain(core: &AppCore, project: &str, id: &str) -> Result<Value, CasterError> {
    let ctx = slice_ctx(core, project, id)?;
    run_read(core, &ctx, "slice.explain", json!({"id": id}))
}

/// `review_show`: a slice's review, `caster.review.show/1`.
pub fn review_show(core: &AppCore, project: &str, id: &str) -> Result<Value, CasterError> {
    let ctx = slice_ctx(core, project, id)?;
    run_read(core, &ctx, "review.show", json!({"id": id}))
}

/// `proof_show`: a slice's proof receipts that count, newest first, each run with its manifest's files and each
/// receipt with its rubrics' goldens, `caster.proof.show/1` (the evidence viewer, SP15.e); with `remeasure`, the
/// engine's re-measures of the proof environment (the re-measure card, §6.5).
pub fn proof_show(core: &AppCore, project: &str, id: &str) -> Result<Value, CasterError> {
    let ctx = proof_ctx(core, project, id)?;
    run_read(core, &ctx, "proof.show", json!({"id": id}))
}

/// `evidence_file`: one file of a receipt's evidence, `caster.evidence.file/1`, named by position, never by a name
/// from the webview: `receipt` is an index into the receipts `proof show` lists, which must have measured `subject`,
/// and `entry` an index into the files it lists for its run `run`, or into its goldens when `run` is `golden`. Rust
/// reads `proof show` again, takes the path from it and runs `evidence file` with it, which checks it against the
/// run's manifest (or the rubrics of the commit's receipts) once more, with every path check of its own. A file over
/// [`EVIDENCE_VIEW_MAX`] is refused (`EVIDENCE_TOO_LARGE`) and stays the CLI's.
pub fn evidence_file(
    core: &AppCore,
    project: &str,
    id: &str,
    receipt: u32,
    subject: &str,
    run: &str,
    entry: u32,
) -> Result<Value, CasterError> {
    use caster_contracts::state::ProofShow;
    use caster_state::proof::GOLDEN_RUN;
    core.require_slot(project)?;
    let usage = |why: String| CasterError::new(ErrorCode::Usage, why);
    let clip = |s: &str| s.chars().take(ID_MAX).collect::<String>();
    let full = matches!(subject.len(), 40 | 64)
        && subject
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !full {
        return Err(usage(format!(
            "{:?} is not a commit a receipt measured: give its full SHA",
            clip(subject)
        )));
    }
    let plain = !run.is_empty()
        && run.len() <= RUN_MAX
        && run.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && run
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'@' | b'=' | b'-'));
    if !plain {
        return Err(usage(format!("{:?} is not a run of a receipt", clip(run))));
    }
    let ctx = proof_ctx(core, project, id)?;
    let shown: ProofShow = serde_json::from_value(run_read(core, &ctx, "proof.show", json!({"id": id}))?)
        .map_err(|e| CasterError::new(ErrorCode::Internal, format!("proof show did not read: {e}")))?;
    let short = &subject[..8];
    let not_found = |why: String| CasterError::new(ErrorCode::NotFound, why);
    let at = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
    let Some(r) = shown.receipts.get(at(receipt)).filter(|r| r.subject == subject) else {
        return Err(not_found(format!(
            "receipt {receipt} of {id} did not measure {short}: the receipts changed, read them again"
        )));
    };
    let (file, size) = if run == GOLDEN_RUN {
        let g = r
            .goldens
            .get(at(entry))
            .ok_or_else(|| not_found(format!("the receipt of {id} at {short} lists no golden {entry}")))?;
        (g.path.clone(), None)
    } else {
        let item = r
            .items
            .iter()
            .find(|i| i.run == run)
            .ok_or_else(|| not_found(format!("the receipt of {id} at {short} has no run {run}")))?;
        if item.over_cap {
            return Err(not_found(format!(
                "run {run} at {short} was over the evidence cap: only its manifest was kept"
            )));
        }
        let f = item
            .files
            .get(at(entry))
            .ok_or_else(|| not_found(format!("the manifest of run {run} at {short} lists no file {entry}")))?;
        (f.path.clone(), Some(f.bytes))
    };
    let too_large = |bytes: u64| {
        CasterError::new(
            ErrorCode::EvidenceTooLarge,
            format!(
                "{file} is {bytes} bytes, more than the app shows ({} MiB): `caster evidence file {id} {short} {run} \
                 <FILE>` reads it",
                EVIDENCE_VIEW_MAX / (1024 * 1024)
            ),
        )
    };
    if let Some(bytes) = size.filter(|b| *b > EVIDENCE_VIEW_MAX) {
        return Err(too_large(bytes));
    }
    let out = run_read(
        core,
        &ctx,
        "evidence.file",
        json!({"id": id, "sha": subject, "run": run, "file": file}),
    )?;
    if let Some(bytes) = out["bytes"].as_u64().filter(|b| *b > EVIDENCE_VIEW_MAX) {
        return Err(too_large(bytes));
    }
    Ok(out)
}

/// `budget`: the verdict, the pace and the calibration, `caster.budget/1`.
pub fn budget(core: &AppCore, project: &str) -> Result<Value, CasterError> {
    project_read(core, project, "budget", json!({}))
}

/// `quota`: the quota readings and their history over one of three spans, `caster.quota/1`.
pub fn quota(core: &AppCore, project: &str, history: HistorySpan) -> Result<Value, CasterError> {
    project_read(core, project, "quota", json!({"history": history.as_str()}))
}

/// `decisions`: the decisions, `caster.decision.list/1`.
pub fn decisions(core: &AppCore, project: &str) -> Result<Value, CasterError> {
    project_read(core, project, "decision.list", json!({}))
}

/// Whether `s` is a `YYYY-MM-DD` date.
pub fn is_date(s: &str) -> bool {
    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/// `queue_show`: a day's queue (today when `date` is absent), `caster.queue.show/1`.
pub fn queue_show(core: &AppCore, project: &str, date: Option<&str>) -> Result<Value, CasterError> {
    core.require_slot(project)?;
    if let Some(d) = date
        && !is_date(d)
    {
        let shown: String = d.chars().take(16).collect();
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("{shown:?} is not a date: use YYYY-MM-DD"),
        ));
    }
    project_read(core, project, "queue.show", json!({ "date": date }))
}

/// `next_actions`: the ranked next actions (at most 10), `caster.next/1`. Their `do` payloads are for the owner to
/// read; the app never runs them.
pub fn next_actions(core: &AppCore, project: &str) -> Result<Value, CasterError> {
    project_read(core, project, "next", json!({"limit": NEXT_LIMIT}))
}

/// `engine_status`: the engine's state word and reason, whether it was interrupted, the steps that wait on the owner and
/// the newest steps, `caster.engine.status/1` (registry op `engine.status`, at most 50 steps).
pub fn engine_status(core: &AppCore, project: &str) -> Result<Value, CasterError> {
    project_read(core, project, "engine.status", json!({ "limit": STEPS_LIMIT }))
}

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
        owner: core.owner(),
        settings: core.settings(),
        smoke: core.smoke,
        open_needs: core.take_open_needs(),
        user_config: core
            .user_file
            .clone()
            .or_else(caster_core::config::user_config_path)
            .map(|p| crate::paths::plain(&p).to_string_lossy().into_owned()),
    }
}

/// `projects_list`.
pub fn projects_list(core: &AppCore) -> ProjectsView {
    core.projects_view()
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
    let r = slot
        .round(false)
        .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the project has no collector"))?;
    if let Some(emit) = core.emitter() {
        crate::worker::publish(core, emit.as_ref(), &slot.id, &r.snap, r.changed, r.marks_moved);
    }
    Ok(r.snap)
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

/// `settings_set`: applies the known keys, writes `settings.json` and returns the settings. Enabling DevTools is an
/// owner act; cancelling its native confirm leaves every setting unchanged.
pub fn settings_set(core: &AppCore, patch: &Value) -> Result<Settings, CasterError> {
    let patch = crate::settings::parse_patch(patch)?;
    let _write = core.settings_write_lock();
    let current = core.settings();
    if patch.devtools == Some(true) && !current.devtools {
        let request = ConfirmRequest::act(
            "Enable DevTools",
            "Enable native DevTools for windows opened after this change.",
            "Enable",
        );
        let choice = {
            let confirm = core.confirm()?;
            let _open = core.confirm_slot().take()?;
            confirm.ask(&request)
        };
        if choice == Choice::Cancel {
            return Ok(current);
        }
    }
    let next = crate::settings::apply(&current, &patch);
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

/// An answer as the dump keeps it: the value, or `{"error": caster.error/1}`.
fn kept(r: Result<Value, CasterError>) -> Value {
    r.unwrap_or_else(|e| json!({ "error": e }))
}

/// `--dump-ipc`: every read command's answer, with one round per project first. Keys are the command names; each
/// command that takes a project maps every project ID to its answer (or `{"error": caster.error/1}` when it failed),
/// the slice commands map each project to its slices by ID, and `step_feed` each project to the steps
/// `engine_status` lists, by step ID. `quota` is read with the 24 h history, `queue_show`
/// for today.
pub fn dump(core: &AppCore) -> Value {
    for s in core.slots() {
        let _ = s.round(false);
    }
    let mut out = Map::new();
    let mut per: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
    for s in core.slots() {
        let id = s.id.as_str();
        let status = project_status(core, id);
        let slices: Vec<String> = status
            .as_ref()
            .map(|snap| snap.slices.iter().map(|r| r.id.clone()).collect())
            .unwrap_or_default();
        let mut put = |cmd: &'static str, v: Value| {
            per.entry(cmd).or_default().insert(id.to_string(), v);
        };
        put(
            "project_status",
            kept(status.and_then(|snap| {
                serde_json::to_value(snap).map_err(|e| CasterError::new(ErrorCode::Internal, e.to_string()))
            })),
        );
        put("owner_state", kept(owner_state(core, id)));
        put("questions", kept(questions(core, id)));
        put("budget", kept(budget(core, id)));
        put("quota", kept(quota(core, id, HistorySpan::Day)));
        put("decisions", kept(decisions(core, id)));
        put("queue_show", kept(queue_show(core, id, None)));
        put("next_actions", kept(next_actions(core, id)));
        let engine = engine_status(core, id);
        let steps: Vec<String> = engine
            .as_ref()
            .ok()
            .and_then(|v| v.get("steps")?.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|s| s.get("step")?.as_str().map(str::to_string))
            .collect();
        put("engine_status", kept(engine));
        let by_step: Map<String, Value> = steps
            .iter()
            .map(|step| {
                let feed = crate::feed::step_page(core, id, step, None).and_then(|f| {
                    serde_json::to_value(f).map_err(|e| CasterError::new(ErrorCode::Internal, e.to_string()))
                });
                (step.clone(), kept(feed))
            })
            .collect();
        put("step_feed", Value::Object(by_step));
        for (cmd, f) in [
            (
                "slice_show",
                slice_show as fn(&AppCore, &str, &str) -> Result<Value, CasterError>,
            ),
            ("slice_explain", slice_explain),
            ("review_show", review_show),
            ("proof_show", proof_show),
        ] {
            let by_id: Map<String, Value> = slices.iter().map(|x| (x.clone(), kept(f(core, id, x)))).collect();
            put(cmd, Value::Object(by_id));
        }
    }
    let info = crate::trace::run(core, "app_info", json!({}), || Ok(app_info(core))).unwrap_or_default();
    out.insert("app_info".into(), json!(info));
    out.insert("app_mode".into(), json!(core.mode()));
    out.insert("launcher_list".into(), json!(crate::launcher::launcher_view(core)));
    out.insert("projects_list".into(), json!(projects_list(core)));
    out.insert("settings_get".into(), json!(settings_get(core)));
    for (cmd, m) in per {
        out.insert(cmd.into(), Value::Object(m));
    }
    out.insert("diagnostics_get".into(), json!(crate::diagnostics::get(core)));
    Value::Object(out)
}
