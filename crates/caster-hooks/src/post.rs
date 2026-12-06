//! The handlers after the fact (architecture §10.4): PostToolUse for commits, SubagentStart, SubagentStop,
//! StopFailure and PreCompact. They record what happened in the ledger and `lanes.json`; the only blocking
//! answers are the gate flag of a commit and one retry of a malformed final message.

use crate::Call;
use crate::files;
use crate::launch;
use crate::pre_tool::{caster_words, command_name};
use crate::role;
use crate::util;
use caster_contracts::config::LaneKind;
use caster_contracts::hook::{HookEvent, HookOutput};
use caster_contracts::ledger::{
    CommitEvent, CostEvent, CutEvent, Event, LaneReported, LaneStarted, ReviewRecorded, Role, Source,
};
use caster_contracts::state::LaneInfo;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::{CommitKind, Conventions};
use caster_core::ids::IdGrammar;
use caster_formats::{report, review, secrets};
use caster_policy::Shell;
use caster_policy::git::parse as parse_git;
use caster_policy::lex;
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

/// How long one git call of these handlers may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(4);
/// A HEAD committed longer ago than this was not made by the command the hook sees.
const COMMIT_WINDOW_MIN: i64 = 15;

fn source(c: &Call, event: HookEvent) -> Source {
    Source::hook(event.event_name(), c.session(), c.agent_id())
}

// ---------------------------------------------------------------------------------------------------------------
// PostToolUse: commits

/// The directories a command commits in: for each `git … commit` or `caster lane commit` segment, the directory it
/// runs in (after earlier `cd` segments and its own `-C` options).
pub(crate) fn commit_dirs(command: &str, shell: Shell, cwd: &Path) -> Vec<PathBuf> {
    let Ok(segments) = lex::split(command, shell) else {
        return Vec::new();
    };
    let mut dir = cwd.to_path_buf();
    let mut out: Vec<PathBuf> = Vec::new();
    for seg in &segments {
        let Some(first) = seg.argv.first() else { continue };
        let name = command_name(first);
        if (name == "cd" || name == "pushd" || name == "set-location") && seg.argv.len() == 2 && !seg.dynamic {
            dir = join(&dir, &seg.argv[1]);
            continue;
        }
        if name == "git" {
            let call = parse_git(&seg.argv);
            if call.subcommand.as_deref() == Some("commit") {
                let mut d = dir.clone();
                for c in call.dirs() {
                    d = join(&d, c);
                }
                push_unique(&mut out, d);
            }
            continue;
        }
        if let Some((words, cdir)) = caster_words(seg)
            && words.len() >= 2
            && words[0] == "lane"
            && words[1] == "commit"
        {
            let d = cdir.map(|x| join(&dir, x)).unwrap_or_else(|| dir.clone());
            push_unique(&mut out, d);
        }
    }
    out
}

