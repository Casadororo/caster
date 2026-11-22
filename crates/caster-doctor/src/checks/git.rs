//! GIT: the hooks path, the hook files, hooks current with `gate.verify`, other hook managers (`GIT004`), the LFS
//! delegates (`GIT005`) and what `push` needs to know the origin is private (`GIT006`).

use super::{Shared, fail, pass, skip, warn};
use crate::site::{self, Site, git_config, git_text};
use caster_contracts::adopt::CheckResult;
use caster_contracts::config::{GateVerify, RequirePrivate};
use caster_io::gatelog::verify_digest;
use caster_io::ledger::{Filter, Ledger};
use caster_op::{Ctx, same_path};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

/// The hooks `caster gate install` writes.
const HOOKS: &[&str] = &["pre-commit", "pre-push"];

/// The LFS delegates a repository on Git LFS needs (architecture §16).
const LFS_HOOKS: &[&str] = &["pre-push", "post-checkout", "post-commit", "post-merge"];

/// How long a forge answer about privacy stays valid (architecture §8.3).
const PRIVATE_TTL_HOURS: i64 = 24;

/// `a/b/` and `a\b` compare as `a/b`.
fn norm(p: &str) -> String {
    let s = p.trim().replace('\\', "/");
    let s = s.strip_prefix("./").unwrap_or(&s);
    s.trim_end_matches('/').to_string()
}

/// GIT001: `core.hooksPath` is the configured hooks dir, written relative so every checkout resolves it.
pub(crate) fn hooks_path(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    let want = site.cfg.git.hooks_path.trim().to_string();
    let fix = format!("git config core.hooksPath {want}");
    let Some(value) = git_config(ctx, &main, "core.hooksPath") else {
        return fail(
            "core.hooksPath is not set: the caster git hooks do not run",
            vec![format!("expected core.hooksPath = {want}")],
            fix,
        );
    };
    let evidence = vec![format!("core.hooksPath = {value}"), format!("expected {want}")];
    if norm(&value) == norm(&want) {
        return pass(format!("core.hooksPath is {want}"));
    }
    let resolved = site::join_rel(&main, &value);
    let expected = site::join_rel(&main, &want);
    if same_path(&resolved, &expected) {
        if Path::new(value.trim()).is_absolute() {
            return warn(
                "core.hooksPath is an absolute path: a moved checkout or another shell's path form runs no hooks",
                evidence,
                fix,
            );
        }
        return pass(format!("core.hooksPath is {want}"));
    }
    if !resolved.is_dir() {
        return fail(
            "core.hooksPath points at a directory that does not exist here: commits run no hooks at all",
            evidence,
            fix,
        );
    }
    fail(
        "core.hooksPath points at another hooks dir: caster's hooks do not run",
        evidence,
        fix,
    )
}

/// GIT002: the generated hooks exist, start with a shebang, have LF endings and (on unix) are executable.
pub(crate) fn hook_files(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(dir) = site.hooks_dir() else {
        return skip("not inside a git repository");
    };
    let mut problems = Vec::new();
    for name in HOOKS {
        let p = dir.join(name);
        problems.extend(hook_problems(&p, name, sh.machine.windows()));
    }
    if problems.is_empty() {
        return pass(format!("pre-commit and pre-push are in {}", site.cfg.git.hooks_path));
    }
    fail(
        "the caster git hooks are missing or broken",
        problems,
        "caster gate install",
    )
}

fn hook_problems(p: &Path, name: &str, windows: bool) -> Vec<String> {
    let Ok(bytes) = std::fs::read(p) else {
        return vec![format!("{name}: missing ({})", site::shown(p))];
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    if !text.starts_with("#!") {
        out.push(format!("{name}: no #! line"));
    }
    if text.contains("\r\n") {
        out.push(format!("{name}: CRLF line endings, which sh cannot run"));
    }
    if !windows && !site::is_executable(p) {
        out.push(format!("{name}: not executable"));
    }
    out
}

static VERIFY_SHA8: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^caster_verify_sha8=['"]?([0-9a-f]{8})['"]?\s*$"#).expect("the verify digest pattern compiles")
});

