//! The mechanical steps of docs/design/engine.md §3.1: no model, only ops run in-process through the registry and
//! git. Each returns its one-line result, or the error that fails the step.

use caster_contracts::engine::PlanEntry;
use caster_contracts::flow::{LaneSetupOutput, MergeResult, MergeStage, PlannedSlice, PushResult};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::proc::{EnvPolicy, Output, RunOpts};
use caster_op::{Ctx, ProjectHandle, Registry, is_within, same_path};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// How long one git call of a mechanical step may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(300);

/// The branch of a slice's lane: `lane/<ID>`.
pub fn lane_branch(id: &str) -> String {
    format!("lane/{id}")
}

/// Where the engine makes lane worktrees: `[engine] worktrees` (`{project}` the project ID) relative to the main
/// checkout, cleaned of `.` and `..`.
pub fn worktrees_dir(p: &ProjectHandle) -> PathBuf {
    let raw = p.config.engine.worktrees.trim().replace("{project}", &p.id);
    let raw = if raw.is_empty() {
        format!("../{}-lanes", p.id)
    } else {
        raw
    };
    let joined = p.main_root.join(raw);
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A slice's lane worktree: `<worktrees>/<ID>`, unchecked (see [`checked_lane_dir`]).
pub fn lane_dir(p: &ProjectHandle, id: &str) -> PathBuf {
    worktrees_dir(p).join(id)
}

/// Whether a slice ID can name a lane dir: not empty, and exactly one plain path component (no separator, no `.`
/// or `..`, no drive or root), so `<worktrees>/<ID>` is a direct child of the worktrees dir.
pub fn lane_id_ok(id: &str) -> bool {
    let mut parts = Path::new(id).components();
    !id.trim().is_empty()
        && id.trim() == id
        && !id.contains(['/', '\\', ':'])
        && matches!(parts.next(), Some(Component::Normal(c)) if c == std::ffi::OsStr::new(id))
        && parts.next().is_none()
}

/// A slice's lane worktree, checked: the ID must pass [`lane_id_ok`], the dir must be a direct child of the
/// worktrees dir (never that dir itself), and it must not hold the main checkout.
pub fn checked_lane_dir(p: &ProjectHandle, id: &str) -> Result<PathBuf, CasterError> {
    if !lane_id_ok(id) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("{id:?} cannot name a lane dir: a slice ID must be one plain path component"),
        ));
    }
    let base = worktrees_dir(p);
    let dir = base.join(id);
    if dir.parent() != Some(base.as_path()) || same_path(&dir, &base) || is_within(&p.main_root, &dir) {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "the lane dir {} is not a dir of its own under [engine] worktrees ({})",
                fwd(&dir),
                fwd(&base)
            ),
        ));
    }
    Ok(dir)
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Runs an op through the registry and reads its data as `T`.
pub(crate) fn op<T: DeserializeOwned>(reg: &Registry, ctx: &Ctx, name: &str, input: Value) -> Result<T, CasterError> {
    let out = reg.run_json(ctx, name, input)?;
    serde_json::from_value(out.json).map_err(|e| {
        CasterError::new(
            ErrorCode::Internal,
            format!("the output of {name} does not read back: {e}"),
        )
    })
}