fn join(base: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn push_unique(v: &mut Vec<PathBuf>, p: PathBuf) {
    if !v.contains(&p) {
        v.push(p);
    }
}

/// The digests a gate pass may be logged under: the verify command, or its steps joined as the hook and the gate
/// join them.
fn verify_digests(c: &Call) -> Vec<String> {
    let steps = c.project.config.gate.verify.steps();
    let mut cmds: Vec<String> = Vec::new();
    match steps.len() {
        0 => {}
        1 => cmds.push(steps[0].to_string()),
        _ => {
            cmds.push(steps.join(" && "));
            cmds.push(steps.join("\n"));
        }
    }
    let mut out: Vec<String> = cmds.iter().map(|s| caster_io::gatelog::verify_digest(s)).collect();
    out.dedup();
    out
}

/// What one `git log -1` says about HEAD.
struct Head {
    sha: String,
    tree: String,
    when: Option<chrono::DateTime<chrono::Utc>>,
    subject: String,
    trailers: Vec<(String, String)>,
}

fn read_head(c: &Call, dir: &Path) -> Option<Head> {
    let out = util::git(
        &c.ctx.env,
        dir,
        &[
            "log",
            "-1",
            "--no-color",
            "--format=%H%x1f%T%x1f%cI%x1f%s%x1f%(trailers:only=true,unfold=true)",
            "HEAD",
            "--",
        ],
        GIT_TIMEOUT,
    )
    .ok()?;
    if !out.success() {
        return None;
    }
    let text = out.stdout.trim_end_matches(['\n', '\r']);
    let parts: Vec<&str> = text.splitn(5, '\u{1f}').collect();
    if parts.len() < 4 {
        return None;
    }
    let trailers = parts
        .get(4)
        .map(|t| {
            t.lines()
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect()
        })
        .unwrap_or_default();
    Some(Head {
        sha: parts[0].trim().to_string(),
        tree: parts[1].trim().to_string(),
        when: chrono::DateTime::parse_from_rfc3339(parts[2].trim())
            .ok()
            .map(|d| d.with_timezone(&chrono::Utc)),
        subject: parts[3].to_string(),
        trailers,
    })
}

/// The PostToolUse handler for `Bash`: a commit without a gate pass for its tree is flagged (R-GIT-02), and every
/// new commit is recorded with its gate evidence.
pub(crate) fn post_commit(c: &Call) -> HookOutput {
    if c.degraded.is_some() {
        return HookOutput::default();
    }
    let ti = c.input.tool_input.as_ref();
    let Some(command) = ti.and_then(|v| v.get("command")).and_then(Value::as_str) else {
        return HookOutput::default();
    };
    let tool = c.input.tool_name.as_deref().unwrap_or("Bash");
    let shell = if tool == "PowerShell" {
        Shell::PowerShell
    } else {
        Shell::Sh
    };
    let dirs = commit_dirs(command, shell, &c.cwd);
    if dirs.is_empty() {
        return HookOutput::default();
    }
    let Some(ops) = c.ops() else {
        return HookOutput::default();
    };
    let digests = verify_digests(c);
    let conventions = Conventions::from_project(&c.project.config).ok();
    let (recent, _) = files::ledger_tail(ops);
    let now = c.now();
    let mut flags: Vec<String> = Vec::new();
    for dir in dirs {
        let Some(root) = caster_io::fsx::worktree_root(&dir) else {
            continue;
        };
        let Some(head) = read_head(c, &root) else { continue };
        let fresh = head
            .when
            .is_some_and(|w| (now - w).num_minutes().abs() <= COMMIT_WINDOW_MIN);
        let known = recent
            .iter()
            .any(|l| matches!(&l.event, Event::Commit(e) if e.sha == head.sha));
        if !fresh || known {
            continue;
        }
        let common = util::git_dir(&root).map(|g| util::common_dir(&g));
        let gate = common.as_deref().and_then(|cd| {
            digests
                .iter()
                .find_map(|d| caster_io::gatelog::find_pass(cd, &head.tree, d))
        });
        let id = conventions
            .as_ref()
            .and_then(|cv| match cv.classify(&head.subject, &head.trailers) {
                CommitKind::Lane { id } | CommitKind::Merge { id, .. } => Some(id.raw),
                CommitKind::Brief { ids } | CommitKind::Plan { ids } => ids.first().map(|i| i.raw.clone()),
                _ => None,
            });
        let mut ev = CommitEvent::default();
        ev.id = id;
        ev.sha = head.sha.clone();
        ev.tree = head.tree.clone();
        ev.branch = util::head_of(&root).0.unwrap_or_default();
        ev.gate = gate.clone();
        let r = files::lock(ops)
            .and_then(|lock| files::append(ops, &lock, now, &source(c, HookEvent::PostCommit), Event::Commit(ev)));
        files::logged(ops, now, "post-commit", c.role, r);
        if gate.is_none() && !digests.is_empty() {
            flags.push(format!(
                "commit {} skipped the gate (R-GIT-02); run `caster gate run` now; the merge re-runs it",
                util::sha7(&head.sha)
            ));
        }
    }
    if flags.is_empty() {
        return HookOutput::default();
    }
    HookOutput::block(flags.join("\n"))
}

// ---------------------------------------------------------------------------------------------------------------
// SubagentStart

/// The prompt a SubagentStart input carries, when it carries one (V11).
fn start_prompt(c: &Call) -> Option<String> {
    if let Some(p) = c.input.prompt.as_deref().filter(|p| !p.trim().is_empty()) {
        return Some(p.to_string());
    }
    ["prompt", "task_prompt", "description"]
        .iter()
        .find_map(|k| c.input.extra.get(*k).and_then(Value::as_str))
        .filter(|p| !p.trim().is_empty())
        .map(str::to_string)
}

/// The scratch dir of a slice: `paths.scratch` with `{id}`.
fn scratch(c: &Call, id: Option<&str>) -> String {
    let s = c.project.config.paths.scratch.trim();
    let s = if s.is_empty() { "build/{id}" } else { s };
    s.replace("{id}", id.unwrap_or("<ID>"))
}

/// The SubagentStart handler: lane-like agents are recorded (`lane.started` and `lanes.json`), matched to their
/// pending launch by the prompt's first line when the input carries it, or as the only pending launch of their
/// agent type; lanes and the merger get the facts of their setup.
pub(crate) fn subagent_start(c: &Call) -> HookOutput {
    let Some(agent) = c.agent_id().map(str::to_string) else {
        return HookOutput::default();
    };
    let agent_type = c.agent_type().unwrap_or("").to_string();
    let target = role::caster_agent(&agent_type);
    let mut context: Vec<String> = Vec::new();
    if c.degraded.is_some() {
        return HookOutput::default();
    }
    let ops = c.ops();
    let worktree = caster_io::fsx::worktree_root(&c.cwd);
    let (branch, head) = worktree.as_deref().map(util::head_of).unwrap_or_default();
    let prompt = start_prompt(c);
    let prompt_id = prompt.as_deref().and_then(launch::slice_of_prompt).and_then(|raw| {
        IdGrammar::from_cfg(&c.project.config.ids)
            .unwrap_or_default()
            .parse(&raw)
            .map(|i| i.raw)
    });
    let lane_branch = branch.as_deref().and_then(|b| {
        Conventions::from_project(&c.project.config)
            .and_then(|cv| cv.with_lane_branches(&c.project.config.git.lane_branch_globs))
            .ok()
            .and_then(|cv| cv.lane_kind(b))
    });
    if let Some(ops) = ops {
        let lanes = files::read_lanes(ops);
        let pending = |l: &LaneInfo| l.state == "pending" && l.agent_id.is_none();
        let matched = match &prompt_id {
            Some(id) => lanes
                .iter()
                .rposition(|l| pending(l) && l.id.as_deref() == Some(id.as_str())),
            None => {
                let same: Vec<usize> = lanes
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| pending(l) && l.agent_type.as_deref() == Some(agent_type.as_str()))
                    .filter(|(_, l)| l.session_id.as_deref().is_none_or(|s| s == c.session()))
                    .map(|(i, _)| i)
                    .collect();
                (same.len() == 1).then(|| same[0])
            }
        };
        // A caster agent of another role (a reviewer or fixer reading a lane's worktree) is never a lane.
        let lane_like = target == Some(Role::Lane)
            || (target.is_none() && (matched.is_some() || prompt_id.is_some() || lane_branch.is_some()));
        if lane_like {
            let now = c.now();
            let wt = worktree.as_deref().map(util::display);
            let kind = lane_branch.unwrap_or(LaneKind::Agent);
            let session = c.session().to_string();
            let r = files::lock(ops).and_then(|lock| {
                let ev = files::update_lanes(ops, &lock, |lanes| {
                    let i = lanes
                        .iter()
                        .rposition(|l| l.agent_id.as_deref() == Some(agent.as_str()))
                        .or_else(|| matched.filter(|&m| m < lanes.len() && pending(&lanes[m])))
                        .unwrap_or_else(|| {
                            lanes.push(files::lane(prompt_id.as_deref(), kind, "running", now));
                            lanes.len() - 1
                        });
                    let l = &mut lanes[i];
                    if l.id.is_none() {
                        l.id = prompt_id.clone();
                    }
                    l.agent_id = Some(agent.clone());
                    l.agent_type = Some(agent_type.clone())
                        .filter(|t| !t.is_empty())
                        .or(l.agent_type.take());
                    if l.session_id.is_none() && !session.is_empty() {
                        l.session_id = Some(session.clone());
                    }
                    l.worktree = wt.clone();
                    l.branch = branch.clone();
                    l.base = head.clone();
                    l.state = "running".into();
                    if l.started.is_none() {
                        l.started = Some(now);
                    }
                    let mut ev = LaneStarted::default();
                    ev.id = l.id.clone();
                    ev.agent_id = agent.clone();
                    ev.agent_type = agent_type.clone();
                    ev.worktree = wt.clone().unwrap_or_default();
                    ev.branch = branch.clone().unwrap_or_default();
                    ev.base = head.clone().unwrap_or_default();
                    ev
                })?;
                let id = ev.id.clone();
                files::append(
                    ops,
                    &lock,
                    now,
                    &source(c, HookEvent::SubagentStart),
                    Event::LaneStarted(ev),
                )?;
                Ok(id)
            });
            let recorded_id = files::logged(ops, now, "subagent-start", c.role, r).flatten();
            let id = recorded_id.as_deref();
            let setup = match id {
                Some(id) => format!("`caster lane setup --id {id}`"),
                None => "`caster lane setup --id <ID>` with the ID of the prompt's first line".into(),
            };
            context.push(format!(
                "Lane{}: its setup command is {setup}; its scratch dir is {} in its worktree.",
                id.map(|i| format!(" {i}")).unwrap_or_default(),
                scratch(c, id)
            ));
        }
    }
    if target == Some(Role::Merger) {
        let integration = util::display(&util::integration_dir(c.project));
        context.push(format!(
            "Merger: the integration worktree is {integration} on {}; its scratch dir is {}.",
            c.project.config.git.integration_branch,
            scratch(c, Some("merge"))
        ));
    }
    if context.is_empty() {
        return HookOutput::default();
    }
    HookOutput::context(HookEvent::SubagentStart, context.join("\n"))
}

