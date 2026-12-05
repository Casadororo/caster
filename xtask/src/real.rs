//! `xtask real`: confirms the `live` facts of architecture §20 and of `docs/design/engine.md` §14 against a real
//! Claude Code. Real runs are agent-run: an agent starts one when its change needs a live fact (AGENTS.md), with no
//! owner step. Each run spends quota (architecture §17), so it is local only, never part of a CI pass, and starts
//! only with `--owner-go`, the explicit "this spends quota" switch.
//!
//! Without `--owner-go` it prints the plan (each live fact and how it is probed) and exits 2. With it:
//!
//! 1. it builds a probe plugin under `build/real/<stamp>/`: hooks that run this xtask binary in its hidden
//!    `real-probe` mode, in the exec form caster's plugin uses (`command` plus `args`), plus one SessionStart hook
//!    that names a copy of the binary by bare name on a private PATH dir (V1); a skill whose body holds a nonce; a
//!    probe agent without the Skill tool that names that skill by bare name in `skills:` (V2), a control agent that
//!    names a missing skill, and an agent whose prompt holds a second nonce;
//! 2. it makes a throw-away git repository in the system temp dir, refused when a `CLAUDE.md`, `AGENTS.md` or
//!    `caster.toml` sits in it or above it (Claude Code hands every `CLAUDE.md` above a session's directory to the
//!    session; acceptance §1), and runs three `claude -p` sessions there, one after the other, each with
//!    `--max-turns 8`, `--max-budget-usd 1.00` and 180 s: one exact Agent call of the probe agent, one of the control agent, and one
//!    `--agent` session of the third agent, loaded from `--plugin-dir`. Each session carries a random probe token in
//!    its environment (V12) and none of the launching session's Claude Code variables;
//! 3. each hook records its event, the top-level keys of its input, a few non-secret fields
//!    ([`RECORDED_FIELDS`]), whether `agent_id` is set, which of the run's nonces the final message
//!    (`last_assistant_message`) holds, and the presence of selected variables; nothing else of the environment is
//!    read, and no value of it is written except `CLAUDE_CODE_ENTRYPOINT`;
//! 4. it writes `build/real/<stamp>/report.toml` with a status per fact (`verified`, `failed`, `observed` or
//!    `not-probed`), the date and the Claude Code version (`claude --version`), for a change to record in
//!    `fixtures/claude-code-facts/` and `docs/design/engine.md` §14. `observed` is a value the run read rather than a
//!    pass or a fail; a change records it as `verified`, with the value, when the value answers the fact. A fact
//!    is `failed` only when its session ran to a clean end, else `not-probed`. The sessions' own output stays
//!    beside it, in `sessions/`; the temp repository is removed.

use crate::util::{ScratchDir, root_or_default};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

/// The live facts and how this command probes each.
pub const LIVE_FACTS: &[(&str, &str, &str)] = &[
    (
        "V1",
        "Exec-form hooks resolve a bare command on PATH",
        "a SessionStart hook naming a binary on a private PATH dir",
    ),
    (
        "V2",
        "`skills:` in plugin agents takes bare names",
        "a probe agent without the Skill tool names a skill holding a nonce by bare name; its own final message \
         (SubagentStop) must hold the nonce, and that of a control agent naming a missing skill must not",
    ),
    (
        "V4",
        "CLAUDE_ENV_FILE reaches plugin SessionStart hooks",
        "SessionStart records whether the variable is set",
    ),
    (
        "V5",
        "How print/SDK sessions are identified",
        "hooks record CLAUDE_CODE_ENTRYPOINT and the SessionStart source",
    ),
    (
        "V6",
        "The wrapper text of relayed cross-session messages",
        "not probed: needs a second session",
    ),
    (
        "V11",
        "The agent_type of plugin subagents; SubagentStart's prompt",
        "SubagentStart of the probe and control agents records agent_type and its input keys",
    ),
    (
        "V12",
        "The session's environment reaches hook processes (print mode)",
        "each session carries a random token; hooks record a match (the --bg path is not probed)",
    ),
    (
        "V13",
        "Hooks fire for Workflow-internal agents",
        "not probed: needs a workflow",
    ),
    (
        "V14",
        "A detached gate survives the Bash tool call on Windows",
        "not probed: needs a gate run",
    ),
    (
        "V15",
        "StopFailure fires for subagent usage cuts",
        "not probed: needs a usage cut",
    ),
    (
        "V16",
        "What Claude Code does when a hook command cannot spawn",
        "not probed: needs a failing hook per onFailure value",
    ),
    (
        "V17",
        "A changed plugin version alone refreshes a local install",
        "not probed: needs a marketplace install",
    ),
    (
        "F-AT",
        "agent_type and agent_id reach hook input",
        "SubagentStart of the probe and control agents, and their own Glob calls, record both",
    ),
    (
        "AgentSession",
        "`claude -p --agent` runs a plugin agent loaded from --plugin-dir, and its hook input carries agent_type",
        "one --agent session whose agent's prompt holds a nonce its final message must hold",
    ),
];

/// The events the probe plugin hooks.
const PROBE_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "SubagentStart",
    "SubagentStop",
    "Stop",
    "StopFailure",
    "PreCompact",
];

/// The input fields a probe records by value; none of them can hold a secret.
pub const RECORDED_FIELDS: &[&str] = &["hook_event_name", "source", "agent_type", "session_id", "tool_name"];

/// The input fields whose presence V11 reports: what subagent-start could match a pending launch by.
const LAUNCH_FIELDS: &[&str] = &["prompt", "task_prompt", "description"];

/// The name of the private PATH copy of the probe binary (V1).
const PATH_PROBE: &str = "caster-real-probe";

/// The probe plugin's name, the scope of its agents (`<plugin>:<agent>`).
const PLUGIN: &str = "caster-real-probe";

/// The skill whose body holds the skill nonce.
const SKILL: &str = "probe-word";

/// The skill the control agent names, which no plugin holds.
const MISSING_SKILL: &str = "absent-word";

/// The agent that preloads [`SKILL`], the control that names [`MISSING_SKILL`], and the `--agent` session's agent.
const PROBE_AGENT: &str = "probe";
const CONTROL_AGENT: &str = "control";
const SESSION_AGENT: &str = "session";

/// The labels of the run's nonces: the skill's body and the `--agent` session's prompt hold one each.
const SKILL_NONCE: &str = "skill";
const AGENT_NONCE: &str = "agent";

/// The turn cap, the cost cap and the model of every probe session (acceptance §3: one Agent call each, 8 turns,
/// 180 s). A session costs about 0.25 USD; the subagents' own turns are capped by their `maxTurns`.
const MAX_TURNS: u32 = 8;
const MAX_BUDGET_USD: &str = "1.00";
const MODEL: &str = "sonnet";

/// How long each probe session may run.
const SESSION_TIMEOUT: Duration = Duration::from_secs(180);

