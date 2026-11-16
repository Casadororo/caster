//! The repository checks: vendored binaries (`AGT003`, R-LOC-01), worktrees and the slices' build caches (WT),
//! Windows paths (WIN), the DECISIONS history (`DEC001`) and the context budgets (CTX).

use super::{Shared, capped, fail, pass, skip, warn};
use crate::site::{self, Site, git_config, git_run, git_text};
use caster_contracts::adopt::CheckResult;
use caster_contracts::config::ContextGuard;
use caster_io::gitx::{Git, WorktreeInfo};
use caster_op::{Ctx, same_path};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

// ---------------------------------------------------------------------------------------------------------------
// AGT003: no vendored binaries.

/// The directories caster adoption writes into, where no executable binary belongs (R-LOC-01). Claude Code's own
/// worktrees under `.claude/worktrees/` hold whole checkouts and are not looked into.
const ADOPTED_DIRS: &[&str] = &[".claude", ".caster"];

/// How deep the binary scan goes.
const SCAN_DEPTH: usize = 6;

/// Whether the file starts with an executable's magic number: PE (`MZ`), ELF, or Mach-O (thin or fat).
fn is_binary_executable(p: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(p) else {
        return false;
    };
    let mut head = [0u8; 4];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    head[..2] == *b"MZ"
        || head == [0x7f, b'E', b'L', b'F']
        || matches!(
            head,
            [0xfe, 0xed, 0xfa, 0xce | 0xcf] | [0xce | 0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe]
        )
}

/// AGT003: no executable binary in the directories adoption writes (R-LOC-01: tools live outside repositories).
pub(crate) fn vendored_binaries(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(root) = site.main_root.clone().or(site.root.clone()) else {
        return skip("not inside a caster project or git repository");
    };
    let mut found = Vec::new();
    for d in ADOPTED_DIRS {
        let dir = root.join(d);
        if !dir.is_dir() {
            continue;
        }
        let walker = walkdir::WalkDir::new(&dir)
            .max_depth(SCAN_DEPTH)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                !(e.file_type().is_dir() && e.depth() == 1 && *d == ".claude" && e.file_name() == "worktrees")
            });
        for e in walker.flatten() {
            if e.file_type().is_file() && is_binary_executable(e.path()) {
                let rel = e.path().strip_prefix(&root).unwrap_or(e.path());
                found.push(rel.display().to_string().replace('\\', "/"));
            }
        }
    }
    if found.is_empty() {
        return pass("no binaries vendored in .claude/ or .caster/");
    }
    let first = found[0].clone();
    fail(
        "an executable binary is vendored in the repository: tools run from the global install (R-LOC-01)",
        capped(found, 10),
        format!("git rm --cached {first}  (and delete it; install caster globally)"),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// WT: worktrees.

/// The worktrees of the repository at `main`, from `git worktree list --porcelain -z`.
fn worktrees(ctx: &Ctx, main: &Path) -> Option<Vec<WorktreeInfo>> {
    Git::open_with(main, site::git_env(&ctx.env)).ok()?.worktrees().ok()
}

/// WT001: worktrees whose directory is gone.
pub(crate) fn prunable_worktrees(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    let Some(list) = worktrees(ctx, &main) else {
        return skip("git worktree list failed");
    };
    let stale: Vec<String> = list
        .into_iter()
        .filter(|w| w.prunable || (!w.bare && !w.path.as_os_str().is_empty() && !w.path.exists()))
        .map(|w| site::shown(&w.path))
        .collect();
    if stale.is_empty() {
        return pass("no stale worktrees");
    }
    warn(
        format!("{} worktree(s) point at directories that are gone", stale.len()),
        capped(stale, 10),
        "git worktree prune",
    )
}

/// A `*`/`?` glob over a branch name.
pub(crate) fn glob_match(glob: &str, text: &str) -> bool {
    fn go(g: &[char], t: &[char]) -> bool {
        match (g.first(), t.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&g[1..], t) || (!t.is_empty() && go(g, &t[1..])),
            (Some('?'), Some(_)) => go(&g[1..], &t[1..]),
            (Some(a), Some(b)) if a == b => go(&g[1..], &t[1..]),
            _ => false,
        }
    }
    let g: Vec<char> = glob.chars().collect();
    let t: Vec<char> = text.chars().collect();
    go(&g, &t)
}