/// Runs git in `dir` with exactly the context's environment (the engine's own, or a test's), and replace refs off:
/// no `refs/replace/` ref stands in for an object.
pub(crate) fn git(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<Output, CasterError> {
    let mut set: Vec<(String, String)> = ctx
        .env
        .vars
        .iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("GIT_NO_REPLACE_OBJECTS"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    set.push(("GIT_NO_REPLACE_OBJECTS".into(), "1".into()));
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: Some(GIT_TIMEOUT),
        env: EnvPolicy::Clear { keep: Vec::new(), set },
        stdin: None,
    };
    caster_io::proc::run("git", args, &opts)
}

/// Git that must succeed; returns its trimmed stdout.
pub(crate) fn git_ok(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<String, CasterError> {
    let out = git(ctx, dir, args)?;
    if out.success() {
        return Ok(out.stdout.trim().to_string());
    }
    let why = out
        .stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("failed")
        .trim()
        .to_string();
    Err(CasterError::new(
        ErrorCode::GitFailed,
        format!("git {}: {why}", args.first().copied().unwrap_or_default()),
    ))
}

/// Whether the slice's `lane/<ID>` branch exists in the repository of `root`.
pub fn branch_exists(ctx: &Ctx, root: &Path, id: &str) -> bool {
    let branch = format!("refs/heads/{}", lane_branch(id));
    git(ctx, root, &["rev-parse", "--verify", "--quiet", &branch]).is_ok_and(|o| o.success())
}

fn sha7(s: &str) -> &str {
    &s[..s.len().min(7)]
}

/// `push`: the op, with its gate pass, attested private origin and non-agent caller checks.
pub fn push(reg: &Registry, ctx: &Ctx) -> Result<String, CasterError> {
    let r: PushResult = op(reg, ctx, "push", json!({}))?;
    Ok(if r.pushed {
        format!("pushed {}..{} to {}/{}", sha7(&r.from), sha7(&r.to), r.remote, r.branch)
    } else {
        format!("{}/{} already at {}", r.remote, r.branch, sha7(&r.to))
    })
}

/// A clean merge: `merge stage`, and `merge finish` when no finding is decided `fix`, or when the engine's fix step
/// fixed them in the lane (the stage reports `fixed`, E3). A merge already staged (the owner's, or one left behind)
/// fails the step untouched: the engine never finishes nor aborts a stage it did not make. A stage this step made
/// is aborted on anything else, so the main checkout is left as it was: a merge with FIX items still to fix, or a
/// conflict (`MERGE_CONFLICT`), becomes a fix step at the next tick.
pub fn merge(reg: &Registry, ctx: &Ctx, id: &str, title: &str) -> Result<String, CasterError> {
    merge_noting(reg, ctx, id, title, &mut Vec::new())
}

/// [`merge`], which also notes in `conflicts` the paths a conflicted stage left unmerged, read before the stage is
/// aborted: the fix step that serves the merge may change them (E3).
pub fn merge_noting(
    reg: &Registry,
    ctx: &Ctx,
    id: &str,
    title: &str,
    conflicts: &mut Vec<String>,
) -> Result<String, CasterError> {
    let p = ctx.project()?;
    if id.trim().is_empty() {
        return Err(CasterError::new(ErrorCode::Usage, "a merge step needs a slice"));
    }
    if let Some(held) = caster_merge::merge::read_lock(&p.ops_dir)? {
        let who = if held.id.trim().is_empty() {
            "a slice"
        } else {
            held.id.as_str()
        };
        return Err(CasterError::new(
            ErrorCode::RunActive,
            format!("a merge of {who} is already staged; finish or abort it"),
        ));
    }
    // No merge was staged before: a merge lock for `id` from here on is this step's own stage.
    let ops = p.ops_dir.clone();
    let abort = || {
        let ours = caster_merge::merge::read_lock(&ops)
            .ok()
            .flatten()
            .is_some_and(|l| l.id == id);
        if ours {
            let _ = reg.run_json(ctx, "merge.abort", json!({ "id": id }));
        }
    };
    let staged: MergeStage = match op(reg, ctx, "merge.stage", json!({ "id": id })) {
        Ok(s) => s,
        Err(e) => {
            if e.code == ErrorCode::MergeConflict {
                *conflicts = caster_merge::merge::conflicted_paths(ctx).unwrap_or_default();
            }
            abort();
            return Err(e);
        }
    };
    if !staged.fix_list.is_empty() && staged.fixed.is_none() {
        abort();
        let n = staged.fix_list.len();
        return Err(CasterError::new(
            ErrorCode::ReviewUndecided,
            format!(
                "{n} finding{} decided fix: not a clean merge; a fix step merges {id}",
                if n == 1 { "" } else { "s" }
            ),
        ));
    }
    let mut input = json!({ "id": id });
    if !title.trim().is_empty() {
        input["summary"] = json!(title.trim());
    }
    let merged: MergeResult = match op(reg, ctx, "merge.finish", input) {
        Ok(m) => m,
        Err(e) => {
            abort();
            return Err(e);
        }
    };
    Ok(format!("merged at {}: {}", sha7(&merged.sha), merged.subject))
}

/// The most slices one plan step may add (E3).
pub const PLAN_MAX: usize = 30;

/// The slices of the plan file now (`paths.plan`); none when it is missing.
pub fn planned(ctx: &Ctx) -> Result<Vec<PlannedSlice>, CasterError> {
    let p = ctx.project()?;
    let path = caster_state::paths::project_path(p, &p.config.paths.plan);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot read {}: {}", fwd(&path), e.kind()),
            ));
        }
    };
    caster_formats::plan::parse(&text)
        .map(|plan| plan.slice)
        .map_err(|e| e.into_error(ErrorCode::ConfigInvalid))
}

