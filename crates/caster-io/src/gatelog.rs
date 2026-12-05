//! `<git-common-dir>/caster/gate.log`: one line per gate result, in the same format the sh hook writes (§6.6).
//!
//! The log is a convenience that saves re-running the gate on commit; nothing that merges or pushes trusts it
//! alone (architecture §6.6).

use crate::err;
use caster_contracts::flow::{GateMode, GateRecord, GateResult};
use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The time format of a line, as `date -u +%Y-%m-%dT%H:%M:%SZ` prints it.
const TS_FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

pub fn path(common_dir: &Path) -> PathBuf {
    common_dir.join("caster").join("gate.log")
}

/// `pass|fail <tree> <full|fast> <seconds> <iso-ts> <verify-sha8>`.
pub fn format(r: &GateRecord) -> String {
    let result = match r.result {
        GateResult::Pass => "pass",
        _ => "fail",
    };
    let mode = match r.mode {
        GateMode::Fast => "fast",
        _ => "full",
    };
    format!(
        "{result} {} {mode} {} {} {}",
        r.tree,
        r.seconds,
        r.ts.format(TS_FORMAT),
        r.verify_sha8
    )
}

/// Parses one line; `None` for anything that is not a well-formed record.
pub fn parse_line(l: &str) -> Option<GateRecord> {
    let f: Vec<&str> = l.split_whitespace().collect();
    let [result, tree, mode, seconds, ts, verify] = f.as_slice() else {
        return None;
    };
    let hex = |s: &str, min: usize, max: usize| {
        (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if !hex(tree, 4, 64) || !hex(verify, 8, 8) {
        return None;
    }
    let mut r = GateRecord::default();
    r.result = match *result {
        "pass" => GateResult::Pass,
        "fail" => GateResult::Fail,
        _ => return None,
    };
    r.mode = match *mode {
        "full" => GateMode::Full,
        "fast" => GateMode::Fast,
        _ => return None,
    };
    r.tree = (*tree).to_string();
    r.seconds = seconds.parse().ok()?;
    r.ts = DateTime::parse_from_rfc3339(ts).ok()?.with_timezone(&Utc);
    r.verify_sha8 = (*verify).to_string();
    Some(r)
}

/// The newest pass for this tree and verify digest, in either mode: the generated pre-commit hook's rule, which
/// lets a commit through on any pass for its staged tree.
pub fn find_pass(common_dir: &Path, tree: &str, verify_sha8: &str) -> Option<GateRecord> {
    let text = std::fs::read(path(common_dir)).ok()?;
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(parse_line)
        .rfind(|r| r.result == GateResult::Pass && r.tree == tree && r.verify_sha8 == verify_sha8)
}

/// The newest pass for this tree and verify digest that answers a request in `mode`: a full request takes only a
/// full pass, so a fast pass (the docs-only gate) never stands in for the full verify; a fast request takes either.
pub fn find_pass_for(common_dir: &Path, tree: &str, verify_sha8: &str, mode: GateMode) -> Option<GateRecord> {
    let text = std::fs::read(path(common_dir)).ok()?;
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(parse_line)
        .rfind(|r| {
            r.result == GateResult::Pass
                && r.tree == tree
                && r.verify_sha8 == verify_sha8
                && (mode == GateMode::Fast || r.mode == GateMode::Full)
        })
}

/// Appends one record as a single write. A dirty record (the worktree did not match the index) is refused: it
/// says nothing about any tree.
pub fn append(common_dir: &Path, r: &GateRecord) -> Result<(), CasterError> {
    if r.dirty {
        return Err(CasterError::new(
            ErrorCode::Internal,
            "a gate result on a worktree that differs from the index is not logged",
        ));
    }
    let line = format(r) + "\n";
    if parse_line(&line).as_ref().map(format).as_deref() != Some(line.trim_end()) {
        return Err(CasterError::new(ErrorCode::Internal, "malformed gate record"));
    }
    let p = path(common_dir);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err::io("cannot create", dir, &e))?;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
        .map_err(|e| err::io("cannot open", &p, &e))?;
    let n = f
        .write(line.as_bytes())
        .map_err(|e| err::io("cannot append to", &p, &e))?;
    if n != line.len() {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!("short write to {}", p.display()),
        ));
    }
    Ok(())
}

/// The first 8 hex digits of the verify command's sha256.
pub fn verify_digest(cmd: &str) -> String {
    err::sha256_hex(cmd.as_bytes())[..8].to_string()
}

