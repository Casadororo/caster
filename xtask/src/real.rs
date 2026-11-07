//! `xtask real`: confirms the `live` facts of architecture §20 against a real Claude Code. Local only, and only
//! with the owner's go, because it starts a print-mode session that spends quota (architecture §17). It is
//! never part of a CI pass.
//!
//! Without `--owner-go` it prints the plan (each live fact and how it is probed) and exits 2. With it:
//!
//! 1. it builds a probe plugin under `build/real/<stamp>/` whose hooks run this xtask binary in its hidden
//!    `real-probe` mode, in the exec form caster's plugin uses (`command` plus `args`), plus one SessionStart
//!    hook that names a copy of the binary by bare name on a private PATH dir (V1);
//! 2. it runs one `claude -p` session with that plugin in a throw-away git repository, with a random probe
//!    token in the session's environment (V12);
//! 3. each hook records its event, the top-level keys of its input, a few non-secret fields (`source`,
//!    `agent_type`, `hook_event_name`) and the presence of selected variables; nothing else of the environment
//!    is read, and no value of it is written except `CLAUDE_CODE_ENTRYPOINT`;
//! 4. it writes `build/real/<stamp>/report.toml` with a status per fact (`verified`, `failed`, `observed` or
//!    `not-probed`) for integration to merge into `fixtures/claude-code-facts.toml`.

