//! Shared test support for the hook handlers: a fixture repository with a bare origin, a lane worktree, an ops dir
//! and a Claude home beside it, a context built the way the `caster` lib builds a hook's (the trusted config of
//! architecture §4.3), a small registry of fake ops for the MCP gating and the reviewer allowlist, and helpers for
//! hook inputs and answers. Every git spawn runs under the fixture's hermetic environment (build plan §1.6), and
//! no test touches the process environment: the handlers read only the `EnvFacts` built here.

#![allow(dead_code)]

use caster_contracts::config::{LaneKind, ProjectConfig};
use caster_contracts::flow::ReviewPacket;
use caster_contracts::hook::{HookEvent, HookInput, HookOutput, PermissionDecision};
use caster_contracts::input::{
    AskAddInput, EvidenceFileInput, HoldInput, NextInput, ProofShowInput, QueueNoteInput, SliceShowInput,
    SpecialistListInput, SpecialistShowInput, StatusInput,
};
use caster_contracts::ledger::{LedgerLine, Role, RoleVia};
use caster_contracts::measure::AgentCost;
use caster_contracts::state::{LaneInfo, LaneList, SliceRow, Stage, StatusCard, StatusSnapshot};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, Trusted};
use caster_hooks::HookDeps;
use caster_hooks::files::SessionsFile;
use caster_io::ledger::{Filter, Ledger};
use caster_io::opsfs;
use caster_op::fakes;
use caster_op::{ConfigSource, Ctx, Effect, EnvFacts, Family, McpFamily, McpMeta, Op, ProjectHandle, Registry};
use caster_op::{RenderOpts, RenderText};
use caster_testkit::FixtureRepo;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The slice every world briefs and runs a lane for.
pub const ID: &str = "G1-S1";
/// The registered orchestrator's session.
pub const ORCH: &str = "orch-1";
/// An interactive session nobody registered.
pub const INTERACTIVE: &str = "int-1";
/// The lane subagent's agent ID.
pub const LANE_AGENT: &str = "a3f9c2e1b07d44a51";
/// A workflow agent recorded in `lanes.json`.
pub const WF_AGENT: &str = "wf7c1d2e3f4a5b6c7";
/// The verify command of the fixture config.
pub const VERIFY: &str = "echo verify";

/// The fixture `caster.toml`: the defaults plus a project rule and an owner gate.
pub fn config(extra: &str) -> String {
    format!(
        "schema = 1\n\n[project]\nid = \"fixture\"\n\n[gate]\nverify = \"{VERIFY}\"\n\n\
         [[policy.deny_bash]]\npattern = '^\\./scripts/load-test\\b'\nunless = '--quick'\n\
         reason = \"Load tests run only in a quiet window\"\n\n\
         [[owner_gates]]\nname = \"release-1\"\ncovers = [\"G1-*\"]\n\n{extra}\n"
    )
}

/// What the injected `card` function does.
#[derive(Debug, Clone)]
pub enum CardMode {
    /// Writes `snapshot.json` with this snapshot (its card at the clock's time) and returns the card.
    Ok(Box<StatusSnapshot>),
    Fail,
    Panic,
}

/// A fixture repository with a lane worktree for [`ID`], an ops dir, a Claude home and a registered orchestrator.
pub struct World {
    pub repo: FixtureRepo,
    pub lane: PathBuf,
    pub ops: PathBuf,
    pub claude_home: PathBuf,
    pub registry: Registry,
    pub card: Mutex<CardMode>,
    /// How many times the injected `card` function ran.
    pub card_calls: Mutex<u32>,
}

impl World {
    /// The default world: the fixture config, a committed brief for [`ID`], a lane worktree on
    /// `worktree-agent-g1-s1`, a fresh snapshot showing [`ID`] briefed, and [`ORCH`] registered.
    pub fn new() -> Self {
        Self::with_config(&config(""))
    }

    pub fn with_config(toml: &str) -> Self {
        let repo = FixtureRepo::new("main").config(toml).brief(ID);
        Self::from_repo(repo)
    }

