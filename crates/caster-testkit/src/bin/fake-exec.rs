//! `fake-exec`: a stand-in `claude` CLI for the headless and engine tests. It emits a scripted stream-json run,
//! or dumps its environment in `env-dump` mode (architecture §7.16).
//!
//! The headless runner spawns it in place of `claude`, with Claude Code's own flags, so unknown arguments are
//! ignored. Every setting therefore has an argument form and a variable form (the variable form survives the
//! runner's scrubbed environment):
//!
//! | Setting | Argument | Variable | Default |
//! |---|---|---|---|
//! | mode | `env-dump` or `sleep`, or a binary name ending in `env-dump` | `FAKE_EXEC_MODE=env-dump\|stream\|sleep` | `stream` |
//! | script | `--script <file>` (one JSON line per line) | `FAKE_EXEC_SCRIPT` | a built-in run |
//! | slice ID for `{id}` | `--id <ID>` | `FAKE_EXEC_ID` | `S1` |
//! | delay between lines | `--delay-ms <n>` | `FAKE_EXEC_DELAY_MS` | 0 |
//! | exit code | `--exit <n>` | `FAKE_EXEC_EXIT` | 0 |
//! | commit a file in cwd | `--commit <path>` | `FAKE_EXEC_COMMIT` | none |
//! | that commit's message | none | `FAKE_EXEC_COMMIT_MESSAGE` | `fake-exec: add file` |
//! | merge a branch into cwd first (`git merge --no-edit -X ours`) | none | `FAKE_EXEC_MERGE` | none |
//! | a queue of runs | none | `FAKE_EXEC_QUEUE` (a directory) | none |
//! | sleeping child PID file | `--child-pid-file <path>` | `FAKE_EXEC_CHILD_PID_FILE` | none |
//! | own PID file | `--pid-file <path>` | `FAKE_EXEC_PID_FILE` | none |
//! | environment dump file (the stream goes on) | `--env-file <path>` | `FAKE_EXEC_ENV_FILE` | none |
//! | hold line `n` (after the first) until the file `<value>.<n>` exists: a test's release, at most 300 s | none | `FAKE_EXEC_GATE` (a path prefix) | none |
//! | never read stdin | `--no-stdin` | `FAKE_EXEC_NO_STDIN=1` | off |
//! | what `--version` prints (empty: nothing) | none | `FAKE_EXEC_VERSION` | `0.0.0-fake (Claude Code)` |
//! | the contract nonce echo (first line, or the schema's `contract_nonce` field) | none | `FAKE_EXEC_ECHO` (`auto`, `off`, or a value to echo instead) | `auto` |
//!
//! In a script, `{id}`, `{session}`, `{cwd}`, `{prompt}`, `{head}` (the cwd's `HEAD` after the commit, empty
//! outside a repository) and `{nonce}` (the contract nonce of the `--append-system-prompt-file` file, empty when it
//! names none) are replaced (JSON-escaped). `env-dump` prints one JSON object
//! `{"args": [...], "cwd": "...", "env": {...}}` with the variables sorted by name; `--env-file` writes the same
//! object to a file before the stream.
//!
//! **A queue** plays different runs in turn, for a caller that starts the fake several times with one
//! environment (an engine's steps and their resumes). Each run takes the first `*.jsonl` file of the
//! `FAKE_EXEC_QUEUE` directory, by name, and renames it to `*.jsonl.taken`: that file is its script. A file
//! `<name>.env` beside it (`NAME=value` lines; `\n` in a value is a newline) sets `FAKE_EXEC_*` variables for that
//! run only. A run that finds the queue empty fails with exit code 2. Only a session run (`-p` or `--print` among
//! the arguments) takes from the queue: another call of the same CLI (`claude agents --json`, which the status
//! collector makes) plays as if there were no queue.
//!
//! **`--version`** outside a session run prints `FAKE_EXEC_VERSION` (or its default) on one line and exits 0.
//!
//! **The contract nonce** (specialists §9.2). The fake plays a model its contract reached: when its prompt asks
//! for the `contract nonce` and the contract file names one (`Contract nonce: <nonce>`), every `result` line's
//! `result` gets the nonce as its first line (`FAKE_EXEC_ECHO=auto`). A run whose `--json-schema` has the
//! engine's `contract_nonce` property echoes in that field instead, as Claude Code makes a model fill a required
//! property: every `StructuredOutput` call's input, and a `result` line's `structured_output` and its `result`
//! when that is a JSON object (the output's text, as Claude Code writes it), get the field. `off` leaves the run as
//! it is; any other value is echoed instead of the nonce.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