/// The verify digest a generated pre-commit hook was written for (its `caster_verify_sha8=` line), when the file is
/// one: the digest its passes are recorded with. `None` for a missing hook or one caster did not generate.
pub fn hook_digest(hook: &Path) -> Option<String> {
    let text = std::fs::read_to_string(hook).ok()?;
    let v = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("caster_verify_sha8="))?
        .trim()
        .trim_matches(['\'', '"']);
    (v.len() == 8 && v.bytes().all(|b| b.is_ascii_hexdigit())).then(|| v.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn record(result: GateResult, tree: &str, verify: &str) -> GateRecord {
        let mut r = GateRecord::default();
        r.result = result;
        r.tree = tree.into();
        r.mode = GateMode::Fast;
        r.seconds = 42;
        r.ts = DateTime::parse_from_rfc3339("2026-11-01T14:02:11Z")
            .unwrap()
            .with_timezone(&Utc);
        r.verify_sha8 = verify_digest(verify);
        r
    }

    const TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

    #[test]
    fn io_gatelog_format_round_trips_and_finds_newest_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path();
        let pass = record(GateResult::Pass, TREE, "cargo test");
        assert_eq!(
            format(&pass),
            format!(
                "pass {TREE} fast 42 2026-11-01T14:02:11Z {}",
                verify_digest("cargo test")
            )
        );
        assert_eq!(parse_line(&format(&pass)), Some(pass.clone()));
        append(common, &record(GateResult::Fail, TREE, "cargo test")).unwrap();
        append(common, &pass).unwrap();
        let mut later = pass.clone();
        later.seconds = 7;
        append(common, &later).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(path(common))
            .unwrap()
            .write_all(b"garbage line\n")
            .unwrap();
        assert_eq!(
            find_pass(common, TREE, &verify_digest("cargo test")).unwrap().seconds,
            7
        );
        assert!(
            find_pass(common, TREE, &verify_digest("cargo test --all")).is_none(),
            "another command"
        );
        assert!(
            find_pass(common, "deadbeef", &verify_digest("cargo test")).is_none(),
            "another tree"
        );
        let mut dirty = pass;
        dirty.dirty = true;
        assert!(append(common, &dirty).is_err());
    }

    #[test]
    fn io_gatelog_full_request_takes_only_a_full_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path();
        let digest = verify_digest("cargo test");
        let fast = record(GateResult::Pass, TREE, "cargo test");
        append(common, &fast).unwrap();
        assert_eq!(
            find_pass(common, TREE, &digest),
            Some(fast.clone()),
            "the hook's rule: any pass"
        );
        assert!(
            find_pass_for(common, TREE, &digest, GateMode::Full).is_none(),
            "a fast pass never answers a full request"
        );
        assert_eq!(find_pass_for(common, TREE, &digest, GateMode::Fast), Some(fast.clone()));
        let mut full = fast.clone();
        full.mode = GateMode::Full;
        full.seconds = 250;
        append(common, &full).unwrap();
        append(common, &fast).unwrap();
        assert_eq!(find_pass_for(common, TREE, &digest, GateMode::Full), Some(full));
        assert_eq!(
            find_pass_for(common, TREE, &digest, GateMode::Fast),
            Some(fast),
            "a fast request takes the newest pass of either mode"
        );
    }

    #[test]
    fn io_gatelog_rejects_malformed_lines() {
        let digest = verify_digest("x");
        for bad in [
            String::new(),
            format!("ok {TREE} full 1 2026-11-01T14:02:11Z {digest}"),
            format!("pass {TREE} slow 1 2026-11-01T14:02:11Z {digest}"),
            format!("pass {TREE} full -1 2026-11-01T14:02:11Z {digest}"),
            format!("pass {TREE} full 1 yesterday {digest}"),
            format!("pass {TREE} full 1 2026-11-01T14:02:11Z XYZ"),
            format!("pass NOTHEX full 1 2026-11-01T14:02:11Z {digest}"),
            format!("pass {TREE} full 1 2026-11-01T14:02:11Z {digest} extra"),
        ] {
            assert!(parse_line(&bad).is_none(), "{bad}");
        }
    }

    /// The shell that runs the generated hooks: `sh` on PATH, or Git for Windows' own next to `git`.
    fn find_sh() -> std::path::PathBuf {
        if let Ok(sh) = which::which("sh") {
            return sh;
        }
        let git = which::which("git").expect("git on PATH");
        let root = git.ancestors().nth(2).expect("git's install root").to_path_buf();
        for rel in ["bin/sh.exe", "usr/bin/sh.exe"] {
            let p = rel.split('/').fold(root.clone(), |p, s| p.join(s));
            if p.is_file() {
                return p;
            }
        }
        panic!("no sh found: the generated git hooks need one");
    }

    /// The line a POSIX hook writes, as the sh hook does it: `date -u` and a sha256 tool, then `printf`.
    #[test]
    fn io_gatelog_line_matches_the_sh_hook() {
        let tmp = tempfile::tempdir().unwrap();
        let common = tmp.path().join("common");
        let verify = "cargo test --workspace --locked";
        let script = r#"
            set -eu
            mkdir -p "$1/caster"
            if command -v sha256sum >/dev/null 2>&1; then d=$(printf '%s' "$2" | sha256sum)
            else d=$(printf '%s' "$2" | shasum -a 256); fi
            d=$(printf '%s' "$d" | cut -c1-8)
            printf 'pass %s %s %s %s %s\n' "$3" fast 12 "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$d" >> "$1/caster/gate.log"
        "#;
        let out = Command::new(find_sh())
            .args(["-c", script, "sh"])
            .arg(common.to_string_lossy().replace('\\', "/"))
            .args([verify, TREE])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = std::fs::read_to_string(path(&common)).unwrap();
        let line = text.lines().next().unwrap();
        let r = parse_line(line).expect("the sh line parses");
        assert_eq!(format(&r), line, "the Rust format writes the same line");
        assert_eq!(r.verify_sha8, verify_digest(verify));
        assert_eq!((r.result, r.mode, r.seconds), (GateResult::Pass, GateMode::Fast, 12));
        assert_eq!(find_pass(&common, TREE, &verify_digest(verify)), Some(r.clone()));
        append(&common, &r).unwrap();
        let both = std::fs::read_to_string(path(&common)).unwrap();
        let lines: Vec<&str> = both.lines().collect();
        assert_eq!(lines, [line, line]);
    }
}
