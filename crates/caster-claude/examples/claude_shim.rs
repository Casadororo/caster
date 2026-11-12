//! A stand-in for the `claude` CLI, for this crate's tests only: no test runs the real one (build plan F5).
//!
//! A test copies this binary into a temporary folder and points a provider at the copy. Each run appends
//! `{"argv": [...], "cwd": "..."}` to `calls.jsonl` beside the copy, then answers from `replies.json` there: a
//! list of `{"prefix": [...], "stdout": "...", "stderr": "...", "code": 0}`, the first whose `prefix` starts the
//! argv winning. With no matching reply it prints nothing and exits 0. It reads no environment variable.

use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        let _ = writeln!(f, "{}", json!({"argv": argv, "cwd": cwd}));
    }
    let replies: Vec<Value> = std::fs::read_to_string(dir.join("replies.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let reply = replies.iter().find(|r| {
        let prefix: Vec<&str> = r["prefix"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        prefix.len() <= argv.len() && prefix.iter().zip(&argv).all(|(p, a)| p == a)
    });
    let Some(reply) = reply else { return };
    print!("{}", reply["stdout"].as_str().unwrap_or(""));
    eprint!("{}", reply["stderr"].as_str().unwrap_or(""));
    let _ = std::io::stdout().flush();
    std::process::exit(reply["code"].as_i64().and_then(|c| i32::try_from(c).ok()).unwrap_or(0));
}
