//! The owner's ops (architecture §8.2, §10.5): questions, decisions, owner acts and queue notes.
//!
//! Owner acts run through the `Effect::Owner` wrapper (no agent marker and, from the CLI, a terminal on stdin and
//! stdout; from the desktop app, its own owner check) and are recorded as `owner.act` ledger lines whose provenance
//! and source follow `ctx.surface`: `tty` and `{cli, role}` from the CLI, `app` and `{app: true}` from the app
//! (app.md §3.10). Every free text passes the secret lint before it is written anywhere (R-SECRET-01).
//!
//! A question asked from an engine step's session records that step (engine §7). Only the MCP server's `ask add`
//! takes one (`ctx.mcp`): it reads the step from its environment (`CASTER_ENGINE_STEP`, which the engine set and
//! the session's agent cannot change for the server Claude Code started), and keeps it only when a step token
//! registered a session for that step in `sessions.json` (as the SessionStart hook writes it) and the engine's
//! record of the step is running with the registered role. No argument names the step, and a command an agent's
//! shell runs records none. Every text of a question is made inert first ([`caster_formats::questions::neutral`]),
//! so no text can forge a field such as `**Step:**` or `**Blocks:**`. The same holds for the question's group
//! (specialists §3.5): a specialist's step asks in its specialist's ID, which the engine's record names, and no
//! other asker's group may name a specialist.

use crate::paths::{git_env, integration_dir, project_path, user_name};
use caster_contracts::engine::StepState;
use caster_contracts::flow::Plan;
use caster_contracts::input::{AllowProtectedInput, AskAddInput};
use caster_contracts::ledger::{
    ActKind, AppProvenance, AskAdded, Event, LedgerLine, MergeRefused, OwnerAct, Provenance, Role, RoleVia, Source,
    TtyProvenance,
};
use caster_contracts::owner::{
    AskAdd, AskAnswer, AskBoard, AskList, AskRelease, DecisionAdd, DecisionEntry, DecisionList, NewQuestion,
    OwnerActOutput, Question, QuestionOption, QueueNote, QueueShow,
};
use caster_contracts::state::{
    Flag, GateState, OwnerRequest, OwnerState, ProtectedRequest, RebaselineRequest, RemeasureRequest, RequestQuote,
    Stage,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::owner::AllowFault;
use caster_io::ledger::{Filter, Ledger};
use caster_op::{Capability, Ctx, ProjectHandle, Surface};
use chrono::{DateTime, FixedOffset, Utc};
use std::path::{Path, PathBuf};

/// The group a question goes to when none is given.
pub(crate) const DEFAULT_GROUP: &str = "Open";
/// How many recent owner acts `owner state` shows.
const RECENT_ACTS: usize = 10;

fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

fn read_text(path: &Path) -> Result<String, CasterError> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot read {}: {e}", path.display()),
        )),
    }
}

fn display(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The provenance and source of an owner act recorded by op `op` on this context's surface: `{tty: {user}}` and
/// `{cli: op, role: owner}` from the CLI, `{app: {}}` and `{app: true}` from the desktop app. A surface this crate
/// does not know yet records nothing: it is refused rather than given the CLI's `tty` provenance.
pub(crate) fn act_origin(ctx: &Ctx, op: &str) -> Result<(Provenance, Source), CasterError> {
    match ctx.surface {
        Surface::Cli => {
            let mut tty = TtyProvenance::default();
            tty.user = user_name(&ctx.env);
            Ok((Provenance::Tty(tty), Source::cli(op, Role::Owner)))
        }
        Surface::App => Ok((Provenance::App(AppProvenance::default()), Source::app())),
        other => Err(CasterError::new(
            ErrorCode::CapabilityDenied,
            format!("owner acts are not recorded from the {other:?} surface"),
        )),
    }
}

/// Records an owner act with the provenance and source of `ctx.surface`; under `--plan` nothing is written.
pub(crate) fn record_act(ctx: &Ctx, op: &str, act: OwnerAct) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    let line = owner_act_line(ctx, op, act)?;
    let mut out = OwnerActOutput::default();
    if !ctx.plan_only() {
        Ledger::open(&p.ops_dir)?.append_line(&line)?;
        out.recorded = true;
    }
    if let Event::OwnerAct(a) = line.event {
        out.act = a;
    }
    Ok(out)
}

/// The ledger line of an owner act, once the owner capability holds and every free text of the act passes the
/// secret lint (R-SECRET-01), with the provenance and source of `ctx.surface`. An approval act from the app is
/// refused while a proof job runs (`RUN_ACTIVE`, [`crate::engine::approval_refusal`]); the terminal's is not.
pub(crate) fn owner_act_line(ctx: &Ctx, op: &str, mut act: OwnerAct) -> Result<LedgerLine, CasterError> {
    ctx.caps.require(Capability::OwnerAct)?;
    for text in [
        &act.reason,
        &act.answer,
        &act.gate,
        &act.remote_url,
        &act.text,
        &act.request,
    ]
    .into_iter()
    .flatten()
    {
        caster_formats::secrets::guard(text)?;
    }
    for text in act.paths.iter().chain(&act.to).chain(&act.loosen) {
        caster_formats::secrets::guard(text)?;
    }
    let (provenance, source) = act_origin(ctx, op)?;
    // Read here, right before the line is written, so a job that starts while the app's dialog is open still counts.
    if caster_core::owner::waits_for_proof(act.act, &provenance)
        && let Some(e) = crate::engine::approval_refusal(ctx.project()?, act.act, &provenance, ctx.now())
    {
        return Err(e);
    }
    act.provenance = Some(provenance);
    Ok(LedgerLine::new(ctx.now(), source, Event::OwnerAct(act)))
}

/// An act of `kind` with a trimmed, non-empty reason.
pub(crate) fn act(kind: ActKind, reason: Option<&str>) -> OwnerAct {
    let mut a = OwnerAct::default();
    a.act = kind;
    a.reason = reason.map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
    a
}

/// `hold <NAME>` or `go <NAME>` (an owner act, R-SPEC-05): holds one specialist, or lifts its hold, recording the act
/// with `specialist` set to its ID; the hold on all work stays as it is. The name is a specialist's ID or display
/// name ([`caster_core::owner::request_target`]) that the config declares, the Head as `head` where it is declared.
/// Any other name is refused, so a reason typed without `--reason` is never recorded as a name, nor read as a hold or
/// go of all work.
pub(crate) fn specialist_act(
    ctx: &Ctx,
    kind: ActKind,
    name: &str,
    reason: Option<&str>,
) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    let op = if kind == ActKind::Go { "go" } else { "hold" };
    let shown = name.trim();
    let all = if kind == ActKind::Go {
        "to lift the hold on all work, run `caster go` with no name"
    } else {
        "to hold all work with a reason, run `caster hold --reason <text>`"
    };
    let id = match caster_core::owner::request_target(&p.config, shown) {
        caster_core::owner::RequestTarget::One(id) if p.config.specialists.contains_key(&id) => id,
        caster_core::owner::RequestTarget::Ambiguous(ids) => {
            return Err(usage(format!(
                "{shown:?} is the display name of {}: name one by its ID",
                ids.join(" and ")
            )));
        }
        _ => {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("caster {op}: no specialist is named {shown:?} (`caster specialist list` names them); {all}"),
            ));
        }
    };
    let mut a = act(kind, reason);
    a.specialist = Some(id);
    record_act(ctx, op, a)
}

/// `signoff <GATE>`: the gate must be one of `[[owner_gates]]`.
pub(crate) fn signoff(ctx: &Ctx, gate: &str, reason: Option<&str>) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    let gate = gate.trim();
    if gate.is_empty() {
        return Err(usage("caster signoff: a gate name is required"));
    }
    if !p.config.owner_gates.iter().any(|g| g.name.trim() == gate) {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no owner gate named {gate} in [[owner_gates]]"),
        )
        .with_run("caster owner state"));
    }
    let mut a = act(ActKind::Signoff, reason);
    a.gate = Some(gate.to_string());
    record_act(ctx, "signoff", a)
}