use crate::util::root_or_default;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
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
        "not probed: needs a subagent launch",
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
        "not probed: needs a subagent launch",
    ),
    (
        "V12",
        "The session's environment reaches hook processes",
        "the session carries a random token; hooks record a match",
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
const RECORDED_FIELDS: &[&str] = &["hook_event_name", "source", "agent_type"];

/// The name of the private PATH copy of the probe binary (V1).
const PATH_PROBE: &str = "caster-real-probe";

/// How long the probe session may run.
const SESSION_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Default, clap::Args)]
pub struct RealArgs {
    /// The owner's go: start a real print-mode session, which spends quota. Without it, only the plan prints.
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

/// The plan, one line per fact.
pub fn plan() -> String {
    let mut s = String::from("xtask real: live facts of architecture §20\n");
    for (id, fact, probe) in LIVE_FACTS {
        s.push_str(&format!("  {id}: {fact}\n      probe: {probe}\n"));
    }
    s.push_str("Starts one `claude -p` session (spends quota). Re-run with --owner-go to proceed.\n");
    s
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

/// What one hook records, from its input and the presence of selected variables.
pub fn probe_record(
    event: &str,
    tag: &str,
    input: &Value,
    vars: &BTreeMap<String, String>,
    token: Option<&str>,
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
    json!({
        "event": event,
        "tag": tag,
        "input_keys": keys,
        "fields": fields,
        "env_file_set": vars.get("CLAUDE_ENV_FILE").is_some_and(|v| !v.is_empty()),
        "entrypoint": vars.get("CLAUDE_CODE_ENTRYPOINT"),
        "claudecode_set": vars.contains_key("CLAUDECODE"),
        "token_matches": token.is_some_and(|t| vars.get("CASTER_PROBE_TOKEN").map(String::as_str) == Some(t)),
    })
}

/// The status of each fact from the records.
pub fn evaluate(records: &[Value]) -> BTreeMap<&'static str, (String, String)> {
    let mut out = BTreeMap::new();
    let start: Vec<&Value> = records.iter().filter(|r| r["event"] == "SessionStart").collect();
    let fired = !records.is_empty();
    let by_tag = |tag: &str| start.iter().any(|r| r["tag"] == tag);
    out.insert(
        "V1",
        if by_tag("path") {
            (
                "verified".to_string(),
                "a bare-name exec-form hook ran from PATH".to_string(),
            )
        } else if by_tag("exec") {
            (
                "failed".to_string(),
                "the absolute-path hook ran, the bare-name one did not".to_string(),
            )
        } else {
            ("not-probed".to_string(), "no SessionStart hook ran".to_string())
        },
    );
    out.insert(
        "V4",
        match start.first() {
            Some(r) if r["env_file_set"] == true => (
                "verified".to_string(),
                "CLAUDE_ENV_FILE set in SessionStart".to_string(),
            ),
            Some(_) => (
                "failed".to_string(),
                "CLAUDE_ENV_FILE absent in SessionStart".to_string(),
            ),
            None => ("not-probed".to_string(), "no SessionStart hook ran".to_string()),
        },
    );
    let entry = records
        .iter()
        .find_map(|r| r["entrypoint"].as_str())
        .unwrap_or("(unset)");
    let source = start
        .iter()
        .find_map(|r| r["fields"]["source"].as_str())
        .unwrap_or("(none)");
    out.insert(
        "V5",
        if fired {
            (
                "observed".to_string(),
                format!("print session: CLAUDE_CODE_ENTRYPOINT={entry}, SessionStart source={source}"),
            )
        } else {
            ("not-probed".to_string(), "no hook ran".to_string())
        },
    );
    out.insert(
        "V12",
        if !fired {
            ("not-probed".to_string(), "no hook ran".to_string())
        } else if records.iter().all(|r| r["token_matches"] == true) {
            (
                "verified".to_string(),
                "the session's environment reached every hook (the --bg path is not probed)".to_string(),
            )
        } else {
            (
                "failed".to_string(),
                "a hook did not see the session's environment".to_string(),
            )
        },
    );
    for (id, _, probe) in LIVE_FACTS {
        out.entry(*id)
            .or_insert_with(|| ("not-probed".to_string(), (*probe).to_string()));
    }
    out
}

/// The report file.
pub fn render_report(status: &BTreeMap<&'static str, (String, String)>, events: &[String]) -> String {
    let mut s = format!(
        "# xtask real: probe results (local only). Hooks seen: {}.\n",
        if events.is_empty() {
            "none".to_string()
        } else {
            events.join(", ")
        }
    );
    for (id, (st, evidence)) in status {
        s.push_str(&format!(
            "\n[{id}]\nmethod = \"live\"\nstatus = \"{st}\"\nevidence = {}\n",
            toml::Value::String(evidence.clone())
        ));
    }
    s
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
    let rec = probe_record(&args.event, &args.tag, &input, &vars, token.as_deref().map(str::trim));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file = args.record.join(format!("{}-{}-{nanos}.json", args.event, args.tag));
    let _ = std::fs::write(file, rec.to_string());
    ExitCode::SUCCESS
}

fn session(root: &Path, args: &RealArgs) -> Result<PathBuf> {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let base = root.join("build/real").join(stamp);
    let record = base.join("records");
    let plugin = base.join("plugin");
    let project = base.join("project");
    let bin_dir = base.join("bin");
    for d in [
        &record,
        &plugin.join(".claude-plugin"),
        &plugin.join("hooks"),
        &project,
        &bin_dir,
    ] {
        std::fs::create_dir_all(d).with_context(|| format!("cannot create {}", d.display()))?;
    }
    let me = std::env::current_exe().context("cannot locate the xtask binary")?;
    let copy = bin_dir.join(format!("{PATH_PROBE}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&me, &copy).context("cannot copy the probe binary")?;
    let token = format!("{:x}", sha2_digest(&format!("{}{:?}", base.display(), Instant::now())));
    std::fs::write(record.join("token"), &token)?;
    std::fs::write(
        plugin.join(".claude-plugin/plugin.json"),
        json!({"name": "caster-real-probe", "version": "0.0.0", "description": "Records hook inputs for xtask real."})
            .to_string(),
    )?;
    std::fs::write(
        plugin.join("hooks/hooks.json"),
        serde_json::to_string_pretty(&probe_hooks_json(&me, &record))?,
    )?;
    let mut git = Command::new("git");
    git.current_dir(&project)
        .args(["-c", "init.defaultBranch=main", "init", "-q"]);
    crate::util::output(&mut git, "git init")?;

    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin_dir.clone()];
    dirs.extend(std::env::split_paths(&path));
    let mut cmd = Command::new(&args.claude);
    cmd.current_dir(&project)
        .args(["-p", "--plugin-dir"])
        .arg(&plugin)
        .args([
            "--output-format",
            "json",
            "Reply with the single word ok. Do not use any tool.",
        ])
        .env("PATH", std::env::join_paths(dirs)?)
        .env("CASTER_PROBE_TOKEN", &token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    println!("real: starting one print-mode session in {}", project.display());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("cannot start {}", args.claude.display()))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            println!("real: the session ended ({status})");
            break;
        }
        if started.elapsed() > SESSION_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("the session did not end within {}s", SESSION_TIMEOUT.as_secs());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(base)
}

fn sha2_digest(text: &str) -> u128 {
    use sha2::Digest;
    let d = sha2::Sha256::digest(text.as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&d[..16]);
    u128::from_be_bytes(b)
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

pub fn run(args: &RealArgs) -> ExitCode {
    if !args.owner_go {
        print!("{}", plan());
        eprintln!("real: needs the owner's go (--owner-go)");
        return ExitCode::from(crate::util::EXIT_ERROR);
    }
    let root = root_or_default(args.root.as_deref());
    let result = session(&root, args).and_then(|base| {
        let records = read_records(&base.join("records"))?;
        let mut events: Vec<String> = records
            .iter()
            .filter_map(|r| r["event"].as_str().map(str::to_string))
            .collect();
        events.sort();
        events.dedup();
        let status = evaluate(&records);
        let report = base.join("report.toml");
        std::fs::write(&report, render_report(&status, &events))?;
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

    #[test]
    fn real_plan_lists_every_live_fact() {
        let p = plan();
        for id in [
            "V1", "V2", "V4", "V5", "V6", "V11", "V12", "V13", "V14", "V15", "V16", "V17",
        ] {
            assert!(p.contains(&format!("  {id}: ")), "{id}");
        }
        assert!(p.contains("--owner-go"));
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
        assert!(!h.to_string().contains("async"));
    }

    #[test]
    fn real_probe_records_presence_not_values() {
        let input =
            json!({"session_id": "s", "source": "startup", "hook_event_name": "SessionStart", "prompt": "secret?"});
        let v = vars(&[
            ("CLAUDE_ENV_FILE", "/tmp/env"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ("CASTER_PROBE_TOKEN", "t1"),
        ]);
        let r = probe_record("SessionStart", "exec", &input, &v, Some("t1"));
        assert_eq!(r["fields"]["source"], "startup");
        assert!(r["fields"].get("prompt").is_none());
        assert!(!r.to_string().contains("/tmp/env") && !r.to_string().contains("secret?"));
        assert_eq!(r["env_file_set"], true);
        assert_eq!(r["token_matches"], true);
        assert_eq!(r["entrypoint"], "sdk-cli");
    }

    #[test]
    fn real_evaluates_facts_from_records() {
        let ok = vars(&[
            ("CLAUDE_ENV_FILE", "/e"),
            ("CLAUDE_CODE_ENTRYPOINT", "sdk-cli"),
            ("CASTER_PROBE_TOKEN", "t"),
        ]);
        let input = json!({"source": "startup"});
        let records = vec![
            probe_record("SessionStart", "exec", &input, &ok, Some("t")),
            probe_record("SessionStart", "path", &input, &ok, Some("t")),
            probe_record("Stop", "exec", &json!({}), &ok, Some("t")),
        ];
        let s = evaluate(&records);
        assert_eq!(s["V1"].0, "verified");
        assert_eq!(s["V4"].0, "verified");
        assert_eq!(s["V5"].0, "observed");
        assert!(s["V5"].1.contains("CLAUDE_CODE_ENTRYPOINT=sdk-cli") && s["V5"].1.contains("source=startup"));
        assert_eq!(s["V12"].0, "verified");
        assert_eq!(s["V17"].0, "not-probed");

        let bare = vars(&[]);
        let s = evaluate(&[probe_record("SessionStart", "exec", &input, &bare, Some("t"))]);
        assert_eq!(
            (s["V1"].0.as_str(), s["V4"].0.as_str(), s["V12"].0.as_str()),
            ("failed", "failed", "failed")
        );
        let s = evaluate(&[]);
        assert!(s.values().all(|(st, _)| st == "not-probed"));
        let report = render_report(&s, &[]);
        assert!(report.contains("[V4]\nmethod = \"live\"\nstatus = \"not-probed\"\n"));
        let parsed: toml::Table = toml::from_str(&report).unwrap();
        assert_eq!(parsed.len(), LIVE_FACTS.len());
    }
}
