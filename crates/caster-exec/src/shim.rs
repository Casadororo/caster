//! The PATH shim (architecture §12.2, layer 3): exactly the tools `[executors.<name>] tools` names, resolved on
//! the primary's PATH when `executor install` runs, and never the primary's own tools.
//!
//! Each tool gets a hard link in `<home>/caster/bin/`, or a copy when the link fails (another volume). On
//! Windows a relocated executable often stops working (Git for Windows' `git.exe` finds its installation from
//! its own path, and most builds load their DLLs from their own directory), so there a tool whose directory
//! holds none of the primary's tools, and lies outside the real home, puts that directory on the PATH instead;
//! any other directory falls back to the link (a rustup proxy works as a link once `RUSTUP_HOME` and
//! `CARGO_HOME` pass through `env_pass`). `<home>/caster/shim.json` records what was done, for `child_env`.

use crate::ExecEnv;
use crate::paths::{shim_dir, shim_manifest};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx::sha256_hex;
use caster_op::Ctx;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The primary's own tools, by command name: never in the shim, and denied by the guard (as hashes).
const PRIMARY_TOOLS: &[&str] = &["caster", "caster-cockpit", "cockpit", "claude"];

/// How a tool reaches the PATH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Method {
    /// A hard link in the shim dir.
    Link,
    /// A copy in the shim dir (the link failed).
    Copy,
    /// The tool's own directory on the PATH (Windows, when that directory holds no primary tool).
    Dir,
}

/// One tool of the shim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ShimTool {
    pub name: String,
    /// The binary on the primary's PATH.
    pub source: PathBuf,
    pub method: Method,
}

/// `<home>/caster/shim.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ShimManifest {
    pub tools: Vec<ShimTool>,
}

impl ShimManifest {
    /// The directories the `Dir` tools put on the PATH, in order, without repeats.
    pub fn dirs(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for t in self.tools.iter().filter(|t| t.method == Method::Dir) {
            if let Some(d) = t.source.parent().map(Path::to_path_buf)
                && !out.contains(&d)
            {
                out.push(d);
            }
        }
        out
    }
}

/// The manifest `executor install` wrote, or an empty one.
pub(crate) fn read_manifest(home: &Path) -> ShimManifest {
    caster_io::opsfs::read_json(&shim_manifest(home)).unwrap_or_default()
}

/// A command's name as the policy lexer compares it: the basename, lowercased, without an executable extension.
pub(crate) fn command_name(word: &str) -> String {
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word).to_lowercase();
    if let Some((stem, ext)) = base.rsplit_once('.')
        && !stem.is_empty()
        && matches!(
            ext,
            "exe" | "com" | "cmd" | "bat" | "ps1" | "sh" | "bash" | "py" | "pyw" | "js" | "mjs" | "cjs"
        )
    {
        return stem.to_string();
    }
    base
}

/// The SHA-256 of each primary tool's command name: the built-in list and the agent CLI the user config names.
/// The guard policy stores these, so it names no tool (§12.2).
pub(crate) fn denied_hashes(ctx: &Ctx) -> Vec<String> {
    let mut names: Vec<String> = PRIMARY_TOOLS.iter().map(|n| (*n).to_string()).collect();
    let cli = command_name(ctx.user.claude.cli.trim());
    if !cli.is_empty() {
        names.push(cli);
    }
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let h = sha256_hex(n.as_bytes());
        if !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// Whether a command name is one of the denied hashes.
pub(crate) fn is_denied(name: &str, hashes: &[String]) -> bool {
    let h = sha256_hex(command_name(name).as_bytes());
    hashes.iter().any(|d| d.eq_ignore_ascii_case(&h))
}

/// The tools of an executor, resolved on the primary's PATH. Refuses a primary tool (by hash), a name that is a
/// path, and a tool that does not resolve.
pub(crate) fn plan(ctx: &Ctx, env: &ExecEnv) -> Result<Vec<ShimTool>, CasterError> {
    let hashes = denied_hashes(ctx);
    let path = ctx.env.get("PATH").unwrap_or("").to_string();
    let mut out: Vec<ShimTool> = Vec::new();
    for raw in &env.tools {
        let name = raw.trim();
        if name.is_empty() || out.iter().any(|t| t.name == name) {
            continue;
        }
        if name.contains(['/', '\\']) || name.starts_with('.') || name.contains(char::is_whitespace) {
            return Err(CasterError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "executor {}: tool {name:?} must be a command name, not a path",
                    env.name
                ),
            ));
        }
        if is_denied(name, &hashes) {
            return Err(CasterError::new(
                ErrorCode::PolicyDenied,
                format!(
                    "executor {}: tool {name:?} is one of the primary's own tools and never enters the shim",
                    env.name
                ),
            ));
        }
        let source = which::which_in(name, Some(&path), &ctx.cwd).map_err(|_| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("executor {}: tool {name:?} is not on this PATH", env.name),
            )
        })?;
        if is_denied(&source.to_string_lossy(), &hashes) {
            return Err(CasterError::new(
                ErrorCode::PolicyDenied,
                format!(
                    "executor {}: tool {name:?} resolves to one of the primary's own tools",
                    env.name
                ),
            ));
        }
        let method = if cfg!(windows) && dir_may_join_path(ctx, &source, &hashes) {
            Method::Dir
        } else {
            Method::Link
        };
        out.push(ShimTool {
            name: name.to_string(),
            source,
            method,
        });
    }
    Ok(out)
}