/// The digests a pre-commit hook may carry for `verify`: the command, or its steps joined as the hook and the gate
/// join them.
pub(crate) fn verify_digests(v: &GateVerify) -> Vec<String> {
    let steps = v.steps();
    let mut cmds: Vec<String> = Vec::new();
    match steps.len() {
        0 => {}
        1 => cmds.push(steps[0].to_string()),
        _ => {
            cmds.push(steps.join(" && "));
            cmds.push(steps.join("\n"));
        }
    }
    let mut out: Vec<String> = cmds.iter().map(|c| verify_digest(c)).collect();
    out.dedup();
    out
}

/// GIT003: the pre-commit hook runs the current `gate.verify` (its baked digest matches).
pub(crate) fn hooks_current(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(dir) = site.hooks_dir() else {
        return skip("not inside a git repository");
    };
    let Ok(text) = std::fs::read_to_string(dir.join("pre-commit")) else {
        return skip("no pre-commit hook (see GIT002)");
    };
    if site.cfg.gate.verify.is_empty() {
        return skip("gate.verify is not set (see CFG001)");
    }
    let Some(baked) = VERIFY_SHA8.captures(&text).map(|c| c[1].to_string()) else {
        return warn(
            "the pre-commit hook was not generated by `caster gate install`",
            vec![format!(
                "{}: no caster_verify_sha8 line",
                site::shown(&dir.join("pre-commit"))
            )],
            "caster gate install",
        );
    };
    let current = verify_digests(&site.cfg.gate.verify);
    if current.contains(&baked) {
        if site.cfg.gate.verify.command().trim() == caster_core::config::BOOTSTRAP_VERIFY {
            return warn(
                "gate.verify is still the bootstrap command: the pre-commit gate passes every commit",
                vec![format!("gate.verify = {}", caster_core::config::BOOTSTRAP_VERIFY)],
                "set gate.verify in caster.toml to the project's build and test command, then caster gate install",
            );
        }
        return pass(format!("the pre-commit hook runs the current gate.verify ({baked})"));
    }
    fail(
        "the pre-commit hook was generated for another gate.verify: commits are verified with an old command",
        vec![
            format!("hook verify digest {baked}"),
            format!("gate.verify digest {}", current.first().cloned().unwrap_or_default()),
        ],
        "caster gate install",
    )
}

/// The hook managers found at the main root, by name, with what each does to the hooks.
fn managers(main: &Path, chained: bool) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if main.join(".husky").is_dir() || package_uses_husky(main) {
        out.push((
            "husky",
            "husky: an install that runs it (npm install) sets core.hooksPath to .husky/_".to_string(),
        ));
    }
    let lefthook = [
        "lefthook.yml",
        "lefthook.yaml",
        ".lefthook.yml",
        ".lefthook.yaml",
        "lefthook.toml",
        "lefthook.json",
    ]
    .into_iter()
    .find(|f| main.join(f).is_file());
    if let Some(f) = lefthook {
        out.push((
            "lefthook",
            format!("lefthook ({f}): `lefthook install` writes its hooks into the core.hooksPath dir, over caster's"),
        ));
    }
    if main.join(".pre-commit-config.yaml").is_file() && !chained {
        out.push((
            "pre-commit",
            "pre-commit (.pre-commit-config.yaml): its hooks are not chained (git.hooks_chain), so they no longer run"
                .to_string(),
        ));
    }
    out
}

/// Whether `package.json` runs or depends on husky.
fn package_uses_husky(main: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(main.join("package.json")) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let script = |k: &str| {
        v.get("scripts")
            .and_then(|s| s.get(k))
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("husky"))
    };
    let dep = |k: &str| v.get(k).and_then(|d| d.get("husky")).is_some();
    script("prepare") || script("postinstall") || dep("devDependencies") || dep("dependencies")
}

/// GIT004: another hook manager that resets `core.hooksPath` or overwrites the hooks.
pub(crate) fn hook_managers(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    let want = site.cfg.git.hooks_path.trim().to_string();
    let fix = format!("git config core.hooksPath {want}");
    if let Some(v) = git_config(ctx, &main, "core.hooksPath")
        && norm(&v).starts_with(".husky")
    {
        return fail(
            "husky has set core.hooksPath: caster's hooks do not run",
            vec![format!("core.hooksPath = {v}"), format!("expected {want}")],
            fix,
        );
    }
    let chained = !site.cfg.git.hooks_chain.is_empty();
    let found = managers(&main, chained);
    if found.is_empty() {
        return pass(if chained {
            format!("previous hooks are chained ({})", site.cfg.git.hooks_chain.join(", "))
        } else {
            "no other hook manager found".to_string()
        });
    }
    let mut evidence: Vec<String> = found.into_iter().map(|(_, what)| what).collect();
    if chained {
        evidence.push(format!("chained: {}", site.cfg.git.hooks_chain.join(", ")));
    }
    warn(
        "another hook manager can take the git hooks over",
        evidence,
        format!("{fix}  (after each install; then caster doctor --check GIT001)"),
    )
}