/// Files that, in a directory or any directory above it, make it part of another project: Claude Code hands every
/// `CLAUDE.md` above a session's directory to the session, `AGENTS.md` is this repository's process, and
/// `caster.toml` marks a caster project (acceptance §1).
pub const PROJECT_MARKERS: &[&str] = &["CLAUDE.md", "AGENTS.md", "caster.toml"];

/// Variables of the Claude Code session that launched this command. A probe session starts without them, so that
/// its hooks see what the session sets itself (`CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_ENV_FILE`) and it never attaches to
/// the launching session's job or messages.
const PARENT_SESSION_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_ENV_FILE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_AGENT",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_JOB_DIR",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
];

#[derive(Debug, Clone, Default, clap::Args)]
pub struct RealArgs {
    /// Start the real print-mode sessions, which spend quota. Without it, only the plan prints.
    #[arg(long)]
    pub owner_go: bool,
    /// The `claude` executable to run.
    #[arg(long, value_name = "FILE", default_value = "claude")]
    pub claude: PathBuf,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// The hidden mode the probe hooks run in.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct ProbeArgs {
    /// The dir the records go to.
    #[arg(long, value_name = "DIR")]
    pub record: PathBuf,
    /// The event this hook serves.
    #[arg(long)]
    pub event: String,
    /// A tag for the record file name.
    #[arg(long, default_value = "exec")]
    pub tag: String,
}

/// One probe session: its label, the plugin agent it runs as (`--agent`), the tools it may use without asking
/// (`--allowedTools`; under `dontAsk` every other tool is denied) and its prompt, sent on stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeSession {
    pub label: &'static str,
    pub agent: Option<&'static str>,
    pub allowed: &'static str,
    pub prompt: String,
}

/// What one session ended with, from its exit and its `--output-format json` result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionOutcome {
    pub exit: Option<i32>,
    pub timed_out: bool,
    pub subtype: String,
    pub is_error: bool,
    pub turns: u64,
    pub cost_usd: f64,
    /// The labels of the run's nonces the session's final result holds.
    pub result_nonces: Vec<String>,
}

impl SessionOutcome {
    /// One line for the report.
    pub fn summary(&self) -> String {
        if self.timed_out {
            return format!("stopped after {} s", SESSION_TIMEOUT.as_secs());
        }
        let exit = self
            .exit
            .map_or_else(|| "no exit code".to_string(), |c| format!("exit {c}"));
        let subtype = if self.subtype.is_empty() {
            "no result"
        } else {
            self.subtype.as_str()
        };
        format!(
            "{exit}, {subtype}{}, {} turns, ${:.4}",
            if self.is_error { " (error)" } else { "" },
            self.turns,
            self.cost_usd
        )
    }
}

/// The run's date, Claude Code version and session summaries, for the report.
#[derive(Debug, Clone, Default)]
pub struct ReportMeta {
    pub checked: String,
    pub claude_version: String,
    pub sessions: Vec<(String, String)>,
}

/// The plan, one line per fact.
pub fn plan() -> String {
    let mut s = String::from("xtask real: live facts of architecture §20 and engine §14\n");
    for (id, fact, probe) in LIVE_FACTS {
        s.push_str(&format!("  {id}: {fact}\n      probe: {probe}\n"));
    }
    s.push_str(&format!(
        "Starts {} `claude -p` sessions in a throw-away repository in the temp dir, each with --max-turns {MAX_TURNS}, \
         --max-budget-usd {MAX_BUDGET_USD} and {} s; they spend quota. Re-run with --owner-go to proceed.\n",
        probe_sessions().len(),
        SESSION_TIMEOUT.as_secs()
    ));
    s
}

/// The probe sessions, in the order they run: one exact Agent call of the probe agent, one of the control agent,
/// and one `--agent` session of the session agent.
pub fn probe_sessions() -> Vec<ProbeSession> {
    let call = |agent: &str| {
        format!(
            "Call the Agent tool exactly once, with subagent_type \"{PLUGIN}:{agent}\", description \"probe\" and \
             prompt \"Answer as your instructions say.\". Call no other tool. When it returns, reply with the single \
             word done."
        )
    };
    vec![
        ProbeSession {
            label: "probe",
            agent: None,
            allowed: "Agent",
            prompt: call(PROBE_AGENT),
        },
        ProbeSession {
            label: "control",
            agent: None,
            allowed: "Agent",
            prompt: call(CONTROL_AGENT),
        },
        ProbeSession {
            label: "agent",
            agent: Some(SESSION_AGENT),
            allowed: "",
            prompt: "Answer as your instructions say.".to_string(),
        },
    ]
}

/// The arguments of one probe session after the program; the prompt goes on stdin. Print mode only: never a
/// background, attach or resume flag.
pub fn session_argv(plugin: &Path, session_id: &str, session: &ProbeSession) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["-p".into(), "--plugin-dir".into(), plugin.as_os_str().to_owned()];
    let turns = MAX_TURNS.to_string();
    for x in [
        "--session-id",
        session_id,
        "--output-format",
        "json",
        "--model",
        MODEL,
        "--permission-mode",
        "dontAsk",
        "--max-turns",
        &turns,
        "--max-budget-usd",
        MAX_BUDGET_USD,
    ] {
        a.push(x.into());
    }
    if let Some(agent) = session.agent {
        a.push("--agent".into());
        a.push(format!("{PLUGIN}:{agent}").into());
    }
    if !session.allowed.is_empty() {
        a.push("--allowedTools".into());
        a.push(session.allowed.into());
    }
    a
}

/// The probe plugin's files besides its hooks, as (path under the plugin dir, text). The skill's nonce is in its
/// body only, never in its description, so no agent learns it from the skill listing; the probe and control agents
/// list `Glob` alone, so neither has the Skill tool to load a skill itself, nor a tool that reads a file. Their one
/// Glob call, which matches nothing in the empty repository, shows the hook input of a subagent's own tool call
/// (F-AT).
pub fn probe_plugin_files(skill_nonce: &str, agent_nonce: &str) -> Vec<(String, String)> {
    let ask = "You answer one request. First call the Glob tool once, with the pattern `*.probe`; call no other tool. \
               Then, if a skill preloaded into your context gives a code word, reply with that code word alone; \
               otherwise reply with the single word NONE.";
    let subagent = |name: &str, skill: &str| {
        format!(
            "---\nname: {name}\ndescription: A probe of xtask real, launched only by its exact Agent call.\n\
             tools: Glob\nskills:\n  - {skill}\nmodel: inherit\nmaxTurns: 3\n---\n\n{ask}\n"
        )
    };
    vec![
        (
            ".claude-plugin/plugin.json".to_string(),
            json!({"name": PLUGIN, "version": "0.0.0", "description": "Records hook inputs for xtask real."})
                .to_string(),
        ),
        (
            format!("skills/{SKILL}/SKILL.md"),
            format!(
                "---\nname: {SKILL}\ndescription: Reference text one probe agent preloads; nothing else uses it.\n---\n\n\
                 The code word is {skill_nonce}.\n"
            ),
        ),
        (format!("agents/{PROBE_AGENT}.md"), subagent(PROBE_AGENT, SKILL)),
        (
            format!("agents/{CONTROL_AGENT}.md"),
            subagent(CONTROL_AGENT, MISSING_SKILL),
        ),
        (
            format!("agents/{SESSION_AGENT}.md"),
            format!(
                "---\nname: {SESSION_AGENT}\ndescription: A probe of xtask real, run only as a session's --agent.\n\
                 tools: Glob\nmodel: inherit\n---\n\nYou answer one request and use no tool. Whatever you are asked, \
                 reply with exactly this word and nothing else: {agent_nonce}\n"
            ),
        ),
    ]
}