/// Whether a planned slice is the plan entry `e`: the same title and dependencies (a plan added in part, resumed).
fn same_entry(s: &PlannedSlice, e: &PlanEntry) -> bool {
    let deps = |d: &[String]| {
        let mut v: Vec<String> = d
            .iter()
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect();
        v.sort();
        v
    };
    let list = |v: &[String]| -> Vec<String> { v.iter().map(|x| x.trim().to_string()).collect() };
    let route = |r: &Option<caster_contracts::flow::SliceRoute>| {
        r.as_ref()
            .map(|r| (r.rule.trim().to_string(), r.why.trim().to_string()))
    };
    s.title.trim() == e.title.trim()
        && deps(&s.depends) == deps(&e.depends)
        && list(&s.touches) == list(&e.touches)
        && list(&s.lenses) == list(&e.lenses)
        && s.class.trim() == e.class.trim()
        && s.request.trim() == e.request.trim()
        && list(&s.rebaseline) == list(&e.rebaseline)
        && route(&s.route) == route(&e.route)
}

/// The `slice.new` input of a plan entry: every field the entry carries.
fn slice_new_input(e: &PlanEntry, commit: bool) -> serde_json::Value {
    let mut input = json!({"id": e.id, "title": e.title, "depends": e.depends});
    if commit {
        input["commit"] = json!(true);
    }
    if !e.touches.is_empty() {
        input["touches"] = json!(e.touches);
    }
    if !e.lenses.is_empty() {
        input["lenses"] = json!(e.lenses);
    }
    if !e.class.is_empty() {
        input["class"] = json!(e.class);
    }
    if !e.request.is_empty() {
        input["request"] = json!(e.request);
    }
    if !e.rebaseline.is_empty() {
        input["rebaseline"] = json!(e.rebaseline);
    }
    if let Some(r) = &e.route {
        input["route_rule"] = json!(r.rule);
        input["route_why"] = json!(r.why);
    }
    input
}

