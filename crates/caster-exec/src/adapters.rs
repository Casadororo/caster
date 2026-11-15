//! The adapters (architecture §12.1): `kimi` (`kimi -p <prompt> --output-format stream-json`), `codex`
//! (`codex exec --json …`) and `generic` (a command template with `{brief}`, `{clone}` and `{id}`).
//!
//! Every adapter starts its CLI in the clone with a short, neutral prompt that points at the rendered brief; the
//! caller (`run`) sets the scrubbed environment. `install` adds the guard copy and, for the vendors with a
//! config file, the managed block that calls the guard before every tool use.

use crate::paths::{caster_dir, guard_path, policy_path, shim_dir, user_dir};
use crate::stream::{self, event};
use crate::{Check, ExecEnv, Executor, RunMeta, RunRequest};
use caster_contracts::adopt::CheckStatus;
use caster_contracts::exec::{ExecEvent, RunSummary};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::{Txn, WriteMode, managed_block};
use caster_op::QuotaSource;
use caster_policy::PolicySpec;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The name of the managed block in a vendor config (`# >>> caster guard`).
pub const BLOCK: &str = "guard";

/// What an adapter is built with besides its kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdapterOpts {
    /// The `caster-guard` binary `install` copies; by default the one beside the running executable.
    pub guard_bin: Option<PathBuf>,
    /// The generic adapter's JSONL field map: `kind`, `text`, `tool`, `session` and `usage`, each naming the
    /// field (a top-level key, or a JSON pointer starting with `/`) that holds it. A mapped field is tried
    /// before the defaults, which still apply.
    /// `run` fills it from the machine entry (`UserExecutor::fields`).
    pub fields: BTreeMap<String, String>,
}

/// The adapter of a kind with options: `kimi`, `codex` or `generic`.
pub fn adapter_with(kind: &str, opts: AdapterOpts) -> Option<Box<dyn Executor>> {
    match kind {
        "kimi" => Some(Box::new(Kimi { opts })),
        "codex" => Some(Box::new(Codex { opts })),
        "generic" => Some(Box::new(Generic { opts })),
        _ => None,
    }
}

/// What an executor's guard hook does not cover, in plain words, for `executor install` and `executor smoke`.
///
/// Codex runs the guard as a `PreToolUse` hook of its config.toml (its hooks docs, checked 2026-11-14), but it
/// lets a tool call run when the hook errors or times out, and it hooks no hosted tool (web search): there the
/// guard is a guardrail, the workspace-write sandbox and the PATH shim are the outer limits, and only a live run
/// shows Codex calling the hook (the smoke runs the guard itself). The two switches each run passes
/// (`-c features.hooks=true` and `--dangerously-bypass-hook-trust`) come from those docs and stay unverified
/// until that live run: a key Codex names otherwise would leave the hook off.
pub fn guard_limits(kind: &str, name: &str) -> Vec<String> {
    match kind {
        "codex" => vec![format!(
            "{name}: Codex runs the guard as its PreToolUse hook but lets a tool call through when the hook errors \
             or times out, and hooks no hosted tool (web search); the workspace-write sandbox and the PATH shim \
             are the outer limits. The switches that turn the hook on (-c features.hooks=true, \
             --dangerously-bypass-hook-trust) are unverified: only a live run shows Codex calling the hook"
        )],
        _ => Vec::new(),
    }
}

/// The vendor config file an adapter merges its block into: `<home>/config.toml` for kimi and codex.
pub fn vendor_config(kind: &str, home: &Path) -> Option<PathBuf> {
    matches!(kind, "kimi" | "codex").then(|| home.join("config.toml"))
}

/// The prompt every adapter gives its CLI: where the task is, and nothing else.
pub fn prompt(run: &RunRequest) -> String {
    let rel = run
        .brief
        .strip_prefix(&run.env.clone)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| run.brief.to_string_lossy().into_owned());
    format!("Read {rel} and do the task it describes. Follow its hand-off section when you finish.")
}