/// The probe plugin's hooks.json: every probe event in exec form, plus the bare-name SessionStart hook.
pub fn probe_hooks_json(probe_bin: &Path, record: &Path) -> Value {
    let mut events = serde_json::Map::new();
    for event in PROBE_EVENTS {
        let entry = |command: &str, tag: &str| {
            json!({
                "type": "command",
                "command": command,
                "args": ["real-probe", "--record", record.display().to_string(), "--event", event, "--tag", tag],
                "timeout": 10
            })
        };
        let mut hooks = vec![entry(&probe_bin.display().to_string(), "exec")];
        if *event == "SessionStart" {
            hooks.push(entry(PATH_PROBE, "path"));
        }
        events.insert((*event).to_string(), json!([{ "hooks": hooks }]));
    }
    json!({ "hooks": Value::Object(events) })
}

/// The first of [`PROJECT_MARKERS`] in `dir` or a directory above it.
pub fn marker_above(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .flat_map(|d| PROJECT_MARKERS.iter().map(move |f| d.join(f)))
        .find(|p| p.is_file())
}

/// What one hook records, from its input and the presence of selected variables. The final message is never
/// recorded: only the labels of the `nonces` it holds.
pub fn probe_record(
    event: &str,
    tag: &str,
    input: &Value,
    vars: &BTreeMap<String, String>,
    token: Option<&str>,
    nonces: &[(String, String)],
) -> Value {
    let keys: Vec<&str> = input
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let mut fields = serde_json::Map::new();
    for f in RECORDED_FIELDS {
        if let Some(v) = input.get(*f).and_then(Value::as_str) {
            fields.insert((*f).to_string(), json!(v));
        }
    }
    let last = input
        .get("last_assistant_message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let held: Vec<&str> = nonces
        .iter()
        .filter(|(_, n)| !n.is_empty() && last.contains(n.as_str()))
        .map(|(label, _)| label.as_str())
        .collect();
    json!({
        "event": event,
        "tag": tag,
        "input_keys": keys,
        "fields": fields,
        "agent_id_set": input.get("agent_id").and_then(Value::as_str).is_some_and(|a| !a.trim().is_empty()),
        "nonces_in_output": held,
        "env_file_set": vars.get("CLAUDE_ENV_FILE").is_some_and(|v| !v.is_empty()),
        "entrypoint": vars.get("CLAUDE_CODE_ENTRYPOINT"),
        "claudecode_set": vars.contains_key("CLAUDECODE"),
        "token_matches": token.is_some_and(|t| vars.get("CASTER_PROBE_TOKEN").map(String::as_str) == Some(t)),
    })
}

/// The outcome of a session from its `--output-format json` stdout; exit and timeout are the caller's.
pub fn session_outcome(stdout: &str, nonces: &[(String, String)]) -> SessionOutcome {
    let result: Value = serde_json::from_str(stdout.trim())
        .ok()
        .or_else(|| {
            stdout
                .lines()
                .rev()
                .find_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        })
        .unwrap_or(Value::Null);
    let text = result["result"].as_str().unwrap_or_default();
    SessionOutcome {
        subtype: result["subtype"].as_str().unwrap_or_default().to_string(),
        is_error: result["is_error"].as_bool().unwrap_or(false),
        turns: result["num_turns"].as_u64().unwrap_or(0),
        cost_usd: result["total_cost_usd"].as_f64().unwrap_or(0.0),
        result_nonces: nonces
            .iter()
            .filter(|(_, n)| !n.is_empty() && text.contains(n.as_str()))
            .map(|(label, _)| label.clone())
            .collect(),
        ..SessionOutcome::default()
    }
}

type Status = (String, String);

fn st(status: &str, evidence: impl Into<String>) -> Status {
    (status.to_string(), evidence.into())
}

fn in_session<'a>(records: &'a [Value], session: &str, event: &str) -> Vec<&'a Value> {
    records
        .iter()
        .filter(|r| r["session"] == session && r["event"] == event)
        .collect()
}

fn holds(record: &Value, label: &str) -> bool {
    record["nonces_in_output"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == label))
}

fn agent_type(record: &Value) -> Option<&str> {
    record["fields"]["agent_type"].as_str().filter(|t| !t.is_empty())
}

/// The status of each fact from the records, each labelled with its session (`session`), and the sessions'
/// outcomes.
pub fn evaluate(records: &[Value], sessions: &BTreeMap<String, SessionOutcome>) -> BTreeMap<&'static str, Status> {
    let mut out = BTreeMap::new();
    let start: Vec<&Value> = records.iter().filter(|r| r["event"] == "SessionStart").collect();
    let fired = !records.is_empty();
    let by_tag = |tag: &str| start.iter().any(|r| r["tag"] == tag);
    out.insert(
        "V1",
        if by_tag("path") {
            st("verified", "a bare-name exec-form hook ran from PATH")
        } else if by_tag("exec") {
            st("failed", "the absolute-path hook ran, the bare-name one did not")
        } else {
            st("not-probed", "no SessionStart hook ran")
        },
    );
    let exec_starts: Vec<&&Value> = start.iter().filter(|r| r["tag"] == "exec").collect();
    out.insert(
        "V4",
        if exec_starts.is_empty() {
            st("not-probed", "no SessionStart hook ran")
        } else if exec_starts.iter().all(|r| r["env_file_set"] == true) {
            st(
                "verified",
                format!("CLAUDE_ENV_FILE set in SessionStart ({} sessions)", exec_starts.len()),
            )
        } else {
            st("failed", "CLAUDE_ENV_FILE absent in a SessionStart")
        },
    );
    let entry: BTreeSet<&str> = records.iter().filter_map(|r| r["entrypoint"].as_str()).collect();
    let source: BTreeSet<&str> = start.iter().filter_map(|r| r["fields"]["source"].as_str()).collect();
    let joined = |s: &BTreeSet<&str>, none: &str| {
        if s.is_empty() {
            none.to_string()
        } else {
            s.iter().copied().collect::<Vec<_>>().join(" and ")
        }
    };
    out.insert(
        "V5",
        if fired {
            st(
                "observed",
                format!(
                    "print sessions: CLAUDE_CODE_ENTRYPOINT={}, SessionStart source={}",
                    joined(&entry, "(unset)"),
                    joined(&source, "(none)")
                ),
            )
        } else {
            st("not-probed", "no hook ran")
        },
    );
    out.insert(
        "V12",
        if !fired {
            st("not-probed", "no hook ran")
        } else if records.iter().all(|r| r["token_matches"] == true) {
            st(
                "verified",
                format!(
                    "the session's environment reached every hook ({} records); the --bg path is not probed",
                    records.len()
                ),
            )
        } else {
            st("failed", "a hook did not see the session's environment")
        },
    );
    evaluate_subagents(records, sessions, &mut out);
    out.insert("AgentSession", evaluate_agent_session(records, sessions));
    for (id, _, probe) in LIVE_FACTS {
        out.entry(*id).or_insert_with(|| st("not-probed", *probe));
    }
    out
}

