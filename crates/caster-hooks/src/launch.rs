//! The launch checks of PreToolUse (architecture §10.4) for `Agent`/`Task` and `Workflow`, and the lane records
//! they keep in `lanes.json`.
//!
//! - **Lanes** (`caster:lane`, or a prompt whose first line is `Slice <ID>.`): the ID follows the grammar; the
//!   brief exists in the integration worktree, lints clean and is committed on the integration branch (the
//!   snapshot shows the slice at `briefed` or later); the prompt names a `Base`; no hold for the roles of
//!   `owner.hold_blocks`; the budget verdict is not `hold` (`slow` → ask). The snapshot is recomputed through the
//!   injected `card` function when it is older than `orchestrator.snapshot_max_age_min` or says the brief is not
//!   committed; a failed recompute asks. The pending launch is then recorded under its ID.
//! - **Reviewers** (`caster:reviewer`): the prompt's SHA-256 equals a packet hash of `<ops>/reviews/*.packet.json`
//!   (R-REV-03).
//! - **Workflows**: the hold and budget checks, when the workflow names a slice.
//! - Any caster agent launched on a model other than its `[roles]` model gets a fact note.

use crate::Call;
use crate::files;
use crate::pre_tool::{Answer, denial};
use crate::role;
use crate::util;
use caster_contracts::config::LaneKind;
use caster_contracts::economy::Verdict as Budget;
use caster_contracts::ledger::{Event, LaneStarted, Role, Source};
use caster_contracts::state::{HoldState, Stage, StatusSnapshot};
use caster_core::ids::IdGrammar;
use serde_json::Value;
use std::path::PathBuf;

/// A packet prompt longer than this is not repeated in a denial (R-REV-03).
const PACKET_INLINE_MAX: usize = 9000;

/// The slice ID of a lane prompt's first line, `Slice <ID>.` (the ID as written; the grammar checks it later).
pub(crate) fn slice_of_prompt(prompt: &str) -> Option<String> {
    let first = prompt.lines().map(str::trim).find(|l| !l.is_empty())?;
    let rest = first.strip_prefix("Slice ").or_else(|| first.strip_prefix("slice "))?;
    let word = rest.split_whitespace().next()?;
    let id = word.trim_end_matches(['.', ':', ',', ';']);
    (!id.is_empty()).then(|| id.to_string())
}

/// The `Base <sha>` a lane prompt names.
fn base_of_prompt(prompt: &str) -> Option<String> {
    let words: Vec<&str> = prompt.split_whitespace().collect();
    words.windows(2).find_map(|w| {
        let key = w[0].trim_end_matches(':');
        if !key.eq_ignore_ascii_case("base") {
            return None;
        }
        let v = w[1].trim_end_matches(['.', ',', ';']);
        (v.len() >= 7 && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_hexdigit())).then(|| v.to_string())
    })
}

/// The project's ID grammar; the default grammar when `[ids]` does not compile (config validation reports it).
fn grammar(c: &Call) -> IdGrammar {
    IdGrammar::from_cfg(&c.project.config.ids).unwrap_or_default()
}

/// The brief file of an ID in the integration worktree.
fn brief_path(c: &Call, id: &str) -> PathBuf {
    let dir = c.project.config.paths.briefs.trim().trim_end_matches(['/', '\\']);
    util::project_path(c.project, &format!("{dir}/{id}.md"))
}

/// The snapshot and budget the launch checks read, recomputed at most once per call.
struct Launch<'a> {
    c: &'a Call<'a>,
    snapshot: Option<StatusSnapshot>,
    /// The budget verdict and hold of a recompute, when one ran.
    fresh: Option<(Budget, HoldState)>,
    recomputed: bool,
    /// A recompute failed: the checks that needed it ask.
    failed: bool,
}

impl<'a> Launch<'a> {
    /// The checks with a fresh snapshot: recomputed when `snapshot.json` is missing or older than the limit.
    fn new(c: &'a Call<'a>) -> Self {
        let mut l = Self::cached(c);
        l.recomputed = false;
        if !l.snapshot_is_fresh() {
            l.recompute();
        }
        l
    }

    /// The checks with `snapshot.json` as it is, never recomputed (the hold check of other launches).
    fn cached(c: &'a Call<'a>) -> Self {
        Self {
            c,
            snapshot: c.ops().and_then(files::read_snapshot),
            fresh: None,
            recomputed: true,
            failed: false,
        }
    }

