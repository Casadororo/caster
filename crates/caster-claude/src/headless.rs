//! Short `claude -p` sessions for engine steps.

use crate::cli::{self, Call};
use caster_contracts::economy::TokenUsage;
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);
const STDERR_TAIL: usize = 8192;

/// One engine step to run in a headless Claude session.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StepSpec {
    pub cli: String,
    pub role: Role,
    pub model: String,
    pub session_id: String,
    pub cwd: PathBuf,
    pub prompt: String,
    pub max_turns: u32,
    pub timeout: Duration,
    pub json_schema: Option<PathBuf>,
    pub contract: Option<PathBuf>,
    pub allowed_tools: Vec<String>,
    pub jsonl: PathBuf,
    pub env: BTreeMap<String, String>,
    pub step: String,
    pub step_token: String,
    pub cargo_jobs: u32,
    pub inherit_auth: bool,
}

impl Default for StepSpec {
    fn default() -> Self {
        Self {
            cli: "claude".into(),
            role: Role::Lane,
            model: String::new(),
            session_id: String::new(),
            cwd: PathBuf::new(),
            prompt: String::new(),
            max_turns: 0,
            timeout: Duration::from_secs(120 * 60),
            json_schema: None,
            contract: None,
            allowed_tools: Vec::new(),
            jsonl: PathBuf::from("step.jsonl"),
            env: BTreeMap::new(),
            step: String::new(),
            step_token: String::new(),
            cargo_jobs: 2,
            inherit_auth: false,
        }
    }
}

/// The final `result` message of a headless step.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct StepResult {
    pub session_id: String,
    pub subtype: String,
    pub is_error: bool,
    pub num_turns: u64,
    pub total_cost_usd: f64,
    pub usage: Option<TokenUsage>,
    pub result: String,
    pub structured_output: Option<Value>,
    pub exit_code: Option<i32>,
}