// ---------------------------------------------------------------------------------------------------------------
// SubagentStop

/// An `Accepted:` line, as the lane report parser reads keys.
static ACCEPTED_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?mi)^\s*(?:[-*+]\s+)?(?:\*\*|__)?accepted(?:\*\*|__)?\s*:").expect("accepted line"));

/// The report format a malformed lane report is blocked with (R-LANE-03).
fn report_format(max: u32) -> String {
    format!(
        "End with the lane report, at most {max} `Key: value` lines:\nSlice: <ID>\nCommit: <sha or none>\nAccepted: yes|partly|no\n\
         Changed: <paths>\nNumbers: <counts>\nDeviations: <list or none>\nOpen: <list or none>\nGate: <gate line>"
    )
}

/// The SubagentStop handler.
pub(crate) fn subagent_stop(c: &Call) -> HookOutput {
    let Some(agent) = c.agent_id().map(str::to_string) else {
        return HookOutput::default();
    };
    if c.degraded.is_some() {
        return HookOutput::default();
    }
    let Some(ops) = c.ops() else {
        return HookOutput::default();
    };
    // An engine step's session, or another agent's that records no state itself (E3), records no lane report and no
    // review of its subagents: the engine applies its steps' outputs in its own process.
    if let Some(marker) = c.ctx.env.agent_writer() {
        files::log_error(
            ops,
            c.now(),
            "subagent-stop",
            c.role,
            &format!("nothing recorded: the session is an agent's ({marker})"),
        );
        return HookOutput::default();
    }
    let agent_type = c.agent_type().unwrap_or("").to_string();
    let target = role::caster_agent(&agent_type);
    let lanes = files::read_lanes(ops);
    let record = files::lane_of_agent(&lanes, &agent).cloned();
    let message = c.input.last_assistant_message.as_deref().unwrap_or("");
    let retry = !c.input.stop_hook_active;
    let mut id: Option<String> = record.as_ref().and_then(|l| l.id.clone());

    let lane_like = target == Some(Role::Lane) || (target.is_none() && record.is_some());
    if lane_like {
        let max = c.project.config.lane.report_max_lines;
        // A report must also state its acceptance in the contract's words (the check the engine holds its build and
        // fix steps to): an `Accepted:` that is not yes, partly or no (`FIX 1-4`, a synonym) would be recorded as
        // the parser's `no` or a synonym's reading, and its slice read `rejected` though its lane never said so.
        let parsed = report::parse_lane_report_stated(message, max as usize);
        let lacks = match &parsed {
            Err(_) => true,
            Ok((r, _, _)) => r.slice.trim().is_empty() || !ACCEPTED_LINE.is_match(message),
        };
        let unstated = matches!(&parsed, Ok((_, _, false)));
        let malformed = lacks || unstated;
        if malformed && retry {
            let why = match &parsed {
                Err(e) => format!("the final message is not a lane report ({e})"),
                Ok(_) if lacks => "the final message's report lacks a `Slice:` or an `Accepted:` line".to_string(),
                Ok(_) => "the report needs an `Accepted:` line whose value starts with the plain word yes, partly \
                          or no: whether the slice's acceptance holds at your commit; what you rejected goes under \
                          Deviations and what is left under Open"
                    .to_string(),
            };
            return HookOutput::block(format!("R-LANE-03: {why}. {}", report_format(max)));
        }
        if malformed {
            // The retry was spent: the lane stopped without a report. It is no longer running; recovery and the
            // owner see a building slice with no report.
            let now = c.now();
            let res = files::lock(ops).and_then(|lock| {
                files::update_lanes(ops, &lock, |lanes| {
                    if let Some(l) = lanes
                        .iter_mut()
                        .rev()
                        .find(|l| l.agent_id.as_deref() == Some(agent.as_str()))
                    {
                        l.state = "stopped".into();
                    }
                })
            });
            files::logged(ops, now, "subagent-stop", c.role, res);
            let what = if lacks {
                "a lane stopped without a parseable report"
            } else {
                "a lane stopped with a report whose `Accepted:` is not yes, partly or no; nothing recorded"
            };
            files::log_error(ops, now, "subagent-stop", c.role, what);
        } else if let Ok((r, _, _)) = parsed {
            let rid = id.clone().unwrap_or_else(|| r.slice.trim().to_string());
            id = Some(rid.clone());
            let now = c.now();
            let res = files::lock(ops).and_then(|lock| {
                let mut ev = LaneReported::default();
                ev.id = rid.clone();
                ev.agent_id = Some(agent.clone());
                ev.report = r;
                files::append(
                    ops,
                    &lock,
                    now,
                    &source(c, HookEvent::SubagentStop),
                    Event::LaneReported(ev),
                )?;
                files::update_lanes(ops, &lock, |lanes| {
                    if let Some(l) = lanes
                        .iter_mut()
                        .rev()
                        .find(|l| l.agent_id.as_deref() == Some(agent.as_str()))
                    {
                        l.state = "reported".into();
                        if l.id.is_none() {
                            l.id = Some(rid.clone());
                        }
                    }
                })
            });
            files::logged(ops, now, "subagent-stop", c.role, res);
        }
    } else if target == Some(Role::Reviewer) {
        match record_review(c, ops, &agent, message) {
            Ok(rid) => id = Some(rid),
            Err(e) if retry => {
                return HookOutput::block(format!(
                    "REVIEW_INVALID: the final message holds no valid caster.review/1 JSON ({}). End with the review \
                     as one ```json block of caster.review/1: id, sha, reviewer, lenses, verdict, confirmed, findings.",
                    util::one_line_redacted(&e.message, 300)
                ));
            }
            Err(e) => {
                files::log_error(
                    ops,
                    c.now(),
                    "subagent-stop",
                    c.role,
                    &format!("review not recorded: {}", e.code),
                );
            }
        }
    }

    record_cost(c, ops, &agent, &agent_type, target, id);
    HookOutput::default()
}