/// Whether the directory of `binary` may go on the child's PATH whole: it lies outside the real home (so no
/// variable of the child names the real home) and holds no primary tool.
fn dir_may_join_path(ctx: &Ctx, binary: &Path, hashes: &[String]) -> bool {
    let Some(dir) = binary.parent() else {
        return false;
    };
    if ctx.env.home().is_some_and(|home| caster_op::is_within(dir, &home)) {
        return false;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten()
        .all(|e| !is_denied(&e.file_name().to_string_lossy(), hashes))
}

/// Fills the shim dir with exactly `tools` (links, or copies when a link fails), removes anything else in it,
/// and writes the manifest. Returns the tools with the method actually used.
pub(crate) fn apply(home: &Path, tools: &[ShimTool]) -> Result<Vec<ShimTool>, CasterError> {
    let dir = shim_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| io_err("cannot create", &dir, &e))?;
    let mut done: Vec<ShimTool> = Vec::new();
    let mut keep: Vec<std::ffi::OsString> = Vec::new();
    for t in tools {
        if t.method == Method::Dir {
            done.push(t.clone());
            continue;
        }
        let Some(file) = t.source.file_name() else {
            continue;
        };
        let target = dir.join(file);
        if target.exists() {
            std::fs::remove_file(&target).map_err(|e| io_err("cannot replace", &target, &e))?;
        }
        let method = if std::fs::hard_link(&t.source, &target).is_ok() {
            Method::Link
        } else {
            std::fs::copy(&t.source, &target).map_err(|e| io_err("cannot copy a tool to", &target, &e))?;
            Method::Copy
        };
        keep.push(file.to_os_string());
        done.push(ShimTool { method, ..t.clone() });
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if !keep.contains(&e.file_name()) && e.path().is_file() {
                std::fs::remove_file(e.path()).map_err(|err| io_err("cannot remove", &e.path(), &err))?;
            }
        }
    }
    let manifest = ShimManifest { tools: done.clone() };
    caster_io::opsfs::write_json(&shim_manifest(home), &manifest)?;
    Ok(done)
}

fn io_err(what: &str, p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("{what} {}: {}", p.display(), e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shim_command_names_match_the_policy_lexer() {
        assert_eq!(command_name(r"C:\Tools\CASTER.EXE"), "caster");
        assert_eq!(command_name("/usr/bin/git"), "git");
        assert_eq!(command_name("python3.12"), "python3.12");
        assert_eq!(command_name("tool.cmd"), "tool");
    }

    #[test]
    fn shim_denies_primary_tools_by_hash() {
        let ctx = caster_op::fakes::ctx(Path::new("."));
        let hashes = denied_hashes(&ctx);
        assert!(hashes.iter().all(|h| h.len() == 64));
        assert!(is_denied("Caster.exe", &hashes));
        assert!(is_denied("/opt/bin/cockpit", &hashes));
        assert!(!is_denied("git", &hashes));
        // The hashes name no tool.
        assert!(hashes.iter().all(|h| !h.contains("caster")));
    }

    #[test]
    fn shim_manifest_dirs_are_the_dir_tools_parents() {
        let m = ShimManifest {
            tools: vec![
                ShimTool {
                    name: "git".into(),
                    source: PathBuf::from("/a/cmd/git.exe"),
                    method: Method::Dir,
                },
                ShimTool {
                    name: "tig".into(),
                    source: PathBuf::from("/a/cmd/tig.exe"),
                    method: Method::Dir,
                },
                ShimTool {
                    name: "cargo".into(),
                    source: PathBuf::from("/b/cargo"),
                    method: Method::Link,
                },
            ],
        };
        assert_eq!(m.dirs(), vec![PathBuf::from("/a/cmd")]);
    }
}
