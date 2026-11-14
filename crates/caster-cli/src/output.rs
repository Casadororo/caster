//! Envelopes, the output modes (`text`, `md`, `json`, `jsonl`), the text form of errors, and the pre-scan that
//! keeps `--json` working when clap refuses the command line.

use crate::tree;
use caster_contracts::{CasterError, Envelope, ErrorCode, Meta, Recovery, Warning};
use caster_op::{Format, OpEntry, Registry, Rendered, schemars};
use serde::Serialize;
use serde_json::Value;
use std::ffi::OsString;
use std::io::Write;

/// The data contract of `--help` under `--json` (an adapter-level output, not a registry op).
pub const HELP_CONTRACT: &str = "caster.help/1";
/// The data contract of `completions <shell>` under `--json`.
pub const COMPLETIONS_CONTRACT: &str = "caster.completions/1";
/// The data contract of `--version` under `--json`: the `version` op's contract.
pub const VERSION_CONTRACT: &str = "caster.version/1";

/// `--help` under `--json` (`caster.help/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(crate = "caster_op::schemars")]
#[non_exhaustive]
pub struct HelpOutput {
    /// The command, as typed: `caster slice list`.
    pub command: String,
    /// The help text clap renders.
    pub text: String,
}

/// `completions <shell>` under `--json` (`caster.completions/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(crate = "caster_op::schemars")]
#[non_exhaustive]
pub struct CompletionsOutput {
    pub shell: String,
    pub script: String,
}

/// The schemas of the adapter-level outputs, by data contract.
// CR: caster-contracts::schema::CATALOG — these two belong in the contract catalog with every other output.
pub fn adapter_schemas() -> Vec<(&'static str, schemars::Schema)> {
    vec![
        (HELP_CONTRACT, schemars::schema_for!(HelpOutput)),
        (COMPLETIONS_CONTRACT, schemars::schema_for!(CompletionsOutput)),
    ]
}

/// How results reach stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Text,
    Json,
    Jsonl,
}

impl Mode {
    pub(crate) fn of(format: Format) -> Self {
        match format {
            Format::Json => Mode::Json,
            Format::Jsonl => Mode::Jsonl,
            _ => Mode::Text,
        }
    }
}

/// The envelope of an op's result: `data` on success, `error` on failure (architecture §6.1).
pub(crate) fn envelope_of(op: &OpEntry, r: Result<Rendered, CasterError>, meta: Meta) -> Envelope {
    match r {
        Ok(rendered) => {
            let warnings = data_warnings(&rendered.json);
            Envelope::success(op.name, op.data_contract, rendered.json, warnings, meta)
        }
        Err(e) => Envelope::failure(op.name, op.data_contract, e, meta),
    }
}

/// The envelope warnings carried by an op's data: each entry of its top-level `warnings` list that is a
/// `{code, message}` object, or a string that starts with a `W_` code (`"W_OVERLAP: G2-S3 touches src/**"`).
/// Entries without a code stay in the data only.
// CR: caster-op::Rendered::warnings — ops have no channel to the envelope's warnings; remove once they do.
pub(crate) fn data_warnings(data: &Value) -> Vec<Warning> {
    let Some(Value::Array(items)) = data.get("warnings") else {
        return Vec::new();
    };
    items.iter().filter_map(coded_warning).collect()
}

fn coded_warning(item: &Value) -> Option<Warning> {
    match item {
        Value::Object(m) => {
            let code = m.get("code")?.as_str()?;
            let message = m.get("message").and_then(Value::as_str).unwrap_or_default();
            is_warning_code(code).then(|| Warning::new(code, message))
        }
        Value::String(s) => {
            let end = s
                .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                .unwrap_or(s.len());
            let (code, rest) = s.split_at(end);
            if !is_warning_code(code) || !(rest.is_empty() || rest.starts_with([':', ' '])) {
                return None;
            }
            let message = rest.trim_start_matches(':').trim();
            Some(Warning::new(code, message))
        }
        _ => None,
    }
}