/// The full headless command, including the CLI program.
pub fn argv(spec: &StepSpec) -> Vec<String> {
    let mut out = vec![
        program(&spec.cli),
        "-p".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--session-id".into(),
        spec.session_id.clone(),
        "--agent".into(),
        format!("caster:{}", spec.role.agent_name().unwrap_or(spec.role.as_str())),
        "--model".into(),
        spec.model.clone(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--allowedTools".into(),
        spec.allowed_tools.join(","),
        "--max-turns".into(),
        spec.max_turns.to_string(),
    ];
    if let Some(path) = &spec.json_schema {
        out.push("--json-schema".into());
        out.push(path.to_string_lossy().into_owned());
    }
    if let Some(path) = &spec.contract {
        out.push("--append-system-prompt-file".into());
        out.push(path.to_string_lossy().into_owned());
    }
    out
}

/// The full resume command, including the CLI program and the follow-up message.
pub fn resume_argv(spec: &StepSpec, message: &str) -> Vec<String> {
    vec![
        program(&spec.cli),
        "-p".into(),
        "--resume".into(),
        spec.session_id.clone(),
        message.into(),
    ]
}

/// The exact child environment, with credentials removed unless inheritance was requested.
pub fn environment(spec: &StepSpec) -> BTreeMap<String, String> {
    let mut env = spec.env.clone();
    if !spec.inherit_auth {
        env.remove("ANTHROPIC_API_KEY");
        env.remove("ANTHROPIC_AUTH_TOKEN");
    }
    env.insert("CASTER_ROLE".into(), spec.role.as_str().into());
    env.insert("CASTER_ENGINE_STEP".into(), spec.step.clone());
    if !spec.step_token.trim().is_empty() {
        env.insert("CASTER_STEP_TOKEN".into(), spec.step_token.clone());
    }
    env.insert(
        "CARGO_BUILD_JOBS".into(),
        if spec.cargo_jobs == 0 { 2 } else { spec.cargo_jobs }.to_string(),
    );
    env
}

/// Spawns a step, writes every stdout line to its JSONL, and returns its final result.
pub fn spawn(spec: impl Borrow<StepSpec>) -> Result<StepResult, CasterError> {
    let spec = spec.borrow();
    if !spec.cwd.is_dir() {
        return Err(error(
            ErrorCode::NotFound,
            "headless step: the working directory does not exist",
        ));
    }
    if let Some(parent) = spec.jsonl.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            error(
                ErrorCode::Io,
                format!("cannot create {}: {}", parent.display(), e.kind()),
            )
        })?;
    }
    let file = std::fs::File::create(&spec.jsonl).map_err(|e| {
        error(
            ErrorCode::Io,
            format!("cannot write {}: {}", spec.jsonl.display(), e.kind()),
        )
    })?;
    let full = argv(spec);
    let args: Vec<&str> = full[1..].iter().map(String::as_str).collect();
    let env = environment(spec);
    let mut child = None;
    for candidate in cli::candidates(&full[0]) {
        let call = Call::new(&args).cwd(Some(&spec.cwd));
        let mut cmd = cli::command(&candidate, &call);
        cmd.env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::proc::hide_window(&mut cmd);
        match cmd.spawn() {
            Ok(c) => {
                child = Some(c);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(error(
                    ErrorCode::ProviderUnavailable,
                    format!("headless step: claude could not be started: {e}"),
                ));
            }
        }
    }
    let mut child = child.ok_or_else(|| {
        error(
            ErrorCode::ProviderUnavailable,
            "headless step: the claude CLI could not be started (is it installed and on PATH?)",
        )
    })?;
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(spec.prompt.as_bytes())
    {
        kill_tree(&mut child);
        let _ = child.wait();
        return Err(error(
            ErrorCode::Io,
            format!("headless step: cannot write the prompt: {e}"),
        ));
    }

    let final_result = Arc::new(Mutex::new(None::<Value>));
    let (out_tx, out_rx) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        let result = Arc::clone(&final_result);
        std::thread::spawn(move || {
            let mut file = file;
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches(['\n', '\r']);
                if line.trim().is_empty() {
                    continue;
                }
                if writeln!(file, "{line}").and_then(|()| file.flush()).is_err() {
                    break;
                }
                if let Ok(v) = serde_json::from_str::<Value>(line)
                    && v.get("type").and_then(Value::as_str) == Some("result")
                {
                    *result.lock().unwrap_or_else(|p| p.into_inner()) = Some(v);
                }
            }
            let _ = out_tx.send(());
        });
    } else {
        let _ = out_tx.send(());
    }

    let stderr = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (err_tx, err_rx) = mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        let tail = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut tail = tail.lock().unwrap_or_else(|p| p.into_inner());
                        tail.extend_from_slice(&chunk[..n]);
                        let excess = tail.len().saturating_sub(STDERR_TAIL);
                        tail.drain(..excess);
                    }
                }
            }
            let _ = err_tx.send(());
        });
    } else {
        let _ = err_tx.send(());
    }

    let deadline = Instant::now() + spec.timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                kill_tree(&mut child);
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                return Err(error(
                    ErrorCode::Internal,
                    format!("headless step: cannot wait for claude: {e}"),
                ));
            }
        }
    };
    let _ = out_rx.recv_timeout(DRAIN_AFTER_EXIT);
    let _ = err_rx.recv_timeout(DRAIN_AFTER_EXIT);
    if timed_out {
        return Err(error(
            ErrorCode::ProviderUnavailable,
            format!("headless step timed out after {} s", spec.timeout.as_secs()),
        ));
    }
    let code = status.and_then(|s| s.code());
    let value = final_result
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .ok_or_else(|| {
            let tail = stderr.lock().unwrap_or_else(|p| p.into_inner());
            let detail = crate::util::one_line(String::from_utf8_lossy(&tail).trim(), 200);
            error(
                ErrorCode::ExecutorFailed,
                if detail.is_empty() {
                    "headless step ended without a result message".into()
                } else {
                    format!("headless step ended without a result message: {detail}")
                },
            )
        })?;
    let mut result = parse_result(&value).ok_or_else(|| {
        error(
            ErrorCode::ExecutorFailed,
            "headless step ended with an invalid result message",
        )
    })?;
    result.exit_code = code;
    Ok(result)
}

/// Parses one final `result` stream message.
pub fn parse_result(v: &Value) -> Option<StepResult> {
    if v.get("type").and_then(Value::as_str) != Some("result") {
        return None;
    }
    Some(StepResult {
        session_id: v.get("session_id").and_then(Value::as_str).unwrap_or_default().into(),
        subtype: v.get("subtype").and_then(Value::as_str).unwrap_or_default().into(),
        is_error: v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
        num_turns: v.get("num_turns").and_then(Value::as_u64).unwrap_or(0),
        total_cost_usd: v.get("total_cost_usd").and_then(Value::as_f64).unwrap_or(0.0),
        usage: v.get("usage").and_then(usage),
        result: v.get("result").and_then(Value::as_str).unwrap_or_default().into(),
        structured_output: v.get("structured_output").cloned(),
        exit_code: None,
    })
}