    fn snapshot_is_fresh(&self) -> bool {
        let Some(s) = &self.snapshot else { return false };
        let max = i64::from(self.c.project.config.orchestrator.snapshot_max_age_min.max(1));
        let age = self.c.now().signed_duration_since(s.card.at);
        s.card.at.timestamp() > 0 && age.num_minutes() < max && age.num_seconds() > -120
    }

    /// Recomputes the card through the injected function (which also refreshes `snapshot.json`), once.
    fn recompute(&mut self) {
        if self.recomputed {
            return;
        }
        self.recomputed = true;
        match (self.c.deps.card)(self.c.ctx) {
            Ok(card) => {
                self.fresh = Some((card.budget.verdict, card.hold.clone()));
                self.snapshot = self.c.ops().and_then(files::read_snapshot).or(self.snapshot.take());
            }
            Err(e) => {
                self.failed = true;
                if let Some(ops) = self.c.ops() {
                    files::log_error(
                        ops,
                        self.c.now(),
                        "pre-tool-use",
                        self.c.role,
                        &format!("the card for a launch check failed: {}", e.code),
                    );
                }
            }
        }
    }

    /// The budget verdict: the recompute's, else the fresh snapshot's; `None` when neither is known.
    fn budget(&self) -> Option<Budget> {
        if let Some((v, _)) = &self.fresh {
            return Some(*v);
        }
        self.snapshot_is_fresh()
            .then(|| self.snapshot.as_ref().map(|s| s.card.budget.verdict))
            .flatten()
    }

    /// The stage of a slice in the snapshot, when it has a row.
    fn stage(&self, id: &str) -> Option<Stage> {
        self.snapshot
            .as_ref()?
            .slices
            .iter()
            .find(|r| r.id.eq_ignore_ascii_case(id))
            .map(|r| r.stage)
    }

    /// The hold: the ledger's tail decides when it can, else the recompute, else the snapshot.
    fn hold(&self) -> HoldState {
        let Some(ops) = self.c.ops() else {
            return HoldState::default();
        };
        files::hold_from_ledger(ops)
            .or_else(|| self.fresh.as_ref().map(|(_, h)| h.clone()))
            .or_else(|| self.snapshot.as_ref().map(|s| s.card.hold.clone()))
            .unwrap_or_default()
    }

    /// HOLD_ACTIVE for a launch of `name` when the hold is active and `owner.hold_blocks` names it.
    fn hold_check(&self, name: &str) -> Answer {
        let blocks = &self.c.project.config.owner.hold_blocks;
        let named = blocks.iter().any(|b| {
            let b = b.trim();
            b.eq_ignore_ascii_case(name)
                || b.strip_prefix(role::AGENT_PREFIX)
                    .is_some_and(|r| r.eq_ignore_ascii_case(name))
        });
        if !named {
            return Answer::pass();
        }
        let h = self.hold();
        match crate::facts::hold_sentence(&h) {
            Some(sentence) => Answer::deny(denial(
                "HOLD_ACTIVE",
                &format!(
                    "{} owner.hold_blocks names {name}, so this launch waits until the owner types go",
                    sentence.trim_end_matches('.')
                ),
                None,
            )),
            None => Answer::pass(),
        }
    }

    /// BUDGET_HOLD on a `hold` verdict, an ask on `slow` or when the verdict cannot be read.
    fn budget_check(&self, what: &str) -> Answer {
        match self.budget() {
            Some(Budget::Hold) => Answer::deny(denial(
                "BUDGET_HOLD",
                &format!("the budget verdict is hold, so {what} waits for the window to reset"),
                Some("caster status --card"),
            )),
            Some(Budget::Slow) => Answer::ask(format!("The budget verdict is slow: confirm {what}.")),
            Some(_) => Answer::pass(),
            None => Answer::ask(format!(
                "The budget verdict could not be computed (the status card failed): confirm {what}."
            )),
        }
    }
}