    pub fn from_repo(repo: FixtureRepo) -> Self {
        let scratch = repo.scratch().to_path_buf();
        let lane = scratch.join("wt-g1-s1");
        let lane_s = lane.to_string_lossy().into_owned();
        repo.git(&["worktree", "add", "-q", "-b", "worktree-agent-g1-s1", &lane_s, "main"]);
        // `<ops.root>/<project.id>/`, as the `caster` lib places it.
        let ops = scratch.join("ops").join("fixture");
        let claude_home = scratch.join("claude-home");
        std::fs::create_dir_all(&ops).unwrap();
        std::fs::create_dir_all(&claude_home).unwrap();
        let w = Self {
            repo,
            lane,
            ops,
            claude_home,
            registry: registry(),
            card: Mutex::new(CardMode::Ok(Box::new(snapshot(&[(ID, Stage::Briefed)])))),
            card_calls: Mutex::new(0),
        };
        w.write_snapshot(&snapshot(&[(ID, Stage::Briefed)]));
        let mut sessions = SessionsFile::default();
        sessions.register_orchestrator(ORCH, RoleVia::UpToken, fakes::epoch());
        opsfs::write_json(&w.ops.join("sessions.json"), &sessions).unwrap();
        w
    }

    pub fn root(&self) -> &Path {
        self.repo.root()
    }

    pub fn scratch(&self) -> &Path {
        self.repo.scratch()
    }

    /// The fixture's hermetic git variables (which also make the scratch dir `HOME`), plus `extra`.
    pub fn env(&self, extra: &[(&str, &str)]) -> EnvFacts {
        let mut vars: BTreeMap<String, String> = self
            .repo
            .git_env()
            .vars()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        for (k, v) in extra {
            vars.insert((*k).to_string(), (*v).to_string());
        }
        EnvFacts::from_vars(vars, false, false)
    }

    /// A hook context at `cwd`, built as `caster::hook_context` builds it: the trusted config of the main root,
    /// or built-in defaults and the load error for a known project whose config is missing or invalid.
    pub fn ctx_at(&self, cwd: &Path, extra: &[(&str, &str)]) -> Ctx {
        let mut ctx = fakes::ctx(cwd);
        ctx.env = self.env(extra);
        ctx.claude_home = Some(self.claude_home.clone());
        match Project::discover_trusted(cwd).expect("discovery never fails") {
            Trusted::Project(p) => {
                ctx.project = Some(ProjectHandle::new(
                    p.cfg,
                    ConfigSource::MainRoot,
                    p.root,
                    p.main_root,
                    self.ops.clone(),
                ));
            }
            Trusted::KnownInvalid { main_root, error } => {
                let mut cfg = ProjectConfig::default();
                cfg.project.id = "fixture".into();
                ctx.project = Some(ProjectHandle::new(
                    cfg,
                    ConfigSource::Defaults,
                    main_root.clone(),
                    main_root,
                    self.ops.clone(),
                ));
                ctx.project_error = Some(error);
            }
            Trusted::NotAProject => {}
        }
        ctx
    }

    pub fn ctx(&self) -> Ctx {
        self.ctx_at(self.root(), &[])
    }

    pub fn set_card(&self, mode: CardMode) {
        *self.card.lock().unwrap() = mode;
    }

    pub fn card_calls(&self) -> u32 {
        *self.card_calls.lock().unwrap()
    }

    /// Runs one handler with the injected card and cost functions.
    pub fn run_with(&self, event: HookEvent, ctx: &Ctx, input: HookInput) -> HookOutput {
        let card = |c: &Ctx| -> Result<StatusCard, CasterError> {
            *self.card_calls.lock().unwrap() += 1;
            let mode = self.card.lock().unwrap().clone();
            match mode {
                CardMode::Ok(s) => {
                    let mut s = *s;
                    s.card.at = c.now();
                    self.write_snapshot(&s);
                    Ok(s.card)
                }
                CardMode::Fail => Err(CasterError::new(ErrorCode::GitFailed, "the card failed")),
                CardMode::Panic => panic!("injected card panic"),
            }
        };
        let cost = |p: &Path| -> Result<AgentCost, CasterError> {
            let mut c = AgentCost::default();
            c.path = p.to_string_lossy().into_owned();
            c.messages = 3;
            c.usage.input = 1200;
            c.usage.output = 300;
            c.cost_eq = 2700.0;
            Ok(c)
        };
        let deps = HookDeps::new(ctx, &self.registry, &card, &cost);
        caster_hooks::handle(event, input, &deps)
    }