/// Whether `.gitattributes` routes anything through Git LFS.
fn uses_lfs(main: &Path) -> bool {
    std::fs::read_to_string(main.join(".gitattributes")).is_ok_and(|t| {
        t.lines()
            .map(str::trim)
            .any(|l| !l.starts_with('#') && l.split_whitespace().any(|w| w == "filter=lfs"))
    })
}

/// GIT005: a repository on Git LFS has the LFS delegates in its hooks.
pub(crate) fn lfs_delegates(ctx: &Ctx, _: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let (Some(main), Some(dir)) = (site.main_root.clone(), site.hooks_dir()) else {
        return skip("not inside a git repository");
    };
    if !uses_lfs(&main) {
        return pass("the repository does not use Git LFS");
    }
    let mut missing = Vec::new();
    for hook in LFS_HOOKS {
        match std::fs::read_to_string(dir.join(hook)) {
            Err(_) => missing.push(format!("{hook}: missing")),
            Ok(t) if !t.contains(&format!("git lfs {hook}")) => {
                missing.push(format!("{hook}: does not run git lfs {hook}"))
            }
            Ok(_) => {}
        }
    }
    if missing.is_empty() {
        return pass("the hooks delegate to Git LFS");
    }
    fail(
        "the repository uses Git LFS but the hooks do not delegate to it: pushes skip the LFS objects",
        missing,
        "caster gate install",
    )
}

/// One forge answer in `<ops>/private-origin.json`, as `push` writes it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct OriginEntry {
    private: bool,
    checked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct OriginCache {
    remotes: BTreeMap<String, OriginEntry>,
}

/// When the cached forge answer for `url` says private, if it is fresh.
fn cached_private(ops_dir: &Path, url: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let cache: OriginCache = caster_io::opsfs::read_json(&ops_dir.join("private-origin.json"))?;
    let key = caster_io::fsx::sha256_hex(url.trim().as_bytes());
    let e = cache.remotes.get(&key)?;
    let at = e.checked_at?;
    let age = now.signed_duration_since(at);
    (e.private && age >= Duration::zero() && age < Duration::hours(PRIVATE_TTL_HOURS)).then_some(at)
}

/// `owner/repo` of a GitHub remote URL (https, ssh or scp-like).
pub(crate) fn github_slug(url: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:https?://(?:[^@/]+@)?|ssh://(?:[^@/]+@)?|git://|[^@/:]+@)github\.com[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$")
            .expect("the GitHub URL pattern compiles")
    });
    let c = RE.captures(url.trim())?;
    Some(format!("{}/{}", &c[1], &c[2]))
}