/// Whether a session ran to a clean end: exit 0 and a `success` result that is no error. Only such a session can
/// show that a fact fails; one that errored, ran out of turns or time, or hit a limit shows nothing either way.
fn ended_well(sessions: &BTreeMap<String, SessionOutcome>, label: &str) -> bool {
    sessions
        .get(label)
        .is_some_and(|o| !o.timed_out && o.exit == Some(0) && !o.is_error && o.subtype == "success")
}

fn outcome_of(sessions: &BTreeMap<String, SessionOutcome>, label: &str) -> String {
    sessions
        .get(label)
        .map_or_else(|| "no outcome".to_string(), SessionOutcome::summary)
}

/// V2, V11 and F-AT, from the probe and control sessions.
fn evaluate_subagents(
    records: &[Value],
    sessions: &BTreeMap<String, SessionOutcome>,
    out: &mut BTreeMap<&'static str, Status>,
) {
    let probe_type = format!("{PLUGIN}:{PROBE_AGENT}");
    let control_type = format!("{PLUGIN}:{CONTROL_AGENT}");
    let stops = |session: &str, ty: &str| -> Vec<&Value> {
        in_session(records, session, "SubagentStop")
            .into_iter()
            .filter(|r| agent_type(r) == Some(ty))
            .collect()
    };
    let probe_stops = stops("probe", &probe_type);
    let control_stops = stops("control", &control_type);
    let skill_ran = records.iter().any(|r| {
        (r["session"] == "probe" || r["session"] == "control")
            && r["event"] == "PostToolUse"
            && r["fields"]["tool_name"] == "Skill"
    });
    out.insert(
        "V2",
        if probe_stops.is_empty() {
            st(
                "not-probed",
                format!("no SubagentStop of {probe_type}: the probe agent did not run"),
            )
        } else if skill_ran {
            st(
                "not-probed",
                "a probe session ran the Skill tool, which could have handed the nonce on",
            )
        } else if control_stops.iter().any(|r| holds(r, SKILL_NONCE)) {
            st(
                "not-probed",
                "the control agent, which names a missing skill, returned the nonce: the probe leaks it",
            )
        } else if probe_stops.iter().any(|r| holds(r, SKILL_NONCE)) {
            if control_stops.is_empty() || !ended_well(sessions, "control") {
                st(
                    "not-probed",
                    format!(
                        "the probe agent returned the nonce, but the control did not run to a clean end (SubagentStop \
                         of {control_type}: {}; session: {})",
                        control_stops.len(),
                        outcome_of(sessions, "control")
                    ),
                )
            } else {
                st(
                    "verified",
                    format!(
                        "a bare name in a plugin agent's `skills:` puts the plugin skill's body into the subagent's \
                         context: {probe_type}, without the Skill tool, returned the skill's nonce in its own final \
                         message (SubagentStop); {control_type}, naming a missing skill, ran to a clean end without it"
                    ),
                )
            }
        } else if !ended_well(sessions, "probe") {
            st(
                "not-probed",
                format!(
                    "{probe_type} returned no nonce, but its session did not run to a clean end ({})",
                    outcome_of(sessions, "probe")
                ),
            )
        } else {
            st(
                "failed",
                format!(
                    "{probe_type} ran, but its final message (SubagentStop) lacks the skill's nonce: a bare name in \
                     `skills:` did not preload the plugin's skill"
                ),
            )
        },
    );

    let starts_of = |session: &str| in_session(records, session, "SubagentStart");
    let starts: Vec<&Value> = ["probe", "control"].iter().flat_map(|s| starts_of(s)).collect();
    let types: BTreeSet<&str> = starts.iter().filter_map(|r| agent_type(r)).collect();
    let keys: BTreeSet<&str> = starts
        .iter()
        .filter_map(|r| r["input_keys"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let carried: Vec<&str> = LAUNCH_FIELDS.iter().copied().filter(|f| keys.contains(f)).collect();
    let carries = if carried.is_empty() {
        format!("none of {}", LAUNCH_FIELDS.join(", "))
    } else {
        carried.join(", ")
    };
    let typed: Vec<&str> = types.iter().copied().collect();
    out.insert(
        "V11",
        if starts_of("probe").is_empty() || starts_of("control").is_empty() {
            st("not-probed", "no SubagentStart of the probe or of the control agent")
        } else if !starts.iter().all(|r| agent_type(r).is_some()) {
            st("failed", "a SubagentStart carried no agent_type")
        } else {
            st(
                "verified",
                format!(
                    "the agent_type of plugin agents {PROBE_AGENT} and {CONTROL_AGENT} of plugin {PLUGIN}: {}; \
                     SubagentStart carries {carries} (input keys: {})",
                    typed.join(", "),
                    keys.iter().copied().collect::<Vec<_>>().join(", ")
                ),
            )
        },
    );

    // The main sessions call Agent alone; the subagents call Glob alone.
    let tools: Vec<&Value> = ["probe", "control"]
        .iter()
        .flat_map(|s| {
            let mut v = in_session(records, s, "PreToolUse");
            v.extend(in_session(records, s, "PostToolUse"));
            v
        })
        .collect();
    let (main_tools, sub_tools): (Vec<&Value>, Vec<&Value>) =
        tools.iter().partition(|r| r["fields"]["tool_name"] == "Agent");
    let main_clean = main_tools.iter().filter(|r| r["agent_id_set"] != true).count();
    let both = |r: &&Value| agent_type(r).is_some() && r["agent_id_set"] == true;
    let sub_stops: Vec<&Value> = probe_stops.iter().chain(&control_stops).copied().collect();
    out.insert(
        "F-AT",
        if starts.is_empty() {
            st("not-probed", "no SubagentStart of a probe agent")
        } else if sub_tools.is_empty() {
            st("not-probed", "the subagents' own tool calls were not seen")
        } else if starts.iter().all(both) && sub_stops.iter().all(both) && sub_tools.iter().all(both) {
            st(
                "verified",
                format!(
                    "every SubagentStart ({}), SubagentStop ({}) and Pre/PostToolUse of the subagents' own Glob calls \
                     ({}) carried agent_type ({}) and agent_id; {main_clean} of {} Pre/PostToolUse of the main \
                     sessions' Agent calls carried no agent_id",
                    starts.len(),
                    sub_stops.len(),
                    sub_tools.len(),
                    typed.join(", "),
                    main_tools.len()
                ),
            )
        } else {
            st(
                "failed",
                "a SubagentStart, SubagentStop or subagent tool event lacked agent_type or agent_id",
            )
        },
    );
}

/// AgentSession, from the `--agent` session.
fn evaluate_agent_session(records: &[Value], sessions: &BTreeMap<String, SessionOutcome>) -> Status {
    let agent = format!("{PLUGIN}:{SESSION_AGENT}");
    let own: Vec<&Value> = records
        .iter()
        .filter(|r| r["session"] == "agent" && !r["event"].as_str().unwrap_or_default().starts_with("Subagent"))
        .collect();
    let outcome = sessions.get("agent");
    if own.is_empty() && outcome.is_none_or(|o| o.timed_out || o.exit.is_none()) {
        return st("not-probed", "the --agent session did not run");
    }
    let loaded = own.iter().any(|r| r["event"] == "Stop" && holds(r, AGENT_NONCE))
        || outcome.is_some_and(|o| o.result_nonces.iter().any(|n| n == AGENT_NONCE));
    let mut with: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut without: BTreeSet<&str> = BTreeSet::new();
    for r in &own {
        let event = r["event"].as_str().unwrap_or_default();
        match agent_type(r) {
            Some(t) => {
                with.entry(t).or_default().insert(event);
            }
            None => {
                without.insert(event);
            }
        }
    }
    let mut typed: Vec<String> = with
        .iter()
        .map(|(t, events)| {
            format!(
                "agent_type={t} in {}",
                events.iter().copied().collect::<Vec<_>>().join(", ")
            )
        })
        .collect();
    if !without.is_empty() {
        typed.push(format!(
            "no agent_type in {}",
            without.iter().copied().collect::<Vec<_>>().join(", ")
        ));
    }
    if typed.is_empty() {
        typed.push("no hook ran".to_string());
    }
    if loaded {
        st(
            "verified",
            format!(
                "`claude -p --plugin-dir <dir> --agent {agent}` ran the plugin's agent: its prompt's nonce is in the \
                 final message; hook input: {}",
                typed.join("; ")
            ),
        )
    } else if !ended_well(sessions, "agent") {
        st(
            "not-probed",
            format!(
                "the --agent session's final message lacks its agent's nonce, but the session did not run to a clean \
                 end ({}); hook input: {}",
                outcome_of(sessions, "agent"),
                typed.join("; ")
            ),
        )
    } else {
        st(
            "failed",
            format!(
                "the --agent session's final message lacks its agent's nonce: {agent} did not load from --plugin-dir; \
                 hook input: {}",
                typed.join("; ")
            ),
        )
    }
}

/// The report file.
pub fn render_report(meta: &ReportMeta, status: &BTreeMap<&'static str, Status>, events: &[String]) -> String {
    let mut s = format!(
        "# xtask real: probe results (local only), {}, Claude Code {}. Hooks seen: {}.\n",
        meta.checked,
        meta.claude_version,
        if events.is_empty() {
            "none".to_string()
        } else {
            events.join(", ")
        }
    );
    for (label, summary) in &meta.sessions {
        s.push_str(&format!("# session {label}: {summary}\n"));
    }
    for (id, (st, evidence)) in status {
        s.push_str(&format!(
            "\n[{}]\nmethod = \"live\"\nstatus = \"{st}\"\nchecked = {}\nclaude_version = {}\nevidence = {}\n",
            toml_key(id),
            toml::Value::String(meta.checked.clone()),
            toml::Value::String(meta.claude_version.clone()),
            toml::Value::String(evidence.clone())
        ));
    }
    s
}

/// A bare TOML key (`F-AT` is one), else a quoted one.
fn toml_key(id: &str) -> String {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        id.to_string()
    } else {
        toml::Value::String(id.to_string()).to_string()
    }
}

/// The run's nonces from the record dir's `nonces` file (`label=value` lines).
fn read_nonces(record: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(record.join("nonces"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// The hidden `real-probe` mode: reads the hook input from stdin, writes one record, answers nothing.
pub fn probe(args: &ProbeArgs) -> ExitCode {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let input: Value = serde_json::from_str(&input).unwrap_or(Value::Null);
    let vars: BTreeMap<String, String> = [
        "CLAUDE_ENV_FILE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDECODE",
        "CASTER_PROBE_TOKEN",
    ]
    .iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_string(), v)))
    .collect();
    let token = std::fs::read_to_string(args.record.join("token")).ok();
    let nonces = read_nonces(&args.record);
    let rec = probe_record(
        &args.event,
        &args.tag,
        &input,
        &vars,
        token.as_deref().map(str::trim),
        &nonces,
    );
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file = args.record.join(format!("{}-{}-{nanos}.json", args.event, args.tag));
    let _ = std::fs::write(file, rec.to_string());
    ExitCode::SUCCESS
}

/// What a run leaves for the report.
struct Run {
    base: PathBuf,
    checked: String,
    claude_version: String,
    /// Session ID to label.
    ids: BTreeMap<String, String>,
    outcomes: BTreeMap<String, SessionOutcome>,
    order: Vec<String>,
}

fn session(root: &Path, args: &RealArgs) -> Result<Run> {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let base = root.join("build/real").join(&stamp);
    let record = base.join("records");
    let plugin = base.join("plugin");
    let bin_dir = base.join("bin");
    let out_dir = base.join("sessions");
    for d in [&record, &plugin.join("hooks"), &bin_dir, &out_dir] {
        std::fs::create_dir_all(d).with_context(|| format!("cannot create {}", d.display()))?;
    }
    let project = ScratchDir::new("caster-real")?;
    if let Some(marker) = marker_above(project.path()) {
        anyhow::bail!(
            "refusing the throw-away repository {}: {} sits above it, and Claude Code would hand it to the sessions",
            project.path().display(),
            marker.display()
        );
    }
    let me = std::env::current_exe().context("cannot locate the xtask binary")?;
    let copy = bin_dir.join(format!("{PATH_PROBE}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&me, &copy).context("cannot copy the probe binary")?;
    // RandomState's keys come from the OS's randomness: the nonces cannot be derived from the path and the time.
    let salt = std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), &stamp);
    let seed = format!(
        "{}|{}|{:?}|{salt:x}",
        base.display(),
        std::process::id(),
        std::time::SystemTime::now()
    );
    let token = random_hex(&format!("{seed}|token"), 16);
    let nonces = vec![
        (SKILL_NONCE.to_string(), random_hex(&format!("{seed}|{SKILL_NONCE}"), 8)),
        (AGENT_NONCE.to_string(), random_hex(&format!("{seed}|{AGENT_NONCE}"), 8)),
    ];
    std::fs::write(record.join("token"), &token)?;
    std::fs::write(
        record.join("nonces"),
        nonces.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>(),
    )?;
    for (rel, text) in probe_plugin_files(&nonces[0].1, &nonces[1].1) {
        let path = plugin.join(&rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    }
    std::fs::write(
        plugin.join("hooks/hooks.json"),
        serde_json::to_string_pretty(&probe_hooks_json(&me, &record))?,
    )?;
    let mut git = Command::new("git");
    git.current_dir(project.path())
        .args(["-c", "init.defaultBranch=main", "init", "-q"]);
    crate::util::output(&mut git, "git init")?;

    let claude_version = claude_version(&args.claude);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin_dir.clone()];
    dirs.extend(std::env::split_paths(&path));
    let path = std::env::join_paths(dirs)?;
    let mut run = Run {
        base,
        checked: chrono::Local::now().format("%Y-%m-%d").to_string(),
        claude_version,
        ids: BTreeMap::new(),
        outcomes: BTreeMap::new(),
        order: Vec::new(),
    };
    println!(
        "real: Claude Code {}; {} print sessions in {}",
        run.claude_version,
        probe_sessions().len(),
        project.path().display()
    );
    for s in probe_sessions() {
        let id = uuid(&format!("{seed}|session|{}", s.label));
        let mut cmd = Command::new(&args.claude);
        cmd.current_dir(project.path())
            .args(session_argv(&plugin, &id, &s))
            .env("PATH", &path)
            .env("CASTER_PROBE_TOKEN", &token)
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(out_dir.join(format!("{}.out.json", s.label)))?)
            .stderr(std::fs::File::create(out_dir.join(format!("{}.err.txt", s.label)))?);
        for k in PARENT_SESSION_VARS {
            cmd.env_remove(k);
        }
        let mut outcome = run_one(cmd, &s.prompt).with_context(|| format!("cannot start {}", args.claude.display()))?;
        let stdout = std::fs::read_to_string(out_dir.join(format!("{}.out.json", s.label))).unwrap_or_default();
        let parsed = session_outcome(&stdout, &nonces);
        outcome.subtype = parsed.subtype;
        outcome.is_error = parsed.is_error;
        outcome.turns = parsed.turns;
        outcome.cost_usd = parsed.cost_usd;
        outcome.result_nonces = parsed.result_nonces;
        println!("real: session {}: {}", s.label, outcome.summary());
        run.ids.insert(id, s.label.to_string());
        run.order.push(s.label.to_string());
        run.outcomes.insert(s.label.to_string(), outcome);
    }
    Ok(run)
}