    /// Runs one handler for `who`, in a context at `who`'s directory with `who`'s environment.
    pub fn run(&self, event: HookEvent, who: &Who, fields: Value) -> HookOutput {
        let ctx = self.ctx_at(&who.cwd, &who.env_refs());
        self.run_with(event, &ctx, who.input(event, fields))
    }

    /// PreToolUse of `tool` with `tool_input` for `who`.
    pub fn pre(&self, who: &Who, tool: &str, tool_input: Value) -> HookOutput {
        self.run(
            HookEvent::PreToolUse,
            who,
            json!({"tool_name": tool, "tool_input": tool_input}),
        )
    }

    /// PreToolUse of a Bash command for `who`.
    pub fn bash(&self, who: &Who, command: &str) -> HookOutput {
        self.pre(who, "Bash", json!({"command": command}))
    }

    // ----- people -----

    pub fn orchestrator(&self) -> Who {
        Who::session(ORCH, self.root())
    }

    pub fn interactive(&self) -> Who {
        Who::session(INTERACTIVE, self.root())
    }

    pub fn lane_agent(&self) -> Who {
        Who::agent(LANE_AGENT, "caster:lane", &self.lane)
    }

    /// A caster agent of type `caster:<name>` working in `cwd`.
    pub fn agent(&self, name: &str, cwd: &Path) -> Who {
        Who::agent(&format!("a-{name}-0001"), &format!("caster:{name}"), cwd)
    }

    // ----- files -----

    pub fn write_snapshot(&self, s: &StatusSnapshot) {
        opsfs::write_json(&self.ops.join("snapshot.json"), s).unwrap();
    }

    pub fn write_lanes(&self, lanes: Vec<LaneInfo>) {
        let mut list = LaneList::default();
        list.lanes = lanes;
        opsfs::write_json(&self.ops.join("lanes.json"), &list).unwrap();
    }

    pub fn lanes(&self) -> Vec<LaneInfo> {
        caster_hooks::files::read_lanes(&self.ops)
    }

    pub fn sessions(&self) -> SessionsFile {
        caster_hooks::files::read_sessions(&self.ops)
    }

    /// Records the default lanes: the Agent lane of [`ID`] and a workflow lane.
    pub fn record_lanes(&self) {
        self.write_lanes(vec![
            lane(Some(ID), LaneKind::Agent, Some(LANE_AGENT), "running"),
            lane(Some("G1-S2"), LaneKind::Workflow, Some(WF_AGENT), "running"),
        ]);
    }

    /// Records a review packet for `id` whose prompt is `prompt`.
    pub fn record_packet(&self, id: &str, prompt: &str) {
        let mut p = ReviewPacket::default();
        p.id = id.to_string();
        p.sha = self.repo.head();
        p.prompt = prompt.to_string();
        p.prompt_sha256 = caster_io::fsx::sha256_hex(prompt.as_bytes());
        let key = id.to_lowercase();
        opsfs::write_json(&self.ops.join("reviews").join(format!("{key}.packet.json")), &p).unwrap();
    }

    pub fn ledger(&self) -> Vec<LedgerLine> {
        Ledger::open(&self.ops).unwrap().read(&Filter::default()).unwrap()
    }

    pub fn kinds(&self) -> Vec<&'static str> {
        self.ledger().iter().map(|l| l.event.kind()).collect()
    }

    pub fn hooks_log(&self) -> String {
        std::fs::read_to_string(self.ops.join("hooks.log")).unwrap_or_default()
    }

    /// A path in the main checkout, with forward slashes (as tool inputs carry them).
    pub fn at_root(&self, rel: &str) -> String {
        slash(&self.root().join(rel))
    }

    /// A path in the lane worktree, with forward slashes.
    pub fn at_lane(&self, rel: &str) -> String {
        slash(&self.lane.join(rel))
    }
}

/// A path with forward slashes.
pub fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A lane record.
pub fn lane(id: Option<&str>, kind: LaneKind, agent: Option<&str>, state: &str) -> LaneInfo {
    let mut l = LaneInfo::default();
    l.id = id.map(str::to_string);
    l.kind = kind;
    l.agent_id = agent.map(str::to_string);
    l.state = state.to_string();
    l.started = Some(fakes::epoch());
    l
}