/// The `Agent`/`Task` launch checks.
pub(crate) fn agent(c: &Call) -> Answer {
    if c.degraded.is_some() {
        return Answer::pass();
    }
    let ti = c.input.tool_input.as_ref();
    let agent_type = util::str_field(ti, &["subagent_type", "agent_type"]).unwrap_or("");
    let prompt = ti.and_then(|v| v.get("prompt")).and_then(Value::as_str).unwrap_or("");
    let model = util::str_field(ti, &["model"]);
    let target = role::caster_agent(agent_type);
    let slice = slice_of_prompt(prompt);
    let lane_like = target == Some(Role::Lane) || (target.is_none() && slice.is_some());

    let mut answer = if target == Some(Role::Reviewer) {
        reviewer(c, prompt)
    } else if lane_like {
        lane(c, agent_type, prompt, slice.as_deref())
    } else if let Some(r) = target {
        Launch::cached(c).hold_check(r.agent_name().unwrap_or(""))
    } else {
        Answer::pass()
    };
    let as_role = if lane_like { Some(Role::Lane) } else { target };
    if let Some(note) = as_role.and_then(|r| off_role_note(c, r, model)) {
        answer.notes.push(note);
    }
    answer
}

/// The `[roles]` model of a role.
fn role_model<'a>(c: &'a Call<'_>, r: Role) -> Option<&'a caster_contracts::config::RoleModel> {
    let roles = &c.project.config.roles;
    Some(match r {
        Role::Lane => &roles.lane,
        Role::Fixer => &roles.fixer,
        Role::Reviewer => &roles.reviewer,
        Role::BriefWriter => &roles.brief_writer,
        Role::Merger => &roles.merger,
        Role::Scribe => &roles.scribe,
        Role::Digest => &roles.digest,
        Role::Planner => &roles.planner,
        Role::Decider => &roles.decider,
        Role::Orchestrator => &roles.orchestrator,
        _ => return None,
    })
}

/// A fact note when a launch names a model other than the role's `[roles]` model (or its escalation).
fn off_role_note(c: &Call, r: Role, model: Option<&str>) -> Option<String> {
    let model = model?.trim();
    let rm = role_model(c, r)?;
    let expected = rm.model.trim();
    if expected.is_empty() || model.eq_ignore_ascii_case(expected) {
        return None;
    }
    if rm
        .escalate
        .as_deref()
        .is_some_and(|e| e.trim().eq_ignore_ascii_case(model))
    {
        return None;
    }
    let name = r.agent_name().unwrap_or(r.as_str());
    Some(format!(
        "Off-role model: this {name} launch names {model}; [roles] {} sets {expected}.",
        r.as_str()
    ))
}

/// R-REV-03: a reviewer is launched with the exact packet prompt `review packet` recorded.
fn reviewer(c: &Call, prompt: &str) -> Answer {
    let Some(ops) = c.ops() else { return Answer::pass() };
    let packets = files::packets(ops);
    let sha = util::sha256(prompt.as_bytes());
    let norm = |s: &str| s.replace("\r\n", "\n").trim().to_string();
    let wanted = norm(prompt);
    if packets
        .iter()
        .any(|p| p.prompt_sha256.eq_ignore_ascii_case(&sha) || (!p.prompt.is_empty() && norm(&p.prompt) == wanted))
    {
        return Answer::pass();
    }
    let g = grammar(c);
    let named: Vec<&str> = g.find_all(prompt);
    let packet = packets
        .iter()
        .rev()
        .find(|p| named.iter().any(|n| p.id.eq_ignore_ascii_case(n)));
    let id = packet
        .map(|p| p.id.clone())
        .or_else(|| named.first().map(|s| (*s).to_string()))
        .unwrap_or_else(|| "<ID>".to_string());
    match packet {
        Some(p) if !p.prompt.is_empty() && p.prompt.chars().count() < PACKET_INLINE_MAX => Answer::deny(format!(
            "R-REV-03: a reviewer is launched with the exact prompt `caster review packet {id}` recorded, and this \
             prompt differs from it. Use: this prompt, unchanged:\n{}",
            p.prompt
        )),
        _ => Answer::deny(denial(
            "R-REV-03",
            &format!(
                "a reviewer is launched with the exact prompt `caster review packet` recorded, and no recorded packet \
                 matches this prompt{}",
                if packet.is_some() {
                    ""
                } else {
                    " (none names this slice)"
                }
            ),
            Some(&format!("caster review packet {id}")),
        )),
    }
}