/// Checks a plan step's slices before any `slice new` (E3), and returns them cleaned (trimmed, a title on one
/// line): at least one slice and at most [`PLAN_MAX`]; each ID one of the project's grammar (checked by `slice new`
/// itself, under `--plan`, which writes nothing), able to name a lane dir, listed once, with a title (no secret-like
/// text: `secrets::guard`, as for a decision's reason), and not planned already unless as this very entry, nor a new
/// control (`<TRACK>0-C<n>`, whose steps get no specialist block) or charter slice (`<TRACK>0`, `<TRACK>0-S<n>`, which
/// only an owner act opens; `slice new` refuses it too), nor a new slice its track's specialist cannot take
/// ([`crate::intake::refusals`]: another specialist's class or owned paths, a request's slice on no specialist's or a
/// retired one's tracks); each `touches` entry that starts with `@` a machine lease (`@machine/display`,
/// `@machine/quiet`, specialists §8); each `rebaseline` item ([`rebaseline_refusals`]) an item the exam of the slice's
/// own specialist defines at the integration head, and not a quiet one; each dependency a slice listed before it or
/// planned already, never itself. The problems otherwise, one line each: they go back to the planner once.
pub fn check_plan(reg: &Registry, ctx: &Ctx, slices: &[PlanEntry]) -> Result<Vec<PlanEntry>, Vec<String>> {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut problems: Vec<String> = Vec::new();
    if slices.is_empty() {
        return Err(vec!["the plan has no slice".into()]);
    }
    if slices.len() > PLAN_MAX {
        problems.push(format!("the plan has {} slices; plan at most {PLAN_MAX}", slices.len()));
    }
    let planned = planned(ctx).map_err(|e| vec![format!("the plan file cannot be read: {}", e.message)])?;
    let mut dry = ctx.clone();
    dry.opts.plan = true;
    let mut out: Vec<PlanEntry> = Vec::new();
    // The integration head the rebaseline items are read at, resolved once, when an entry has some.
    let mut head: Option<Option<String>> = None;
    for raw in slices {
        let id = raw.id.trim().to_string();
        let title = one_line(&raw.title);
        let depends: Vec<String> = raw
            .depends
            .iter()
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty())
            .collect();
        let mut entry = PlanEntry::new(id.clone(), title.clone(), depends.clone());
        let clean = |v: &[String]| -> Vec<String> {
            v.iter()
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        };
        entry.touches = clean(&raw.touches);
        entry.lenses = clean(&raw.lenses);
        entry.class = raw.class.trim().to_string();
        entry.request = raw.request.trim().to_string();
        // Each item once, in the planner's order, as `slice new` records them.
        for item in clean(&raw.rebaseline) {
            if !entry.rebaseline.contains(&item) {
                entry.rebaseline.push(item);
            }
        }
        entry.route = raw.route.as_ref().map(|r| {
            let mut r2 = caster_contracts::flow::SliceRoute::default();
            r2.rule = one_line(&r.rule);
            r2.why = one_line(&r.why);
            r2
        });
        if id.is_empty() {
            problems.push("a slice has no ID".into());
            continue;
        }
        let shown = quote_id(&id);
        if out.iter().any(|e| e.id == id) {
            problems.push(format!("{shown} is listed twice"));
            continue;
        }
        if !lane_id_ok(&id) {
            problems.push(format!(
                "{shown} cannot name a lane: an ID is one plain word of the grammar"
            ));
        }
        // A token in `touches` is a machine lease (specialists §8); any other `@` word would take none.
        let unknown = caster_state::unknown_tokens(&entry.touches);
        for t in &unknown {
            problems.push(format!(
                "{shown} touches {}, which is no machine lease: a touches entry that starts with @ is {} or {}",
                quote_id(t),
                caster_state::MACHINE_DISPLAY,
                caster_state::MACHINE_QUIET
            ));
        }
        if title.is_empty() {
            problems.push(format!("{shown} has no title"));
        } else if title.chars().count() > 200 {
            problems.push(format!("the title of {shown} is longer than 200 characters"));
        } else if caster_formats::secrets::guard(&title).is_err() {
            problems.push(format!("the title of {shown} holds a secret-like text"));
        }
        match planned.iter().find(|s| s.id.trim() == id) {
            Some(s) if !same_entry(s, &entry) => problems.push(format!(
                "{shown} is planned already, as another slice; choose another ID"
            )),
            Some(_) => {}
            None => {
                // A control's steps get no specialist block (specialists §9.2): a plan step must not make one.
                if ctx
                    .project()
                    .is_ok_and(|p| caster_state::engine::is_control_slice(&p.config, &id))
                {
                    problems.push(format!(
                        "{shown} is a control (`<TRACK>0-C<n>`), whose steps run without their specialist's rules; a \
                         plan step may not make one"
                    ));
                }
                // A charter slice changes its specialist's canon and exam, and only an owner act opens one (§9.3).
                if ctx
                    .project()
                    .is_ok_and(|p| caster_state::engine::is_charter_slice(&p.config, &id))
                {
                    problems.push(format!(
                        "{shown} is a charter slice (`<TRACK>0`, `<TRACK>0-S<n>`), which only the owner opens; plan the \
                         work as a slice of the specialist's other tracks, or ask the owner"
                    ));
                }
                // Routing (specialists §4): a class, touched paths and a request's slice that its track's specialist
                // cannot take.
                if let Ok(p) = ctx.project() {
                    problems.extend(crate::intake::refusals(&p.config, &entry));
                    // Rebaseline items (specialists §6.5): the slice's own specialist's, defined at the head.
                    if !entry.rebaseline.is_empty() {
                        let head = head.get_or_insert_with(|| integration_head(ctx, p));
                        problems.extend(rebaseline_refusals(ctx, p, head.as_deref(), &entry));
                    }
                }
                if !ctx
                    .project()
                    .is_ok_and(|p| caster_state::engine::is_charter_slice(&p.config, &id))
                {
                    // `slice new` under --plan checks the ID and the dependencies against the grammar, and writes
                    // nothing (it refuses a charter ID too, which the problem above already names). A touches token
                    // named above is left out, so it is named once.
                    let mut checked = entry.clone();
                    checked.touches.retain(|t| !unknown.contains(t));
                    // A rebaseline item that is no item name is named above too.
                    checked
                        .rebaseline
                        .retain(|i| caster_formats::exam::item_specialist(i).is_some());
                    let input = slice_new_input(&checked, false);
                    if let Err(e) = reg.run_json(&dry, "slice.new", input) {
                        problems.push(format!("{shown}: {}", e.message));
                    }
                }
            }
        }
        for d in &depends {
            if d == &id {
                problems.push(format!("{shown} depends on itself"));
            } else if !out.iter().any(|e| &e.id == d) && !planned.iter().any(|s| s.id.trim() == d) {
                problems.push(format!(
                    "{shown} depends on {}, which is neither listed before it nor planned",
                    quote_id(d)
                ));
            }
        }
        out.push(entry);
    }
    if problems.is_empty() { Ok(out) } else { Err(problems) }
}

