//! The scripted fake [`Agents`] (tests only: compiled under `cfg(test)` or the `fake-agents` feature, which no
//! release build enables). A JSON script says, per kind and slice, how many polls a step runs, how it ends, and
//! what the "agent" did, applied through the same ops a real lane or reviewer reaches: files written in the
//! worktree and `lane commit`, then `lane report`, for a build; `review record` for a review. Every call is
//! logged for the tests to read. A step the engine asks to echo its contract nonce (specialists §9.2) echoes it,
//! as a model its contract reached does, unless its script step says `no_echo`; the Claude Code version the fake
//! reports is the script's, which a test may change while the engine runs ([`ScriptedAgents::claude_version_handle`]).

use crate::agents::{AgentEnd, AgentPoll, AgentTask, Agents};
use crate::mech;
use caster_contracts::engine::{EchoCheck, StepAgent, StepKind, StepRecord};
use caster_contracts::flow::LaneCommitOutput;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::Ctx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The variable that names the script for `caster-engine run` in a `fake-agents` build.
pub const FAKE_AGENTS_VAR: &str = "CASTER_ENGINE_FAKE_AGENTS";

/// How a scripted step ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    #[default]
    Done,
    Failed,
    /// Never ends by itself: it runs until it is cancelled.
    Hang,
}

/// One scripted step.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptStep {
    pub kind: StepKind,
    /// The slice it is for; any slice when absent.
    pub slice: Option<String>,
    /// Polls answered `Running` before the step ends.
    pub polls: u32,
    pub outcome: Outcome,
    /// Files written in the step's cwd, by path relative to it.
    pub files: BTreeMap<String, String>,
    /// `lane commit <slice> -m <commit>` in the step's cwd.
    pub commit: Option<String>,
    /// `lane report <slice>` with this text; `{id}` and `{sha7}` (the commit's) are filled in.
    pub report: Option<String>,
    /// `review record <slice>` with this record; `{id}` and `{head}` (the cwd's HEAD) are filled in.
    pub review: Option<Value>,
    /// The step's result line.
    pub result: String,
    /// Asked to echo its contract nonce, the step does not: it ends failed with the echo `missing`, nothing applied.
    pub no_echo: bool,
}

/// A whole script.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Script {
    pub steps: Vec<ScriptStep>,
    /// The pids [`Agents::alive`] calls alive.
    pub live_pids: Vec<u32>,
    /// The pid a resume gives its step.
    pub resume_pid: Option<u32>,
    /// The Claude Code version the fake reports ([`Agents::claude_version`]); none: not known.
    pub claude_version: Option<String>,
}

/// One call the engine made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Start {
        step: String,
        kind: StepKind,
        slice: Option<String>,
    },
    Poll {
        step: String,
    },
    Cancel {
        step: String,
    },
    Resume {
        step: String,
    },
}

/// A step the fake runs now, and the polls it has left.
#[derive(Debug, Clone)]
struct Running {
    script: ScriptStep,
    polls_left: u32,
}

/// The scripted fake.
#[derive(Debug, Default)]
pub struct ScriptedAgents {
    script: Script,
    used: Vec<bool>,
    running: BTreeMap<String, Running>,
    calls: Arc<Mutex<Vec<Call>>>,
    next_pid: u32,
    version: Arc<Mutex<Option<String>>>,
}

impl ScriptedAgents {
    pub fn new(script: Script) -> Self {
        Self {
            used: vec![false; script.steps.len()],
            version: Arc::new(Mutex::new(script.claude_version.clone())),
            script,
            next_pid: 40_000,
            ..Self::default()
        }
    }

    /// The Claude Code version the fake reports, shared: a test changes it while the engine runs, as an update of
    /// Claude Code would.
    pub fn claude_version_handle(&self) -> Arc<Mutex<Option<String>>> {
        Arc::clone(&self.version)
    }