/// The lane launch checks, then the pending record.
fn lane(c: &Call, agent_type: &str, prompt: &str, slice: Option<&str>) -> Answer {
    let g = grammar(c);
    let Some(raw) = slice else {
        return Answer::deny(denial(
            "USAGE",
            "a lane prompt starts with `Slice <ID>.`, as `caster lane plan` writes it",
            Some("caster lane plan <ID>"),
        ));
    };
    let Some(parsed) = g.parse(raw) else {
        return Answer::deny(denial(
            "USAGE",
            &format!(
                "`{}` is not a slice ID of this project's grammar",
                caster_io::text::one_line(raw, 40)
            ),
            Some("caster lane plan <ID>"),
        ));
    };
    let id = parsed.raw.clone();
    let mut l = Launch::new(c);

    let a = l.hold_check("lane");
    if !a.is_pass() {
        return a;
    }

    let path = brief_path(c, &id);
    let rel = util::rel_display(&path, &util::integration_dir(c.project));
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Answer::deny(denial(
            "NOT_FOUND",
            &format!("{id} has no brief at {rel} in the integration worktree"),
            Some(&format!("caster brief new {id}")),
        ));
    };
    let findings = match caster_formats::brief::parse(&text) {
        Ok(b) => {
            let is_id = |s: &str| g.is_id(s);
            let mut lc = caster_formats::brief::LintCtx::new(&is_id);
            lc.file_id = Some(&id);
            caster_formats::brief::lint(&b, &c.project.config.brief, &lc)
                .into_iter()
                .map(|f| format!("{} {}", f.rule, f.message))
                .collect::<Vec<_>>()
        }
        Err(e) => vec![e.to_string()],
    };
    if !findings.is_empty() {
        let shown: Vec<String> = findings
            .iter()
            .take(3)
            .map(|f| caster_io::text::one_line(f, 120))
            .collect();
        return Answer::deny(denial(
            "BRIEF_LINT",
            &format!(
                "the brief of {id} does not lint clean ({}{})",
                shown.join("; "),
                if findings.len() > 3 {
                    format!("; +{} more", findings.len() - 3)
                } else {
                    String::new()
                }
            ),
            Some(&format!("caster brief lint {id}")),
        ));
    }

    if l.stage(&id).is_none_or(|s| s < Stage::Briefed) {
        l.recompute();
    }
    match l.stage(&id) {
        Some(s) if s >= Stage::Briefed => {}
        _ if l.failed => {
            return Answer::ask(format!(
                "Whether the brief of {id} is committed could not be read (the status card failed): confirm the launch."
            ));
        }
        _ => {
            return Answer::deny(denial(
                "BRIEF_UNCOMMITTED",
                &format!("the brief of {id} is not committed on the integration branch"),
                Some(&format!("caster brief commit {id}")),
            ));
        }
    }

    if base_of_prompt(prompt).is_none() {
        let (_, head) = util::head_of(&util::integration_dir(c.project));
        let base = head
            .as_deref()
            .map(|h| format!(" (the integration head is {})", util::sha7(h)))
            .unwrap_or_default();
        return Answer::deny(denial(
            "USAGE",
            &format!(
                "the lane prompt of {id} names no `Base <sha>`{base}; `caster lane plan {id}` prints the exact prompt"
            ),
            Some(&format!("caster lane plan {id}")),
        ));
    }

    let budget = l.budget_check(&format!("the launch of {id}"));
    if budget
        .decision
        .as_ref()
        .is_some_and(|(d, _)| *d == caster_contracts::hook::PermissionDecision::Deny)
    {
        return budget;
    }
    register_pending(c, &id, agent_type);
    budget
}

/// Records the pending launch of `id` in `lanes.json`, until SubagentStart or `caster lane setup --id` completes it.
fn register_pending(c: &Call, id: &str, agent_type: &str) {
    let Some(ops) = c.ops() else { return };
    let now = c.now();
    let session = c.session().to_string();
    let r = files::lock(ops).and_then(|lock| {
        files::update_lanes(ops, &lock, |lanes| {
            lanes.retain(|l| !(l.state == "pending" && l.id.as_deref() == Some(id)));
            let mut l = files::lane(Some(id), LaneKind::Agent, "pending", now);
            l.agent_type = (!agent_type.is_empty()).then(|| agent_type.to_string());
            l.session_id = (!session.is_empty()).then_some(session);
            lanes.push(l);
        })
    });
    files::logged(ops, now, "pre-tool-use", c.role, r);
}