/// The guard binary to copy: the configured one, else `caster-guard` beside the running executable.
pub(crate) fn guard_source(opts: &AdapterOpts) -> Result<PathBuf, CasterError> {
    if let Some(p) = &opts.guard_bin {
        return Ok(p.clone());
    }
    let file = format!("caster-guard{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(&file)))
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                "caster-guard is not installed beside caster; install it on its own (it is built without the \
                 primary feature)",
            )
        })
}

/// Adds the guard copy to a transaction.
fn add_guard(opts: &AdapterOpts, env: &ExecEnv, txn: &mut Txn) -> Result<(), CasterError> {
    let src = guard_source(opts)?;
    let bytes = std::fs::read(&src)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", src.display(), e.kind())))?;
    txn.write_exec(&guard_path(&env.home), bytes, WriteMode::Replace);
    Ok(())
}

/// The managed block's body for a vendor, rendered from `executors/<kind>.block.toml.j2`.
pub(crate) fn block_body(kind: &str, env: &ExecEnv) -> Result<String, CasterError> {
    let deny: Vec<&str> = if kind == "kimi" {
        vec!["Shell(git push*)", "Shell(git config*)"]
    } else {
        Vec::new()
    };
    let ctx = caster_templates::TemplateCtx::new()
        .with("version", json!(caster_templates::VERSION))
        .with("guard", json!(guard_path(&env.home).to_string_lossy()))
        .with("policy", json!(policy_path(&env.home).to_string_lossy()))
        .with("deny", json!(deny));
    caster_templates::render(&format!("executors/{kind}.block.toml.j2"), &ctx).map_err(|e| {
        if e.message.contains("one word") {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "executor {}: its home path cannot be written into a command line (quotes, $, %, ! or `)",
                    env.name
                ),
            )
        } else {
            e
        }
    })
}

/// The vendor config with the block merged in, refused when the result does not parse as TOML. The message
/// never quotes the file, which may hold a key.
pub(crate) fn merged_config(config: &Path, body: &str) -> Result<String, CasterError> {
    let current = match std::fs::read(config) {
        Ok(b) => String::from_utf8(b).map_err(|_| {
            CasterError::new(
                ErrorCode::ConfigInvalid,
                format!("{} is not UTF-8 text; nothing was written", config.display()),
            )
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot read {}: {}", config.display(), e.kind()),
            ));
        }
    };
    let merged = managed_block(&current, BLOCK, "#", body);
    if toml::from_str::<toml::Table>(&merged).is_err() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "{} does not parse as TOML with the guard block; it was left as it was",
                config.display()
            ),
        ));
    }
    Ok(merged)
}

/// Adds the vendor block (checked to parse once merged) to a transaction.
fn add_block(kind: &str, env: &ExecEnv, txn: &mut Txn) -> Result<(), CasterError> {
    let Some(config) = vendor_config(kind, &env.home) else {
        return Ok(());
    };
    let body = block_body(kind, env)?;
    merged_config(&config, &body)?;
    txn.write(
        &config,
        managed_block("", BLOCK, "#", &body).into_bytes(),
        WriteMode::Merge,
    );
    Ok(())
}