/// `allow-protected <ID> [--sha SHA] [--loosen ITEM.FIELD=VALUE]... [--path GLOB]...`.
///
/// `--sha` binds the Allow to the refused commit (docs/design/specialists.md §9.3): it must begin the commit of the
/// slice's latest protected refusal, still open ([`caster_core::owner::refused_commit`]), and the act records that
/// commit in full; any other is refused, since an Allow bound to it could never lift anything. A bound act needs
/// `--path` (it covers those paths only through them), and a blank `--sha` is refused. `--loosen` is
/// shape-checked and recorded only, and needs `--sha`: a loosening names an exam change of one commit.
pub(crate) fn allow_protected(ctx: &Ctx, input: &AllowProtectedInput) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    let id = input.id.trim();
    if id.is_empty() {
        return Err(usage("caster allow-protected: a slice ID is required"));
    }
    let g = caster_core::ids::IdGrammar::from_cfg(&p.config.ids)?;
    if !g.is_id(id) {
        return Err(usage(format!("{id} is not a slice ID of this project's grammar")));
    }
    let loosen: Vec<String> = input
        .loosen
        .iter()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let paths: Vec<String> = input
        .paths
        .iter()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let sha = input.sha.as_deref().map(str::trim);
    // The same checks as the typed prompt's (caster-hooks), worded for the terminal's flags.
    if let Err(fault) = caster_core::owner::allow_shape(sha, &paths, &loosen) {
        let why = match fault {
            AllowFault::Loosen(bad) => format!(
                "--loosen `{}` is not <item>.<field>=<value>",
                caster_io::text::one_line(&bad, 80)
            ),
            AllowFault::BlankSha => "--sha is empty; give the refused commit's sha8".to_string(),
            AllowFault::LoosenWithoutSha => {
                "--loosen needs --sha, the refused commit it loosens the exam of".to_string()
            }
            AllowFault::ShaWithoutPaths => {
                "--sha allows only the paths it names; give each refused path with --path".to_string()
            }
        };
        return Err(usage(format!("caster allow-protected: {why}")));
    }
    let mut a = act(ActKind::AllowProtected, None);
    if let Some(given) = sha {
        let ledger = Ledger::open(&p.ops_dir)?.read(&Filter::default())?;
        let full = caster_core::owner::refused_commit(&ledger, id, given)
            .map_err(|why| usage(format!("caster allow-protected: {why}")).with_run("caster owner state"))?;
        a.sha = Some(full);
    }
    a.id = Some(id.to_string());
    a.paths = paths;
    a.loosen = loosen;
    record_act(ctx, "allow-protected", a)
}

/// `baseline accept <ID> <SHA>` (an owner act, docs/design/specialists.md §6.5): the owner accepts the candidate
/// goldens of the items slice `id`'s plan entry rebaselines. `sha` must begin the commit of the slice's open
/// `REBASELINE_PENDING` refusal and no other refused commit ([`caster_core::owner::refused_commit_of`]); the act
/// records that commit in full, as `allow-protected --sha` does; the merge reads it for that commit and for the
/// receipt that stood when it was recorded ([`caster_core::owner::accepted_rebaseline`]). Any other digits are
/// refused: an accept bound to them could lift nothing. From the app it waits while a proof job runs
/// ([`owner_act_line`]); the terminal's does not.
pub(crate) fn baseline_accept(ctx: &Ctx, id: &str, sha: &str) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let id = id.trim();
    if id.is_empty() {
        return Err(usage("caster baseline accept: a slice ID is required"));
    }
    let g = caster_core::ids::IdGrammar::from_cfg(&p.config.ids)?;
    if !g.is_id(id) {
        return Err(usage(format!("{id} is not a slice ID of this project's grammar")));
    }
    let ledger = Ledger::open(&p.ops_dir)?.read(&Filter::default())?;
    let full = caster_core::owner::refused_commit_of(&ledger, id, sha, ErrorCode::RebaselinePending)
        .map_err(|why| usage(format!("caster baseline accept: {why}")).with_run(&format!("caster merge plan {id}")))?;
    let mut a = act(ActKind::Accept, None);
    a.id = Some(id.to_string());
    a.sha = Some(full);
    record_act(ctx, "baseline.accept", a)
}

/// `baseline accept --env <sha8>` (an owner act, specialists §6.5): the owner accepts the environment's re-measure the
/// engine ran on the integration head the digits begin (8 to 64 hex digits): a done re-measure step
/// ([`caster_core::proof::REMEASURE`]) measured it, and no other such step's head begins with them. The act records the
/// head in full in `sha`, with no `id`; the engine then commits what that re-measure captured
/// (`engine.committed`, `commit_kind = "remeasure"`), or nothing when a newer re-measure or commit has passed it.
pub(crate) fn remeasure_accept(ctx: &Ctx, given: &str) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let given = given.trim();
    if given.len() < caster_core::owner::SHA_PREFIX_MIN
        || given.len() > 64
        || !given.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(usage(format!(
            "caster baseline accept --env: `{}` is not a commit: give at least the first {} hex digits of the \
             integration head the re-measure's card names",
            given.chars().filter(|c| !c.is_control()).take(40).collect::<String>(),
            caster_core::owner::SHA_PREFIX_MIN
        )));
    }
    let mut heads: Vec<String> = caster_io::opsfs::read_steps(&p.ops_dir)
        .into_iter()
        .filter(|s| {
            s.kind == caster_contracts::engine::StepKind::Proof
                && s.state == StepState::Done
                && s.slice.as_deref() == Some(caster_core::proof::REMEASURE)
        })
        .filter_map(|s| s.proof.map(|pr| pr.integration.trim().to_ascii_lowercase()))
        .filter(|h| h.len() >= given.len() && h[..given.len()].eq_ignore_ascii_case(given))
        .collect();
    heads.sort();
    heads.dedup();
    let full = match heads.as_slice() {
        [one] => one.clone(),
        [] => {
            return Err(usage(format!(
                "caster baseline accept --env: no re-measure the engine ran has an integration head beginning {given}"
            ))
            .with_run("caster next"));
        }
        more => {
            return Err(usage(format!(
                "caster baseline accept --env: {given} begins more than one re-measured head ({}); give the one the \
                 card names in full",
                more.join(" and ")
            )));
        }
    };
    let mut a = act(ActKind::Accept, None);
    a.sha = Some(full);
    record_act(ctx, "baseline.accept", a)
}

/// `attest-private [--remote R]`: the remote's fetch URL, without credentials.
pub(crate) fn attest_private(ctx: &Ctx, remote: Option<&str>) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    let remote = remote
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or(p.config.git.remote.as_str())
        .to_string();
    let git = caster_io::gitx::Git::open_with(&integration_dir(p), git_env(&ctx.env))?;
    let url = git
        .remote_url(&remote, false)
        .map_err(|_| CasterError::new(ErrorCode::NotFound, format!("no remote {remote}")))?;
    let url = caster_io::gitx::scrub_urls(url.trim());
    let mut a = act(ActKind::AttestPrivate, None);
    a.remote_url = Some(url);
    record_act(ctx, "attest-private", a)
}

/// `request <NAME>... <TEXT>` (an owner act, specialists §5.1): one request to every named specialist, `to`
/// holding their IDs in the order named, each once, and `text` the owner's words as given (trimmed). Each name is
/// resolved by [`caster_core::owner::request_target`]; an unknown or ambiguous one, or a retired (paused) specialist
/// other than the Head, refuses the whole request. The request's ID is the ledger's next `R<n>`, taken and
/// appended under one hold of the ops-dir lock, so two requests made at once never get the same one. The act is
/// inert until intake reads it.
pub(crate) fn request(ctx: &Ctx, names: &[String], text: &str) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let text = text.trim();
    if text.is_empty() {
        return Err(usage("caster request: the request's text is required"));
    }
    let mut to: Vec<String> = Vec::new();
    for name in names {
        let shown = name.trim();
        let id = match caster_core::owner::request_target(&p.config, shown) {
            caster_core::owner::RequestTarget::One(id) => id,
            caster_core::owner::RequestTarget::Ambiguous(ids) => {
                return Err(usage(format!(
                    "{shown:?} is the display name of {}: name one by its ID",
                    ids.join(" and ")
                )));
            }
            caster_core::owner::RequestTarget::Unknown => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!(
                        "no specialist is named {shown:?}: name one by its ID or display name, or the Head (head), \
                         and quote the text as one argument"
                    ),
                ));
            }
        };
        // The Head takes every request; a retired specialist starts nothing (R-SPEC-05), so it takes none.
        if id != caster_core::owner::HEAD && p.config.specialists.get(&id).is_some_and(|s| s.paused) {
            return Err(usage(format!(
                "{id} is retired (paused = true) and starts nothing: ask the Head (head)"
            )));
        }
        if !to.contains(&id) {
            to.push(id);
        }
    }
    if to.is_empty() {
        return Err(usage("caster request: name a specialist, or the Head (head)"));
    }
    let mut a = act(ActKind::Request, None);
    a.to = to;
    a.text = Some(text.to_string());
    record_on_ledger(ctx, "request", |acts| {
        let id = caster_core::owner::next_request_id(acts)
            .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the ledger holds the last request ID there is"))?;
        a.request = Some(id);
        Ok(a)
    })
}