/// A lane worktree at least this old (by its `.git` file, written when the worktree was added) with nothing left
/// to merge is reported; a younger one may be a lane that has not committed yet.
const LANE_MIN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// WT002: lane worktrees a day old or more with nothing left to merge: `caster lane clean --merged` removes them.
pub(crate) fn merged_lane_worktrees(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    let integration = site.cfg.git.integration_branch.trim().to_string();
    let int_ref = format!("refs/heads/{integration}");
    if integration.is_empty() || git_text(ctx, &main, &["rev-parse", "--verify", "--quiet", &int_ref]).is_none() {
        // A repository with commits but without the integration branch cannot build a review packet, merge or
        // push; one with no commit yet simply has nothing to check.
        if git_text(ctx, &main, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_none() {
            return skip(format!("no integration branch `{integration}` yet (no commit)"));
        }
        return warn(
            format!("the integration branch `{integration}` does not exist: review packets, merges and pushes need it"),
            Vec::new(),
            format!("git branch {integration}   (or set git.integration_branch in caster.toml)"),
        );
    }
    let Some(list) = worktrees(ctx, &main) else {
        return skip("git worktree list failed");
    };
    let globs = &site.cfg.git.lane_branch_globs;
    let now = SystemTime::now();
    let mut done = Vec::new();
    for w in list {
        let Some(branch) = w.branch.as_deref() else {
            continue;
        };
        if same_path(&w.path, &main) || !w.path.exists() || !globs.iter().any(|g| glob_match(&g.glob, branch)) {
            continue;
        }
        let old_enough = std::fs::metadata(w.path.join(".git"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|d| d >= LANE_MIN_AGE);
        if !old_enough {
            continue;
        }
        let range = format!("{int_ref}..refs/heads/{branch}");
        let ahead = git_text(ctx, &main, &["rev-list", "--count", &range]).and_then(|n| n.parse::<u64>().ok());
        if ahead == Some(0) {
            done.push(format!("{} ({branch}): nothing left to merge", site::shown(&w.path)));
        }
    }
    if done.is_empty() {
        return pass("no finished lane worktree is left over");
    }
    warn(
        format!("{} lane worktree(s) have nothing left to merge", done.len()),
        capped(done, 10),
        "caster lane clean --merged --plan",
    )
}

/// The build caches' total above which `WT003` warns: about eight slices' cargo target dirs.
pub(crate) const CACHE_WARN_BYTES: u64 = 64 * 1024 * 1024 * 1024;

/// How long `WT003` measures before it reports what it has counted as a lower bound.
const CACHE_SCAN: Duration = Duration::from_secs(10);

/// The directory that holds the slices' scratch dirs: the parent of `paths.scratch` when its last component is
/// `{id}` (`build/` for `build/{id}`), inside the main root.
fn scratch_base(main: &Path, template: &str) -> Option<PathBuf> {
    let t = template.trim().replace('\\', "/");
    if t.starts_with('/') || t.contains(':') {
        return None;
    }
    let parts: Vec<&str> = t.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let (last, parent) = parts.split_last()?;
    if *last != "{id}" || parent.is_empty() || parent.iter().any(|p| *p == ".." || p.contains(['{', '}'])) {
        return None;
    }
    Some(parent.iter().fold(main.to_path_buf(), |p, c| p.join(c)))
}

/// WT003: the size of the slices' build caches in the main checkout (each slice's `paths.scratch` dir, which holds
/// its cargo target dir), with a warning over [`CACHE_WARN_BYTES`].
pub(crate) fn build_caches(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    let Some(base) = scratch_base(&main, &site.cfg.paths.scratch) else {
        return skip("paths.scratch has no parent dir with an {id} component inside the repository");
    };
    cache_report(&base, CACHE_WARN_BYTES, Instant::now() + CACHE_SCAN)
}

/// The `WT003` result for the dirs under `base`: the total, the largest dirs as evidence, a warning at `warn_at`.
pub(crate) fn cache_report(base: &Path, warn_at: u64, deadline: Instant) -> CheckResult {
    let Ok(rd) = std::fs::read_dir(base) else {
        return pass(format!("no build caches ({} does not exist)", site::shown(base)));
    };
    let mut dirs: Vec<(u64, String)> = Vec::new();
    let mut complete = true;
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let (bytes, all) = caster_io::fsx::dir_size(&e.path(), Some(deadline));
        complete &= all;
        dirs.push((bytes, e.file_name().to_string_lossy().into_owned()));
    }
    let total: u64 = dirs.iter().map(|d| d.0).sum();
    let size = caster_io::fsx::human_bytes;
    let at_least = if complete { "" } else { "at least " };
    let summary = format!(
        "the build caches in {} take {at_least}{} in {} dir(s)",
        site::shown(base),
        size(total),
        dirs.len()
    );
    if total < warn_at {
        return pass(format!("{summary} (a warning at {})", size(warn_at)));
    }
    dirs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let evidence: Vec<String> = dirs.iter().map(|(b, n)| format!("{n}: {}", size(*b))).collect();
    warn(
        format!("{summary}, over the {} warning threshold", size(warn_at)),
        capped(evidence, 10),
        "caster lane clean --merged --plan",
    )
}

// ---------------------------------------------------------------------------------------------------------------
// WIN: Windows paths.

/// Lane worktrees nest under the main root, so a long root approaches the Windows path limit (architecture §16).
pub(crate) const WIN_ROOT_MAX: usize = 80;

/// WIN001: the main root path is short enough for nested lane worktrees on Windows.
pub(crate) fn path_length(ctx: &Ctx, sh: &Shared) -> CheckResult {
    if !sh.machine.windows() {
        return skip("applies on Windows only");
    }
    let site = Site::of(ctx);
    let Some(root) = site.main_root.clone().or(site.root.clone()) else {
        return skip("not inside a caster project or git repository");
    };
    let len = root.as_os_str().to_string_lossy().chars().count();
    if len <= WIN_ROOT_MAX {
        return pass(format!(
            "the main root path has {len} characters (at most {WIN_ROOT_MAX})"
        ));
    }
    warn(
        format!("the main root path has {len} characters: lane worktrees under it near the Windows path limit"),
        vec![site::shown(&root)],
        "move the checkout to a shorter path, for example C:\\src\\<name>",
    )
}

/// WIN002: `core.longpaths` is on, as `caster init` sets it on Windows.
pub(crate) fn long_paths(ctx: &Ctx, sh: &Shared) -> CheckResult {
    if !sh.machine.windows() {
        return skip("applies on Windows only");
    }
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    match git_config(ctx, &main, "core.longpaths").map(|v| v.to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "true" | "yes" | "on" | "1") => pass("core.longpaths is on"),
        other => warn(
            "core.longpaths is off: git fails on paths over 260 characters",
            vec![format!(
                "core.longpaths = {}",
                other.unwrap_or_else(|| "(unset)".into())
            )],
            "git config core.longpaths true",
        ),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// DEC001: DECISIONS is append-only.

/// The most commits of DECISIONS compared.
const DEC_MAX_COMMITS: usize = 2000;

/// DEC001: every committed version of DECISIONS (and the working copy) only appends to the one before.
pub(crate) fn decisions_append_only(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let rel = site.cfg.paths.decisions.trim().replace('\\', "/");
    if rel.is_empty() || rel.starts_with("@ops/") {
        return skip("paths.decisions is not a committed file");
    }
    let Some(dir) = site.integration_dir() else {
        return skip("not inside a git repository");
    };
    let integration = site.cfg.git.integration_branch.trim().to_string();
    let rev = format!("refs/heads/{integration}");
    let rev = if git_text(ctx, &dir, &["rev-parse", "--verify", "--quiet", &rev]).is_some() {
        rev
    } else {
        "HEAD".to_string()
    };
    let log = match git_run(
        ctx,
        &dir,
        &[
            "log",
            "--first-parent",
            "--reverse",
            "--format=%H%x09%s",
            &rev,
            "--",
            &rel,
        ],
    ) {
        Ok(out) if out.success() => out.stdout,
        _ => return skip("no history to read yet"),
    };
    let commits: Vec<(String, String)> = log
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(s, m)| (s.to_string(), m.to_string()))
        .collect();
    let working = std::fs::read_to_string(site::join_rel(&dir, &rel)).ok();
    if commits.is_empty() && working.is_none() {
        return pass(format!("{rel} has no history yet"));
    }
    let Ok(git) = Git::open_with(&dir, site::git_env(&ctx.env)) else {
        return skip("not inside a git repository");
    };
    let skipped = commits.len().saturating_sub(DEC_MAX_COMMITS);
    let mut rewrites = Vec::new();
    let mut prev: Option<String> = None;
    for (sha, subject) in commits.iter().skip(skipped) {
        let cur = match git.show_file(sha, &rel) {
            Ok(text) => text.unwrap_or_default(),
            Err(_) => continue,
        };
        if let Some(old) = &prev
            && !caster_formats::decisions::is_append_only(old, &cur)
        {
            let what = if cur.trim().is_empty() {
                "deleted it"
            } else {
                "rewrote earlier lines"
            };
            rewrites.push(format!("{} {what}: {}", &sha[..sha.len().min(7)], subject));
        }
        prev = Some(cur);
    }
    if let (Some(old), Some(now)) = (&prev, &working)
        && !caster_formats::decisions::is_append_only(old, now)
    {
        rewrites.push("the working copy rewrites committed lines (uncommitted)".to_string());
    }
    if rewrites.is_empty() {
        let n = commits.len() - skipped;
        return pass(format!("{rel} was only appended to ({n} commits)"));
    }
    fail(
        format!("{rel} was edited, not only appended to: entries are never changed"),
        capped(rewrites, 10),
        format!("restore the removed text in a new commit; record a change of mind with caster decision add ({rel})"),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// CTX: context budgets.

/// Claude Code warns when its memory files exceed about this many characters.
pub(crate) const MEMORY_MAX_CHARS: usize = 40_000;

/// The memory files every session loads: `CLAUDE.md` and the files it imports with `@path` lines (one level),
/// or `AGENTS.md` alone when there is no `CLAUDE.md`.
fn memory_files(root: &Path) -> Vec<(PathBuf, usize)> {
    let size = |p: &Path| std::fs::read_to_string(p).ok().map(|t| t.chars().count());
    let claude = root.join("CLAUDE.md");
    let mut out: Vec<(PathBuf, usize)> = Vec::new();
    match std::fs::read_to_string(&claude) {
        Ok(text) => {
            out.push((claude.clone(), text.chars().count()));
            for line in text.lines() {
                let Some(rest) = line.trim().strip_prefix('@') else {
                    continue;
                };
                let rel = rest.split_whitespace().next().unwrap_or("");
                if rel.is_empty() || rel.starts_with('~') || Path::new(rel).is_absolute() {
                    continue;
                }
                let p = site::join_rel(root, rel);
                if let Some(n) = size(&p)
                    && !out.iter().any(|(q, _)| same_path(q, &p))
                {
                    out.push((p, n));
                }
            }
        }
        Err(_) => {
            let agents = root.join("AGENTS.md");
            if let Some(n) = size(&agents) {
                out.push((agents, n));
            }
        }
    }
    out
}

/// CTX001: the memory files every session loads stay within Claude Code's budget.
pub(crate) fn memory_size(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(root) = site.root.clone().or(site.main_root.clone()) else {
        return skip("not inside a caster project or git repository");
    };
    let files = memory_files(&root);
    if files.is_empty() {
        return warn(
            "no CLAUDE.md or AGENTS.md: sessions start without the caster rules",
            Vec::new(),
            "caster init --plan",
        );
    }
    let total: usize = files.iter().map(|(_, n)| n).sum();
    let evidence: Vec<String> = files
        .iter()
        .map(|(p, n)| {
            let rel = p.strip_prefix(&root).unwrap_or(p);
            format!("{}: {n} characters", rel.display().to_string().replace('\\', "/"))
        })
        .collect();
    if total <= MEMORY_MAX_CHARS {
        return pass(format!(
            "the memory files hold {total} characters (at most {MEMORY_MAX_CHARS})"
        ));
    }
    warn(
        format!("the memory files hold {total} characters: every session pays for them (at most {MEMORY_MAX_CHARS})"),
        evidence,
        "move detail out of CLAUDE.md and AGENTS.md into docs the agents read on demand",
    )
}

/// The `Read` limit above which the context guard barely guards.
const MAX_READ_LINES_CEILING: u32 = 1000;

/// CTX002: the orchestrator context guard (R-CTX-01) is on with a useful limit.
pub(crate) fn context_guard(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    if site.file.is_none() {
        return skip("no caster.toml here");
    }
    let o = &site.cfg.orchestrator;
    if o.context_guard == ContextGuard::Off {
        return warn(
            "the orchestrator context guard is off (R-CTX-01): long reads fill the orchestrator's context",
            vec!["orchestrator.context_guard = \"off\"".to_string()],
            "set [orchestrator] context_guard = \"deny\" in caster.toml",
        );
    }
    if o.max_read_lines > MAX_READ_LINES_CEILING {
        return warn(
            format!(
                "orchestrator.max_read_lines is {}: the context guard barely applies",
                o.max_read_lines
            ),
            vec![format!(
                "at most {MAX_READ_LINES_CEILING} is useful; the default is 200"
            )],
            "set [orchestrator] max_read_lines = 200 in caster.toml",
        );
    }
    let mode = match o.context_guard {
        ContextGuard::Warn => "warn",
        _ => "deny",
    };
    pass(format!(
        "the orchestrator context guard is on ({mode}, {} lines)",
        o.max_read_lines
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_glob_match_handles_stars_and_marks() {
        assert!(glob_match("worktree-agent-*", "worktree-agent-a3f9"));
        assert!(glob_match("worktree-wf_*", "worktree-wf_1"));
        assert!(glob_match("lane/?1", "lane/G1"));
        assert!(!glob_match("worktree-agent-*", "main"));
        assert!(!glob_match("lane/?1", "lane/G12"));
    }

    #[test]
    fn doctor_wt003_reports_the_build_cache_size_with_a_threshold() {
        use caster_contracts::adopt::CheckStatus;
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("build");
        for (name, n) in [("Q1", 3000usize), ("Q1-review", 1000), ("Q2", 500)] {
            std::fs::create_dir_all(base.join(name).join("target")).unwrap();
            std::fs::write(base.join(name).join("target").join("blob"), vec![0u8; n]).unwrap();
        }
        let later = Instant::now() + Duration::from_secs(60);
        let r = cache_report(&base, 10_000, later);
        assert_eq!(r.status, CheckStatus::Pass, "{r:?}");
        assert!(r.message.contains("4.4 KB in 3 dir(s)"), "{}", r.message);
        let r = cache_report(&base, 4000, later);
        assert_eq!(r.status, CheckStatus::Warn, "{r:?}");
        assert!(r.message.contains("over the 3.9 KB warning threshold"), "{}", r.message);
        assert_eq!(r.evidence, ["Q1: 2.9 KB", "Q1-review: 1000 B", "Q2: 500 B"]);
        assert_eq!(r.fix.as_deref(), Some("caster lane clean --merged --plan"));
        let r = cache_report(&base, 4000, Instant::now());
        assert!(
            r.message.contains("at least"),
            "a spent deadline is a lower bound: {}",
            r.message
        );
        let r = cache_report(&dir.path().join("none"), 4000, later);
        assert_eq!(r.status, CheckStatus::Pass);
        let root = Path::new("/r");
        assert_eq!(scratch_base(root, "build/{id}"), Some(root.join("build")));
        assert_eq!(scratch_base(root, "{id}"), None);
        assert_eq!(scratch_base(root, "../x/{id}"), None);
    }

    #[test]
    fn doctor_binary_magic_is_recognised() {
        let dir = tempfile::tempdir().unwrap();
        let cases: &[(&str, &[u8], bool)] = &[
            ("pe", b"MZ\x90\x00rest", true),
            ("elf", b"\x7fELF\x02\x01", true),
            ("macho", &[0xcf, 0xfa, 0xed, 0xfe, 7], true),
            ("fat", &[0xca, 0xfe, 0xba, 0xbe, 0], true),
            ("script", b"#!/bin/sh\necho", false),
            ("short", b"M", false),
        ];
        for (name, bytes, want) in cases {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            assert_eq!(is_binary_executable(&p), *want, "{name}");
        }
    }
}