// CR: caster_formats::stream::usage - CAP001 forbids this tier-2 dependency.
fn usage(v: &Value) -> Option<TokenUsage> {
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    let output = n("output_tokens").or_else(|| n("completion_tokens"));
    let input = n("input_tokens").or_else(|| n("prompt_tokens"));
    if output.is_none() && input.is_none() {
        return None;
    }
    let cache_write = n("cache_creation_input_tokens").unwrap_or(0);
    let explicit_read = n("cache_read_input_tokens");
    let included_read = n("cached_input_tokens").or_else(|| {
        v.get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64)
    });
    let input = input.unwrap_or(0);
    let (input, cache_read) = match (explicit_read, included_read) {
        (Some(r), _) => (input, r),
        (None, Some(r)) => (input.saturating_sub(r), r),
        (None, None) => (input, 0),
    };
    Some(TokenUsage::new(input, cache_write, cache_read, output.unwrap_or(0)))
}

fn program(cli: &str) -> String {
    let cli = cli.trim();
    if cli.is_empty() { "claude".into() } else { cli.into() }
}

fn error(code: ErrorCode, message: impl Into<String>) -> CasterError {
    CasterError::new(code, message)
}

fn kill_tree(child: &mut Child) {
    crate::proc::kill_tree(child);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> StepSpec {
        StepSpec {
            role: Role::Reviewer,
            model: "sonnet".into(),
            session_id: "11111111-1111-1111-1111-111111111111".into(),
            cwd: PathBuf::from("worktree"),
            max_turns: 60,
            json_schema: Some(PathBuf::from("schema.json")),
            contract: Some(PathBuf::from("contract.md")),
            allowed_tools: vec!["Read".into(), "Bash".into()],
            ..StepSpec::default()
        }
    }

    #[test]
    fn headless_argv_is_the_designed_command() {
        let args = argv(&spec());
        assert_eq!(
            args,
            [
                "claude",
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--session-id",
                "11111111-1111-1111-1111-111111111111",
                "--agent",
                "caster:reviewer",
                "--model",
                "sonnet",
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Read,Bash",
                "--max-turns",
                "60",
                "--json-schema",
                "schema.json",
                "--append-system-prompt-file",
                "contract.md",
            ]
        );
        let lane = argv(&StepSpec {
            role: Role::Lane,
            json_schema: None,
            contract: None,
            ..spec()
        });
        assert!(!lane.iter().any(|a| a == "--json-schema"));
        assert!(lane.contains(&"caster:lane".into()));
    }

    #[test]
    fn headless_env_drops_api_keys_unless_inherit() {
        let mut spec = spec();
        spec.env.insert("ANTHROPIC_API_KEY".into(), "one".into());
        spec.env.insert("ANTHROPIC_AUTH_TOKEN".into(), "two".into());
        spec.env.insert("PATH".into(), "bin".into());
        spec.step = "review".into();
        spec.step_token = "nonce".into();
        let env = environment(&spec);
        assert!(!env.contains_key("ANTHROPIC_API_KEY"));
        assert!(!env.contains_key("ANTHROPIC_AUTH_TOKEN"));
        assert_eq!(env.get("PATH").map(String::as_str), Some("bin"));
        assert_eq!(env.get("CASTER_ROLE").map(String::as_str), Some("reviewer"));
        assert_eq!(env.get("CASTER_ENGINE_STEP").map(String::as_str), Some("review"));
        assert_eq!(env.get("CASTER_STEP_TOKEN").map(String::as_str), Some("nonce"));
        assert_eq!(env.get("CARGO_BUILD_JOBS").map(String::as_str), Some("2"));
        spec.inherit_auth = true;
        let env = environment(&spec);
        assert_eq!(env.get("ANTHROPIC_API_KEY").map(String::as_str), Some("one"));
        assert_eq!(env.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str), Some("two"));
    }

    #[test]
    fn headless_resume_argv_carries_the_session_and_message() {
        assert_eq!(
            resume_argv(&spec(), "Continue after the stall"),
            [
                "claude",
                "-p",
                "--resume",
                "11111111-1111-1111-1111-111111111111",
                "Continue after the stall"
            ]
        );
    }
}