const SESSION: &str = "fake-session-0001";

/// What `--version` prints by default.
const VERSION: &str = "0.0.0-fake (Claude Code)";

/// The contract line that names the nonce (`caster-templates`' specialist block).
const NONCE_LINE: &str = "Contract nonce: ";

/// The property the engine adds to the schema of a structured step it asks for the nonce
/// (`caster_engine::claude::NONCE_FIELD`).
const NONCE_FIELD: &str = "contract_nonce";

/// The tool through which a structured step returns its output (`caster_engine::claude::SCHEMA_TOOL`).
const SCHEMA_TOOL: &str = "StructuredOutput";

#[derive(Debug, Default)]
struct Opts {
    env_dump: bool,
    sleep: bool,
    script: Option<PathBuf>,
    id: Option<String>,
    delay_ms: u64,
    exit: u8,
    commit: Option<String>,
    commit_message: Option<String>,
    merge: Option<String>,
    child_pid_file: Option<PathBuf>,
    pid_file: Option<PathBuf>,
    env_file: Option<PathBuf>,
    gate: Option<PathBuf>,
    no_stdin: bool,
    /// The `--append-system-prompt-file` file.
    contract: Option<PathBuf>,
    /// The `--json-schema` has [`NONCE_FIELD`] among its properties.
    nonce_field: bool,
    /// `FAKE_EXEC_ECHO`: `None` for `auto`.
    echo: Option<String>,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut vars: BTreeMap<String, String> = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect();
    let session_run = args.iter().skip(1).any(|a| a == "-p" || a == "--print");
    if let Some(dir) = vars
        .get("FAKE_EXEC_QUEUE")
        .filter(|v| session_run && !v.is_empty())
        .cloned()
    {
        match take_from_queue(Path::new(&dir)) {
            Ok(set) => vars.extend(set),
            Err(msg) => {
                eprintln!("fake-exec: {msg}");
                return ExitCode::from(2);
            }
        }
    }
    if !session_run && args.iter().skip(1).any(|a| a == "--version") {
        let version = vars.get("FAKE_EXEC_VERSION").map_or(VERSION, String::as_str);
        if !version.is_empty() {
            println!("{version}");
        }
        return ExitCode::SUCCESS;
    }
    let opts = match parse(&args, &vars) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("fake-exec: {msg}");
            return ExitCode::from(2);
        }
    };
    if opts.sleep {
        std::thread::sleep(Duration::from_secs(60));
        return ExitCode::SUCCESS;
    }
    if let Some(path) = &opts.pid_file
        && let Err(e) = std::fs::write(path, std::process::id().to_string())
    {
        eprintln!("fake-exec: write {}: {e}", path.display());
        return ExitCode::from(3);
    }
    if let Some(path) = &opts.child_pid_file
        && let Err(msg) = spawn_sleeper(path)
    {
        eprintln!("fake-exec: {msg}");
        return ExitCode::from(3);
    }
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let dump = json!({ "args": args.get(1..).unwrap_or_default(), "cwd": cwd, "env": vars });
    if let Some(path) = &opts.env_file
        && let Err(e) = std::fs::write(path, dump.to_string())
    {
        eprintln!("fake-exec: write {}: {e}", path.display());
        return ExitCode::from(3);
    }
    let mut prompt = String::new();
    if !opts.no_stdin {
        let _ = std::io::stdin().read_to_string(&mut prompt);
    }
    let mut out = std::io::stdout().lock();
    if opts.env_dump {
        let _ = writeln!(out, "{dump}");
        let _ = out.flush();
        return ExitCode::from(opts.exit);
    }
    if let Some(branch) = &opts.merge
        && let Err(msg) = merge_branch(branch)
    {
        eprintln!("fake-exec: {msg}");
        return ExitCode::from(3);
    }
    if let Some(path) = &opts.commit
        && let Err(msg) = commit_file(path, opts.commit_message.as_deref())
    {
        eprintln!("fake-exec: {msg}");
        return ExitCode::from(3);
    }
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let lines = match &opts.script {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string)
                .collect(),
            Err(e) => {
                eprintln!("fake-exec: cannot read the script {}: {e}", path.display());
                return ExitCode::from(2);
            }
        },
        None => builtin_script(),
    };
    let id = opts.id.as_deref().unwrap_or("S1");
    let nonce = opts.contract.as_deref().and_then(contract_nonce).unwrap_or_default();
    let echo = match opts.echo.as_deref() {
        _ if !prompt.contains("contract nonce") => None,
        None | Some("auto") => Some(nonce.clone()).filter(|n| !n.is_empty()),
        Some("off") => None,
        Some(other) => Some(other.to_string()),
    };
    for (n, line) in lines.iter().enumerate() {
        if n > 0 && opts.delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(opts.delay_ms));
        }
        if n > 0
            && let Some(gate) = &opts.gate
        {
            // A caller that must act while the run is open releases each line by creating `<gate>.<n>`; the cap
            // keeps a forgotten release from leaving a process behind.
            let mut file = gate.clone().into_os_string();
            file.push(format!(".{n}"));
            let file = PathBuf::from(file);
            let until = std::time::Instant::now() + Duration::from_secs(300);
            while !file.exists() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let line = substitute(line, id, &cwd, &prompt)
            .replace("{head}", &head)
            .replace("{nonce}", &nonce);
        let line = match &echo {
            Some(said) if opts.nonce_field => in_field(&line, said),
            Some(first) => echoed(&line, first),
            None => line,
        };
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            // The reader went away; a vendor CLI would stop too.
            return ExitCode::from(opts.exit);
        }
    }
    ExitCode::from(opts.exit)
}