/// Records the owner act `build` makes from the ledger's owner-act lines, reading them and appending the act under
/// one hold of the ops-dir lock, so no other act lands in between (a request's ID, a cancel's open request). An
/// act over one ledger line is refused before anything is written, never cut; under `--plan` nothing is written.
fn record_on_ledger(
    ctx: &Ctx,
    op: &str,
    build: impl FnOnce(&[LedgerLine]) -> Result<OwnerAct, CasterError>,
) -> Result<OwnerActOutput, CasterError> {
    record_and_drop(ctx, op, |acts| build(acts).map(|a| (a, None)))
}

/// [`record_on_ledger`], and then the file `build` names removed under the same hold of the ops-dir lock (a cancel
/// drops the plan of a held quote). The act first: a failure in between leaves the act recorded and the file to its
/// readers, which drop the plan of a cancelled request themselves. Under `--plan` nothing is written or removed.
fn record_and_drop(
    ctx: &Ctx,
    op: &str,
    build: impl FnOnce(&[LedgerLine]) -> Result<(OwnerAct, Option<PathBuf>), CasterError>,
) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let lock = caster_io::opsfs::lock(&p.ops_dir)?;
    let ledger = Ledger::open(&p.ops_dir)?;
    // The owner acts, and the intake outcomes that close requests (a cancel names an open request).
    let mut acts = Filter::default();
    acts.kinds = caster_core::owner::REQUEST_KINDS
        .iter()
        .map(|k| k.to_string())
        .collect();
    let (act, dropped) = build(&ledger.read(&acts)?)?;
    let line = owner_act_line(ctx, op, act)?;
    let bytes = serde_json::to_string(&line).map_or(usize::MAX, |s| s.len() + 1);
    if bytes > caster_io::ledger::MAX_LINE_BYTES {
        return Err(usage(format!(
            "the {op} is {bytes} bytes as a ledger line, over the {}-byte limit: shorten it, or write the detail \
             to a file and name the file",
            caster_io::ledger::MAX_LINE_BYTES
        )));
    }
    let mut out = OwnerActOutput::default();
    if !ctx.plan_only() {
        ledger.append_line_held(&lock, &line)?;
        out.recorded = true;
        if let Some(path) = dropped
            && let Err(kind) = remove_soon(&path)
        {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!(
                    "the {op} is recorded, but {} could not be removed ({kind}): nothing of it is added, and the \
                     engine's slices step removes the file once no hold is on (or remove it by hand)",
                    display(&path)
                ),
            ));
        }
    }
    drop(lock);
    if let Event::OwnerAct(a) = line.event {
        out.act = a;
    }
    Ok(out)
}

/// Removes `path`, gone already counting as removed, trying again briefly while another process holds it open (a
/// reader of the plan file, on Windows); the error's kind when it stays.
fn remove_soon(path: &Path) -> Result<(), std::io::ErrorKind> {
    let mut tries = 0;
    loop {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if tries >= 10 => return Err(e.kind()),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// `cancel <REQUEST>` (an owner act, specialists §5.1), written `R<n>` (any case, leading zeros aside): withdraws
/// an open request before its intake, or drops the held quote of one intake took in. Checked and recorded under one
/// hold of the ops-dir lock, every read made again there:
///
/// - an open request (no cancel, no intake outcome) is withdrawn; a plan that waits for it in
///   `@ops/engine/plan.json` (one whose intake line is missing) is removed with it;
/// - a request intake planned is cancelled only while its quote is held (more tasks than `[owner] quote_hold_over`
///   and no go of the owner's for it) and none of its slices has started: none of the plan's entries, and no slice of
///   the request, is in the plan, and no step or lane started for an entry. The cancel is recorded, then the plan
///   file removed: nothing of the request runs, the hold its quote put on intake lifts, and no slice of it is added
///   from then on ([`caster_core::owner::request_cancelled`], read by `slice new` and the engine);
/// - anything else is refused and nothing is written: an unknown request, a second cancel, an answered request, and
///   one whose slices go, or went, into the plan (a cancel never unplans those: hold them instead).
pub(crate) fn cancel(ctx: &Ctx, request: &str) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let given = request.trim();
    let Some(n) = caster_core::owner::request_number(given) else {
        return Err(usage(format!(
            "{given:?} is not a request ID: write it R<n>, as `caster request` printed it"
        )));
    };
    let id = caster_core::owner::request_id(n);
    let ops = p.ops_dir.clone();
    let (hold_over, parallel) = (p.config.owner.quote_hold_over, p.config.engine.max_agents);
    record_and_drop(ctx, "cancel", |acts| {
        if caster_core::owner::request_act(acts, &id).is_none() {
            return Err(
                CasterError::new(ErrorCode::NotFound, format!("no request {id}")).with_run("caster owner state")
            );
        }
        if caster_core::owner::request_cancelled(acts, n) {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("request {id} is not open: it was cancelled already"),
            ));
        }
        let mut a = act(ActKind::Cancel, None);
        a.request = Some(id.clone());
        let plan = crate::engine::read_plan(&ops);
        let quote = plan
            .as_ref()
            .and_then(|plan| caster_core::owner::plan_quote(acts, plan, hold_over, parallel))
            .filter(|q| q.request == id);
        let plan_file = crate::engine::plan_path(&ops);
        let open = caster_core::owner::open_requests(acts)
            .iter()
            .any(|r| r.request.as_deref().and_then(caster_core::owner::request_number) == Some(n));
        if open {
            return Ok((a, quote.map(|_| plan_file)));
        }
        match (quote, plan) {
            (Some(q), Some(plan)) if q.held => {
                if let Some(slice) = started_slice(ctx, &plan, n)? {
                    return Err(CasterError::new(
                        ErrorCode::NotFound,
                        format!(
                            "request {id}'s quote is held, but its slice {slice} is in the plan or has started: a \
                             cancel never unplans a slice (hold it to stop it)"
                        ),
                    )
                    .with_run("caster status"));
                }
                Ok((a, Some(plan_file)))
            }
            (Some(q), _) => Err(CasterError::new(
                ErrorCode::NotFound,
                format!(
                    "request {id} is not open: intake has taken it in, and its quote waits for no go ({}): its slices \
                     go into the plan, and a cancel never unplans them (hold them to stop them)",
                    q.line()
                ),
            )),
            _ => Err(CasterError::new(
                ErrorCode::NotFound,
                format!(
                    "request {id} is not open: intake has taken it in, and no quote of it waits for your go (it was \
                     answered, or its slices are in the plan: hold them to stop them)"
                ),
            )),
        }
    })
}

/// The first slice of request `n`'s waiting `plan` that has started, read under the ops-dir lock: one of the plan's
/// entries, or a slice that names the request, in the project's plan, or an entry a step or lane started for.
fn started_slice(
    ctx: &Ctx,
    plan: &caster_contracts::engine::EnginePlan,
    n: u32,
) -> Result<Option<String>, CasterError> {
    let p = ctx.project()?;
    let entries: Vec<&str> = plan.slices.iter().map(|e| e.id.trim()).collect();
    let (_, text) = plan_text(p)?;
    let flow = parse_plan(&text)?;
    if let Some(s) = flow
        .slice
        .iter()
        .find(|s| entries.contains(&s.id.trim()) || caster_core::owner::request_number(&s.request) == Some(n))
    {
        return Ok(Some(s.id.trim().to_string()));
    }
    let mut starts = Filter::default();
    starts.kinds = vec!["step.started".into(), "lane.started".into()];
    for l in Ledger::open(&p.ops_dir)?.read(&starts)? {
        let slice = match &l.event {
            Event::StepStarted(s) => s.slice.as_deref(),
            Event::LaneStarted(s) => s.id.as_deref(),
            _ => None,
        };
        if let Some(slice) = slice.map(str::trim).filter(|s| entries.contains(s)) {
            return Ok(Some(slice.to_string()));
        }
    }
    Ok(None)
}

