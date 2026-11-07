//! `xtask stubs`: the `todo!(` stubs left in the workspace's sources, by the slice that owns them (the stub's
//! argument, `todo!("F6")`). It fails while any is left; the release review ends at zero (build plan R1).

use crate::util::{Finding, fail, report, root_or_default};
use crate::workspace::{members, source};
use anyhow::Result;
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct StubsArgs {
    /// Print only the per-slice counts, not each location.
    #[arg(long)]
    pub summary: bool,
    /// Count only the stubs of these slices (repeatable).
    #[arg(long = "slice", value_name = "ID")]
    pub slices: Vec<String>,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// One stub: where it is and the slice its argument names (empty for a bare `todo!()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stub {
    pub path: String,
    pub line: usize,
    pub slice: String,
}

/// Whether byte `pos` of a code line is inside a string literal: an odd number of unescaped quotes before it.
fn in_string(line: &str, pos: usize) -> bool {
    let mut quotes = 0;
    let mut escaped = false;
    for c in line[..pos].chars() {
        match c {
            '\\' if !escaped => {
                escaped = true;
                continue;
            }
            '"' if !escaped => quotes += 1,
            _ => {}
        }
        escaped = false;
    }
    quotes % 2 == 1
}

/// Every `todo!(` in the members' `src/` trees, outside comments, string literals and `#[cfg(test)]` items.
pub fn find(root: &Path) -> Result<Vec<Stub>> {
    let re = Regex::new(r#"\btodo!\s*\(\s*(?:"([^"]*)")?"#).expect("stub regex");
    let mut out = Vec::new();
    for m in members(root)? {
        for path in m.rust_files(&["src"]) {
            let src = source(root, &path, true)?;
            for (n, line) in src.lines.iter().enumerate() {
                for c in re.captures_iter(line) {
                    if c.get(0).is_some_and(|m| in_string(line, m.start())) {
                        continue;
                    }
                    out.push(Stub {
                        path: src.rel.clone(),
                        line: n + 1,
                        slice: c.get(1).map_or_else(String::new, |s| s.as_str().to_string()),
                    });
                }
            }
        }
    }
    Ok(out)
}

/// The stub count per slice, sorted by slice.
pub fn by_slice(stubs: &[Stub]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for s in stubs {
        *m.entry(if s.slice.is_empty() {
            "(none)".to_string()
        } else {
            s.slice.clone()
        })
        .or_insert(0) += 1;
    }
    m
}

pub fn run(args: &StubsArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    let stubs = match find(&root) {
        Ok(s) => s,
        Err(e) => return fail("stubs", &e),
    };
    let stubs: Vec<Stub> = stubs
        .into_iter()
        .filter(|s| args.slices.is_empty() || args.slices.contains(&s.slice))
        .collect();
    let counts = by_slice(&stubs);
    for (slice, n) in &counts {
        println!("{slice}: {n}");
    }
    let findings = if args.summary {
        if stubs.is_empty() {
            Vec::new()
        } else {
            vec![Finding::file(
                "",
                "STUB",
                format!("{} todo!() stub(s) left", stubs.len()),
            )]
        }
    } else {
        stubs
            .iter()
            .map(|s| {
                let owner = if s.slice.is_empty() {
                    "no slice"
                } else {
                    s.slice.as_str()
                };
                Finding::new(&s.path, s.line, "STUB", format!("todo!() stub of {owner}"))
            })
            .collect()
    };
    report("stubs", findings, &format!("{} slice(s)", counts.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stubs_are_found_by_slice_outside_comments() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("crates/caster-x");
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname = \"caster-x\"\n").unwrap();
        std::fs::write(
            c.join("src/lib.rs"),
            "fn a() { todo!(\"A2\") }\n// todo!(\"F1\") in a comment\nfn b() { todo!() }\nfn c() { todo!( \"A2\" ) }\n\
             const S: &str = \"say todo!() in a \\\"string\\\" todo!(\\\"X\\\")\"; fn d() { todo!(\"B1\") }\n",
        )
        .unwrap();
        let stubs = find(dir.path()).unwrap();
        let lines: Vec<(usize, &str)> = stubs.iter().map(|s| (s.line, s.slice.as_str())).collect();
        assert_eq!(lines, vec![(1, "A2"), (3, ""), (4, "A2"), (5, "B1")]);
        assert!(in_string("let s = \"a todo!(", 13) && !in_string("x(\"a\\\"\"); todo!(", 10));
        let counts = by_slice(&stubs);
        assert_eq!(counts.get("A2"), Some(&2));
        assert_eq!(counts.get("(none)"), Some(&1));
    }
}