/// GIT006: what `push` needs to know the origin is private (`git.require_private`, architecture §8.3).
pub(crate) fn private_origin(ctx: &Ctx, sh: &Shared) -> CheckResult {
    let site = Site::of(ctx);
    let Some(main) = site.main_root.clone() else {
        return skip("not inside a git repository");
    };
    let remote = site.cfg.git.remote.trim().to_string();
    let mode = site.cfg.git.require_private;
    if mode == RequirePrivate::Off {
        return pass("no privacy check: git.require_private = false (public project)");
    }
    if remote.is_empty() || remote.starts_with('-') {
        return skip("git.remote is not a remote name (see CFG012)");
    }
    let Some(url) = git_text(ctx, &main, &["remote", "get-url", "--push", &remote]).filter(|u| !u.is_empty()) else {
        return warn(
            format!("the remote `{remote}` is not configured: nothing can be pushed"),
            Vec::new(),
            format!("git remote add {remote} <url>"),
        );
    };
    let shown_url = caster_io::gitx::scrub_urls(&url);
    if mode == RequirePrivate::Attest {
        let attested = ctx
            .project
            .as_ref()
            .and_then(|p| Ledger::open(&p.ops_dir).ok())
            .and_then(|l| l.read(&Filter::default()).ok())
            .is_some_and(|events| caster_core::owner::attested_private(&events, &url));
        if attested {
            return pass(format!("the owner attested that {shown_url} is private"));
        }
        return warn(
            format!("push refuses until the owner attests that {shown_url} is private"),
            vec!["git.require_private = \"attest\"".to_string()],
            format!("caster attest-private --remote {remote}"),
        );
    }
    // "verify": through the forge CLI.
    let Some(slug) = github_slug(&url) else {
        return fail(
            "git.require_private = \"verify\" has no built-in check for this remote's forge: push refuses",
            vec![format!("{remote} = {shown_url}")],
            "set git.require_private = \"attest\" in caster.toml, then caster attest-private",
        );
    };
    if let Some(at) = ctx
        .project
        .as_ref()
        .and_then(|p| cached_private(&p.ops_dir, &url, ctx.now()))
    {
        return pass(format!(
            "{slug} was verified private at {}",
            at.format("%Y-%m-%d %H:%M UTC")
        ));
    }
    let windows = sh.machine.windows();
    let Some(gh) = site::which_all(&ctx.env, "gh", windows, false).into_iter().next() else {
        return fail(
            "the GitHub CLI (gh) is not on PATH: push cannot verify that the origin is private",
            vec![format!("{remote} = {shown_url}")],
            "install the GitHub CLI, then gh auth login",
        );
    };
    if !ctx.caps.network {
        return warn(
            "gh is installed, but its login cannot be checked here (no network)",
            vec![format!("gh = {}", site::shown(&gh))],
            "gh auth status",
        );
    }
    match gh_visibility(&gh, &slug) {
        Some(v) if v.eq_ignore_ascii_case("private") || v.eq_ignore_ascii_case("internal") => {
            pass(format!("{slug} is {} on GitHub", v.to_ascii_lowercase()))
        }
        Some(v) => fail(
            format!(
                "{slug} is {} on GitHub: push refuses a non-private origin",
                v.to_ascii_lowercase()
            ),
            vec![format!("{remote} = {shown_url}")],
            "make the repository private, or set git.require_private = false for a public project",
        ),
        None => fail(
            format!("gh could not read {slug}: not logged in, or no access"),
            vec![format!("gh = {}", site::shown(&gh))],
            "gh auth login",
        ),
    }
}

/// `gh repo view <slug> --json visibility`: the visibility word, or `None` when gh fails. Its output is parsed for
/// that one field and never shown.
fn gh_visibility(gh: &Path, slug: &str) -> Option<String> {
    let opts = caster_io::proc::RunOpts {
        cwd: None,
        timeout: Some(std::time::Duration::from_secs(30)),
        env: caster_io::proc::EnvPolicy::Inherit,
        stdin: None,
    };
    let program = gh.to_string_lossy().into_owned();
    let out = caster_io::proc::run(&program, &["repo", "view", slug, "--json", "visibility"], &opts).ok()?;
    if !out.success() {
        return None;
    }
    let v: Value = serde_json::from_str(out.stdout.trim()).ok()?;
    v.get("visibility").and_then(Value::as_str).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_github_slug_reads_every_url_form() {
        for url in [
            "https://github.com/acme/api.git",
            "https://github.com/acme/api",
            "https://user@github.com/acme/api.git",
            "git@github.com:acme/api.git",
            "ssh://git@github.com/acme/api.git",
        ] {
            assert_eq!(github_slug(url).as_deref(), Some("acme/api"), "{url}");
        }
        for url in [
            "https://gitlab.com/acme/api.git",
            "/srv/git/api.git",
            "C:/repos/api.git",
        ] {
            assert_eq!(github_slug(url), None, "{url}");
        }
    }

    #[test]
    fn doctor_verify_digests_cover_the_step_joins() {
        let one = GateVerify::Command("cargo test".into());
        assert_eq!(verify_digests(&one), vec![verify_digest("cargo test")]);
        let steps = GateVerify::Steps(vec!["a".into(), "b".into()]);
        let d = verify_digests(&steps);
        assert!(d.contains(&verify_digest("a && b")));
        assert!(d.contains(&verify_digest("a\nb")));
    }

    #[test]
    fn doctor_hooks_path_norm_ignores_spelling() {
        assert_eq!(norm("./.caster/hooks/"), ".caster/hooks");
        assert_eq!(norm(".caster\\hooks"), ".caster/hooks");
    }
}