/// `go --request <REQUEST>` (an owner act, specialists §5.1): lets the held quote of a request into the plan. The
/// request's plan must wait in `@ops/engine/plan.json` with more tasks than `[owner] quote_hold_over` and no go of
/// the owner's for it since intake ([`caster_core::owner::plan_quote`]); anything else is refused and nothing is
/// written. Checked and recorded under one hold of the ops-dir lock, so the go names the quote the owner was shown.
/// The act is a `go` that names the request, which leaves the hold on all work as it is
/// ([`caster_core::owner::moves_the_hold`]).
pub(crate) fn go_request(ctx: &Ctx, request: &str, reason: Option<&str>) -> Result<OwnerActOutput, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let given = request.trim();
    let Some(n) = caster_core::owner::request_number(given) else {
        return Err(usage(format!(
            "{given:?} is not a request ID: write it R<n>, as `caster request` printed it"
        )));
    };
    let id = caster_core::owner::request_id(n);
    let ops = p.ops_dir.clone();
    let (hold_over, parallel) = (p.config.owner.quote_hold_over, p.config.engine.max_agents);
    record_on_ledger(ctx, "go", |acts| {
        if caster_core::owner::request_act(acts, &id).is_some() && caster_core::owner::request_cancelled(acts, n) {
            return Err(CasterError::new(
                ErrorCode::NotFound,
                format!("{id} was cancelled: no go lets any of it on"),
            ));
        }
        let quote = crate::engine::read_plan(&ops)
            .and_then(|plan| caster_core::owner::plan_quote(acts, &plan, hold_over, parallel))
            .filter(|q| q.request == id);
        match quote {
            Some(q) if q.held && q.recorded => {}
            Some(q) if q.held => {
                return Err(CasterError::new(ErrorCode::NotFound, q.waits()));
            }
            Some(q) => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!(
                        "{id}'s quote waits for no go: {} is not over quote_hold_over ({hold_over}), or a go let it \
                         on already",
                        q.line()
                    ),
                ));
            }
            None if caster_core::owner::request_act(acts, &id).is_none() => {
                return Err(
                    CasterError::new(ErrorCode::NotFound, format!("no request {id}")).with_run("caster owner state")
                );
            }
            None => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!(
                        "{id} has no quote waiting for a go: no plan of its own waits in @ops/engine/plan.json \
                         (intake has not planned it, its slices are in the plan already, or its plan was dropped)"
                    ),
                )
                .with_run("caster engine status"));
            }
        }
        let mut a = act(ActKind::Go, reason);
        a.request = Some(id.clone());
        Ok(a)
    })
}

/// The questions file of a project.
pub(crate) fn questions_path(p: &ProjectHandle) -> PathBuf {
    project_path(p, &p.config.paths.questions)
}

/// The variable the engine sets on a step's session, which its MCP server and shell inherit (engine §4.2).
const ENGINE_STEP_VAR: &str = "CASTER_ENGINE_STEP";

/// One session of `sessions.json` as the SessionStart hook writes it (`caster_hooks::files::SessionEntry`), read
/// for its registration only.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct Registration {
    role: Role,
    via: Option<RoleVia>,
    registered_at: Option<DateTime<Utc>>,
    step: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct Registrations {
    sessions: Vec<Registration>,
}

/// The engine step that asks (engine §7), from its record.
struct Asker {
    step: String,
    /// The role its step token registered, which its record names too.
    role: Role,
    /// The specialist its record names (specialists §3.5): the engine's, never the asker's.
    specialist: Option<String>,
}

/// The engine step that asks, with the role its step token registered (engine §7). Only through the MCP server
/// (`ctx.mcp`), whose environment the session's agent cannot change; only for a step that a step token registered
/// a session of an agent role for; and only while the engine's record of that step is running, with that role.
/// `None` otherwise, and the question records no step: a step waits only on questions that record it, so a
/// question without one holds nothing back.
fn asking_step(ctx: &Ctx, p: &ProjectHandle) -> Option<Asker> {
    if !ctx.mcp {
        return None;
    }
    let step = ctx.env.get(ENGINE_STEP_VAR).map(str::trim).filter(|s| !s.is_empty())?;
    if !step.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) || step.starts_with('.') {
        return None;
    }
    let file: Registrations = caster_io::opsfs::read_json(&p.ops_dir.join("sessions.json")).unwrap_or_default();
    let role = file
        .sessions
        .iter()
        .filter(|s| {
            s.via == Some(RoleVia::StepToken)
                && s.registered_at.is_some()
                && s.role.agent_name().is_some()
                && s.step.as_deref().map(str::trim) == Some(step)
        })
        .max_by_key(|s| s.registered_at)
        .map(|s| s.role)?;
    let rec = crate::engine::read_step(&p.ops_dir, step)?;
    let agent = rec.agent.as_ref().filter(|a| a.role == role)?;
    (rec.step == step && rec.state == StepState::Running).then(|| Asker {
        step: step.to_string(),
        role,
        specialist: agent.specialist.clone(),
    })
}

/// Whether a question group names a specialist of the project: its ID or its display name, compared as CFG034
/// compares names ([`caster_core::locale::norm_word`]: case, spaces and a final `.` or `!` aside). Paused
/// specialists count: their names are still theirs. This must match at least every group the questions file files
/// under the same heading (`caster_formats::questions`: trimmed, one line, ASCII case aside), or a group could
/// still land under a specialist's heading.
fn names_a_specialist(cfg: &caster_contracts::config::ProjectConfig, group: &str) -> bool {
    let g = caster_core::locale::norm_word(group);
    !g.is_empty()
        && cfg.specialists.iter().any(|(id, s)| {
            caster_core::locale::norm_word(id) == g
                || (!s.name.trim().is_empty() && caster_core::locale::norm_word(&s.name) == g)
        })
}

/// `ask add`.
pub(crate) fn ask_add(ctx: &Ctx, input: &AskAddInput) -> Result<AskAdd, CasterError> {
    let p = ctx.project()?;
    let (title, question) = (input.title.as_str(), input.question.as_str());
    let (context, options, default) = (input.context.as_deref(), &input.options, input.default.as_deref());
    let (blocks, group) = (&input.blocks, input.group.as_deref());
    if title.trim().is_empty() || question.trim().is_empty() {
        return Err(usage("caster ask add: --title and --question are required"));
    }
    let loc = caster_core::locale::resolve(&p.config);
    // Every text is the asker's, an agent's included: no marker in it may parse as a field (engine §7).
    let inert = |t: &str| caster_formats::questions::neutral(t.trim(), &loc);
    let (title, question) = (inert(title), inert(question));
    let (context, default) = (context.map(inert), default.map(inert));
    let asker = asking_step(ctx, p);
    let mut q = NewQuestion::default();
    // Specialists §3.5: a specialist's step asks in its specialist's ID, from the engine's record and whatever
    // group it gives; no other asker's group may name a specialist, so none speaks as one: it gets the default.
    q.group = match asker.as_ref().and_then(|a| a.specialist.as_deref()).map(inert) {
        Some(id) if !id.trim().is_empty() => id.trim().to_string(),
        _ => group
            .map(inert)
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty() && !names_a_specialist(&p.config, g))
            .unwrap_or(DEFAULT_GROUP)
            .to_string(),
    };
    q.title = title.trim().to_string();
    q.question = question.trim().to_string();
    q.context = context.as_deref().unwrap_or("").trim().to_string();
    for o in options {
        let (k, text) = o
            .split_once('=')
            .ok_or_else(|| usage(format!("--option {o}: write it as K=TEXT")))?;
        if k.trim().is_empty() || text.trim().is_empty() {
            return Err(usage(format!("--option {o}: write it as K=TEXT")));
        }
        let mut opt = QuestionOption::default();
        opt.key = inert(k);
        opt.text = inert(text);
        q.options.push(opt);
    }
    if let Some(d) = default.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        if !q.options.is_empty() && !q.options.iter().any(|o| o.key == d) {
            return Err(usage(format!("--default {d} names no --option")));
        }
        q.default = Some(d.to_string());
    }
    q.blocks = blocks.iter().map(|b| inert(b)).filter(|b| !b.is_empty()).collect();
    q.step = asker.as_ref().map(|a| a.step.clone());
    let role = asker.map_or(Role::Orchestrator, |a| a.role);
    write_question(ctx, p, &q, Source::cli("ask.add", role))
}