fn parse(args: &[String], vars: &BTreeMap<String, String>) -> Result<Opts, String> {
    let mut o = Opts {
        env_dump: args.first().is_some_and(|a| {
            std::path::Path::new(a)
                .file_stem()
                .is_some_and(|s| s.to_string_lossy().ends_with("env-dump"))
        }),
        ..Opts::default()
    };
    match vars.get("FAKE_EXEC_MODE").map(String::as_str) {
        Some("env-dump") => o.env_dump = true,
        Some("sleep") => o.sleep = true,
        Some("stream") | Some("") | None => {}
        Some(other) => return Err(format!("unknown FAKE_EXEC_MODE {other:?}")),
    }
    o.script = vars
        .get("FAKE_EXEC_SCRIPT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    o.id = vars.get("FAKE_EXEC_ID").filter(|v| !v.is_empty()).cloned();
    if let Some(v) = vars.get("FAKE_EXEC_DELAY_MS").filter(|v| !v.is_empty()) {
        o.delay_ms = v
            .parse()
            .map_err(|_| format!("FAKE_EXEC_DELAY_MS is not a number: {v:?}"))?;
    }
    if let Some(v) = vars.get("FAKE_EXEC_EXIT").filter(|v| !v.is_empty()) {
        o.exit = v
            .parse()
            .map_err(|_| format!("FAKE_EXEC_EXIT is not an exit code: {v:?}"))?;
    }
    o.commit = vars.get("FAKE_EXEC_COMMIT").filter(|v| !v.is_empty()).cloned();
    o.commit_message = vars.get("FAKE_EXEC_COMMIT_MESSAGE").filter(|v| !v.is_empty()).cloned();
    o.merge = vars.get("FAKE_EXEC_MERGE").filter(|v| !v.is_empty()).cloned();
    o.child_pid_file = vars
        .get("FAKE_EXEC_CHILD_PID_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    o.pid_file = vars
        .get("FAKE_EXEC_PID_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    o.env_file = vars
        .get("FAKE_EXEC_ENV_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    o.gate = vars.get("FAKE_EXEC_GATE").filter(|v| !v.is_empty()).map(PathBuf::from);
    o.no_stdin = vars.get("FAKE_EXEC_NO_STDIN").is_some_and(|v| v == "1");
    o.echo = vars.get("FAKE_EXEC_ECHO").filter(|v| !v.is_empty()).cloned();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "env-dump" => o.env_dump = true,
            "sleep" => o.sleep = true,
            "--script" => o.script = Some(PathBuf::from(value("--script")?)),
            "--id" => o.id = Some(value("--id")?),
            "--delay-ms" => {
                let v = value("--delay-ms")?;
                o.delay_ms = v.parse().map_err(|_| format!("--delay-ms is not a number: {v:?}"))?;
            }
            "--exit" => {
                let v = value("--exit")?;
                o.exit = v.parse().map_err(|_| format!("--exit is not an exit code: {v:?}"))?;
            }
            "--commit" => o.commit = Some(value("--commit")?),
            "--child-pid-file" => o.child_pid_file = Some(PathBuf::from(value("--child-pid-file")?)),
            "--pid-file" => o.pid_file = Some(PathBuf::from(value("--pid-file")?)),
            "--env-file" => o.env_file = Some(PathBuf::from(value("--env-file")?)),
            "--no-stdin" => o.no_stdin = true,
            "--append-system-prompt-file" => {
                o.contract = Some(PathBuf::from(value("--append-system-prompt-file")?));
            }
            "--json-schema" => {
                let schema = serde_json::from_str::<Value>(&value("--json-schema")?).unwrap_or_default();
                o.nonce_field = schema["properties"].get(NONCE_FIELD).is_some();
            }
            // A vendor flag: ignored.
            _ => {}
        }
    }
    Ok(o)
}

/// Takes the next run of a queue: the first `*.jsonl` by name, renamed to `*.jsonl.taken` (a rename that fails
/// means another run took it first: the next file is tried). Returns the variables of the run: its script, and
/// those of its `.env` file.
fn take_from_queue(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read the queue {}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    names.sort();
    for script in names {
        let taken = script.with_extension("jsonl.taken");
        if std::fs::rename(&script, &taken).is_err() {
            continue;
        }
        let mut set = BTreeMap::new();
        set.insert("FAKE_EXEC_SCRIPT".to_string(), taken.to_string_lossy().into_owned());
        if let Ok(text) = std::fs::read_to_string(script.with_extension("env")) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                if let Some((k, v)) = line.split_once('=') {
                    set.insert(k.trim().to_string(), v.replace("\\n", "\n"));
                }
            }
        }
        return Ok(set);
    }
    Err(format!("the queue {} is empty", dir.display()))
}