/// The checks every adapter makes before a run; `login` names the credential file whose presence says the CLI
/// was logged in (never read here).
fn preflight_common(kind: &str, env: &ExecEnv, login: Option<PathBuf>) -> Vec<Check> {
    let mut out = Vec::new();
    let check = |id: &str, ok: bool, warn: bool, pass: String, fail: String, fix: Option<String>| {
        let status = if ok {
            CheckStatus::Pass
        } else if warn {
            CheckStatus::Warn
        } else {
            CheckStatus::Fail
        };
        let mut c = Check::new(id, "EXE", status, if ok { pass } else { fail });
        if !ok {
            c.fix = fix;
        }
        c
    };
    let name = &env.name;
    let install = format!("caster executor install {name}");
    let home_ok = env.home.is_dir();
    out.push(check(
        "EXE001",
        home_ok && guard_path(&env.home).is_file() && policy_path(&env.home).is_file(),
        false,
        format!("{name}: the guard and its policy are installed"),
        format!("{name}: the guard is not installed in the executor home"),
        Some(install.clone()),
    ));
    if let Some(config) = vendor_config(kind, &env.home) {
        let has_block = std::fs::read_to_string(&config)
            .is_ok_and(|t| t.lines().any(|l| l.trim() == format!("# >>> caster {BLOCK}")));
        out.push(check(
            "EXE001",
            has_block,
            false,
            format!("{name}: the vendor config calls the guard"),
            format!("{name}: the vendor config has no guard block"),
            Some(install),
        ));
    }
    if let Some(file) = login {
        out.push(check(
            "EXE002",
            file.exists(),
            true,
            format!("{name}: the CLI has been logged in"),
            format!("{name}: the CLI has not been logged in with its executor home"),
            Some(format!(
                "start the CLI with {} and log in",
                caster_dir(&env.home).join(launcher_name()).display()
            )),
        ));
    }
    out.push(check(
        "EXE004",
        env.clone.join(".git").is_dir(),
        false,
        format!("{name}: the clone exists"),
        format!("{name}: no clone at {}", env.clone.display()),
        Some(format!("caster executor clone {name}")),
    ));
    out
}

/// The launcher file `executor install` writes into `<home>/caster/`.
pub fn launcher_name() -> &'static str {
    if cfg!(windows) { "launch.cmd" } else { "launch.sh" }
}

/// The directory holding a credential store, when it has any `*.json` file.
fn any_json(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "json"))
}

/// A command in the clone running `program` with `args`.
fn command_in(program: &str, args: &[String], clone: &Path) -> Result<Command, CasterError> {
    if program.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "the executor CLI is not set",
        ));
    }
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(clone);
    Ok(cmd)
}

// ----- kimi -----

/// Kimi Code: print mode with a JSON-lines stream, home `KIMI_CODE_HOME`, a quota from the coding endpoint.
struct Kimi {
    opts: AdapterOpts,
}

impl Executor for Kimi {
    fn kind(&self) -> &'static str {
        "kimi"
    }

    fn preflight(&self, env: &ExecEnv) -> Vec<Check> {
        let login =
            any_json(&env.home.join("credentials")).unwrap_or_else(|| env.home.join("credentials").join("*.json"));
        preflight_common("kimi", env, Some(login))
    }

    fn install(&self, env: &ExecEnv, _policy: &PolicySpec, txn: &mut Txn) -> Result<(), CasterError> {
        add_block("kimi", env, txn)?;
        add_guard(&self.opts, env, txn)
    }

    fn command(&self, run: &RunRequest) -> Result<Command, CasterError> {
        let args = vec![
            "-p".to_string(),
            prompt(run),
            "--output-format".into(),
            "stream-json".into(),
        ];
        command_in(&run.env.cli, &args, &run.env.clone)
    }

    fn parse_line(&self, line: &str) -> Option<ExecEvent> {
        stream::parse_json(line)
    }

    fn summarize(&self, events: &[ExecEvent], meta: &RunMeta) -> RunSummary {
        stream::summarize(events, meta)
    }

    fn quota(&self, env: &ExecEnv) -> Option<Box<dyn QuotaSource>> {
        Some(Box::new(crate::quota::KimiQuota::new(&env.name, &env.home)))
    }
}

// ----- codex -----

/// Codex CLI: `exec --json` in the workspace-write sandbox with no approvals, the guard hook trusted for the
/// invocation (Codex otherwise skips a config hook it has not recorded as trusted) and hooks switched on from the
/// command line (a `.codex/` layer in the clone cannot turn them off), home `CODEX_HOME`. See [`guard_limits`].
struct Codex {
    opts: AdapterOpts,
}