/// The integration branch's head commit, in full; `None` when the branch has none.
fn integration_head(ctx: &Ctx, p: &ProjectHandle) -> Option<String> {
    let branch = p.config.git.integration_branch.trim();
    if branch.is_empty() || branch.starts_with('-') {
        return None;
    }
    let refname = format!("refs/heads/{branch}^{{commit}}");
    git(ctx, &p.main_root, &["rev-parse", "--verify", "--quiet", &refname])
        .ok()
        .filter(Output::success)
        .map(|o| o.stdout.trim().to_string())
        .filter(|sha| !sha.is_empty())
}

/// What `check_plan` refuses of a plan entry's `rebaseline` items (specialists §6.5), one line each: an item name
/// that is not `<specialist>.<name>`; an item of another specialist than the slice's (a slice moves only its own
/// specialist's references), or of a slice on no specialist's tracks; one the exam of its specialist at the
/// integration head `head` does not define (`caster_flow::exam::exam_at`: an exam that cannot be used defines none);
/// a quiet item (`lease = "quiet"`, or in `[nightly]`), which never runs in a slice's proof. A model-written plan can
/// say "these items do not count yet" only for items that exist and are the slice's own, and the merge still waits
/// for the owner's accept of each.
pub fn rebaseline_refusals(ctx: &Ctx, p: &ProjectHandle, head: Option<&str>, e: &PlanEntry) -> Vec<String> {
    let id = e.id.trim();
    let shown = quote_id(id);
    let mine = caster_state::engine::specialist_of(&p.config, id);
    let mut exams: BTreeMap<String, Option<caster_contracts::proof::Exam>> = BTreeMap::new();
    let mut out = Vec::new();
    for item in &e.rebaseline {
        let quoted = quote_id(item);
        let Some(owner) = caster_formats::exam::item_specialist(item) else {
            out.push(format!(
                "{shown} rebaselines {quoted}, which is no exam item name (`<specialist>.<name>`)"
            ));
            continue;
        };
        match mine {
            None => {
                out.push(format!(
                    "{shown} rebaselines {quoted}, but it is on no specialist's tracks: only a specialist's slice moves \
                     a reference of its exam"
                ));
                continue;
            }
            Some(m) if m != owner => {
                out.push(format!(
                    "{shown} rebaselines {quoted}, an item of `{owner}`'s exam, not of `{m}`'s: a slice moves only its \
                     own specialist's references; plan that part on `{owner}`'s tracks"
                ));
                continue;
            }
            Some(_) => {}
        }
        let Some(at) = head else {
            out.push(format!(
                "{shown} rebaselines {quoted}, but the integration branch has no head to read `{owner}`'s exam at"
            ));
            continue;
        };
        let exam = exams
            .entry(owner.to_string())
            .or_insert_with(|| caster_flow::exam::exam_at(ctx, &p.main_root, at, owner));
        let at7 = &at[..at.len().min(7)];
        match exam.as_ref() {
            None => out.push(format!(
                "{shown} rebaselines {quoted}, but `{owner}` has no usable exam at the integration head {at7}"
            )),
            Some(x) if !x.items.contains_key(item.as_str()) => out.push(format!(
                "{shown} rebaselines {quoted}, which `{owner}`'s exam at the integration head {at7} does not define"
            )),
            Some(x)
                if x.nightly.items.iter().any(|n| n.trim() == item)
                    || x.items
                        .get(item.as_str())
                        .is_some_and(|i| i.lease == Some(caster_contracts::proof::ExamLease::Quiet)) =>
            {
                out.push(format!(
                    "{shown} rebaselines {quoted}, a quiet item, which runs only at night on the integration head, \
                     never in a slice's proof"
                ))
            }
            Some(_) => {}
        }
    }
    out
}