/// Records a reviewer's final message as `<ops>/reviews/<key>.json` and `review.recorded`; returns the slice ID. As
/// `review record` does, it refuses a finding that carries a source and adds the engine's findings from the proof
/// receipt for the reviewed commit (docs/design/specialists.md §5.4, `caster_io::receipts`).
fn record_review(c: &Call, ops: &Path, agent: &str, message: &str) -> Result<String, CasterError> {
    let invalid = |m: String| CasterError::new(ErrorCode::ReviewInvalid, m);
    let cfg = &c.project.config;
    let value = review::extract_json(message).ok_or_else(|| invalid("no JSON object in the final message".into()))?;
    let mut r = review::from_json(&value).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    // Only the engine records a fix of a review (`record_fix`); a reviewer's output never carries one, nor a
    // finding's source.
    r.fixed = None;
    review::refuse_sourced(&r).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    let g = IdGrammar::from_cfg(&cfg.ids).unwrap_or_default();
    let id = g
        .parse(r.id.trim())
        .ok_or_else(|| invalid(format!("`{}` is not a slice ID", caster_io::text::one_line(&r.id, 40))))?;
    // A slice that names its own lenses in the plan is reviewed with those (`[[slice]] lenses`).
    let plan_file = util::integration_dir(c.project).join(cfg.paths.plan.trim());
    let lenses = std::fs::read_to_string(plan_file)
        .ok()
        .and_then(|t| caster_formats::plan::parse(&t).ok())
        .and_then(|p| p.slice.into_iter().find(|s| s.id == id.raw))
        .map(|s| s.lenses)
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| cfg.review.lenses.clone());
    let problems = review::validate_lenses(&r, &cfg.review, &lenses);
    if !problems.is_empty() {
        return Err(invalid(format!(
            "the review does not follow [review]: {}",
            problems.join("; ")
        )));
    }
    r.id = id.raw.clone();
    let sha = r.sha.trim().to_string();
    if sha.is_empty() || sha.starts_with('-') || sha.contains(char::is_whitespace) {
        return Err(invalid("the review's sha is not a commit".into()));
    }
    let dir = caster_io::fsx::worktree_root(&c.cwd).unwrap_or_else(|| c.project.main_root.clone());
    let spec = format!("{sha}^{{commit}}");
    let out = util::git(
        &c.ctx.env,
        &dir,
        &["rev-parse", "--verify", "--quiet", &spec],
        GIT_TIMEOUT,
    )
    .map_err(|e| invalid(e.message))?;
    if !out.success() {
        return Err(invalid(format!(
            "the review's sha {} is not a commit of this repository",
            caster_io::text::one_line(&sha, 60)
        )));
    }
    r.sha = out.stdout.trim().to_string();
    let receipts = caster_io::receipts::Receipts::read(ops)?;
    review::add_proof_findings(&mut r, receipts.of(&id.raw)).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    review::render_md_checked(&r, &cfg.review).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    let json = serde_json::to_string(&r)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the review does not serialise"))?;
    secrets::guard(&json)?;
    let key = g.review_key(&id);
    let now = c.now();
    let lock = files::lock(ops)?;
    caster_io::opsfs::write_json(&files::review_path(ops, &key), &r)?;
    let mut ev = ReviewRecorded::default();
    ev.id = id.raw.clone();
    ev.key = key;
    ev.sha = r.sha.clone();
    ev.reviewer = r.reviewer.clone();
    ev.findings = u32::try_from(r.findings.len()).unwrap_or(u32::MAX);
    let mut src = source(c, HookEvent::SubagentStop);
    src.agent_id = Some(agent.to_string());
    files::append(ops, &lock, now, &src, Event::ReviewRecorded(ev))?;
    Ok(id.raw)
}