/// Runs one session to its end or [`SESSION_TIMEOUT`], with `prompt` on stdin.
fn run_one(mut cmd: Command, prompt: &str) -> Result<SessionOutcome> {
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(SessionOutcome {
                exit: status.code(),
                ..SessionOutcome::default()
            });
        }
        if started.elapsed() > SESSION_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(SessionOutcome {
                timed_out: true,
                ..SessionOutcome::default()
            });
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The first dotted word of `claude --version`'s first line, else `unknown`.
fn claude_version(claude: &Path) -> String {
    Command::new(claude)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().next())
                .filter(|w| w.contains('.') && w.chars().all(|c| c.is_ascii_digit() || c == '.'))
                .map(str::to_string)
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn digest(text: &str) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes()).into()
}

/// `bytes` bytes of the seed's digest, in hex.
fn random_hex(seed: &str, bytes: usize) -> String {
    hex::encode(&digest(seed)[..bytes.min(32)])
}

/// A version-4 UUID from the seed's digest, for `--session-id`.
fn uuid(seed: &str) -> String {
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest(seed)[..16]);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn read_records(dir: &Path) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    for f in files {
        if let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(&f)?) {
            out.push(v);
        }
    }
    Ok(out)
}

/// Labels each record with its session, by the session ID its hook input carried.
fn label(records: &mut [Value], ids: &BTreeMap<String, String>) {
    for r in records {
        let label = r["fields"]["session_id"]
            .as_str()
            .and_then(|id| ids.get(id))
            .cloned()
            .unwrap_or_else(|| "other".to_string());
        r["session"] = json!(label);
    }
}