impl Executor for Codex {
    fn kind(&self) -> &'static str {
        "codex"
    }

    fn preflight(&self, env: &ExecEnv) -> Vec<Check> {
        preflight_common("codex", env, Some(env.home.join("auth.json")))
    }

    fn install(&self, env: &ExecEnv, _policy: &PolicySpec, txn: &mut Txn) -> Result<(), CasterError> {
        add_block("codex", env, txn)?;
        add_guard(&self.opts, env, txn)
    }

    fn command(&self, run: &RunRequest) -> Result<Command, CasterError> {
        let args: Vec<String> = [
            "exec",
            "--json",
            "--sandbox",
            "workspace-write",
            "-c",
            "approval_policy=\"never\"",
            "-c",
            "features.hooks=true",
            "--dangerously-bypass-hook-trust",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .chain([prompt(run)])
        .collect();
        command_in(&run.env.cli, &args, &run.env.clone)
    }

    fn parse_line(&self, line: &str) -> Option<ExecEvent> {
        codex_event(line)
    }

    fn summarize(&self, events: &[ExecEvent], meta: &RunMeta) -> RunSummary {
        let mut s = stream::summarize(events, meta);
        s.tool_calls = codex_tool_calls(events);
        s
    }

    fn quota(&self, _env: &ExecEnv) -> Option<Box<dyn QuotaSource>> {
        None
    }
}

/// Codex's tool calls: each tool item once, whether the stream shows it started, completed or both.
fn codex_tool_calls(events: &[ExecEvent]) -> u64 {
    let mut ids: Vec<&str> = Vec::new();
    let mut anonymous = 0u64;
    for e in events
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "tool_call" | "tool_result"))
    {
        match e.raw.as_ref().and_then(|r| r.get("item")).and_then(Value::as_str) {
            Some(id) if !ids.contains(&id) => ids.push(id),
            Some(_) => {}
            None if e.kind == "tool_call" => anonymous += 1,
            None => {}
        }
    }
    ids.len() as u64 + anonymous
}

/// The tool item types of Codex's stream.
const CODEX_TOOLS: &[&str] = &["command_execution", "file_change", "mcp_tool_call", "web_search"];

/// One line of `codex exec --json`: `thread.started` (init), `item.started` / `item.completed` (tool calls,
/// messages), `turn.completed` (usage), `turn.failed` and `error`.
fn codex_event(line: &str) -> Option<ExecEvent> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let t = v.get("type").and_then(Value::as_str)?;
    let e = match t {
        "thread.started" => {
            let mut e = event("init");
            e.session_id = v.get("thread_id").and_then(Value::as_str).map(str::to_string);
            e
        }
        "item.started" | "item.completed" => {
            let item = v.get("item").unwrap_or(&Value::Null);
            let it = item.get("type").and_then(Value::as_str).unwrap_or("");
            let id = item.get("id").and_then(Value::as_str);
            if CODEX_TOOLS.contains(&it) {
                let mut e = event(if t == "item.started" {
                    "tool_call"
                } else {
                    "tool_result"
                });
                e.tool = Some(it.to_string());
                e.raw = id.map(|id| json!({ "item": id }));
                e
            } else if it == "agent_message" && t == "item.completed" {
                let mut e = event("message");
                e.text = item.get("text").and_then(Value::as_str).map(str::to_string);
                e
            } else {
                let mut e = event("other");
                e.raw = Some(json!({ "type": t, "item_type": it }));
                e
            }
        }
        "turn.completed" => {
            let mut e = event("usage");
            e.usage = v.get("usage").and_then(stream::usage);
            e
        }
        "turn.failed" | "error" => {
            let mut e = event("error");
            e.text = v
                .pointer("/error/message")
                .or_else(|| v.get("message"))
                .and_then(Value::as_str)
                .map(str::to_string);
            e
        }
        _ => {
            let mut e = event("other");
            e.raw = Some(json!({ "type": t }));
            e
        }
    };
    Some(e)
}