/// Records the agent's cost from its transcript (the injected parser). Best effort.
fn record_cost(c: &Call, ops: &Path, agent: &str, agent_type: &str, target: Option<Role>, id: Option<String>) {
    let Some(path) = c
        .input
        .agent_transcript_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        return;
    };
    let now = c.now();
    let cost = match (c.deps.cost)(Path::new(path)) {
        Ok(cost) => cost,
        Err(e) => {
            files::log_error(
                ops,
                now,
                "subagent-stop",
                c.role,
                &format!("the cost could not be read: {}", e.code),
            );
            return;
        }
    };
    let mut ev = CostEvent::default();
    ev.id = id;
    ev.role = Some(target.unwrap_or(Role::Subagent));
    ev.agent_id = Some(agent.to_string());
    ev.agent_type = Some(agent_type.to_string()).filter(|t| !t.is_empty());
    ev.model = cost
        .by_model
        .iter()
        .max_by_key(|m| m.usage.output + m.usage.input)
        .map(|m| m.model.clone());
    ev.usage = cost.usage;
    ev.cost_eq = cost.cost_eq;
    let r = files::lock(ops)
        .and_then(|lock| files::append(ops, &lock, now, &source(c, HookEvent::SubagentStop), Event::Cost(ev)));
    files::logged(ops, now, "subagent-stop", c.role, r);
}