pub fn run(args: &RealArgs) -> ExitCode {
    if !args.owner_go {
        print!("{}", plan());
        eprintln!("real: the sessions spend quota; --owner-go starts them");
        return ExitCode::from(crate::util::EXIT_ERROR);
    }
    let root = root_or_default(args.root.as_deref());
    let result = session(&root, args).and_then(|run| {
        let mut records = read_records(&run.base.join("records"))?;
        label(&mut records, &run.ids);
        let mut events: Vec<String> = records
            .iter()
            .filter_map(|r| r["event"].as_str().map(str::to_string))
            .collect();
        events.sort();
        events.dedup();
        let status = evaluate(&records, &run.outcomes);
        let meta = ReportMeta {
            checked: run.checked.clone(),
            claude_version: run.claude_version.clone(),
            sessions: run
                .order
                .iter()
                .map(|l| (l.clone(), run.outcomes[l].summary()))
                .collect(),
        };
        let report = run.base.join("report.toml");
        std::fs::write(&report, render_report(&meta, &status, &events))?;
        for (id, (st, evidence)) in &status {
            println!("{id}: {st} - {evidence}");
        }
        println!("real: report in {} (local only; not a CI pass)", report.display());
        Ok(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => crate::util::fail("real", &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn nonces() -> Vec<(String, String)> {
        vec![
            (SKILL_NONCE.to_string(), "n0skill".to_string()),
            (AGENT_NONCE.to_string(), "n0agent".to_string()),
        ]
    }

    /// One record of `session`, as the probe hook writes it and the run labels it.
    fn rec(session: &str, event: &str, tag: &str, input: Value, v: &BTreeMap<String, String>) -> Value {
        let mut r = probe_record(event, tag, &input, v, Some("t"), &nonces());
        r["session"] = json!(session);
        r
    }

    #[test]
    fn real_plan_lists_every_live_fact() {
        let p = plan();
        for id in [
            "V1",
            "V2",
            "V4",
            "V5",
            "V6",
            "V11",
            "V12",
            "V13",
            "V14",
            "V15",
            "V16",
            "V17",
            "F-AT",
            "AgentSession",
        ] {
            assert!(p.contains(&format!("  {id}: ")), "{id}");
        }
        assert!(p.contains("--owner-go") && p.contains("spend quota"));
    }

    #[test]
    fn real_probe_hooks_use_exec_form_with_a_path_probe() {
        let h = probe_hooks_json(Path::new("/x/xtask"), Path::new("/r"));
        let start = h["hooks"]["SessionStart"][0]["hooks"].as_array().unwrap();
        assert_eq!(start.len(), 2);
        assert_eq!(start[0]["command"], "/x/xtask");
        assert_eq!(start[1]["command"], PATH_PROBE);
        assert_eq!(start[0]["args"][0], "real-probe");
        assert!(h["hooks"]["PreToolUse"][0].get("matcher").is_none());
        assert!(h["hooks"]["SubagentStop"][0].get("matcher").is_none());
        assert!(!h.to_string().contains("async"));
    }

    #[test]
    fn real_probe_records_presence_not_values() {
        let input = json!({"session_id": "s", "source": "startup", "hook_event_name": "SessionStart",
            "prompt": "secret?", "agent_id": "a1", "last_assistant_message": "the word is n0skill"});
        let v = vars(&[
            ("CLAUDE_ENV_FILE", "/tmp/env"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ("CASTER_PROBE_TOKEN", "t1"),
        ]);
        let r = probe_record("SessionStart", "exec", &input, &v, Some("t1"), &nonces());
        assert_eq!(r["fields"]["source"], "startup");
        assert_eq!(r["fields"]["session_id"], "s");
        assert!(r["fields"].get("prompt").is_none());
        let text = r.to_string();
        assert!(!text.contains("/tmp/env") && !text.contains("secret?") && !text.contains("the word is"));
        assert!(!text.contains("n0skill") && !text.contains("\"a1\""), "{text}");
        assert_eq!(r["agent_id_set"], true);
        assert_eq!(r["nonces_in_output"], json!([SKILL_NONCE]));
        assert_eq!(r["env_file_set"], true);
        assert_eq!(r["token_matches"], true);
        assert_eq!(r["entrypoint"], "sdk-cli");
    }

    #[test]
    fn real_sessions_cap_turns_and_stay_in_print_mode() {
        let sessions = probe_sessions();
        assert_eq!(
            sessions.iter().map(|s| s.label).collect::<Vec<_>>(),
            ["probe", "control", "agent"]
        );
        for s in &sessions {
            let argv: Vec<String> = session_argv(Path::new("/p"), "id-1", s)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let after = |flag: &str| argv.iter().position(|a| a == flag).map(|i| argv[i + 1].as_str());
            assert_eq!(argv[0], "-p");
            assert_eq!(after("--plugin-dir"), Some("/p"));
            assert_eq!(after("--max-turns"), Some("8"));
            assert_eq!(after("--max-budget-usd"), Some("1.00"));
            assert_eq!(after("--permission-mode"), Some("dontAsk"));
            assert_eq!(after("--session-id"), Some("id-1"));
            for banned in ["--bg", "--background", "--resume", "-r", "--continue", "-c", "attach"] {
                assert!(!argv.iter().any(|a| a == banned), "{banned} in {argv:?}");
            }
            assert!(!argv.iter().any(|a| a == &s.prompt), "the prompt goes on stdin");
        }
        let flags = |s: &ProbeSession| -> Vec<String> {
            session_argv(Path::new("/p"), "i", s)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let probe = flags(&sessions[0]);
        assert!(probe.windows(2).any(|w| w == ["--allowedTools", "Agent"]));
        assert!(!probe.iter().any(|a| a == "--agent"));
        assert!(sessions[0].prompt.contains(&format!("\"{PLUGIN}:{PROBE_AGENT}\"")));
        assert!(sessions[1].prompt.contains(&format!("\"{PLUGIN}:{CONTROL_AGENT}\"")));
        let agent = flags(&sessions[2]);
        assert!(agent.windows(2).any(|w| w == ["--agent", "caster-real-probe:session"]));
        assert!(!agent.iter().any(|a| a == "--allowedTools"));
        assert_eq!(SESSION_TIMEOUT, Duration::from_secs(180));
    }

    #[test]
    fn real_plugin_agents_name_the_skill_by_bare_name_without_the_skill_tool() {
        let files: BTreeMap<String, String> = probe_plugin_files("n0skill", "n0agent").into_iter().collect();
        let skill = &files[&format!("skills/{SKILL}/SKILL.md")];
        let (front, body) = skill.trim_start_matches("---\n").split_once("\n---\n").unwrap();
        assert!(
            !front.contains("n0skill") && body.contains("n0skill"),
            "the nonce is in the body only"
        );
        assert!(
            !front.contains("disable-model-invocation"),
            "such a skill cannot be preloaded"
        );
        let probe = &files["agents/probe.md"];
        assert!(probe.contains(&format!("skills:\n  - {SKILL}\n")), "bare name: {probe}");
        assert!(!probe.contains(&format!("{PLUGIN}:{SKILL}")));
        let control = &files["agents/control.md"];
        assert!(control.contains(&format!("skills:\n  - {MISSING_SKILL}\n")));
        assert!(
            !files.keys().any(|k| k.contains(MISSING_SKILL)),
            "the control's skill is missing"
        );
        for name in ["probe", "control", "session"] {
            let agent = &files[&format!("agents/{name}.md")];
            assert!(agent.contains("\ntools: Glob\n"), "{name} lists Glob alone: {agent}");
            assert!(!agent.contains("Skill"), "{name} has no Skill tool");
            assert!(!agent.contains("n0skill"), "{name} never holds the skill's nonce");
        }
        assert!(files["agents/session.md"].contains("n0agent"));
        let manifest: Value = serde_json::from_str(&files[".claude-plugin/plugin.json"]).unwrap();
        assert_eq!(manifest["name"], PLUGIN);
    }

    #[test]
    fn real_project_refuses_a_marker_above_it() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("a/b/c");
        std::fs::create_dir_all(&deep).unwrap();
        // Nothing planted: whatever sits above the temp dir on this machine, nothing inside the tree is found.
        assert!(marker_above(&deep).is_none_or(|m| !m.starts_with(tmp.path())));
        for marker in PROJECT_MARKERS {
            let at = tmp.path().join("a").join(marker);
            std::fs::write(&at, "x").unwrap();
            assert_eq!(marker_above(&deep), Some(at.clone()), "{marker}");
            std::fs::remove_file(&at).unwrap();
        }
    }

    #[test]
    fn real_session_outcome_reads_the_result_line() {
        let out = json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 3,
            "total_cost_usd": 0.0412, "result": "n0agent"})
        .to_string();
        let o = session_outcome(&format!("{out}\n"), &nonces());
        assert_eq!((o.subtype.as_str(), o.is_error, o.turns), ("success", false, 3));
        assert_eq!(o.result_nonces, [AGENT_NONCE]);
        assert!(
            SessionOutcome { exit: Some(0), ..o }
                .summary()
                .starts_with("exit 0, success, 3 turns, $0.04")
        );
        let none = session_outcome("not json", &nonces());
        assert_eq!(none, SessionOutcome::default());
        assert!(
            SessionOutcome {
                timed_out: true,
                ..none
            }
            .summary()
            .contains("180 s")
        );
        assert_eq!(uuid("x").len(), 36);
        assert_eq!(&uuid("x")[14..15], "4");
    }

    #[test]
    fn real_evaluates_facts_from_records() {
        let ok = vars(&[
            ("CLAUDE_ENV_FILE", "/e"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ("CASTER_PROBE_TOKEN", "t"),
        ]);
        let start = json!({"source": "startup"});
        let sub = |ty: &str, extra: Value| {
            let mut v = json!({"agent_type": ty, "agent_id": "a1"});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };
        let mut records = Vec::new();
        for s in ["probe", "control", "agent"] {
            records.push(rec(s, "SessionStart", "exec", start.clone(), &ok));
            records.push(rec(s, "SessionStart", "path", start.clone(), &ok));
        }
        records.push(rec("probe", "PreToolUse", "exec", json!({"tool_name": "Agent"}), &ok));
        let glob = sub("caster-real-probe:probe", json!({"tool_name": "Glob"}));
        records.push(rec("probe", "PreToolUse", "exec", glob, &ok));
        records.push(rec(
            "probe",
            "SubagentStart",
            "exec",
            sub("caster-real-probe:probe", json!({})),
            &ok,
        ));
        records.push(rec(
            "probe",
            "SubagentStop",
            "exec",
            sub("caster-real-probe:probe", json!({"last_assistant_message": "n0skill"})),
            &ok,
        ));
        records.push(rec(
            "control",
            "SubagentStart",
            "exec",
            sub("caster-real-probe:control", json!({})),
            &ok,
        ));
        records.push(rec(
            "control",
            "SubagentStop",
            "exec",
            sub("caster-real-probe:control", json!({"last_assistant_message": "NONE"})),
            &ok,
        ));
        let agent_in = json!({"agent_type": "caster-real-probe:session", "last_assistant_message": "n0agent"});
        records.push(rec("agent", "Stop", "exec", agent_in, &ok));
        let sessions: BTreeMap<String, SessionOutcome> = ["probe", "control", "agent"]
            .iter()
            .map(|l| {
                (
                    l.to_string(),
                    SessionOutcome {
                        exit: Some(0),
                        subtype: "success".into(),
                        ..SessionOutcome::default()
                    },
                )
            })
            .collect();
        let s = evaluate(&records, &sessions);
        assert_eq!(s["V1"].0, "verified");
        assert_eq!(s["V4"].0, "verified");
        assert_eq!(s["V5"].0, "observed");
        assert!(s["V5"].1.contains("CLAUDE_CODE_ENTRYPOINT=sdk-cli") && s["V5"].1.contains("source=startup"));
        assert_eq!(s["V12"].0, "verified");
        assert!(s["V12"].1.contains("--bg path is not probed"));
        assert_eq!(s["V2"].0, "verified", "{:?}", s["V2"]);
        assert_eq!(s["V11"].0, "verified");
        assert!(
            s["V11"]
                .1
                .contains("caster-real-probe:control, caster-real-probe:probe"),
            "{:?}",
            s["V11"]
        );
        assert!(
            s["V11"].1.contains("none of prompt, task_prompt, description"),
            "{:?}",
            s["V11"]
        );
        assert_eq!(s["F-AT"].0, "verified", "{:?}", s["F-AT"]);
        let fat = &s["F-AT"].1;
        assert!(
            fat.contains(
                "every SubagentStart (2), SubagentStop (2) and Pre/PostToolUse of the subagents' own Glob calls (1)"
            ),
            "{fat}"
        );
        assert!(
            fat.contains("1 of 1 Pre/PostToolUse of the main sessions' Agent calls carried no agent_id"),
            "{fat}"
        );
        // A subagent's own tool call without agent_id fails F-AT.
        let mut bare_tool = records.clone();
        for r in &mut bare_tool {
            if r["fields"]["tool_name"] == "Glob" {
                r["agent_id_set"] = json!(false);
            }
        }
        assert_eq!(evaluate(&bare_tool, &sessions)["F-AT"].0, "failed");
        // No subagent tool call seen: F-AT is not probed, never verified by default.
        let no_tool: Vec<Value> = records
            .iter()
            .filter(|r| r["fields"]["tool_name"] != "Glob")
            .cloned()
            .collect();
        assert_eq!(evaluate(&no_tool, &sessions)["F-AT"].0, "not-probed");
        // V11 needs a SubagentStart of both agents.
        let one: Vec<Value> = records
            .iter()
            .filter(|r| !(r["session"] == "control" && r["event"] == "SubagentStart"))
            .cloned()
            .collect();
        assert_eq!(evaluate(&one, &sessions)["V11"].0, "not-probed");
        assert_eq!(s["AgentSession"].0, "verified", "{:?}", s["AgentSession"]);
        assert!(
            s["AgentSession"]
                .1
                .contains("agent_type=caster-real-probe:session in Stop")
        );
        assert!(s["AgentSession"].1.contains("no agent_type in SessionStart"));
        assert_eq!(s["V17"].0, "not-probed");

        // The probe's own output lacks the nonce: bare names did not preload.
        let mut failed = records.clone();
        for r in &mut failed {
            if r["event"] == "SubagentStop" {
                r["nonces_in_output"] = json!([]);
            }
            if r["event"] == "Stop" {
                r["nonces_in_output"] = json!([]);
            }
        }
        let s = evaluate(&failed, &sessions);
        assert_eq!(s["V2"].0, "failed");
        assert_eq!(s["AgentSession"].0, "failed");
        // A session that errored or ran out of turns shows nothing either way: not probed, never failed.
        let mut cut = sessions.clone();
        for o in cut.values_mut() {
            o.subtype = "error_max_turns".into();
            o.is_error = true;
        }
        let s = evaluate(&failed, &cut);
        assert_eq!(
            (s["V2"].0.as_str(), s["AgentSession"].0.as_str()),
            ("not-probed", "not-probed")
        );
        assert!(s["V2"].1.contains("error_max_turns (error)"), "{:?}", s["V2"]);
        // The control must run to a clean end for the probe's nonce to count.
        assert_eq!(evaluate(&records, &cut)["V2"].0, "not-probed");
        // The control returns the nonce: the probe leaks it, so it proves nothing.
        let mut leaky = records.clone();
        for r in &mut leaky {
            if r["event"] == "SubagentStop" {
                r["nonces_in_output"] = json!([SKILL_NONCE]);
            }
        }
        assert_eq!(evaluate(&leaky, &sessions)["V2"].0, "not-probed");
        // A Skill tool call in a probe session could have handed the nonce on.
        let mut skilled = records.clone();
        skilled.push(rec("probe", "PostToolUse", "exec", json!({"tool_name": "Skill"}), &ok));
        assert_eq!(evaluate(&skilled, &sessions)["V2"].0, "not-probed");
        // No control run: not probed either.
        let alone: Vec<Value> = records.iter().filter(|r| r["session"] != "control").cloned().collect();
        assert_eq!(evaluate(&alone, &sessions)["V2"].0, "not-probed");

        let bare = vars(&[]);
        let s = evaluate(
            &[rec("probe", "SessionStart", "exec", start.clone(), &bare)],
            &BTreeMap::new(),
        );
        assert_eq!(
            (s["V1"].0.as_str(), s["V4"].0.as_str(), s["V12"].0.as_str()),
            ("failed", "failed", "failed")
        );
        let s = evaluate(&[], &BTreeMap::new());
        assert!(s.values().all(|(st, _)| st == "not-probed"), "{s:?}");
        let meta = ReportMeta {
            checked: "2026-12-04".into(),
            claude_version: "2.1.337".into(),
            sessions: vec![("probe".into(), "exit 0".into())],
        };
        let report = render_report(&meta, &s, &[]);
        assert!(report.contains(
            "[V4]\nmethod = \"live\"\nstatus = \"not-probed\"\nchecked = \"2026-12-04\"\nclaude_version = \"2.1.337\"\n"
        ));
        assert!(report.contains("# session probe: exit 0\n"));
        let parsed: toml::Table = toml::from_str(&report).unwrap();
        assert_eq!(parsed.len(), LIVE_FACTS.len());
        assert!(parsed.contains_key("F-AT") && parsed.contains_key("AgentSession"));
    }
}