    /// The script in a JSON file.
    pub fn load(path: &Path) -> Result<Self, CasterError> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            CasterError::new(
                ErrorCode::Io,
                format!("cannot read the agents script {}: {}", path.display(), e.kind()),
            )
        })?;
        let script: Script = serde_json::from_str(&text).map_err(|e| {
            CasterError::new(
                ErrorCode::Usage,
                format!("the agents script {} is invalid: {e}", path.display()),
            )
        })?;
        Ok(Self::new(script))
    }

    /// The calls so far, shared: the handle stays valid after the fake moves into an engine.
    pub fn calls(&self) -> Arc<Mutex<Vec<Call>>> {
        Arc::clone(&self.calls)
    }

    fn log(&self, c: Call) {
        self.calls.lock().unwrap_or_else(|p| p.into_inner()).push(c);
    }

    fn matches(s: &ScriptStep, kind: StepKind, slice: Option<&str>) -> bool {
        s.kind == kind && (s.slice.is_none() || s.slice.as_deref() == slice)
    }

    /// The first unused script step for this kind and slice.
    fn take(&mut self, kind: StepKind, slice: Option<&str>) -> Option<ScriptStep> {
        let i = self
            .script
            .steps
            .iter()
            .enumerate()
            .position(|(i, s)| !self.used[i] && Self::matches(s, kind, slice))?;
        self.used[i] = true;
        Some(self.script.steps[i].clone())
    }

    /// Any script step for this kind and slice (a step followed after a restart, or resumed).
    fn any(&self, kind: StepKind, slice: Option<&str>) -> Option<ScriptStep> {
        self.script
            .steps
            .iter()
            .find(|s| Self::matches(s, kind, slice))
            .cloned()
    }

    fn agent(&mut self, role: caster_contracts::ledger::Role, model: &str, step: &str, cwd: &str) -> StepAgent {
        self.next_pid += 1;
        let mut a = StepAgent::default();
        a.role = role;
        a.model = model.to_string();
        a.session_id = format!("fake-{step}");
        a.pid = Some(self.next_pid);
        a.cwd = cwd.to_string();
        a
    }

    /// What the scripted agent did, through the ops: files, `lane commit`, `lane report`, `review record`.
    fn apply(ctx: &Ctx, rec: &StepRecord, s: &ScriptStep) -> Result<String, CasterError> {
        let cwd = rec
            .agent
            .as_ref()
            .map(|a| PathBuf::from(&a.cwd))
            .unwrap_or_else(|| ctx.cwd.clone());
        let id = rec.slice.clone().unwrap_or_default();
        let mut here = ctx.clone();
        here.cwd = cwd.clone();
        let reg = caster::registry();
        let io = |p: &Path, e: std::io::Error| {
            CasterError::new(ErrorCode::Io, format!("cannot write {}: {}", p.display(), e.kind()))
        };
        for (rel, text) in &s.files {
            let path = cwd.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
            }
            std::fs::write(&path, text).map_err(|e| io(&path, e))?;
        }
        let mut sha = String::new();
        if let Some(summary) = &s.commit {
            let c: LaneCommitOutput = mech::op(&reg, &here, "lane.commit", json!({"id": id, "summary": summary}))?;
            sha = c.sha;
        }
        let scratch = caster_state::engine::steps_dir(&ctx.project()?.ops_dir);
        if let Some(report) = &s.report {
            let text = report.replace("{id}", &id).replace("{sha7}", &sha[..sha.len().min(7)]);
            let file = scratch.join(format!("{}.report.md", rec.step));
            std::fs::write(&file, text).map_err(|e| io(&file, e))?;
            reg.run_json(&here, "lane.report", json!({"id": id, "file": file}))?;
        }
        if let Some(review) = &s.review {
            let head = mech::git_ok(ctx, &cwd, &["rev-parse", "HEAD"])?;
            let text = review.to_string().replace("{id}", &id).replace("{head}", &head);
            let file = scratch.join(format!("{}.review.md", rec.step));
            std::fs::write(&file, format!("Review done.\n\n```json\n{text}\n```\n")).map_err(|e| io(&file, e))?;
            reg.run_json(ctx, "review.record", json!({"id": id, "file": file}))?;
        }
        Ok(if s.result.is_empty() {
            format!("{} {id}: done (scripted)", rec.kind.as_str())
        } else {
            s.result.clone()
        })
    }
}