/// Adds question `q` to the questions file and appends its `ask.added` line under `src`, under one hold of the
/// ops-dir lock; under `--plan` it only says what it would add.
fn write_question(ctx: &Ctx, p: &ProjectHandle, q: &NewQuestion, src: Source) -> Result<AskAdd, CasterError> {
    let loc = caster_core::locale::resolve(&p.config);
    let path = questions_path(p);
    let lock = caster_io::opsfs::lock(&p.ops_dir)?;
    let text = read_text(&path)?;
    let (new_text, n) =
        caster_formats::questions::add_checked(&text, q, &loc).map_err(|e| e.into_error(ErrorCode::Usage))?;
    let mut out = AskAdd::default();
    out.n = n;
    out.group = q.group.clone();
    out.path = display(&path);
    if ctx.plan_only() {
        return Ok(out);
    }
    caster_io::fsx::atomic_write(&path, new_text.as_bytes())?;
    let mut ev = AskAdded::default();
    ev.n = n;
    ev.title = q.title.clone();
    ev.group = q.group.clone();
    ev.blocks = q.blocks.clone();
    ev.step = q.step.clone();
    let line = LedgerLine::new(ctx.now(), src, Event::AskAdded(ev));
    Ledger::open(&p.ops_dir)?.append_line_held(&lock, &line)?;
    Ok(out)
}

/// The engine's owner card for a slice its proof blocks (docs/design/specialists.md §5.4): a question titled
/// [`crate::proof::blocked_title`], grouped under the slice's specialist (its ID, from the trusted config; the
/// default group for a slice of none), that blocks the slice and names no step, recorded `ask.added` with the
/// engine's source. A library call of the engine's, not an op: no asker may name a specialist's group through `ask
/// add` but that specialist's own step, and no agent reaches this. Refused in an agent's environment.
pub(crate) fn ask_blocked(ctx: &Ctx, b: &crate::proof::Blocked) -> Result<AskAdd, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "a blocked slice's owner card")?;
    let p = ctx.project()?;
    let loc = caster_core::locale::resolve(&p.config);
    let inert = |t: &str| caster_formats::questions::neutral(t.trim(), &loc);
    let sha7 = |h: &String| h.chars().take(7).collect::<String>();
    let heads: Vec<String> = b.heads.iter().map(sha7).collect();
    let mut q = NewQuestion::default();
    q.group = crate::engine::specialist_of(&p.config, &b.id)
        .map(str::to_string)
        .unwrap_or_else(|| DEFAULT_GROUP.to_string());
    // caster's own words, a slice ID and a commit: kept as written, so the ledger finds the card by its title.
    q.title = crate::proof::blocked_title(b);
    q.question = inert(&format!(
        "The proof of {} failed at lane heads {} since it last passed, so the engine no longer fixes it. Fix the \
         lane by hand (the engine proves each new lane commit, and a passing receipt lifts the block), change the \
         exam through a charter slice, or reject the slice.",
        b.id,
        heads.join(", ")
    ));
    if !b.failing.is_empty() {
        q.context = inert(&format!(
            "Failing at {}: {}.",
            heads.last().map_or("", String::as_str),
            b.failing.join("; ")
        ));
    }
    q.blocks = vec![b.id.clone()];
    write_question(ctx, p, &q, Source::engine())
}

/// The questions of a project, in number order.
pub(crate) fn all_questions(p: &ProjectHandle) -> Vec<Question> {
    crate::snapshot::questions(p)
}

/// `ask list [--open]`, paged by offset cursors.
pub(crate) fn ask_list(
    ctx: &Ctx,
    open: bool,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> Result<AskList, CasterError> {
    let p = ctx.project()?;
    let all = all_questions(p);
    let mut out = AskList::default();
    out.open = u32::try_from(all.iter().filter(|q| q.is_open()).count()).unwrap_or(u32::MAX);
    let picked: Vec<Question> = all.into_iter().filter(|q| !open || q.is_open()).collect();
    let (page, next) = page(picked, cursor, limit)?;
    out.questions = page;
    out.next_cursor = next;
    Ok(out)
}

/// One page of `items` from an offset cursor; the next cursor when more remain.
pub(crate) fn page<T>(
    items: Vec<T>,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> Result<(Vec<T>, Option<String>), CasterError> {
    let start: usize = match cursor.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => c.parse().map_err(|_| usage(format!("invalid cursor {c}")))?,
        None => 0,
    };
    let total = items.len();
    let limit = limit.map_or(usize::MAX, |l| usize::try_from(l.max(1)).unwrap_or(usize::MAX));
    let page: Vec<T> = items.into_iter().skip(start).take(limit).collect();
    let end = start.saturating_add(page.len());
    let next = (end < total).then(|| end.to_string());
    Ok((page, next))
}

/// `ask answer <N> <TEXT>` (an owner act): the answer goes into the questions file and the ledger.
pub(crate) fn ask_answer(ctx: &Ctx, n: u32, text: &str) -> Result<AskAnswer, CasterError> {
    let p = ctx.project()?;
    ctx.caps.require(Capability::OwnerAct)?;
    let text = text.trim();
    if n == 0 || text.is_empty() {
        return Err(usage("caster ask answer: a question number and an answer are required"));
    }
    caster_formats::secrets::guard(text)?;
    let loc = caster_core::locale::resolve(&p.config);
    let path = questions_path(p);
    let lock = caster_io::opsfs::lock(&p.ops_dir)?;
    let current = read_text(&path)?;
    let new_text =
        caster_formats::questions::answer(&current, n, text, &loc).map_err(|e| e.into_error(ErrorCode::Usage))?;
    let mut a = act(ActKind::Answer, None);
    a.question = Some(n);
    a.answer = Some(text.to_string());
    let (provenance, source) = act_origin(ctx, "ask.answer")?;
    a.provenance = Some(provenance);
    let mut out = AskAnswer::default();
    out.n = n;
    if !ctx.plan_only() {
        caster_io::fsx::atomic_write(&path, new_text.as_bytes())?;
        let line = LedgerLine::new(ctx.now(), source, Event::OwnerAct(a.clone()));
        Ledger::open(&p.ops_dir)?.append_line_held(&lock, &line)?;
        out.recorded = true;
    }
    out.act = a;
    Ok(out)
}

/// `ask release` (an owner act): records `owner.act {act: release}`. The engine resumes every step that waited on
/// the owner before this act at its next tick, each unanswered question with its default, or named as unanswered
/// when it has none (engine §7). The output names the steps waiting now.
pub(crate) fn ask_release(ctx: &Ctx) -> Result<AskRelease, CasterError> {
    let p = ctx.project()?;
    let recorded = record_act(ctx, "ask.release", act(ActKind::Release, None))?;
    let mut out = AskRelease::default();
    out.steps = crate::engine::read_steps(&p.ops_dir)
        .into_iter()
        .filter(|s| s.state == StepState::WaitingOwner)
        .map(|s| s.step)
        .collect();
    out.act = recorded.act;
    out.recorded = recorded.recorded;
    Ok(out)
}

/// `machine` (an owner act, specialists §8): records `owner.act {act: machine}`. The engine lets the proof jobs that
/// wait for the machine run at its next tick: those it had queued when the act was recorded (`state.json`'s
/// `machine`), never one queued later, which waits for a new act or the night window. It approves nothing, so it
/// does not wait for a running proof job.
pub(crate) fn machine(ctx: &Ctx) -> Result<OwnerActOutput, CasterError> {
    record_act(ctx, "machine", act(ActKind::Machine, None))
}

/// `ask board [--html OUT]`.
pub(crate) fn ask_board(ctx: &Ctx, html: Option<&Path>) -> Result<AskBoard, CasterError> {
    let p = ctx.project()?;
    let all = all_questions(p);
    let mut out = AskBoard::default();
    out.open = u32::try_from(all.iter().filter(|q| q.is_open()).count()).unwrap_or(u32::MAX);
    if let Some(path) = html {
        let loc = caster_core::locale::resolve(&p.config);
        let page = caster_formats::questions::board_html(&all, &loc);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            ctx.cwd.join(path)
        };
        caster_io::fsx::atomic_write(&path, page.as_bytes())?;
        out.html = Some(display(&path));
    }
    Ok(out)
}

/// The decisions file of a project.
fn decisions_path(p: &ProjectHandle) -> PathBuf {
    project_path(p, &p.config.paths.decisions)
}