fn spawn_sleeper(path: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("find fake-exec: {e}"))?;
    let child = Command::new(exe)
        .arg("sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn sleeping child: {e}"))?;
    std::fs::write(path, child.id().to_string()).map_err(|e| format!("write {}: {e}", path.display()))
}

/// The nonce a contract file names on its last `Contract nonce: ` line; `None` without one.
fn contract_nonce(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(NONCE_LINE))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// A stream line with `first` put as the first line of its final message, when it is a `result` line.
fn echoed(line: &str, first: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else {
        return line.to_string();
    };
    if v.get("type").and_then(Value::as_str) != Some("result") {
        return line.to_string();
    }
    let text = v.get("result").and_then(Value::as_str).unwrap_or_default();
    v["result"] = json!(format!("{first}\n{text}"));
    v.to_string()
}

/// A stream line with `said` as the structured output's [`NONCE_FIELD`]: in every [`SCHEMA_TOOL`] call's input of
/// an `assistant` line, and in a `result` line's `structured_output` and its `result` when that parses as a JSON
/// object.
fn in_field(line: &str, said: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else {
        return line.to_string();
    };
    let put = |out: &mut Value| {
        if let Some(o) = out.as_object_mut() {
            o.insert(NONCE_FIELD.into(), json!(said));
        }
    };
    match v.get("type").and_then(Value::as_str) {
        Some("assistant") => {
            let content = v
                .get_mut("message")
                .and_then(|m| m.get_mut("content"))
                .and_then(Value::as_array_mut);
            for item in content.into_iter().flatten() {
                if item["type"] == "tool_use" && item["name"] == SCHEMA_TOOL {
                    put(&mut item["input"]);
                }
            }
        }
        Some("result") => {
            if let Some(out) = v.get_mut("structured_output") {
                put(out);
            }
            let text = v.get("result").and_then(Value::as_str).unwrap_or_default();
            if let Ok(mut out) = serde_json::from_str::<Value>(text)
                && out.is_object()
            {
                put(&mut out);
                v["result"] = json!(out.to_string());
            }
        }
        _ => {}
    }
    v.to_string()
}