/// The `Workflow` checks: hold and budget, for every slice the workflow names.
pub(crate) fn workflow(c: &Call) -> Answer {
    if c.degraded.is_some() {
        return Answer::pass();
    }
    let Some(ti) = c.input.tool_input.as_ref() else {
        return Answer::pass();
    };
    let text = serde_json::to_string(ti).unwrap_or_default();
    let g = grammar(c);
    let snapshot = c.ops().and_then(files::read_snapshot);
    let mut ids: Vec<String> = Vec::new();
    for found in g.find_all(&text) {
        let known = snapshot
            .as_ref()
            .is_some_and(|s| s.slices.iter().any(|r| r.id.eq_ignore_ascii_case(found)))
            || brief_path(c, found).is_file();
        if known && !ids.iter().any(|i| i.eq_ignore_ascii_case(found)) {
            ids.push(found.to_string());
        }
    }
    if ids.is_empty() {
        return Answer::pass();
    }
    let l = Launch::new(c);
    let a = l.hold_check("lane");
    if !a.is_pass() {
        return a;
    }
    let what = format!("the workflow for {}", ids.join(", "));
    l.budget_check(&what)
}

/// Completes the lane record of `agent` with the ID its `caster lane setup --id <ID>` names: the pending launch of
/// that ID (or the agent's own record) becomes a running lane with the worktree, branch and base of the command's
/// directory, and `lane.started` is recorded with the ID when the record did not carry it yet.
pub(crate) fn complete_lane_setup(c: &Call, agent: &str, id: &str) {
    let Some(ops) = c.ops() else { return };
    let g = grammar(c);
    let Some(parsed) = g.parse(id) else { return };
    let id = parsed.raw;
    let now = c.now();
    let worktree = caster_io::fsx::worktree_root(&c.cwd);
    let (branch, head) = worktree.as_deref().map(util::head_of).unwrap_or_default();
    let agent_type = c.agent_type().unwrap_or("").to_string();
    let session = c.session().to_string();
    let wt_text = worktree.as_deref().map(util::display);
    let r = files::lock(ops).and_then(|lock| {
        let started = files::update_lanes(ops, &lock, |lanes| {
            let pos = lanes
                .iter()
                .rposition(|l| l.agent_id.as_deref() == Some(agent))
                .or_else(|| {
                    lanes
                        .iter()
                        .rposition(|l| l.state == "pending" && l.id.as_deref() == Some(id.as_str()))
                });
            let had_id =
                pos.is_some_and(|i| lanes[i].id.as_deref() == Some(id.as_str()) && lanes[i].agent_id.is_some());
            let i = match pos {
                Some(i) => i,
                None => {
                    lanes.push(files::lane(Some(&id), LaneKind::Agent, "running", now));
                    lanes.len() - 1
                }
            };
            let l = &mut lanes[i];
            l.id = Some(id.clone());
            l.agent_id = Some(agent.to_string());
            if l.agent_type.is_none() && !agent_type.is_empty() {
                l.agent_type = Some(agent_type.clone());
            }
            if l.session_id.is_none() && !session.is_empty() {
                l.session_id = Some(session.clone());
            }
            if wt_text.is_some() {
                l.worktree = wt_text.clone();
                l.branch = branch.clone();
                l.base = head.clone();
            }
            if l.state == "pending" || l.state.is_empty() {
                l.state = "running".into();
            }
            if l.started.is_none() {
                l.started = Some(now);
            }
            (!had_id).then(|| {
                let mut ev = LaneStarted::default();
                ev.id = Some(id.clone());
                ev.agent_id = agent.to_string();
                ev.agent_type = l.agent_type.clone().unwrap_or_default();
                ev.worktree = l.worktree.clone().unwrap_or_default();
                ev.branch = l.branch.clone().unwrap_or_default();
                ev.base = l.base.clone().unwrap_or_default();
                ev
            })
        })?;
        if let Some(ev) = started {
            let src = Source::hook("PreToolUse", c.session(), Some(agent));
            files::append(ops, &lock, now, &src, Event::LaneStarted(ev))?;
        }
        Ok(())
    });
    files::logged(ops, now, "pre-tool-use", c.role, r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_prompts_name_their_slice_and_base() {
        let p = "Slice G1-S2. Brief docs/process/briefs/G1-S2.md (sha 3f2a91c0). Base 4be1c07. Picks: none.";
        assert_eq!(slice_of_prompt(p).as_deref(), Some("G1-S2"));
        assert_eq!(base_of_prompt(p).as_deref(), Some("4be1c07"));
        assert_eq!(slice_of_prompt("\n  Slice D1.\nmore").as_deref(), Some("D1"));
        assert_eq!(slice_of_prompt("Build the slice G1-S2."), None);
        assert_eq!(base_of_prompt("Slice G1. Base: main."), None);
        assert_eq!(base_of_prompt("Slice G1. base: 4be1c07aa"), Some("4be1c07aa".into()));
    }
}