/// An ID quoted for a message: at most 40 characters, on one line.
fn quote_id(id: &str) -> String {
    let flat: String = id.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s: String = flat.chars().take(40).collect();
    if flat.chars().count() > 40 {
        s.push_str("...");
    }
    format!("`{s}`")
}

/// The `slices` step (E3): the slices of `@ops/engine/plan.json` added to the plan with `slice new --commit`, one by
/// one, in order, after the file's slices checked again ([`check_plan`]: the file may have changed since the plan
/// step wrote it), so a file that does not check adds nothing. A slice already planned as this very entry is
/// skipped, so a plan added in part resumes where it stopped; one planned as another slice fails the step. The file
/// goes once every slice is in; on a failure it stays, and the next tick runs this step again. A request's plan
/// whose quote waits for the owner's go (specialists §5.1) adds nothing: `HOLD_ACTIVE`, whatever the tick read. The
/// plan of a request the owner cancelled is dropped, nothing added ([`drop_cancelled`]); `slice new` refuses each
/// of its slices too, under the ops-dir lock, should the cancel land while this step adds them.
pub fn slices(reg: &Registry, ctx: &Ctx) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let path = caster_state::engine::plan_path(&p.ops_dir);
    let Some(plan) = caster_state::engine::read_plan(&p.ops_dir) else {
        return Ok("no plan waits to be added".into());
    };
    let mut kinds = caster_io::ledger::Filter::default();
    kinds.kinds = caster_state::engine::QUOTE_KINDS
        .iter()
        .map(|k| k.to_string())
        .collect();
    let events = caster_io::ledger::Ledger::open(&p.ops_dir)?.read(&kinds)?;
    let quote = quote_of(p, &events, &plan);
    if let Some(q) = quote.as_ref().filter(|q| q.cancelled) {
        return drop_cancelled(ctx, &plan.step, &q.request);
    }
    if let Some(q) = quote.filter(|q| q.held) {
        return Err(CasterError::new(
            ErrorCode::HoldActive,
            format!("no slice is added: {}", q.waits()),
        ));
    }
    let checked = check_plan(reg, ctx, &plan.slices).map_err(|problems| {
        CasterError::new(
            ErrorCode::Usage,
            format!(
                "the plan of {} in {} does not check, so no slice is added: {}. Fix what it names, or remove the \
                 file to drop the plan (a request it served is asked again with `caster request`)",
                plan.step,
                fwd(&path),
                problems.join("; ")
            ),
        )
    })?;
    let mut added: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for e in &checked {
        let planned = planned(ctx)?;
        if let Some(s) = planned.iter().find(|s| s.id.trim() == e.id) {
            if same_entry(s, e) {
                skipped.push(e.id.clone());
                continue;
            }
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!(
                    "{} is planned already as another slice; the plan of {} stops here",
                    e.id, plan.step
                ),
            ));
        }
        let input = slice_new_input(e, true);
        let added_one = reg.run_json(ctx, "slice.new", input);
        // A cancel that landed after this step read the quote: `slice new` refused its slice under the ops-dir
        // lock, and the step ends as the drop of a cancelled plan, not as a failure.
        if added_one.is_err()
            && added.is_empty()
            && let Some(q) = quote_now(ctx, &plan).filter(|q| q.cancelled)
        {
            return drop_cancelled(ctx, &plan.step, &q.request);
        }
        added_one.map_err(|err| {
            let mut err = err;
            err.message = format!(
                "slice new {}: {}{}",
                e.id,
                err.message,
                if added.is_empty() {
                    String::new()
                } else {
                    format!(" (added before it: {}; the next tick adds the rest)", added.join(", "))
                }
            );
            err
        })?;
        added.push(e.id.clone());
    }
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot remove {}: {}", fwd(&path), e.kind()),
            ));
        }
    }
    let mut line = format!(
        "planned {}",
        if added.is_empty() {
            "nothing new".to_string()
        } else {
            added.join(", ")
        }
    );
    if !skipped.is_empty() {
        line.push_str(&format!("; already in the plan: {}", skipped.join(", ")));
    }
    Ok(line)
}

/// The quote of `plan` from `events` ([`caster_state::engine::plan_quote`]), with the project's threshold.
fn quote_of(
    p: &ProjectHandle,
    events: &[caster_contracts::ledger::LedgerLine],
    plan: &caster_contracts::engine::EnginePlan,
) -> Option<caster_state::engine::Quote> {
    caster_state::engine::plan_quote(events, plan, p.config.owner.quote_hold_over, p.config.engine.max_agents)
}