// ---------------------------------------------------------------------------------------------------------------
// StopFailure and PreCompact

/// The fixed class of a stop error: never its text, which may carry a payload.
pub(crate) fn error_class(c: &Call) -> &'static str {
    let mut text = String::new();
    if let Some(e) = &c.input.error {
        text.push_str(&e.to_string());
    }
    for k in ["error_type", "error", "reason", "stop_reason"] {
        if let Some(v) = c.input.extra.get(k) {
            text.push(' ');
            text.push_str(&v.to_string());
        }
    }
    let t = text.to_ascii_lowercase();
    if t.contains("rate_limit") || t.contains("rate limit") || t.contains("429") {
        "rate_limit"
    } else if t.contains("usage") || t.contains("quota") || t.contains("limit reached") {
        "usage_limit"
    } else if t.contains("overload") || t.contains("529") {
        "overloaded"
    } else if t.contains("auth") || t.contains("401") || t.contains("403") || t.contains("credential") {
        "auth"
    } else if t.contains("billing") || t.contains("credit") {
        "billing"
    } else if t.contains("context") || t.contains("too long") || t.contains("max_tokens") {
        "context_limit"
    } else if t.contains("timeout") || t.contains("timed out") || t.contains("network") || t.contains("connect") {
        "network"
    } else if t.trim().is_empty() {
        "unknown"
    } else {
        "other"
    }
}