/// A fresh snapshot whose slices are at the given stages, with a `go` budget.
pub fn snapshot(rows: &[(&str, Stage)]) -> StatusSnapshot {
    let mut s = StatusSnapshot::default();
    s.card.project = "fixture".into();
    s.card.at = fakes::epoch();
    s.card.integration.branch = "main".into();
    s.card.integration.head = "4be1c07".into();
    for (id, stage) in rows {
        let mut r = SliceRow::default();
        r.id = (*id).to_string();
        r.stage = *stage;
        s.slices.push(r);
    }
    s
}

/// Who calls a hook: the session, the agent (for subagents), the directory and the environment.
#[derive(Debug, Clone)]
pub struct Who {
    pub session: String,
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Who {
    pub fn session(id: &str, cwd: &Path) -> Self {
        Self {
            session: id.to_string(),
            agent_id: None,
            agent_type: None,
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
        }
    }

    pub fn agent(agent_id: &str, agent_type: &str, cwd: &Path) -> Self {
        Self {
            session: ORCH.to_string(),
            agent_id: Some(agent_id.to_string()),
            agent_type: Some(agent_type.to_string()),
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
        }
    }

    pub fn with_env(mut self, k: &str, v: &str) -> Self {
        self.env.push((k.to_string(), v.to_string()));
        self
    }

    pub fn env_refs(&self) -> Vec<(&str, &str)> {
        self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    /// The hook input of `event` for this caller, with `fields` merged in.
    pub fn input(&self, event: HookEvent, fields: Value) -> HookInput {
        let mut v = json!({
            "session_id": self.session,
            "transcript_path": "/tmp/transcript.jsonl",
            "cwd": slash(&self.cwd),
            "hook_event_name": event.event_name(),
        });
        if let Some(a) = &self.agent_id {
            v["agent_id"] = json!(a);
        }
        if let Some(t) = &self.agent_type {
            v["agent_type"] = json!(t);
        }
        if let (Some(obj), Some(extra)) = (v.as_object_mut(), fields.as_object()) {
            for (k, val) in extra {
                obj.insert(k.clone(), val.clone());
            }
        }
        serde_json::from_value(v).expect("a hook input")
    }
}

// ----- answers -----

/// The permission decision of a PreToolUse answer, if any.
pub fn decision(out: &HookOutput) -> Option<PermissionDecision> {
    out.hook_specific_output.as_ref().and_then(|h| h.permission_decision)
}

/// The permission decision's reason, or "".
pub fn reason(out: &HookOutput) -> String {
    out.hook_specific_output
        .as_ref()
        .and_then(|h| h.permission_decision_reason.clone())
        .unwrap_or_default()
}

/// The `additionalContext`, or "".
pub fn context(out: &HookOutput) -> String {
    out.hook_specific_output
        .as_ref()
        .and_then(|h| h.additional_context.clone())
        .unwrap_or_default()
}

/// Asserts a deny whose reason starts with `rule:`; returns the reason.
#[track_caller]
pub fn assert_denied(out: &HookOutput, rule: &str) -> String {
    let r = reason(out);
    assert_eq!(
        decision(out),
        Some(PermissionDecision::Deny),
        "expected a deny by {rule}, got {out:?}"
    );
    assert!(r.starts_with(&format!("{rule}:")), "expected {rule}, got {r:?}");
    assert!(
        out.hook_specific_output
            .as_ref()
            .is_some_and(|h| h.hook_event_name == "PreToolUse"),
        "{out:?}"
    );
    r
}

/// Asserts an ask whose reason names `rule`.
#[track_caller]
pub fn assert_asked(out: &HookOutput, rule: &str) -> String {
    let r = reason(out);
    assert_eq!(
        decision(out),
        Some(PermissionDecision::Ask),
        "expected an ask by {rule}, got {out:?}"
    );
    assert!(r.contains(rule), "expected {rule}, got {r:?}");
    r
}

/// Asserts that a PreToolUse answer makes no decision (the tool call goes on to the user's own permissions).
#[track_caller]
pub fn assert_passed(out: &HookOutput) {
    assert_eq!(decision(out), None, "expected no decision, got {out:?}");
    assert!(out.decision.is_none(), "{out:?}");
}

// ----- a registry of fake ops -----

caster_op::declare_output!(
    /// The fake ops' output.
    pub Out
);

impl RenderText for Out<Value> {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        out.push_str(&self.0.to_string());
    }
}

macro_rules! fake_op {
    ($ty:ident, $name:literal, [$($cli:literal),+], $effect:expr, $mcp:expr, $input:ty) => {
        pub struct $ty;
        impl Op for $ty {
            const NAME: &'static str = $name;
            const CLI: &'static [&'static str] = &[$($cli),+];
            const FAMILY: Family = Family::State;
            const EFFECT: Effect = $effect;
            const ABOUT: &'static str = "a fake op";
            const DATA_CONTRACT: &'static str = concat!("caster.", $name, "/1");
            const MCP: Option<McpMeta> = $mcp;
            type Input = $input;
            type Output = Out<Value>;
            fn run(_ctx: &Ctx, _input: Self::Input) -> Result<Self::Output, CasterError> {
                Ok(Value::Null.into())
            }
        }
    };
}

