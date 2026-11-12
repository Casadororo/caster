//! What a `measure` target names: a transcript, a folder of transcripts, a session, a job, a subagent, or a
//! slice. Resolved in that order:
//!
//! 1. an existing path (relative to the working directory): a `.jsonl` file, or every `.jsonl` file of a folder
//!    and of its `subagents/` folder;
//! 2. a session ID: its transcript and its subagents' transcripts;
//! 3. a subagent ID (`agent-<id>.jsonl`);
//! 4. a job's short ID (`<claude home>/jobs/<short>/state.json` names its session);
//! 5. a slice ID: the subagents whose description names it as a whole word (`Lane A1: …` names `A1`, not
//!    `A10` or `A1-S2`).

use crate::ClaudeHome;
use crate::subagents::read_meta;
use caster_contracts::{CasterError, ErrorCode};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The transcripts `target` names, sorted within each kind; `NOT_FOUND` when it names none.
pub fn resolve(target: &str, cwd: &Path, home: Option<&ClaudeHome>) -> Result<Vec<PathBuf>, CasterError> {
    let t = target.trim();
    let not_found = || {
        CasterError::new(
            ErrorCode::NotFound,
            format!("no transcript, session, agent, job or slice matches {t}"),
        )
    };
    if t.is_empty() {
        return Err(not_found());
    }
    let as_path = cwd.join(t);
    if as_path.is_file() {
        return Ok(vec![as_path]);
    }
    if as_path.is_dir() {
        let mut out = jsonl_files(&as_path);
        out.extend(jsonl_files(&as_path.join("subagents")));
        return if out.is_empty() { Err(not_found()) } else { Ok(out) };
    }
    let Some(home) = home.filter(|_| crate::safe_id(t)) else {
        return Err(not_found());
    };
    if let Some(found) = session(home, t) {
        return Ok(found);
    }
    if let Some(agent) = home.subagent_transcript(t) {
        return Ok(vec![agent]);
    }
    let state = home.jobs_dir().join(t).join("state.json");
    if let Some(sid) = read_json(&state).and_then(|v| v["sessionId"].as_str().map(String::from))
        && let Some(found) = session(home, &sid)
    {
        return Ok(found);
    }
    let by_slice = slice_agents(home, t);
    if by_slice.is_empty() {
        Err(not_found())
    } else {
        Ok(by_slice)
    }
}

/// A session's transcript followed by its subagents' transcripts.
fn session(home: &ClaudeHome, id: &str) -> Option<Vec<PathBuf>> {
    let main = home.transcript(id)?;
    let mut out = vec![main];
    if let Some(dir) = home.session_dir(id) {
        out.extend(jsonl_files(&dir.join("subagents")));
    }
    Some(out)
}

/// The subagent transcripts whose metadata description names `id` as a whole word.
fn slice_agents(home: &ClaudeHome, id: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = home
        .session_dirs()
        .into_iter()
        .flat_map(|s| jsonl_files(&s.join("subagents")))
        .filter(|p| {
            let meta = read_meta(&crate::subagents::meta_path(p));
            names_word(meta["description"].as_str().unwrap_or(""), id)
        })
        .collect();
    out.sort();
    out
}

/// Whether `text` contains `word` (case-insensitively) with no letter, digit, `-` or `_` on either side.
pub fn names_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let (text, word) = (text.to_lowercase(), word.to_lowercase());
    let joins = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_');
    let mut from = 0;
    while let Some(at) = text[from..].find(&word) {
        let start = from + at;
        let end = start + word.len();
        if !joins(text[..start].chars().next_back()) && !joins(text[end..].chars().next()) {
            return true;
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// The `.jsonl` files of a folder, sorted.
fn jsonl_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "jsonl"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_targets_name_words_whole() {
        assert!(names_word("Lane A1: the parser", "a1"));
        assert!(names_word("review (A1)", "A1"));
        assert!(!names_word("Lane A10: more", "A1"));
        assert!(!names_word("Lane A1-S2", "A1"));
        assert!(names_word("Lane A1-S2", "A1-S2"));
        assert!(!names_word("XA1", "A1"));
        assert!(!names_word("anything", ""));
    }

    #[test]
    fn claude_targets_resolve_each_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let home = ClaudeHome::at(tmp.path().join("home"));
        let proj = home.projects_dir().join("p");
        let subs = proj.join("s1").join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        std::fs::write(proj.join("s1.jsonl"), "{}\n").unwrap();
        std::fs::write(subs.join("agent-a1.jsonl"), "{}\n").unwrap();
        std::fs::write(subs.join("agent-a1.meta.json"), r#"{"description":"Lane B2: tests"}"#).unwrap();
        std::fs::write(subs.join("agent-a2.jsonl"), "{}\n").unwrap();
        std::fs::write(subs.join("agent-a2.meta.json"), r#"{"description":"Review B20"}"#).unwrap();
        let job = home.jobs_dir().join("1b83faf0");
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(job.join("state.json"), r#"{"sessionId":"s1"}"#).unwrap();
        let cwd = tmp.path();
        let h = Some(&home);

        let session = resolve("s1", cwd, h).unwrap();
        assert_eq!(
            session,
            [
                proj.join("s1.jsonl"),
                subs.join("agent-a1.jsonl"),
                subs.join("agent-a2.jsonl")
            ]
        );
        assert_eq!(resolve("1b83faf0", cwd, h).unwrap(), session, "a job names its session");
        assert_eq!(resolve("a2", cwd, h).unwrap(), [subs.join("agent-a2.jsonl")]);
        assert_eq!(
            resolve("B2", cwd, h).unwrap(),
            [subs.join("agent-a1.jsonl")],
            "a slice, whole word"
        );
        assert_eq!(
            resolve("home/projects/p/s1.jsonl", cwd, h).unwrap(),
            [cwd.join("home/projects/p/s1.jsonl")]
        );
        assert_eq!(
            resolve("home/projects/p/s1", cwd, h).unwrap().len(),
            2,
            "a folder and its subagents"
        );
        for missing in ["nope", "", "../s1"] {
            assert_eq!(
                resolve(missing, cwd, h).unwrap_err().code,
                ErrorCode::NotFound,
                "{missing}"
            );
        }
        assert_eq!(
            resolve("s1", cwd, None).unwrap_err().code,
            ErrorCode::NotFound,
            "no home, paths only"
        );
    }
}
