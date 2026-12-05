//! `fixtures/claude-code-facts.toml` (architecture §20): the per-slice records merged into one file, which doctor
//! check FCT001 reads. The latest slice record of each fact is in it verbatim, every fact of the §20 table is
//! recorded, and each record is well formed for its method.

mod common;

use common::repo_root;
use std::collections::{BTreeMap, BTreeSet};
use toml::{Table, Value};

/// The facts of architecture §20 and their methods.
const FACTS: &[(&str, &str)] = &[
    ("V1", "live"),
    ("V2", "live"),
    ("V3", "docs"),
    ("V4", "live"),
    ("V5", "live"),
    ("V6", "live"),
    ("V7", "cli-readonly"),
    ("V8", "docs"),
    ("V9", "docs"),
    ("V10", "docs"),
    ("V11", "live"),
    ("V12", "live"),
    ("V13", "live"),
    ("V14", "live"),
    ("V15", "live"),
    ("V16", "live"),
    ("V17", "live"),
];

fn parse(rel: &str) -> Table {
    let path = repo_root().join(rel);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    text.parse::<Table>()
        .unwrap_or_else(|e| panic!("{rel} does not parse: {e}"))
}

fn merged() -> Table {
    parse("fixtures/claude-code-facts.toml")
}

fn slice_files() -> Vec<String> {
    let dir = repo_root().join("fixtures/claude-code-facts");
    let mut stems: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    stems.sort();
    stems
}

#[test]
fn facts_merged_file_holds_every_slice_record() {
    let merged = merged();
    // The latest record of each fact by `checked` (an ISO date): a live run's record supersedes a builder's.
    let mut latest: BTreeMap<String, (String, String, Table)> = BTreeMap::new();
    for stem in slice_files() {
        for (id, record) in parse(&format!("fixtures/claude-code-facts/{stem}.toml")) {
            let record = record
                .as_table()
                .cloned()
                .unwrap_or_else(|| panic!("{id} of {stem}.toml is a table"));
            let checked = record
                .get("checked")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            // Dates compare as text, so each must be YYYY-MM-DD.
            let shape: Vec<usize> = checked.split('-').map(str::len).collect();
            assert!(
                shape == [4, 2, 2] && checked.chars().all(|c| c.is_ascii_digit() || c == '-'),
                "{id} of {stem}.toml: checked {checked:?} is not YYYY-MM-DD"
            );
            // Two records of one fact on the same date leave the merged file ambiguous (doctor would keep a failed
            // one): fold them into one record instead.
            match latest.get(&id) {
                Some((at, other, _)) if *at == checked => {
                    panic!("{id} is recorded by {other} and {stem} on the same date")
                }
                Some((at, ..)) if *at > checked => {}
                _ => {
                    latest.insert(id, (checked, stem.clone(), record));
                }
            }
        }
    }
    for (id, (_, stem, record)) in &latest {
        let mut m = merged
            .get(id)
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_else(|| panic!("{id} of {stem}.toml is not in the merged file"));
        assert_eq!(
            m.remove("slice")
                .and_then(|s| s.as_str().map(str::to_string))
                .as_deref(),
            Some(stem.as_str()),
            "{id} names the slice that checked it last"
        );
        assert_eq!(&m, record, "{id} is {stem}'s record verbatim");
    }
    let merged_ids: BTreeSet<&String> = merged.keys().collect();
    assert_eq!(
        merged_ids,
        latest.keys().collect(),
        "the merged file holds the latest slice records and nothing else"
    );
}

#[test]
fn facts_cover_the_architecture_table_with_its_methods() {
    let merged = merged();
    for (id, method) in FACTS {
        let r = merged
            .get(*id)
            .and_then(Value::as_table)
            .unwrap_or_else(|| panic!("{id} is not recorded"));
        assert_eq!(r.get("method").and_then(Value::as_str), Some(*method), "{id}");
    }
}

#[test]
fn facts_records_are_well_formed() {
    for (id, record) in merged() {
        let r = record.as_table().unwrap_or_else(|| panic!("{id} is a table"));
        let get = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default();
        for key in ["fact", "method", "status", "checked", "evidence"] {
            assert!(!get(key).trim().is_empty(), "{id} has a {key}");
        }
        assert!(
            ["docs", "cli-readonly", "live"].contains(&get("method")),
            "{id}: method {}",
            get("method")
        );
        assert!(
            ["verified", "unverified", "failed"].contains(&get("status")),
            "{id}: status {}",
            get("status")
        );
        // A live fact stays unverified until a real run (`xtask real`) confirms or refutes it, on a version it names.
        if get("method") == "live" && get("status") != "unverified" {
            assert!(
                !get("claude_version").trim().is_empty(),
                "{id} names the Claude Code version it was checked on"
            );
        }
        if get("status") != "verified" {
            assert!(!get("fallback").trim().is_empty(), "{id} names its active fallback");
        }
    }
}