/// The quote of `plan` read from the ledger now; `None` when it cannot be read.
fn quote_now(ctx: &Ctx, plan: &caster_contracts::engine::EnginePlan) -> Option<caster_state::engine::Quote> {
    let p = ctx.project().ok()?;
    let mut kinds = caster_io::ledger::Filter::default();
    kinds.kinds = caster_state::engine::QUOTE_KINDS
        .iter()
        .map(|k| k.to_string())
        .collect();
    let events = caster_io::ledger::Ledger::open(&p.ops_dir)
        .and_then(|l| l.read(&kinds))
        .ok()?;
    quote_of(p, &events, plan)
}

/// The `slices` step's end for the plan of `step`, a request the owner cancelled (specialists §5.1): the plan file
/// removed under the ops-dir lock, when it is still that step's, and no slice added. `caster cancel` removes it
/// itself; this is the repair when its removal failed, or the file was written back.
fn drop_cancelled(ctx: &Ctx, step: &str, request: &str) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let path = caster_state::engine::plan_path(&p.ops_dir);
    let _lock = caster_io::opsfs::lock(&p.ops_dir)?;
    if caster_state::engine::read_plan(&p.ops_dir).is_some_and(|plan| plan.step == step) {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(CasterError::new(
                    ErrorCode::Io,
                    format!("cannot remove {}: {}", fwd(&path), e.kind()),
                ));
            }
        }
    }
    Ok(format!(
        "planned nothing: the owner cancelled {request}, so the plan of {step} is dropped"
    ))
}

/// A lane's worktree, made on launch ([`worktree`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaneWorktree {
    pub dir: PathBuf,
    /// `worktree <dir> on lane/<ID> at <sha7>`.
    pub line: String,
    /// Its `[lane] setup` commands, not run yet: the engine runs them as a job (SP11.b).
    pub setup: Vec<caster_flow::SetupCommand>,
}

/// A lane's worktree on launch: `git worktree add <worktrees>/<ID> -b lane/<ID> <integration>` (or the branch's
/// existing worktree, after an earlier attempt), then `lane setup --id <ID>` without its commands (`no_steps`: the
/// record, the links and the copies), which it returns for the engine to run as a job.
pub fn worktree(reg: &Registry, ctx: &Ctx, id: &str) -> Result<LaneWorktree, CasterError> {
    let p = ctx.project()?;
    let root = p.main_root.clone();
    let dir = checked_lane_dir(p, id)?;
    let branch = lane_branch(id);
    let base = p.config.git.integration_branch.trim().to_string();
    let dir_text = dir.to_string_lossy().replace('\\', "/");
    if dir.exists() {
        let on = git(ctx, &dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
        if !(on.success() && on.stdout.trim() == branch) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{dir_text} exists and is not the worktree of {branch}; move it away"),
            ));
        }
    } else {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                CasterError::new(
                    ErrorCode::Io,
                    format!("cannot create {}: {}", parent.display(), e.kind()),
                )
            })?;
        }
        let known = git(
            ctx,
            &root,
            &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
        )?;
        if known.success() {
            git_ok(ctx, &root, &["worktree", "add", &dir_text, &branch])?;
        } else {
            git_ok(ctx, &root, &["worktree", "add", "-b", &branch, &dir_text, &base])?;
        }
    }
    let head = git_ok(ctx, &dir, &["rev-parse", "HEAD"])?;
    let _: LaneSetupOutput = op(
        reg,
        ctx,
        "lane.setup",
        json!({ "dir": dir_text, "id": id, "no_steps": true }),
    )?;
    let setup = caster_flow::lane_setup_commands(ctx, &dir)?;
    Ok(LaneWorktree {
        line: format!("worktree {dir_text} on {branch} at {}", sha7(&head)),
        dir,
        setup,
    })
}

/// Whether `dir` is a checkout of its own on `branch` (its top level is `dir` itself, its HEAD the branch).
fn is_lane_checkout(ctx: &Ctx, dir: &Path, branch: &str) -> bool {
    let top = git(ctx, dir, &["rev-parse", "--show-toplevel"]);
    let head = git(ctx, dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    match (top, head) {
        (Ok(t), Ok(h)) => {
            t.success() && h.success() && same_path(Path::new(t.stdout.trim()), dir) && h.stdout.trim() == branch
        }
        _ => false,
    }
}

/// The last non-empty line of a git error.
fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("failed")
        .trim()
        .to_string()
}

