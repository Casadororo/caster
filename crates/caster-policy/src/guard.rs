//! The executor guard's check (architecture §7.6, §12.2 item 4).
//!
//! A [`GuardSpec`] names the clone (the only writable root), the directories readable besides it, the
//! integration branch, the hooks dir and the hashed basenames of denied commands. Everything outside the clone
//! and `read_also` is denied, so the spec needs to name nothing else. Every deny is neutral: its `rule` is a
//! kind (`path`, `publish`, `hooks`, `history`, `branch`, `command`, `dynamic`, `input`), its reason is
//! [`GUARD_REASON`] and its hint names no rule and no tool.

use crate::engine::{At, Hit, Out, Rule, View, What, quote_sh};
use crate::texts::{GUARD_REASON, neutral_hint, neutral_kind};
use crate::{Access, GuardCall, GuardInput, GuardSpec, Shell, Verdict, paths};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// [`crate::guard_check`] with a canonicalisation callback, so a link inside the clone cannot point out of it.
pub fn guard_check_with(g: &GuardSpec, input: &GuardInput, canon: &dyn Fn(&Path) -> Option<PathBuf>) -> Verdict {
    let view = View::from_guard(g);
    let base = view.default_cwd();
    let cwd = if input.cwd.as_os_str().is_empty() {
        base
    } else {
        paths::normalize(&input.cwd.to_string_lossy(), &base, None, canon)
    };
    let out = match &input.call {
        GuardCall::Argv { argv } => {
            // An empty argv names no command: malformed input, refused like any input the guard cannot read.
            if argv.is_empty() {
                Out::Deny(Hit {
                    rule: Rule::Parse,
                    what: What::Unparsable,
                })
            } else {
                let command = argv.iter().map(|a| quote_sh(a)).collect::<Vec<_>>().join(" ");
                let at = At {
                    cwd,
                    branch: None,
                    canon,
                    read: None,
                };
                view.command(&command, Shell::Sh, false, &at)
            }
        }
        GuardCall::Tool { name, input } => tool_call(&view, name, input, cwd, canon),
    };
    neutral(out)
}

fn neutral(out: Out) -> Verdict {
    match out {
        Out::Allow => Verdict::Allow,
        Out::Deny(h) | Out::Ask(h) => {
            let kind = neutral_kind(&h);
            Verdict::Deny {
                rule: kind,
                reason: GUARD_REASON.to_string(),
                hint: Some(neutral_hint(kind).to_string()),
            }
        }
    }
}

const COMMAND_KEYS: &[&str] = &["command", "cmd", "script", "commands", "shell_command", "bash_command"];
const CWD_KEYS: &[&str] = &["cwd", "workdir", "working_directory", "workingdirectory", "work_dir"];
const PATH_KEYS: &[&str] = &[
    "path",
    "paths",
    "file",
    "files",
    "file_path",
    "filepath",
    "file_paths",
    "filename",
    "notebook_path",
    "target",
    "target_file",
    "destination",
    "dest",
    "source",
    "src",
    "old_path",
    "new_path",
    "absolute_path",
    "relative_path",
    "directory",
    "dir",
    "root",
    "location",
    "output",
    "output_path",
    "outfile",
];
const PATTERN_KEYS: &[&str] = &["pattern", "glob", "include", "exclude"];
const WRITE_WORDS: &[&str] = &[
    "write", "edit", "replace", "create", "delete", "remove", "move", "rename", "patch", "apply", "insert", "append",
    "mkdir", "touch", "save", "notebook",
];

struct ToolCtx<'v, 'a> {
    view: &'v View<'a>,
    shell: Shell,
    access: Access,
    cwd: PathBuf,
    canon: &'v dyn Fn(&Path) -> Option<PathBuf>,
}

/// A vendor CLI's tool call: every command, path and patch in its input is checked; anything else passes.
fn tool_call(view: &View, name: &str, input: &Value, cwd: PathBuf, canon: &dyn Fn(&Path) -> Option<PathBuf>) -> Out {
    let lname = name.to_lowercase();
    let shell = if lname.contains("powershell") || lname.contains("pwsh") {
        Shell::PowerShell
    } else {
        Shell::Sh
    };
    let access = if WRITE_WORDS.iter().any(|w| lname.contains(w)) {
        Access::Write
    } else {
        Access::Read
    };
    let mut ctx = ToolCtx {
        view,
        shell,
        access,
        cwd,
        canon,
    };
    if let Value::Object(map) = input {
        for (k, v) in map {
            if CWD_KEYS.contains(&k.to_lowercase().as_str())
                && let Some(dir) = v.as_str()
            {
                let out = view.path(dir, &ctx.cwd, Access::Read, canon);
                if out != Out::Allow {
                    return out;
                }
                let at = At {
                    cwd: ctx.cwd.clone(),
                    branch: None,
                    canon,
                    read: None,
                };
                ctx.cwd = view.abs(dir, &ctx.cwd, &at);
            }
        }
    }
    walk(&ctx, input, 0)
}

