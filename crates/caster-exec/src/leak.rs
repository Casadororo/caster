//! The leak lint over everything an executor can see (architecture §12.4): the brief, `guard-policy.json`, the
//! vendor block, the files `executor install` writes, and the clone's visible tree (doctor `EXE003`).
//!
//! The terms are `caster_formats::leak`'s static ones plus the primary's paths (the ops root and dir, the agent
//! home, the user config dir, the primary repository) and the project's `forbidden_terms`. The executor's own
//! paths (its clone and home) are masked before the scan: a clone at `C:/src/acme-exec` beside a primary at
//! `C:/src/acme` would otherwise match the primary's path as a prefix.

use crate::ExecEnv;
use caster_contracts::flow::LintFinding;
use caster_op::Ctx;
use std::path::Path;

/// The extra leak terms of a context: the primary's paths and the executor's forbidden terms.
pub(crate) fn extras(ctx: &Ctx, env: &ExecEnv) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        let s = s.trim().to_string();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    add(path_text(&caster_core::config::ops_root(&ctx.user)));
    if let Some(p) = &ctx.project {
        add(path_text(&p.ops_dir));
        add(path_text(&p.main_root));
        add(path_text(&p.root));
    }
    if let Some(h) = &ctx.claude_home {
        add(path_text(h));
    }
    let user_file = ctx.user_file.clone().or_else(caster_core::config::user_config_path);
    if let Some(dir) = user_file.as_deref().and_then(Path::parent) {
        add(path_text(dir));
    }
    for t in &env.project.forbidden_terms {
        add(t.clone());
    }
    out
}

/// The executor's own paths, masked before a scan (longest first, so a nested one does not split a longer one).
fn allowed(env: &ExecEnv) -> Vec<String> {
    let mut v: Vec<String> = [&env.clone, &env.home]
        .iter()
        .filter(|p| !p.as_os_str().is_empty())
        .flat_map(|p| {
            let n = normalize(&path_text(p));
            let twin = msys_twin(&n);
            std::iter::once(n).chain(twin)
        })
        .filter(|s| s.len() > 1)
        .collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    v.dedup();
    v
}

/// The leak findings of one text an executor will see, with `what` (a file name) prefixed to each message.
pub(crate) fn scan(ctx: &Ctx, env: &ExecEnv, what: &str, text: &str) -> Vec<LintFinding> {
    scan_with(&extras(ctx, env), &allowed(env), what, text)
}

fn scan_with(extras: &[String], allowed: &[String], what: &str, text: &str) -> Vec<LintFinding> {
    let mut masked = String::with_capacity(text.len());
    for line in text.split('\n') {
        let mut l = normalize(line);
        for a in allowed {
            l = l.replace(a.as_str(), "<executor>");
        }
        masked.push_str(&l);
        masked.push('\n');
    }
    caster_formats::leak::scan(&masked, extras)
        .into_iter()
        .map(|f| {
            let message = if what.is_empty() {
                f.message
            } else {
                format!("{what}: {}", f.message)
            };
            LintFinding::new(f.rule, message, f.line)
        })
        .collect()
}

/// Lowercase, backslashes as slashes, runs of slashes collapsed: the leak lint's own normalisation, so the
/// masked text and the terms compare alike.
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_slash = false;
    for c in s.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' {
            if last_slash {
                continue;
            }
            last_slash = true;
        } else {
            last_slash = false;
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// The other spelling of a Windows drive path: `c:/x` and `/c/x`.
fn msys_twin(p: &str) -> Option<String> {
    let b = p.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        return Some(format!("/{}{}", char::from(b[0]), &p[2..]));
    }
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
        return Some(format!("{}:{}", char::from(b[1]), &p[2..]));
    }
    None
}

fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Whether `path` is a regular file (not a link) that really lies inside `dir`, links in its parents resolved.
/// The executor controls its clone's tree, so caster reads nothing there that leads elsewhere.
pub(crate) fn plain_file_inside(path: &Path, dir: &Path) -> Option<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.is_file() && caster_op::is_within(path, dir)).then_some(meta)
}

/// The leak findings of the clone's visible tree: every tracked file present on disk (the sparse checkout hides
/// the rest), read as text up to 1 MiB; binary files, and links or anything else that leads out of the clone,
/// are skipped.
pub(crate) fn scan_tree(ctx: &Ctx, env: &ExecEnv) -> Result<Vec<LintFinding>, caster_contracts::CasterError> {
    const MAX: u64 = 1024 * 1024;
    let listed = crate::git::git(ctx, &env.clone, &["ls-files", "-z"])?;
    let extras = extras(ctx, env);
    let allowed = allowed(env);
    let mut out = Vec::new();
    for rel in listed.split('\0').filter(|p| !p.is_empty()) {
        let path = env.clone.join(rel);
        let Some(meta) = plain_file_inside(&path, &env.clone) else {
            continue;
        };
        if meta.len() > MAX {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        out.extend(scan_with(&extras, &allowed, rel, &text));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn env(clone: &str, home: &str) -> ExecEnv {
        ExecEnv {
            clone: PathBuf::from(clone),
            home: PathBuf::from(home),
            ..ExecEnv::default()
        }
    }

    #[test]
    fn leak_masks_the_executor_paths_only() {
        let e = env("/src/acme-exec", "/homes/exec");
        let extras = vec!["/src/acme".to_string()];
        let allowed = allowed(&e);
        // The clone's own path is not the primary's, even though it starts like it.
        assert!(scan_with(&extras, &allowed, "f", "clone: /src/acme-exec/x").is_empty());
        assert!(scan_with(&extras, &allowed, "f", r#"{"clone":"\\src\\acme-exec"}"#).is_empty());
        // The primary's path itself is found, with the file named.
        let f = scan_with(&extras, &allowed, "guard-policy.json", "a\nread /src/acme/docs");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line, Some(2));
        assert!(f[0].message.starts_with("guard-policy.json: "), "{}", f[0].message);
        // The static terms still apply.
        assert_eq!(scan_with(&[], &allowed, "", "ask the Orchestrator").len(), 1);
    }

    #[test]
    fn leak_masks_drive_paths_in_both_spellings() {
        let e = env(r"C:\work\acme-exec", r"D:\homes\exec");
        let extras = vec![r"C:\work\acme".to_string()];
        let allowed = allowed(&e);
        assert!(scan_with(&extras, &allowed, "", "/c/work/acme-exec/src").is_empty());
        assert_eq!(scan_with(&extras, &allowed, "", "/c/work/acme/src").len(), 1);
    }

    #[test]
    fn leak_reads_only_plain_files_inside_the_clone() {
        let tmp = tempfile::tempdir().unwrap();
        let clone = tmp.path().join("clone");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(clone.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(clone.join("src").join("a.txt"), "a").unwrap();
        std::fs::write(outside.join("secret.txt"), "s").unwrap();
        assert!(plain_file_inside(&clone.join("src").join("a.txt"), &clone).is_some());
        assert!(plain_file_inside(&clone.join("src"), &clone).is_none(), "a directory");
        assert!(plain_file_inside(&clone.join("missing"), &clone).is_none());
        assert!(plain_file_inside(&outside.join("secret.txt"), &clone).is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.txt"), clone.join("link.txt")).unwrap();
            std::os::unix::fs::symlink(&outside, clone.join("dir")).unwrap();
            assert!(plain_file_inside(&clone.join("link.txt"), &clone).is_none(), "a link");
            assert!(
                plain_file_inside(&clone.join("dir").join("secret.txt"), &clone).is_none(),
                "a linked dir"
            );
        }
    }
}