// ----- generic -----

/// Any CLI agent: the command template in `cli` (`{brief}`, `{clone}`, `{id}`), JSON lines read through a field
/// map, plain lines read as messages; no quota and no vendor config.
struct Generic {
    opts: AdapterOpts,
}

impl Generic {
    /// The fields to try for `key`, in order: the mapped one first, then the defaults (a map adds a place to
    /// look, so a line in a common shape, such as the final result, still reads).
    fn field(&self, key: &str, defaults: &'static [&'static str]) -> Vec<String> {
        let mapped = self
            .opts
            .fields
            .get(key)
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty());
        mapped
            .into_iter()
            .chain(defaults.iter().map(|s| (*s).to_string()))
            .collect()
    }
}

/// A field of a JSON line: a top-level key, or a JSON pointer.
fn pick<'a>(v: &'a Value, field: &str) -> Option<&'a Value> {
    if field.starts_with('/') {
        v.pointer(field)
    } else {
        v.get(field)
    }
}

impl Executor for Generic {
    fn kind(&self) -> &'static str {
        "generic"
    }

    fn preflight(&self, env: &ExecEnv) -> Vec<Check> {
        preflight_common("generic", env, None)
    }

    fn install(&self, env: &ExecEnv, _policy: &PolicySpec, txn: &mut Txn) -> Result<(), CasterError> {
        add_guard(&self.opts, env, txn)
    }

    fn command(&self, run: &RunRequest) -> Result<Command, CasterError> {
        let words = split_words(&run.env.cli)?;
        let fill = |w: &str| {
            w.replace("{brief}", &run.brief.to_string_lossy())
                .replace("{clone}", &run.env.clone.to_string_lossy())
                .replace("{id}", &run.id.raw)
        };
        let mut words = words.iter().map(|w| fill(w));
        let program = words
            .next()
            .ok_or_else(|| CasterError::new(ErrorCode::ConfigInvalid, "the executor command template is empty"))?;
        let args: Vec<String> = words.collect();
        command_in(&program, &args, &run.env.clone)
    }

    fn parse_line(&self, line: &str) -> Option<ExecEvent> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            let mut e = event("message");
            e.text = Some(trimmed.to_string());
            return Some(e);
        };
        if !v.is_object() {
            return None;
        }
        let first = |key: &str, defaults: &'static [&'static str]| {
            self.field(key, defaults).iter().find_map(|f| pick(&v, f).cloned())
        };
        let kind_raw = first("kind", &["type", "kind", "event"])
            .and_then(|k| k.as_str().map(str::to_lowercase))
            .unwrap_or_default();
        let text = first("text", &["text", "message", "content", "result"]).and_then(|t| stream::content_text(&t));
        let tool = first("tool", &["tool", "tool_name", "name"]).and_then(|t| t.as_str().map(str::to_string));
        let session = first("session", &["session_id", "thread_id"]).and_then(|t| t.as_str().map(str::to_string));
        let usage = first("usage", &["usage"]).and_then(|u| stream::usage(&u));
        let kind = if kind_raw.contains("result") && tool.is_none() || kind_raw == "end" || kind_raw == "done" {
            "end"
        } else if kind_raw.contains("tool") && kind_raw.contains("result") {
            "tool_result"
        } else if kind_raw.contains("tool") || tool.is_some() {
            "tool_call"
        } else if kind_raw.contains("error") {
            "error"
        } else if kind_raw.contains("init") || kind_raw.contains("start") {
            "init"
        } else if text.is_some() {
            "message"
        } else if usage.is_some() {
            "usage"
        } else {
            "other"
        };
        let mut e = event(kind);
        e.text = text;
        e.tool = tool;
        e.session_id = session;
        e.usage = usage;
        if kind == "other" {
            e.raw = Some(v);
        }
        Some(e)
    }

    fn summarize(&self, events: &[ExecEvent], meta: &RunMeta) -> RunSummary {
        stream::summarize(events, meta)
    }

    fn quota(&self, _env: &ExecEnv) -> Option<Box<dyn QuotaSource>> {
        None
    }
}