fake_op!(
    StatusOp,
    "status",
    ["status"],
    Effect::Read,
    Some(McpMeta::new("status", McpFamily::Core, McpMeta::LANE_ROLES)),
    StatusInput
);
fake_op!(
    SliceShowOp,
    "slice.show",
    ["slice", "show"],
    Effect::Read,
    Some(McpMeta::new("slice", McpFamily::Core, McpMeta::LANE_ROLES)),
    SliceShowInput
);
fake_op!(
    NextOp,
    "next",
    ["next"],
    Effect::Read,
    Some(McpMeta::new("next", McpFamily::Core, McpMeta::ORCHESTRATOR_ROLES)),
    NextInput
);
fake_op!(
    QueueNoteOp,
    "queue.note",
    ["queue", "note"],
    Effect::Ops,
    Some(McpMeta::new("queue_note", McpFamily::Core, McpMeta::SCRIBE_ROLES)),
    QueueNoteInput
);
fake_op!(HoldOp, "hold", ["hold"], Effect::Owner, None, HoldInput);
// A Read op at a path that begins another op's (`queue` beside `queue note`), which the real registry does not have:
// the reviewer's allowlist leaves it off, since the policy would take `note` for its argument.
fake_op!(QueueOp, "queue", ["queue"], Effect::Read, None, NextInput);
// The specialists' reads (specialists §9.3): Read ops with no MCP tool, withheld from reviewers by name.
fake_op!(
    SpecialistListOp,
    "specialist.list",
    ["specialist", "list"],
    Effect::Read,
    None,
    SpecialistListInput
);
fake_op!(
    SpecialistShowOp,
    "specialist.show",
    ["specialist", "show"],
    Effect::Read,
    None,
    SpecialistShowInput
);
// The proof reads (specialists §9.3): a slice's receipts and one evidence file, withheld from reviewers the same way.
fake_op!(
    ProofShowOp,
    "proof.show",
    ["proof", "show"],
    Effect::Read,
    None,
    ProofShowInput
);
fake_op!(
    EvidenceFileOp,
    "evidence.file",
    ["evidence", "file"],
    Effect::Read,
    None,
    EvidenceFileInput
);

/// The roles of caster-state's `ask.add` (engine §7): the orchestrator's and the owner's sessions, and the agent
/// roles of the engine's steps.
pub const ASK_ROLES: &[Role] = &[
    Role::Owner,
    Role::Orchestrator,
    Role::Interactive,
    Role::Lane,
    Role::Reviewer,
    Role::BriefWriter,
    Role::Fixer,
    Role::Planner,
    Role::Decider,
];
fake_op!(
    AskAddOp,
    "ask.add",
    ["ask", "add"],
    Effect::Ops,
    Some(McpMeta::new("ask_add", McpFamily::Owner, ASK_ROLES)),
    AskAddInput
);

/// The fake registry: `status`, `slice show`, `next`, `queue note`, `queue`, `ask add`, `hold`, `specialist list`,
/// `specialist show`, `proof show` and `evidence file`.
pub fn registry() -> Registry {
    let mut r = Registry::new();
    r.add::<StatusOp>();
    r.add::<SliceShowOp>();
    r.add::<NextOp>();
    r.add::<QueueNoteOp>();
    r.add::<QueueOp>();
    r.add::<AskAddOp>();
    r.add::<HoldOp>();
    r.add::<SpecialistListOp>();
    r.add::<SpecialistShowOp>();
    r.add::<ProofShowOp>();
    r.add::<EvidenceFileOp>();
    r
}

/// The role names, for messages.
pub fn role_name(r: Role) -> &'static str {
    r.as_str()
}