/// Before a rejected lane goes to brief its slice again (engine §3.2): its branch's tip kept under
/// `refs/caster/rejected/<ID>/<sha7>` (no lane branch, so no slice reads it as its lane), so the commits the new brief
/// replaces stay reachable. "no branch to keep" when the branch is gone.
pub fn park_rejected(ctx: &Ctx, id: &str) -> Result<String, CasterError> {
    let p = ctx.project()?;
    checked_lane_dir(p, id)?;
    let root = p.main_root.clone();
    let branch = format!("refs/heads/{}^{{commit}}", lane_branch(id));
    let tip = git(ctx, &root, &["rev-parse", "--verify", "--quiet", &branch])?;
    if !tip.success() {
        return Ok("no branch to keep".into());
    }
    let sha = tip.stdout.trim().to_string();
    let name = format!("refs/caster/rejected/{id}/{}", sha7(&sha));
    git_ok(ctx, &root, &["update-ref", &name, &sha])?;
    Ok(format!("its head kept at {name}"))
}

/// After `merged`: the lane's worktree, its branch and its scratch dir (`paths.scratch` for the ID, when that
/// path names the ID inside the main checkout) removed. Only the engine's own lane dir is touched
/// ([`checked_lane_dir`]): it is deleted when `git worktree remove --force` removed the worktree and left files
/// behind, or when git refused but the dir is the checkout of `lane/<ID>`; anything else fails the step.
pub fn cleanup(ctx: &Ctx, id: &str) -> Result<String, CasterError> {
    let p = ctx.project()?;
    let root = p.main_root.clone();
    let dir = checked_lane_dir(p, id)?;
    let branch = lane_branch(id);
    let mut removed: Vec<String> = Vec::new();
    let remove_all = |dir: &Path, text: &str| {
        std::fs::remove_dir_all(dir)
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot remove {text}: {}", e.kind())))
    };
    if dir.exists() {
        let text = fwd(&dir);
        let gone = git(ctx, &root, &["worktree", "remove", "--force", &text])?;
        if gone.success() {
            if dir.exists() {
                remove_all(&dir, &text)?;
            }
        } else if is_lane_checkout(ctx, &dir, &branch) {
            remove_all(&dir, &text)?;
        } else {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!(
                    "cannot remove {text}: git worktree remove: {}; it is not the checkout of {branch}, so it stays",
                    last_line(&gone.stderr)
                ),
            ));
        }
        removed.push(text);
    }
    git_ok(ctx, &root, &["worktree", "prune"])?;
    let known = git(
        ctx,
        &root,
        &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )?;
    if known.success() {
        git_ok(ctx, &root, &["branch", "-D", &branch])?;
        removed.push(branch);
    }
    let scratch = p.config.paths.scratch.trim();
    if scratch.contains("{id}") {
        let rel = scratch.replace("{id}", id);
        let inside = Path::new(&rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        let path = root.join(&rel);
        if inside && path != root && path.is_dir() {
            std::fs::remove_dir_all(&path)
                .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot remove {rel}: {}", e.kind())))?;
            removed.push(rel);
        }
    }
    Ok(if removed.is_empty() {
        "nothing left to remove".to_string()
    } else {
        format!("removed {}", removed.join(", "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_plan_same_entry_compares_class_and_request() {
        let mut s = PlannedSlice::default();
        s.id = "G1-S1".into();
        s.title = "T".into();
        let mut e = PlanEntry::new("G1-S1", "T", vec![]);
        assert!(same_entry(&s, &e));
        e.class = "ui".into();
        assert!(!same_entry(&s, &e), "a class the planned slice lacks");
        s.class = "ui".into();
        assert!(same_entry(&s, &e));
        e.request = "R1".into();
        assert!(!same_entry(&s, &e), "a request the planned slice lacks");
        s.request = "R1".into();
        e.touches = vec!["a/**".into()];
        assert!(!same_entry(&s, &e), "touches differ");
        s.touches = vec!["a/**".into()];
        let mut route = caster_contracts::flow::SliceRoute::default();
        route.rule = "named".into();
        e.route = Some(route);
        assert!(!same_entry(&s, &e), "a route the planned slice lacks");
        s.route = e.route.clone();
        assert!(same_entry(&s, &e));
    }
}