/// Replaces `{id}`, `{session}`, `{cwd}` and `{prompt}` with JSON-escaped values (without the quotes).
fn substitute(line: &str, id: &str, cwd: &str, prompt: &str) -> String {
    let esc = |s: &str| {
        let quoted = Value::String(s.to_string()).to_string();
        quoted[1..quoted.len() - 1].to_string()
    };
    line.replace("{id}", &esc(id))
        .replace("{session}", &esc(SESSION))
        .replace("{cwd}", &esc(cwd))
        .replace("{prompt}", &esc(prompt))
}

/// A short, neutral run: init, a text turn, one tool call and its result, a final report, the result line.
fn builtin_script() -> Vec<String> {
    let report = "Slice: {id}\nCommit: none\nAccepted: yes\nChanged: none\nNumbers: 0 tests\n\
                  Deviations: none\nOpen: none\nGate: not run";
    [
        json!({"type": "system", "subtype": "init", "session_id": "{session}", "cwd": "{cwd}",
               "tools": ["Bash", "Read", "Edit"]}),
        json!({"type": "assistant", "message": {"role": "assistant",
               "content": [{"type": "text", "text": "Reading the brief for {id}."}]}}),
        json!({"type": "assistant", "message": {"role": "assistant",
               "content": [{"type": "tool_use", "id": "call_1", "name": "Bash",
                            "input": {"command": "git status --short"}}]}}),
        json!({"type": "user", "message": {"role": "user",
               "content": [{"type": "tool_result", "tool_use_id": "call_1", "content": ""}]}}),
        json!({"type": "assistant", "message": {"role": "assistant",
               "content": [{"type": "text", "text": report}]}}),
        json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "{session}",
               "num_turns": 3, "result": report,
               "usage": {"input_tokens": 1200, "output_tokens": 340, "cache_read_input_tokens": 800}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect()
}

/// Writes `path` (relative to cwd) and commits it with git, as an executor finishing its work would.
fn commit_file(path: &str, message: Option<&str>) -> Result<(), String> {
    let p = std::path::Path::new(path);
    if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    std::fs::write(p, "written by fake-exec\n").map_err(|e| format!("write {path}: {e}"))?;
    for args in [
        vec!["add", "--", path],
        vec!["commit", "-q", "-m", message.unwrap_or("fake-exec: add file")],
    ] {
        let out = Command::new("git")
            .args(&args)
            .output()
            .map_err(|e| format!("spawn git: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args[0],
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    Ok(())
}

/// Merges `branch` into cwd's checkout, its conflicts resolved in favour of cwd (`-X ours`), as a fixer bringing
/// the integration branch into its lane would. It runs before `FAKE_EXEC_COMMIT`.
fn merge_branch(branch: &str) -> Result<(), String> {
    let out = Command::new("git")
        .args(["merge", "--no-edit", "-q", "-X", "ours", branch])
        .output()
        .map_err(|e| format!("spawn git: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "git merge {branch} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}