/// `W_` followed by upper-case words: `W_STALE_WORKTREE`.
fn is_warning_code(code: &str) -> bool {
    code.strip_prefix("W_").is_some_and(|rest| {
        !rest.is_empty()
            && rest.starts_with(|c: char| c.is_ascii_uppercase())
            && rest
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

/// The exit code of a result: the error's code, or 10 when the data reports findings (`"ok": false` at the top
/// level, as `doctor`, `brief lint`, `review check` and `config validate` do), else 0.
pub(crate) fn exit_code(r: &Result<Rendered, CasterError>) -> u8 {
    match r {
        Ok(rendered) => findings_exit(&rendered.json),
        Err(e) => e.exit_code(),
    }
}

/// 10 when `data` is an object whose `ok` is `false`, else 0.
pub(crate) fn findings_exit(data: &Value) -> u8 {
    match data.get("ok") {
        Some(Value::Bool(false)) => 10,
        _ => 0,
    }
}

/// The envelopes of `--format jsonl`: one per item of the data's only top-level list of items (a `warnings` list
/// is not one), each carrying the other fields unchanged and that list cut to the one item, so every line is valid
/// under the same data contract. Data without exactly one such list, an empty list, or a failure is one envelope.
pub(crate) fn jsonl(env: Envelope) -> Vec<Envelope> {
    let Some(Value::Object(map)) = &env.data else {
        return vec![env];
    };
    let mut arrays = map.iter().filter(|(k, v)| v.is_array() && k.as_str() != "warnings");
    let (key, items) = match (arrays.next(), arrays.next()) {
        (Some((k, Value::Array(items))), None) if !items.is_empty() => (k.clone(), items.clone()),
        _ => return vec![env],
    };
    items
        .into_iter()
        .map(|item| {
            let mut one = env.clone();
            if let Some(Value::Object(m)) = &mut one.data {
                m.insert(key.clone(), Value::Array(vec![item]));
            }
            one
        })
        .collect()
}

/// Writes envelopes as JSON lines.
pub(crate) fn write_envelopes(out: &mut dyn Write, envs: &[Envelope]) {
    for e in envs {
        match serde_json::to_string(e) {
            Ok(s) => {
                let _ = writeln!(out, "{s}");
            }
            Err(_) => {
                let _ = writeln!(
                    out,
                    r#"{{"contract":"{}","op":"","data_contract":"","ok":false,"error":{{"code":"INTERNAL","category":"internal","message":"the envelope does not serialise","retryable":false,"remediation":null,"recovery":null}},"warnings":[],"meta":{{"version":"{}","project":null,"elapsed_ms":0}}}}"#,
                    caster_contracts::ENVELOPE,
                    crate::VERSION
                );
            }
        }
    }
}

/// Prints one envelope in `json` or `jsonl` mode.
pub(crate) fn write_envelope(out: &mut dyn Write, mode: Mode, env: Envelope) {
    match mode {
        Mode::Jsonl => write_envelopes(out, &jsonl(env)),
        _ => write_envelopes(out, &[env]),
    }
}

/// Writes text with exactly one trailing newline (nothing for empty text).
pub(crate) fn write_text(out: &mut dyn Write, text: &str) {
    if text.is_empty() {
        return;
    }
    let _ = out.write_all(text.as_bytes());
    if !text.ends_with('\n') {
        let _ = out.write_all(b"\n");
    }
}

/// The text form of an error, for stderr: `error[CODE]: message`, then the remediation and recovery.
pub(crate) fn error_text(e: &CasterError) -> String {
    let mut s = format!("error[{}]: {}\n", e.code, e.message);
    let remediation = e.remediation.as_ref().and_then(|r| r.command.as_deref());
    if let Some(cmd) = remediation {
        s.push_str(&format!("  run: {cmd}\n"));
    }
    match &e.recovery {
        Some(Recovery::RetryAfter { seconds }) => s.push_str(&format!("  retry after {seconds} s\n")),
        Some(Recovery::Run { command }) if Some(command.as_str()) != remediation => {
            s.push_str(&format!("  run: {command}\n"))
        }
        Some(Recovery::AskOwner { question }) => s.push_str(&format!("  ask the owner: {question}\n")),
        Some(Recovery::Resume { agent_id }) => s.push_str(&format!("  resume agent {agent_id}\n")),
        _ => {}
    }
    s
}

/// What the pre-scan of a raw command line found: the output mode and the command words that name a node of
/// the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prescan {
    pub mode: Mode,
    pub path: Vec<String>,
}

impl Prescan {
    /// `caster slice list`, or `caster` for an empty path.
    pub fn command(&self) -> String {
        std::iter::once("caster")
            .chain(self.path.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The op the path names, if it names one.
    pub fn op<'r>(&self, reg: &'r Registry) -> Option<&'r OpEntry> {
        reg.find_cli(&self.path)
    }

    /// The `op` field of an envelope for this path: the op's name, else the words joined with dots.
    pub fn op_name(&self, reg: &Registry) -> String {
        self.op(reg).map_or_else(|| self.path.join("."), |e| e.name.to_string())
    }
}

/// Scans a command line clap may refuse for the output mode (`--json`, `--format json|jsonl`) and for the
/// command words, so that a usage error still answers with an envelope that names the op.
pub(crate) fn prescan(reg: &Registry, argv: &[OsString]) -> Prescan {
    let mut json = false;
    let mut format: Option<String> = None;
    let mut path: Vec<String> = Vec::new();
    let mut words_done = false;
    let mut it = argv.iter().skip(1).map(|a| a.to_string_lossy().into_owned());
    while let Some(tok) = it.next() {
        if tok == "--" {
            break;
        }
        if tok == "--json" {
            json = true;
        } else if let Some(v) = tok.strip_prefix("--format=") {
            format = Some(v.to_string());
        } else if tok == "--format" {
            format = it.next();
        } else if tree::VALUE_FLAGS.contains(&tok.as_str()) {
            let _ = it.next();
        } else if tok.starts_with('-') {
            // Another flag, or an attached value (`--project=DIR`, `-CDIR`): nothing to learn from it.
        } else if !words_done {
            if path.is_empty() && tok == "help" {
                continue;
            }
            let mut next = path.clone();
            next.push(tok);
            if names_a_node(reg, &next) {
                path = next;
            } else {
                words_done = true;
            }
        }
    }
    let mode = match format.as_deref() {
        Some("jsonl") => Mode::Jsonl,
        Some("json") => Mode::Json,
        _ if json => Mode::Json,
        _ => Mode::Text,
    };
    Prescan { mode, path }
}

/// Whether `path` is an op's CLI path or a prefix of one, or an adapter-level command.
fn names_a_node(reg: &Registry, path: &[String]) -> bool {
    let adapter = [tree::COMPLETIONS, tree::MCP, tree::COCKPIT, tree::HOOK];
    if path.len() == 1 && adapter.contains(&path[0].as_str()) {
        return true;
    }
    if path.len() == 2 && path[0] == tree::MCP && path[1] == "serve" {
        return true;
    }
    reg.iter()
        .any(|e| e.cli.len() >= path.len() && e.cli.iter().zip(path).all(|(a, b)| *a == b))
}

/// The usage error of a command line clap refused, as one line plus the help command.
pub(crate) fn usage_error(message: &str, pre: &Prescan) -> CasterError {
    CasterError::new(ErrorCode::Usage, clip(message)).with_run(&format!("{} --help", pre.command()))
}

/// The first paragraph of a clap error on one line, without its `error: ` prefix: `the following required
/// arguments were not provided: <ID>`, or `invalid value 'x' for '--stage <S>' [possible values: …]`.
pub(crate) fn first_paragraph(rendered: &str) -> String {
    let words: Vec<&str> = rendered
        .lines()
        .map(str::trim)
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty() && !l.starts_with("Usage:"))
        .flat_map(str::split_whitespace)
        .collect();
    let line = words.join(" ");
    let line = line.strip_prefix("error: ").unwrap_or(&line);
    if line.is_empty() {
        "invalid command line".to_string()
    } else {
        line.to_string()
    }
}

/// At most 300 characters, so a long argument never floods an error message.
pub(crate) fn clip(s: &str) -> String {
    const MAX: usize = 300;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clap_errors_keep_their_first_paragraph() {
        let missing = "error: the following required arguments were not provided:\n  <ID>\n\nUsage: caster slice show <ID>\n\nFor more information, try '--help'.\n";
        assert_eq!(
            first_paragraph(missing),
            "the following required arguments were not provided: <ID>"
        );
        let unexpected = "error: unexpected argument '--bogus' found\n\n  tip: to pass '--bogus' as a value, use '-- --bogus'\n\nUsage: caster slice list [OPTIONS]\n";
        assert_eq!(first_paragraph(unexpected), "unexpected argument '--bogus' found");
        assert_eq!(first_paragraph("\n\n"), "invalid command line");
    }

    #[test]
    fn coded_warnings_are_lifted_from_the_data() {
        let data = json!({"warnings": [
            "W_OVERLAP: G2-S3 touches src/parser/**",
            "W_STALE_WORKTREE 2 merged worktrees",
            "W_UNDECIDED",
            {"code": "W_MISSING", "message": "no brief"},
            "3 slices ready",
            "W_lower: not a code",
            "W_OVERLAPPING-x",
            {"code": "OVERLAP", "message": "no W_ prefix"},
            7
        ]});
        let w: Vec<(String, String)> = data_warnings(&data).into_iter().map(|w| (w.code, w.message)).collect();
        let pairs: Vec<(&str, &str)> = w.iter().map(|(c, m)| (c.as_str(), m.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("W_OVERLAP", "G2-S3 touches src/parser/**"),
                ("W_STALE_WORKTREE", "2 merged worktrees"),
                ("W_UNDECIDED", ""),
                ("W_MISSING", "no brief"),
            ]
        );
        assert!(data_warnings(&json!({"rows": []})).is_empty());
        assert!(data_warnings(&json!([1, 2])).is_empty());
    }

    #[test]
    fn findings_exit_ten_only_on_a_top_level_false_ok() {
        assert_eq!(findings_exit(&json!({"ok": false})), 10);
        assert_eq!(findings_exit(&json!({"ok": true})), 0);
        assert_eq!(findings_exit(&json!({"rows": [{"ok": false}]})), 0);
        assert_eq!(findings_exit(&json!([])), 0);
    }

    #[test]
    fn clip_marks_a_cut() {
        assert_eq!(clip("short"), "short");
        let long = "x".repeat(400);
        assert_eq!(clip(&long).chars().count(), 301);
        assert!(clip(&long).ends_with('…'));
    }
}