/// The option key an answer chooses: its first word, when that is one of the question's option keys.
fn chosen(q: &Question, answer: &str) -> (Option<String>, String) {
    let a = answer.trim();
    let first: String = a.chars().take_while(|c| c.is_alphanumeric()).collect();
    let key = first.trim_start_matches('(').to_string();
    if !key.is_empty() && q.options.iter().any(|o| o.key.eq_ignore_ascii_case(&key)) {
        let rest = a[first.len()..]
            .trim_start_matches([')', ':', '.', ',', ' ', '—', '-'])
            .trim()
            .to_string();
        let text = if rest.is_empty() {
            q.options
                .iter()
                .find(|o| o.key.eq_ignore_ascii_case(&key))
                .map(|o| o.text.clone())
                .unwrap_or_default()
        } else {
            rest
        };
        return (Some(key), text);
    }
    (None, a.to_string())
}

/// `decision add --from-question N` (ops) or `decision add TEXT` (an owner act).
pub(crate) fn decision_add(
    ctx: &Ctx,
    from_question: Option<u32>,
    text: Option<&str>,
) -> Result<DecisionAdd, CasterError> {
    let p = ctx.project()?;
    let date = ctx.now().format("%Y-%m-%d").to_string();
    let mut entry = DecisionEntry::default();
    entry.date = date;
    match (from_question, text.map(str::trim).filter(|t| !t.is_empty())) {
        (Some(n), None) => {
            let q = all_questions(p)
                .into_iter()
                .find(|q| q.n == n)
                .ok_or_else(|| CasterError::new(ErrorCode::NotFound, format!("no question {n}")))?;
            let Some(answer) = q.answer.clone().filter(|a| !a.trim().is_empty()) else {
                return Err(CasterError::new(
                    ErrorCode::OwnerAnswerRequired,
                    format!("question {n} has no answer yet"),
                ));
            };
            let (choice, text) = chosen(&q, &answer);
            entry.question = Some(n);
            entry.title = q.title.clone();
            entry.choice = choice;
            entry.text = text;
            entry.source = format!("owner answer to question {n}");
            entry.affects = q.blocks.clone();
        }
        (None, Some(t)) => {
            ctx.caps.require(Capability::OwnerAct)?;
            caster_formats::secrets::guard(t)?;
            let (g, c) = crate::snapshot::grammar(p)?;
            let e = crate::gather(ctx).unwrap_or_default();
            let known = crate::derive::known_ids(&e, &g, &c);
            entry.title = title_of(t);
            entry.text = t.to_string();
            entry.source = format!("owner ({})", user_name(&ctx.env));
            entry.affects = known.find_known(&g, t).into_iter().map(|i| i.raw).collect();
        }
        (Some(_), Some(_)) => return Err(usage("caster decision add: --from-question or TEXT, not both")),
        (None, None) => return Err(usage("caster decision add: --from-question N or TEXT is required")),
    }
    let path = decisions_path(p);
    // The lock covers the read too, so a concurrent writer cannot lose an update (`--plan` writes nothing).
    let _lock = if ctx.plan_only() {
        None
    } else {
        Some(caster_io::opsfs::lock(&p.ops_dir)?)
    };
    let current = read_text(&path)?;
    let new_text =
        caster_formats::decisions::append_checked(&current, &entry).map_err(|e| e.into_error(ErrorCode::Usage))?;
    if !ctx.plan_only() {
        caster_io::fsx::atomic_write(&path, new_text.as_bytes())?;
    }
    let mut out = DecisionAdd::default();
    out.entry = entry;
    out.path = display(&path);
    Ok(out)
}

/// The first sentence of a free-text decision, at most 60 characters.
fn title_of(t: &str) -> String {
    let first = t
        .split(['.', '\n', ';'])
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or(t);
    caster_io::text::one_line(first, 60)
}

/// `decision list`.
pub(crate) fn decision_list(ctx: &Ctx) -> Result<DecisionList, CasterError> {
    let p = ctx.project()?;
    let mut out = DecisionList::default();
    out.entries = caster_formats::decisions::parse(&read_text(&decisions_path(p))?);
    Ok(out)
}

/// `owner state`: the hold, the specialists the owner holds, the open questions, the gates, the recent acts, the
/// protected requests and the owner's requests that wait (open, or with a held quote).
pub(crate) fn owner_state(ctx: &Ctx) -> Result<OwnerState, CasterError> {
    let p = ctx.project()?;
    let ledger = Ledger::open(&p.ops_dir)?.read(&Filter::default())?;
    let mut out = OwnerState::default();
    out.hold = caster_core::owner::hold_state(&ledger);
    // The specialists the owner holds that the config still declares (R-SPEC-05).
    out.held = caster_core::owner::held_specialists(&ledger)
        .into_iter()
        .filter(|h| p.config.specialists.contains_key(&h.specialist))
        .collect();
    out.open_questions = all_questions(p).iter().filter(|q| q.is_open()).map(|q| q.n).collect();
    if !p.config.owner_gates.is_empty() {
        let (g, c) = crate::snapshot::grammar(p)?;
        let e = crate::gather(ctx)?;
        let slices = crate::derive::derive_all(&e, &g, &c, ctx.now());
        for gate in &p.config.owner_gates {
            let mut s = GateState::default();
            s.name = gate.name.clone();
            s.covers = gate.covers.clone();
            s.signed_off = caster_core::owner::signed_off(&ledger, &gate.name);
            s.waiting_on = slices
                .iter()
                .filter(|x| gate.covers.iter().any(|cv| g.glob_match(cv.trim(), &x.id)))
                .filter(|x| x.row.stage < Stage::Merged)
                .map(|x| x.id.raw.clone())
                .collect();
            out.gates.push(s);
        }
    }
    let acts: Vec<OwnerAct> = ledger
        .iter()
        .filter_map(|l| match &l.event {
            Event::OwnerAct(a) if a.provenance.is_some() => Some(a.clone()),
            _ => None,
        })
        .collect();
    out.recent = acts[acts.len().saturating_sub(RECENT_ACTS)..].to_vec();
    out.protected = protected_requests(&p.config, &ledger);
    out.requests = owner_requests(p, &ledger);
    out.rebaseline = rebaseline_requests(ctx, &ledger);
    out.remeasure = remeasure_requests(ctx, &ledger);
    Ok(out)
}

/// The environment's re-measure that waits for the owner's accept in `owner state` (specialists §6.5, SP19.e), at
/// most one, read as the engine carries an accept out: the newest re-measure receipt that counts
/// ([`crate::proof::REMEASURE`]), its fingerprint measured whole and the newest whole receipt's (the engine waits on
/// no older one), with no `accept` naming its integration head recorded after it (the engine commits on one, or spends
/// the re-measure and runs a new one), whose specialists' records still hold another fingerprint at the integration
/// head (`crate::proof::remeasured_specialists`, read where it ran and again at the head now). The row names the
/// golden directories the accept captures again (`crate::proof::remeasure_captures`) and how each fingerprint changed.
/// Nothing is read beyond the ledger without a re-measure receipt in it; anything that does not read lists none.
fn remeasure_requests(ctx: &Ctx, ledger: &[LedgerLine]) -> Vec<RemeasureRequest> {
    use crate::proof::{REMEASURE, fingerprint_digest};
    if !ledger
        .iter()
        .any(|l| matches!(&l.event, Event::ProofRan(r) if r.id.trim() == REMEASURE))
    {
        return Vec::new();
    }
    let Ok(p) = ctx.project() else {
        return Vec::new();
    };
    let receipts = crate::proof::Receipts::index(ledger, &crate::engine::read_steps(&p.ops_dir));
    let Some((at, r)) = receipts.of_slice(REMEASURE).into_iter().next() else {
        return Vec::new();
    };
    let digest = fingerprint_digest(&r.fingerprint);
    let newest = receipts.newest().map(|n| fingerprint_digest(&n.fingerprint));
    if caster_io::receipts::fingerprint_failed(&r.fingerprint) || newest.as_deref() != Some(digest.as_str()) {
        return Vec::new();
    }
    let Some(line) = ledger
        .iter()
        .rposition(|l| matches!(&l.event, Event::ProofRan(x) if x == r))
    else {
        return Vec::new();
    };
    let accepted = ledger[line..].iter().any(|l| {
        matches!(&l.event, Event::OwnerAct(a)
            if a.act == ActKind::Accept
                && a.provenance.is_some()
                && a.id.as_deref().is_none_or(|i| i.trim().is_empty())
                && a.sha.as_deref().is_some_and(|s| s.trim().eq_ignore_ascii_case(r.integration.trim())))
    });
    if accepted {
        return Vec::new();
    }
    let Ok(git) = caster_io::gitx::Git::open_with(&integration_dir(p), git_env(&ctx.env)) else {
        return Vec::new();
    };
    let exams = crate::proof::exams_at(&git, &r.integration).unwrap_or_default();
    let old = crate::proof::remeasured_specialists(&git, &p.config, &exams, r);
    // Still due at the integration head now: a record committed since (the accepted re-measure, the owner's own) that
    // holds this fingerprint for every one of them leaves nothing to accept.
    let head = git.rev_parse(&format!("refs/heads/{}", p.config.git.integration_branch));
    let due = head.is_ok_and(|head| {
        old.keys().any(|sp| {
            git.show_file(&head, &caster_formats::exam::env_path(sp))
                .ok()
                .flatten()
                .and_then(|t| caster_formats::exam::parse_env(&t).ok())
                .is_none_or(|env| fingerprint_digest(&env.fingerprint) != digest)
        })
    });
    if old.is_empty() || !due {
        return Vec::new();
    }
    let specialists: Vec<String> = old.keys().cloned().collect();
    let mut w = RemeasureRequest::default();
    w.sha = r.integration.clone();
    w.step = r.step.clone();
    w.subject = r.subject.clone();
    w.changes = old
        .iter()
        .map(|(sp, was)| format!("{sp}: {}", crate::proof::fingerprint_change(was, &r.fingerprint)))
        .collect();
    w.goldens = crate::proof::remeasure_captures(&git, &p.ops_dir, &exams, r, &specialists);
    w.specialists = specialists;
    w.at = at;
    vec![w]
}