/// The StopFailure handler: a `cut` with the error class and the lanes that were running (the recovery anchor).
pub(crate) fn stop_failure(c: &Call) -> HookOutput {
    let Some(ops) = c.ops() else {
        return HookOutput::default();
    };
    let now = c.now();
    let class = error_class(c);
    let session = c.session().to_string();
    let agent = c.agent_id().map(str::to_string);
    let r = files::lock(ops).and_then(|lock| {
        let cut_lanes = files::update_lanes(ops, &lock, |lanes| {
            let mut ids = Vec::new();
            for l in lanes.iter_mut() {
                let running = matches!(l.state.as_str(), "running" | "stalled");
                let ours = match &agent {
                    Some(a) => l.agent_id.as_deref() == Some(a.as_str()),
                    None => l.session_id.as_deref().is_none_or(|s| s == session),
                };
                if running && ours {
                    l.state = "cut".into();
                    ids.push(l.id.clone().or_else(|| l.agent_id.clone()).unwrap_or_default());
                }
            }
            ids.retain(|i| !i.is_empty());
            ids
        })?;
        let mut ev = CutEvent::default();
        ev.error = class.to_string();
        ev.session_id = Some(session.clone()).filter(|s| !s.is_empty());
        ev.lanes = cut_lanes;
        files::append(ops, &lock, now, &source(c, HookEvent::StopFailure), Event::Cut(ev))
    });
    files::logged(ops, now, "stop-failure", c.role, r);
    HookOutput::default()
}

/// The PreCompact handler: refreshes `snapshot.json` through the injected `card` function.
pub(crate) fn pre_compact(c: &Call) -> HookOutput {
    if c.degraded.is_some() {
        return HookOutput::default();
    }
    if let Err(e) = (c.deps.card)(c.ctx)
        && let Some(ops) = c.ops()
    {
        files::log_error(
            ops,
            c.now(),
            "pre-compact",
            c.role,
            &format!("the card failed: {}", e.code),
        );
    }
    HookOutput::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_dirs_follow_cd_and_dash_c() {
        let cwd = Path::new("/r");
        let d = |cmd: &str| commit_dirs(cmd, Shell::Sh, cwd);
        assert_eq!(d("git commit -m x"), vec![PathBuf::from("/r")]);
        assert_eq!(
            d("git -C wt -c core.hooksPath=/h commit -m x"),
            vec![PathBuf::from("/r/wt")]
        );
        assert_eq!(d("cd /w && git add . && git commit -m x"), vec![PathBuf::from("/w")]);
        assert_eq!(d("caster lane commit G1 -m x"), vec![PathBuf::from("/r")]);
        assert!(d("git status && echo commit").is_empty());
        assert!(d("git log --grep commit").is_empty());
    }

    #[test]
    fn accepted_lines_are_found() {
        assert!(ACCEPTED_LINE.is_match("Slice: G1\n**Accepted:** yes"));
        assert!(ACCEPTED_LINE.is_match("- accepted: partly"));
        assert!(!ACCEPTED_LINE.is_match("Slice: G1\nThe work was accepted."));
    }
}