impl Agents for ScriptedAgents {
    fn claude_version(&mut self, _ctx: &Ctx) -> Option<String> {
        self.version.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn start(&mut self, _ctx: &Ctx, task: &AgentTask) -> Result<StepAgent, CasterError> {
        self.log(Call::Start {
            step: task.step.clone(),
            kind: task.kind,
            slice: task.slice.clone(),
        });
        let Some(script) = self.take(task.kind, task.slice.as_deref()) else {
            return Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                format!(
                    "the script has no {} step for {}",
                    task.kind.as_str(),
                    task.slice.as_deref().unwrap_or("the project")
                ),
            ));
        };
        let polls_left = script.polls;
        self.running.insert(task.step.clone(), Running { script, polls_left });
        let cwd = task.cwd.to_string_lossy().replace('\\', "/");
        Ok(self.agent(task.role, &task.model, &task.step, &cwd))
    }

    fn poll(&mut self, ctx: &Ctx, step: &mut StepRecord) -> AgentPoll {
        self.log(Call::Poll {
            step: step.step.clone(),
        });
        if !self.running.contains_key(&step.step) {
            let Some(script) = self.any(step.kind, step.slice.as_deref()) else {
                return AgentPoll::Ended(AgentEnd::failed("the script does not know this step"));
            };
            let polls_left = script.polls;
            self.running.insert(step.step.clone(), Running { script, polls_left });
        }
        let Some(r) = self.running.get_mut(&step.step) else {
            return AgentPoll::Running;
        };
        if r.script.outcome == Outcome::Hang {
            return AgentPoll::Running;
        }
        if r.polls_left > 0 {
            r.polls_left -= 1;
            return AgentPoll::Running;
        }
        let script = r.script.clone();
        self.running.remove(&step.step);
        if script.outcome == Outcome::Failed {
            return AgentPoll::Ended(AgentEnd::failed("the scripted step failed"));
        }
        if let Some(agent) = step.agent.as_mut().filter(|a| a.echo == Some(EchoCheck::Asked)) {
            if script.no_echo {
                agent.echo = Some(EchoCheck::Missing);
                return AgentPoll::Ended(AgentEnd::failed(
                    "the contract nonce was not echoed (scripted): its output was not applied",
                ));
            }
            agent.echo = Some(EchoCheck::Echoed);
        }
        match Self::apply(ctx, step, &script) {
            Ok(line) => AgentPoll::Ended(AgentEnd::done(line)),
            Err(e) => AgentPoll::Ended(AgentEnd::failed(format!("{}: {}", e.code.as_str(), e.message))),
        }
    }

    fn cancel(&mut self, step: &mut StepRecord) {
        self.log(Call::Cancel {
            step: step.step.clone(),
        });
        self.running.remove(&step.step);
    }

    fn resume(&mut self, _ctx: &Ctx, step: &StepRecord) -> Result<StepAgent, CasterError> {
        self.log(Call::Resume {
            step: step.step.clone(),
        });
        let script = self.any(step.kind, step.slice.as_deref()).unwrap_or_default();
        let polls_left = script.polls;
        self.running.insert(step.step.clone(), Running { script, polls_left });
        let mut agent = step.agent.clone().unwrap_or_default();
        self.next_pid += 1;
        agent.pid = Some(self.script.resume_pid.unwrap_or(self.next_pid));
        agent.pid_started = None;
        Ok(agent)
    }

    fn alive(&self, agent: &StepAgent) -> bool {
        agent.pid.is_some_and(|p| self.script.live_pids.contains(&p))
    }
}