/// Splits a command template into words: whitespace separates, and single or double quotes group (a
/// backslash is literal, so Windows paths need no escaping).
pub(crate) fn split_words(s: &str) -> Result<Vec<String>, CasterError> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            None => {
                cur.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "the executor command template has an unclosed quote",
        ));
    }
    if started {
        out.push(cur);
    }
    Ok(out)
}

/// Joins words back into a template, quoting the ones with whitespace.
pub(crate) fn join_words(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if w.is_empty() || w.contains(char::is_whitespace) {
                format!("\"{w}\"")
            } else {
                w.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The directories of the executor home the adapter's world needs (created at install): the shim, the child's
/// home and temp dir, and on Windows its `APPDATA` and `LOCALAPPDATA`, which programs expect to exist.
pub(crate) fn home_dirs(env: &ExecEnv) -> Vec<PathBuf> {
    let user = user_dir(&env.home);
    let mut dirs = vec![shim_dir(&env.home), crate::paths::tmp_dir(&env.home), user.clone()];
    if cfg!(windows) {
        dirs.push(user.join("AppData").join("Roaming"));
        dirs.push(user.join("AppData").join("Local"));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::ids::SliceId;

    fn req(cli: &str) -> RunRequest {
        let mut r = RunRequest::default();
        r.env.name = "x".into();
        r.env.cli = cli.into();
        r.env.clone = PathBuf::from("/w/exec");
        r.brief = PathBuf::from("/w/exec/build/T5/brief.md");
        r.id = SliceId::new("T5", "T5", None);
        r
    }

    fn args(cmd: &Command) -> Vec<String> {
        cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn adapters_kimi_runs_print_mode_with_a_neutral_prompt() {
        let k = adapter_with("kimi", AdapterOpts::default()).unwrap();
        assert_eq!(k.kind(), "kimi");
        let cmd = k.command(&req("/bin/kimi")).unwrap();
        let a = args(&cmd);
        assert_eq!(a[0], "-p");
        assert_eq!(
            a[1],
            "Read build/T5/brief.md and do the task it describes. Follow its hand-off section when you finish."
        );
        assert_eq!(&a[2..], ["--output-format", "stream-json"]);
        assert_eq!(cmd.get_current_dir(), Some(Path::new("/w/exec")));
        assert!(caster_formats::leak::scan(&a.join(" "), &[]).is_empty());
        assert!(k.quota(&req("kimi").env).is_some());
    }

    #[test]
    fn adapters_codex_runs_exec_json_without_approvals() {
        let c = adapter_with("codex", AdapterOpts::default()).unwrap();
        let a = args(&c.command(&req("codex")).unwrap());
        assert_eq!(&a[..4], ["exec", "--json", "--sandbox", "workspace-write"]);
        assert!(a.contains(&"--dangerously-bypass-hook-trust".to_string()));
        assert!(
            a.windows(2).any(|w| w == ["-c", "features.hooks=true"]),
            "hooks are on whatever the clone's own layer says: {a:?}"
        );
        assert!(a.last().unwrap().starts_with("Read build/T5/brief.md"));
        let limits = guard_limits("codex", "cx").join(" ");
        assert!(
            limits.contains("errors or times out")
                && limits.contains("unverified")
                && limits.contains("features.hooks=true")
                && limits.contains("live run"),
            "{limits}"
        );
        assert!(guard_limits("kimi", "k").is_empty());
        assert!(c.quota(&req("codex").env).is_none());
        let lines = [
            r#"{"type":"thread.started","thread_id":"th-1"}"#,
            r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"ls"}}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","exit_code":0}}"#,
            r#"{"type":"item.completed","item":{"id":"i2","type":"file_change"}}"#,
            r#"{"type":"item.completed","item":{"id":"i3","type":"agent_message","text":"Accepted: yes"}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":40,"output_tokens":9}}"#,
            "not json",
        ];
        let events: Vec<ExecEvent> = lines.iter().filter_map(|l| c.parse_line(l)).collect();
        assert_eq!(events.len(), 6);
        let s = c.summarize(&events, &RunMeta::default());
        assert_eq!(s.session_id.as_deref(), Some("th-1"));
        assert_eq!(s.tool_calls, 2, "i1 once, i2 once");
        assert_eq!(s.last_message, "Accepted: yes");
        let u = s.usage.unwrap();
        assert_eq!((u.input, u.cache_read, u.output), (60, 40, 9));
    }

    #[test]
    fn adapters_generic_fills_the_template() {
        let g = adapter_with("generic", AdapterOpts::default()).unwrap();
        let cmd = g
            .command(&req(
                r#""C:\Tools\my agent.exe" run --task {brief} --dir '{clone}' --tag={id}"#,
            ))
            .unwrap();
        assert_eq!(cmd.get_program().to_string_lossy(), r"C:\Tools\my agent.exe");
        let a = args(&cmd);
        assert_eq!(a[0], "run");
        assert_eq!(a[2], Path::new("/w/exec/build/T5/brief.md").to_string_lossy());
        assert_eq!(a[5], "--tag=T5");
        assert!(g.command(&req("")).is_err());
        assert!(split_words("a 'b").is_err());
        assert_eq!(
            join_words(&["/x/my tool".to_string(), "-v".into()]),
            "\"/x/my tool\" -v"
        );
    }

    #[test]
    fn adapters_generic_reads_mapped_and_plain_lines() {
        let mut opts = AdapterOpts::default();
        opts.fields.insert("text".into(), "/data/say".into());
        let g = adapter_with("generic", opts).unwrap();
        let e = g.parse_line(r#"{"event":"chat","data":{"say":"hello"}}"#).unwrap();
        assert_eq!((e.kind.as_str(), e.text.as_deref()), ("message", Some("hello")));
        let e = g.parse_line(r#"{"type":"tool_call","tool":"edit"}"#).unwrap();
        assert_eq!((e.kind.as_str(), e.tool.as_deref()), ("tool_call", Some("edit")));
        let e = g.parse_line("plain progress text").unwrap();
        assert_eq!(e.kind, "message");
        assert!(g.parse_line("   ").is_none());
        let e = g
            .parse_line(r#"{"type":"result","result":"Accepted: no","usage":{"input_tokens":3,"output_tokens":1}}"#)
            .unwrap();
        assert_eq!(e.kind, "end");
        assert!(g.quota(&req("x").env).is_none());
    }

    #[test]
    fn adapters_vendor_blocks_refuse_a_config_that_will_not_parse() {
        let dir = tempfile::tempdir().unwrap();
        let env = ExecEnv {
            name: "kimi".into(),
            home: dir.path().join("home"),
            ..ExecEnv::default()
        };
        let body = block_body("kimi", &env).unwrap();
        let config = dir.path().join("config.toml");
        // No file: the block alone.
        let merged = merged_config(&config, &body).unwrap();
        assert!(merged.contains("# >>> caster guard"));
        // A config whose `hooks` is not an array of tables cannot take the block.
        std::fs::write(&config, "hooks = \"off\"\napi_key = \"sk-value\"\n").unwrap();
        let e = merged_config(&config, &body).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid);
        assert!(!e.message.contains("sk-value"), "the message never quotes the file");
        assert!(adapter_with("other", AdapterOpts::default()).is_none());
        assert_eq!(vendor_config("generic", dir.path()), None);
    }
}