/// The rebaselines of `owner state` (specialists §6.5, SP19.f): each slice whose open `REBASELINE_PENDING` refusal
/// names its lane head and answers the receipt that stands, with no accept of it, read by the rule `next`'s card
/// reads ([`crate::next::rebaseline_at`]), oldest refusal first. The project's state is read only when `ledger` holds
/// such a refusal no `merged` line of its slice follows; when it cannot be read, none is listed (`next` still names
/// them), so the other owner cards stay.
fn rebaseline_requests(ctx: &Ctx, ledger: &[LedgerLine]) -> Vec<RebaselineRequest> {
    let code = ErrorCode::RebaselinePending;
    let refused: std::collections::BTreeSet<&str> = ledger
        .iter()
        .filter_map(|l| match &l.event {
            Event::MergeRefused(r) if r.code.trim() == code.as_str() => Some(r.id.trim()),
            _ => None,
        })
        .collect();
    if !refused
        .iter()
        .any(|id| caster_core::owner::open_refusal_of(ledger, id, code).is_some())
    {
        return Vec::new();
    }
    let Ok(p) = ctx.project() else {
        return Vec::new();
    };
    let (Ok((g, c)), Ok(e)) = (crate::snapshot::grammar(p), crate::gather(ctx)) else {
        return Vec::new();
    };
    // The slices `next` would merge (`next::rank`'s `would_merge`): a slice its proof blocks, one held, one whose proof
    // is due (the integration head moved: its receipt is no longer the pair's), one whose receipt waits for the
    // environment's re-measure (SP19.e) or that is no longer merge-ready gets no card, as `next` shows none, and an
    // accept could bind candidates the next proof replaces.
    let slices = crate::derive::derive_all(&e, &g, &c, ctx.now());
    // No debt job matters here: it only has the integration head read for the machine card.
    let proof = crate::proof::view(ctx, &e, &slices, &e.receipts, false);
    let mergeable = |s: &&crate::SliceState| {
        crate::next::merge_ready(s)
            && !s.row.flags.contains(&Flag::Blocked)
            && !proof.due.contains_key(&s.id.raw)
            && !proof.held.contains_key(&s.id.raw)
            && !crate::next::env_waits_at(&e, &proof.integration, s)
    };
    let mut out: Vec<RebaselineRequest> = slices
        .iter()
        .filter(mergeable)
        .filter_map(|s| match crate::next::rebaseline_at(&e, &proof.integration, s) {
            crate::next::Rebaseline::Pending(w) => Some(w),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    out
}

/// The requests of `owner state` (specialists §5.1), by ID: each open one, and the one whose quote waits in
/// `@ops/engine/plan.json` for the owner's go, with that quote. A quote that waits for no go (under the threshold, let
/// on, cancelled) is not shown: its slices go into the plan, or are dropped.
fn owner_requests(p: &ProjectHandle, ledger: &[LedgerLine]) -> Vec<OwnerRequest> {
    let row = |line: &LedgerLine, a: &OwnerAct| {
        let mut r = OwnerRequest::default();
        r.id = a
            .request
            .as_deref()
            .and_then(caster_core::owner::request_number)
            .map(caster_core::owner::request_id)
            .unwrap_or_default();
        r.to = a.to.clone();
        r.text = a.text.clone().unwrap_or_default();
        r.at = line.ts;
        r
    };
    let mut rows: Vec<OwnerRequest> = caster_core::owner::open_request_lines(ledger)
        .into_iter()
        .map(|(l, a)| row(l, a))
        .collect();
    let held = crate::engine::read_plan(&p.ops_dir)
        .and_then(|plan| {
            caster_core::owner::plan_quote(
                ledger,
                &plan,
                p.config.owner.quote_hold_over,
                p.config.engine.max_agents,
            )
        })
        .filter(|q| q.held);
    if let Some(q) = held {
        let mut quote = RequestQuote::default();
        quote.tasks = q.tasks;
        quote.hold_over = q.hold_over;
        quote.eta_min = q.eta_min;
        quote.eta_sample = q.eta_sample;
        quote.go = q.recorded;
        if let Some(r) = rows.iter_mut().find(|r| r.id == q.request) {
            r.quote = Some(quote);
        } else if let Some((l, a)) = caster_core::owner::request_line(ledger, &q.request) {
            let mut r = row(l, a);
            r.quote = Some(quote);
            rows.push(r);
        }
    }
    rows.sort_by_key(|r| caster_core::owner::request_number(&r.id));
    rows
}

/// The protected requests of a ledger (app.md §3.10): per slice, its latest `merge.refused` for protected paths,
/// unless a later owner `allow_protected` act for that slice covers every path it names, or a later `merged` event
/// records the slice. Oldest refusal first. A specialist's directory or an instrument path (`cfg`'s charter scope)
/// is covered only by an act bound to the refusal's commit, as the merge reads it
/// ([`caster_core::owner::allowed_protected`]); a scope that does not compile leaves every request open.
pub(crate) fn protected_requests(
    cfg: &caster_contracts::config::ProjectConfig,
    ledger: &[LedgerLine],
) -> Vec<ProtectedRequest> {
    let scope = caster_core::config::CharterScope::of(cfg).ok();
    // `Debug` prints an error code's serialised name, as `merge stage` records it.
    let protected_code = format!("{:?}", ErrorCode::ProtectedPathTouched);
    let mut latest: Vec<(usize, &LedgerLine, &MergeRefused)> = Vec::new();
    for (n, line) in ledger.iter().enumerate() {
        let Event::MergeRefused(r) = &line.event else {
            continue;
        };
        let id = r.id.trim();
        if id.is_empty() || r.code.trim() != protected_code {
            continue;
        }
        latest.retain(|(_, _, old)| old.id.trim() != id);
        latest.push((n, line, r));
    }
    latest
        .into_iter()
        .filter(|(n, _, r)| {
            let after = &ledger[n + 1..];
            let id = r.id.trim();
            let merged = after
                .iter()
                .any(|l| matches!(&l.event, Event::Merged(m) if m.id.trim() == id));
            // Ordinary paths by the acts after the refusal, as in 0.2; a specialist's directory and the instruments
            // by the whole ledger, as the merge reads them (an act bound to this refusal's commit counts whenever it
            // was recorded).
            let allowed = scope.as_ref().is_some_and(|s| {
                let covers = |events: &[LedgerLine], paths: &[String]| {
                    caster_core::owner::allowed_protected(events, id, paths, s, &r.sha)
                };
                let (bound, ordinary): (Vec<String>, Vec<String>) = r.paths.iter().cloned().partition(|p| s.holds(p));
                if bound.is_empty() {
                    return covers(after, &r.paths);
                }
                (ordinary.is_empty() || covers(after, &ordinary)) && covers(ledger, &bound)
            });
            !merged && !allowed
        })
        .map(|(_, line, r)| {
            let mut req = ProtectedRequest::default();
            req.id = r.id.trim().to_string();
            req.paths = r.paths.clone();
            req.at = line.ts;
            req.code = r.code.trim().to_string();
            req.sha = r.sha.trim().to_string();
            req
        })
        .collect()
}

/// `<ops>/queue/<date>.md`.
fn queue_path(p: &ProjectHandle, date: &str) -> PathBuf {
    p.ops_dir.join("queue").join(format!("{date}.md"))
}

/// A `yyyy-mm-dd` date, refused otherwise (it names a file).
fn valid_date(d: &str) -> Result<String, CasterError> {
    chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d")
        .map(|x| x.format("%Y-%m-%d").to_string())
        .map_err(|_| usage(format!("invalid date {d}: use yyyy-mm-dd")))
}

/// The owner's offset from UTC at `now`: this machine's local zone. The queue is the owner's notebook, so its
/// file dates and note times are the owner's local ones; notes written before (UTC dates and times) keep their
/// files and still read by date.
fn owner_offset(now: DateTime<Utc>) -> FixedOffset {
    *now.with_timezone(&chrono::Local).offset()
}

/// The queue file's date and the note's time at a local moment: `(yyyy-mm-dd, HH:MM)`.
fn queue_stamp(at: DateTime<FixedOffset>) -> (String, String) {
    (at.format("%Y-%m-%d").to_string(), at.format("%H:%M").to_string())
}

/// `queue note <TEXT>`: a line `- HH:MM <text>` in today's queue, both in the owner's local time.
pub(crate) fn queue_note(ctx: &Ctx, text: &str) -> Result<QueueNote, CasterError> {
    queue_note_in(ctx, text, owner_offset(ctx.now()))
}

/// [`queue_note`] in the owner's zone `zone`.
fn queue_note_in(ctx: &Ctx, text: &str, zone: FixedOffset) -> Result<QueueNote, CasterError> {
    let p = ctx.project()?;
    if text.trim().is_empty() {
        return Err(usage("caster queue note: the note text is required"));
    }
    let (date, time) = queue_stamp(ctx.now().with_timezone(&zone));
    let line = caster_formats::queue::note_checked(&time, text).map_err(|e| e.into_error(ErrorCode::Usage))?;
    let path = queue_path(p, &date);
    let mut out = QueueNote::default();
    out.date = date;
    out.line = line.clone();
    out.path = display(&path);
    if ctx.plan_only() {
        return Ok(out);
    }
    let _lock = caster_io::opsfs::lock(&p.ops_dir)?;
    let mut current = read_text(&path)?;
    if !current.is_empty() && !current.ends_with('\n') {
        current.push('\n');
    }
    current.push_str(&line);
    current.push('\n');
    caster_io::fsx::atomic_write(&path, current.as_bytes())?;
    Ok(out)
}

/// `queue show [--date D]`: the queue of `D`, by default the owner's local today. The default day also names
/// the queue file of today's UTC date when that date is later than the local one and its file exists: notes
/// written there before the queue used local time, which the local today does not show yet.
pub(crate) fn queue_show(ctx: &Ctx, date: Option<&str>) -> Result<(QueueShow, Option<String>), CasterError> {
    queue_show_in(ctx, date, owner_offset(ctx.now()))
}

/// [`queue_show`] in the owner's zone `zone`.
fn queue_show_in(ctx: &Ctx, date: Option<&str>, zone: FixedOffset) -> Result<(QueueShow, Option<String>), CasterError> {
    let p = ctx.project()?;
    let mut utc_named = None;
    let date = match date.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => valid_date(d)?,
        None => {
            let now = ctx.now();
            let local = now.with_timezone(&zone);
            let utc_date = now.format("%Y-%m-%d").to_string();
            if now.date_naive() > local.date_naive() && queue_path(p, &utc_date).is_file() {
                utc_named = Some(utc_date);
            }
            queue_stamp(local).0
        }
    };
    let text = read_text(&queue_path(p, &date))?;
    let mut out = QueueShow::default();
    out.notes = text
        .lines()
        .filter(|l| caster_formats::queue::parse_line(l).is_some())
        .map(str::to_string)
        .collect();
    out.date = date;
    Ok((out, utc_named))
}

/// The plan of a project, from the integration worktree (an absent file is an empty plan).
pub(crate) fn plan_text(p: &ProjectHandle) -> Result<(PathBuf, String), CasterError> {
    let path = project_path(p, &p.config.paths.plan);
    Ok((path.clone(), read_text(&path)?))
}

/// Checks a plan text parses before it is extended.
pub(crate) fn parse_plan(text: &str) -> Result<Plan, CasterError> {
    caster_formats::plan::parse(text).map_err(|e| e.into_error(ErrorCode::ConfigInvalid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::ProjectConfig;
    use caster_op::{ConfigSource, fakes};
    use std::sync::Arc;

    #[test]
    fn queue_stamp_is_the_local_date_and_time() {
        let utc: DateTime<Utc> = "2026-11-16T01:11:00Z".parse().unwrap();
        let west = FixedOffset::west_opt(3 * 3600).unwrap();
        assert_eq!(
            queue_stamp(utc.with_timezone(&west)),
            ("2026-11-15".to_string(), "22:11".to_string()),
            "01:11 UTC is 22:11 the day before, three hours west"
        );
        let east = FixedOffset::east_opt(5 * 3600 + 1800).unwrap();
        assert_eq!(
            queue_stamp(utc.with_timezone(&east)),
            ("2026-11-16".to_string(), "06:41".to_string())
        );
    }

    /// A context with a project whose ops dir is in `dir`, its clock at `at`.
    fn ctx_at(dir: &Path, at: &str) -> Ctx {
        let mut ctx = fakes::ctx(dir);
        ctx.clock = Arc::new(fakes::FixedClock::new(at.parse().unwrap()));
        ctx.project = Some(ProjectHandle::new(
            ProjectConfig::default(),
            ConfigSource::MainRoot,
            dir.to_path_buf(),
            dir.to_path_buf(),
            dir.join("ops"),
        ));
        ctx
    }

    #[test]
    fn queue_note_and_show_use_the_owner_zone() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = ctx_at(dir.path(), "2026-11-16T01:11:00Z");
        let west = FixedOffset::west_opt(3 * 3600).unwrap();

        // The UTC queue of before: a file named by today's UTC date, later than the owner's date.
        let queue = dir.path().join("ops").join("queue");
        std::fs::create_dir_all(&queue).unwrap();
        std::fs::write(queue.join("2026-11-16.md"), "- 01:05 written in UTC\n").unwrap();

        let note = queue_note_in(&ctx, "look at the parser", west).unwrap();
        assert_eq!(note.date, "2026-11-15", "the owner's date, a day before UTC's");
        assert_eq!(note.line, "- 22:11 look at the parser");
        assert!(note.path.ends_with("2026-11-15.md"), "{}", note.path);

        let (shown, utc_named) = queue_show_in(&ctx, None, west).unwrap();
        assert_eq!(shown.date, "2026-11-15");
        assert_eq!(shown.notes, ["- 22:11 look at the parser"]);
        assert_eq!(
            utc_named.as_deref(),
            Some("2026-11-16"),
            "the UTC-named file is pointed at"
        );

        let (old, hint) = queue_show_in(&ctx, Some("2026-11-16"), west).unwrap();
        assert_eq!(old.notes, ["- 01:05 written in UTC"], "it still reads by its date");
        assert_eq!(hint, None, "an explicit date names no other file");

        // East of UTC the UTC date is never later, so yesterday's local file is not pointed at.
        let east = FixedOffset::east_opt(9 * 3600).unwrap();
        let ctx = ctx_at(dir.path(), "2026-11-15T16:00:00Z");
        let (shown, utc_named) = queue_show_in(&ctx, None, east).unwrap();
        assert_eq!((shown.date.as_str(), utc_named), ("2026-11-16", None));
        // The same local and UTC date: nothing to point at either.
        let (_, utc_named) = queue_show_in(&ctx, None, FixedOffset::east_opt(0).unwrap()).unwrap();
        assert_eq!(utc_named, None);
    }
}