fn walk(ctx: &ToolCtx, value: &Value, depth: u32) -> Out {
    if depth > 8 {
        return Out::Allow;
    }
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let out = entry(ctx, &k.to_lowercase(), v, depth);
                if out != Out::Allow {
                    return out;
                }
            }
            Out::Allow
        }
        Value::Array(items) => {
            for item in items {
                let out = walk(ctx, item, depth + 1);
                if out != Out::Allow {
                    return out;
                }
            }
            Out::Allow
        }
        _ => Out::Allow,
    }
}

fn entry(ctx: &ToolCtx, key: &str, v: &Value, depth: u32) -> Out {
    let at = || At {
        cwd: ctx.cwd.clone(),
        branch: None,
        canon: ctx.canon,
        read: None,
    };
    if COMMAND_KEYS.contains(&key) {
        return match v {
            Value::String(s) => ctx.view.command(s, ctx.shell, false, &at()),
            Value::Array(items) if items.iter().all(Value::is_string) => {
                let argv: Vec<String> = items.iter().filter_map(|i| i.as_str().map(quote_sh)).collect();
                if argv.is_empty() {
                    Out::Allow
                } else {
                    ctx.view.command(&argv.join(" "), Shell::Sh, false, &at())
                }
            }
            other => walk(ctx, other, depth + 1),
        };
    }
    if CWD_KEYS.contains(&key) {
        return Out::Allow;
    }
    if PATH_KEYS.contains(&key) {
        return match v {
            Value::String(s) => ctx.view.path(s, &ctx.cwd, ctx.access, ctx.canon),
            Value::Array(items) => {
                for s in items.iter().filter_map(Value::as_str) {
                    let out = ctx.view.path(s, &ctx.cwd, ctx.access, ctx.canon);
                    if out != Out::Allow {
                        return out;
                    }
                }
                Out::Allow
            }
            other => walk(ctx, other, depth + 1),
        };
    }
    if PATTERN_KEYS.contains(&key) {
        if let Some(s) = v.as_str()
            && (s.starts_with(['/', '\\', '~']) || s.contains("..") || s.as_bytes().get(1) == Some(&b':'))
        {
            return ctx.view.path(literal_prefix(s), &ctx.cwd, Access::Search, ctx.canon);
        }
        return Out::Allow;
    }
    if let Some(s) = v.as_str() {
        for p in patch_paths(s) {
            let out = ctx.view.path(&p, &ctx.cwd, Access::Write, ctx.canon);
            if out != Out::Allow {
                return out;
            }
        }
        return Out::Allow;
    }
    walk(ctx, v, depth + 1)
}

/// The directory part of a glob before its first metacharacter.
fn literal_prefix(pattern: &str) -> &str {
    match pattern.find(['*', '?', '[', '{']) {
        None => pattern,
        Some(i) => match pattern[..i].rfind(['/', '\\']) {
            Some(slash) if slash > 0 => &pattern[..slash],
            Some(_) => &pattern[..1],
            None => ".",
        },
    }
}

/// The files a patch text names: the `*** Update File:` form and unified diff headers.
fn patch_paths(text: &str) -> Vec<String> {
    let looks_like_patch = text.contains("*** Begin Patch")
        || text.contains("\n+++ ")
        || text.starts_with("--- ")
        || text.starts_with("diff --git ")
        || text.contains("\ndiff --git ");
    if !looks_like_patch {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        for prefix in [
            "*** Add File: ",
            "*** Update File: ",
            "*** Delete File: ",
            "*** Move to: ",
        ] {
            if let Some(rest) = line.strip_prefix(prefix) {
                out.push(rest.trim().to_string());
            }
        }
        for prefix in ["+++ ", "--- "] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let p = rest.split('\t').next().unwrap_or(rest).trim();
                if p != "/dev/null" {
                    let p = p.strip_prefix("a/").or_else(|| p.strip_prefix("b/")).unwrap_or(p);
                    out.push(p.to_string());
                }
            }
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            for part in rest.split_whitespace() {
                let p = part
                    .strip_prefix("a/")
                    .or_else(|| part.strip_prefix("b/"))
                    .unwrap_or(part);
                out.push(p.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_paths_cover_both_formats() {
        let p = "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n*** Add File: /etc/z\n*** End Patch";
        assert_eq!(patch_paths(p), vec!["src/a.rs", "/etc/z"]);
        let d = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n";
        assert!(patch_paths(d).iter().all(|p| p == "x"));
        assert!(patch_paths("plain text").is_empty());
    }

    #[test]
    fn literal_prefix_of_globs() {
        assert_eq!(literal_prefix("/etc/**/*.conf"), "/etc");
        assert_eq!(literal_prefix("../x/*"), "../x");
        assert_eq!(literal_prefix("*.rs"), ".");
    }
}
