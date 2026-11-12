//! The context a run starts with: tokens at turns 1, 10 and 20, docs against code.
//!
//! A turn is one assistant message (lines that share a message ID are one turn); its context is the input,
//! cache read and cache write tokens of its usage. Docs and code are what the run read in its first
//! [`EARLY_TURNS`] turns with the `Read` tool, estimated at four characters per token from the tool results:
//! Markdown and plain text count as docs, every other file as code.

use crate::util::{context_tokens, display_path, json_lines};
use caster_contracts::measure::{ContextRun, InitContext};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How many turns count as the start of a run.
pub const EARLY_TURNS: usize = 20;

/// File extensions that count as docs.
const DOC_EXTENSIONS: &[&str] = &["md", "mdx", "markdown", "txt", "rst", "adoc", "org"];

pub fn init_context(paths: &[PathBuf]) -> InitContext {
    let mut out = InitContext::default();
    out.runs = paths.iter().map(|p| run_context(p)).collect();
    out
}

/// One run's context; a transcript that cannot be read gives zeros.
pub fn run_context(path: &Path) -> ContextRun {
    let mut run = ContextRun::default();
    run.path = display_path(path);
    let Ok(lines) = json_lines(path) else {
        return run;
    };
    let mut turns: Vec<u64> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    // Read calls of the early turns: tool use ID to whether the file is docs.
    let mut reads: HashMap<String, bool> = HashMap::new();
    for v in &lines {
        match v["type"].as_str() {
            Some("assistant") => {
                let msg = &v["message"];
                if v["isApiErrorMessage"].as_bool().unwrap_or(false) {
                    continue;
                }
                let ctx = context_tokens(&msg["usage"]);
                let id = msg["id"].as_str().unwrap_or("");
                let new_turn = ctx > 0 && (id.is_empty() || seen_ids.insert(id.to_string()));
                if new_turn {
                    turns.push(ctx);
                }
                if turns.len() > EARLY_TURNS {
                    continue;
                }
                for b in msg["content"].as_array().into_iter().flatten() {
                    if b["type"] == "tool_use"
                        && b["name"] == "Read"
                        && let (Some(id), Some(file)) = (b["id"].as_str(), b["input"]["file_path"].as_str())
                    {
                        reads.insert(id.to_string(), is_doc(file));
                    }
                }
            }
            Some("user") => {
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    let Some(docs) = b["tool_use_id"].as_str().and_then(|id| reads.remove(id)) else {
                        continue;
                    };
                    let tokens = result_chars(&b["content"]).div_ceil(4);
                    if docs {
                        run.docs_tokens += tokens;
                    } else {
                        run.code_tokens += tokens;
                    }
                }
            }
            _ => {}
        }
    }
    run.turn1 = turns.first().copied().unwrap_or(0);
    run.turn10 = turns.get(9).copied();
    run.turn20 = turns.get(19).copied();
    run
}

/// Whether a path names a docs file.
fn is_doc(file: &str) -> bool {
    let p = Path::new(file);
    match p.extension().and_then(|x| x.to_str()) {
        Some(ext) => DOC_EXTENSIONS.iter().any(|d| d.eq_ignore_ascii_case(ext)),
        None => {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_uppercase();
            ["README", "LICENSE", "CHANGELOG", "NOTICE"].contains(&name.as_str())
        }
    }
}

/// The characters of a tool result: a string, or the text of its blocks.
fn result_chars(content: &Value) -> u64 {
    let n = match content {
        Value::String(s) => s.chars().count(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .map(|t| t.chars().count())
            .sum(),
        _ => 0,
    };
    n as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/transcripts")
            .join(name)
    }

    #[test]
    fn claude_context_turns_and_docs_against_code() {
        let ctx = init_context(&[fixture("lane.jsonl"), fixture("no-such.jsonl")]);
        assert_eq!(ctx.runs.len(), 2);
        let r = &ctx.runs[0];
        assert_eq!(r.turn1, 5_610, "input + cache read + cache write of the first message");
        assert_eq!((r.turn10, r.turn20), (None, None), "three turns only");
        assert_eq!(r.docs_tokens, 100, "400 characters of a brief");
        assert_eq!(r.code_tokens, 200, "800 characters of source");
        assert_eq!(ctx.runs[1].turn1, 0);
    }

    #[test]
    fn claude_context_counts_turns_once_per_message() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("long.jsonl");
        let mut text = String::new();
        for i in 1..=25u64 {
            for _ in 0..2 {
                text.push_str(&format!(
                    "{{\"type\":\"assistant\",\"message\":{{\"id\":\"m{i}\",\"usage\":{{\"input_tokens\":{i}}}}}}}\n"
                ));
            }
        }
        std::fs::write(&f, text).unwrap();
        let r = run_context(&f);
        assert_eq!((r.turn1, r.turn10, r.turn20), (1, Some(10), Some(20)));
        assert!(is_doc("docs/a.MD") && is_doc("README") && !is_doc("src/main.rs") && !is_doc("Makefile"));
    }
}
