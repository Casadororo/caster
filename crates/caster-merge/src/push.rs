//! `push` (architecture §8.3): the only route to the remote for any agent (R-GIT-01).
//!
//! The push happens only when every check holds, in this order:
//!
//! 1. the caller is not a subagent: no subagent role in `CASTER_ROLE`, and not run from a lane worktree
//!    (`PUSH_REMOTE`);
//! 2. the integration branch is in `git.push_refs` (`PUSH_REMOTE`);
//! 3. the remote exists and its push URL matches `git.remote_url`, when that is set (`PUSH_REMOTE`);
//! 4. the origin is known to be private, by `git.require_private` (`NOT_PRIVATE`);
//! 5. a gate pass exists for the tree of the integration HEAD (`GATE_MISSING`);
//! 6. the push is a fast-forward of the remote branch (`NOT_FAST_FORWARD`).
//!
//! The settings come from the config committed at the integration HEAD, the commit being pushed (§4.3).
//!
//! **Private origin.** `"verify"` asks the forge: `gh repo view <owner>/<repo> --json visibility` for a
//! `github.com` URL (other forges need `"attest"`). A private (or internal) answer is cached in
//! `<ops>/private-origin.json` for 24 hours, keyed by the SHA-256 of the URL, so the file never holds a URL's
//! credentials; a changed URL misses the cache. `"attest"` needs an owner act `attest_private` naming this exact
//! URL. `false` checks nothing.
//!
//! **Gate pass.** The pass must be for HEAD's tree and the digest of a verify command: the one committed at HEAD,
//! or the one at HEAD's first parent, which is the verify `merge finish` gates a merge commit with.

use crate::repo::{Repo, verify_command};
use caster_contracts::flow::{PrivateCheck, PushResult};
use caster_contracts::input::PushInput;
use caster_contracts::ledger::{Event, PushedEvent, Role};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::owner::attested_private;
use caster_io::fsx::{sha256_hex, worktree_root};
use caster_io::gatelog;
use caster_io::gitx::scrub_urls;
use caster_io::opsfs;
use caster_io::proc::{self, EnvPolicy, RunOpts};
use caster_io::text::one_line;
use caster_op::{Ctx, same_path};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The private-origin cache's file name in the ops dir.
pub const PRIVATE_ORIGIN_FILE: &str = "private-origin.json";

/// How long a forge answer stays valid.
pub const PRIVATE_TTL_HOURS: i64 = 24;

/// `<ops>/private-origin.json`: forge answers keyed by the SHA-256 of the remote URL.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PrivateOriginCache {
    pub v: u32,
    pub remotes: BTreeMap<String, PrivateOriginEntry>,
}

/// One forge answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PrivateOriginEntry {
    /// The URL without credentials, for people reading the file.
    pub url: String,
    pub private: bool,
    /// The forge's word, for example `PRIVATE`.
    pub visibility: String,
    /// `gh`.
    pub via: String,
    pub checked_at: DateTime<Utc>,
}

/// `<ops>/private-origin.json`.
pub fn private_origin_path(ops_dir: &Path) -> PathBuf {
    ops_dir.join(PRIVATE_ORIGIN_FILE)
}

/// The cache key of a remote URL.
pub fn url_key(url: &str) -> String {
    sha256_hex(url.trim().as_bytes())
}

/// A fresh, private answer for this URL, if the cache holds one.
pub fn cached_private(ops_dir: &Path, url: &str, now: DateTime<Utc>) -> Option<PrivateOriginEntry> {
    let cache: PrivateOriginCache = opsfs::read_json(&private_origin_path(ops_dir))?;
    let e = cache.remotes.get(&url_key(url))?;
    let age = now.signed_duration_since(e.checked_at);
    (e.private && age >= Duration::zero() && age < Duration::hours(PRIVATE_TTL_HOURS)).then(|| e.clone())
}

/// Stores a forge answer for this URL.
pub fn store_private(ops_dir: &Path, url: &str, entry: PrivateOriginEntry) -> Result<(), CasterError> {
    let _lock = opsfs::lock(ops_dir)?;
    let path = private_origin_path(ops_dir);
    let mut cache: PrivateOriginCache = opsfs::read_json(&path).unwrap_or_default();
    cache.v = 1;
    cache.remotes.insert(url_key(url), entry);
    opsfs::write_json(&path, &cache)
}

/// The `owner/repo` of a `github.com` URL (`https://`, `ssh://` or `git@github.com:`), with any credentials and a
/// final `.git` dropped; `None` for any other URL.
pub fn github_repo(url: &str) -> Option<String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("ssh://")) {
        let start = u.len() - r.len();
        let after = &u[start..];
        let (authority, path) = after.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        let host = host.split(':').next()?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path.to_string()
    } else {
        let r = lower.strip_prefix("git@github.com:")?;
        u[u.len() - r.len()..].to_string()
    };
    let path = rest.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (parts.next().is_none() && ok(owner) && ok(repo)).then(|| format!("{owner}/{repo}"))
}

/// The visibility in `gh repo view --json visibility` output, upper-cased.
pub fn parse_visibility(stdout: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    v.get("visibility")?
        .as_str()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
}

/// Whether a forge visibility keeps the code from the public.
pub fn visibility_is_private(visibility: &str) -> bool {
    matches!(visibility, "PRIVATE" | "INTERNAL")
}

fn push_remote(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::PushRemote, msg)
}

fn not_private(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::NotPrivate, msg)
}

/// Refuses a subagent caller: a subagent role in `CASTER_ROLE`, or a working directory in a linked worktree that
/// is not the integration worktree (a lane's).
fn refuse_subagent(repo: &Repo, ctx: &Ctx) -> Result<(), CasterError> {
    let refused = match ctx.env.role_hint {
        Some(Role::Orchestrator | Role::Owner | Role::Interactive) => None,
        Some(role) => Some(role.as_str().to_string()),
        // A name that is no known role (`executor`, a typo) fails closed; an absent or blank variable passes.
        None => ctx
            .env
            .get("CASTER_ROLE")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string),
    };
    if let Some(role) = refused {
        return Err(push_remote(format!(
            "the {role} role does not push; the orchestrator runs caster push"
        )));
    }
    if let Some(top) = worktree_root(&ctx.cwd)
        && top.join(".git").is_file()
        && !same_path(&top, repo.main_root())
        && !same_path(&top, &repo.dir)
    {
        return Err(push_remote(format!(
            "caster push does not run from the linked worktree {}; the orchestrator runs it from the main checkout",
            top.display()
        )));
    }
    Ok(())
}

/// How the origin is known to be private, or the refusal.
fn private_check(
    repo: &Repo,
    ctx: &Ctx,
    mode: caster_contracts::config::RequirePrivate,
    remote: &str,
    url: &str,
) -> Result<PrivateCheck, CasterError> {
    use caster_contracts::config::RequirePrivate;
    let mut pc = PrivateCheck::default();
    match mode {
        RequirePrivate::Off => {
            pc.mode = "off".into();
            pc.via = "off".into();
            Ok(pc)
        }
        RequirePrivate::Attest => {
            pc.mode = "attest".into();
            if attested_private(&repo.owner_acts()?, url) {
                pc.private = true;
                pc.via = "owner act".into();
                return Ok(pc);
            }
            Err(not_private(format!(
                "no attest_private owner act names the current URL of {remote}; the owner attests it"
            ))
            .with_run(&format!("caster attest-private --remote {remote}")))
        }
        _ => {
            pc.mode = "verify".into();
            let now = ctx.now();
            if let Some(e) = cached_private(repo.ops_dir(), url, now) {
                pc.private = true;
                pc.via = "cache".into();
                pc.checked_at = Some(e.checked_at);
                return Ok(pc);
            }
            let Some(slug) = github_repo(url) else {
                return Err(not_private(format!(
                    "{} is not a github.com URL, so its privacy cannot be verified; set git.require_private = \
                     \"attest\" and have the owner attest it",
                    one_line(&scrub_urls(url), 120)
                )));
            };
            let entry = forge_verdict(&slug, url, gh_visibility(&slug)?, now)?;
            pc.private = true;
            pc.via = entry.via.clone();
            pc.checked_at = Some(entry.checked_at);
            if !ctx.plan_only() {
                store_private(repo.ops_dir(), url, entry)?;
            }
            Ok(pc)
        }
    }
}

/// The cache entry a forge's answer for `slug` becomes, or `NOT_PRIVATE` for a visibility that is not private.
/// The entry keeps the URL without its credentials.
pub fn forge_verdict(
    slug: &str,
    url: &str,
    visibility: String,
    now: DateTime<Utc>,
) -> Result<PrivateOriginEntry, CasterError> {
    if !visibility_is_private(&visibility) {
        return Err(not_private(format!(
            "{slug} is {} on GitHub; caster pushes only to a private origin",
            visibility.to_ascii_lowercase()
        )));
    }
    Ok(PrivateOriginEntry {
        url: scrub_urls(url),
        private: true,
        visibility,
        via: "gh".into(),
        checked_at: now,
    })
}

/// `gh repo view <slug> --json visibility`; a missing or unauthenticated `gh` refuses the push.
fn gh_visibility(slug: &str) -> Result<String, CasterError> {
    let opts = RunOpts {
        cwd: None,
        timeout: Some(std::time::Duration::from_secs(60)),
        env: EnvPolicy::Inherit,
        stdin: None,
    };
    let out = proc::run("gh", &["repo", "view", slug, "--json", "visibility"], &opts)
        .map_err(|_| not_private("gh is not installed, so the origin's privacy cannot be verified (doctor GIT006)"))?;
    if !out.success() {
        return Err(not_private(format!(
            "gh could not read {slug} (not authenticated, or no access), so its privacy is not verified (doctor GIT006)"
        )));
    }
    parse_visibility(&out.stdout).ok_or_else(|| not_private(format!("gh gave no visibility for {slug}")))
}

/// The remote's tip of `branch`, from `git ls-remote`; `None` when the remote has no such branch.
fn remote_tip(repo: &Repo, remote: &str, branch: &str) -> Result<Option<String>, CasterError> {
    let full = format!("refs/heads/{branch}");
    let out = repo.git_text(&["ls-remote", "--heads", remote, &full])?;
    Ok(out.lines().find_map(|l| {
        let (sha, name) = l.split_once('\t')?;
        (name.trim() == full).then(|| sha.trim().to_string())
    }))
}

/// The verify digests a pass for HEAD's tree may carry: HEAD's config and its first parent's.
fn verify_digests(repo: &Repo, head: &str) -> Vec<String> {
    let mut out = Vec::new();
    for rev in [head.to_string(), format!("{head}^")] {
        let Ok(sha) = repo.git.rev_parse(&rev) else {
            continue;
        };
        if let Ok(cfg) = repo.trusted_at(&sha) {
            let v = verify_command(&cfg.gate.verify);
            if !v.trim().is_empty() {
                let d = gatelog::verify_digest(&v);
                if !out.contains(&d) {
                    out.push(d);
                }
            }
        }
    }
    out
}

/// `push [--plan]`.
pub fn push(ctx: &Ctx, _input: PushInput) -> Result<PushResult, CasterError> {
    let repo = Repo::open(ctx)?;
    refuse_subagent(&repo, ctx)?;
    let branch = repo.branch().to_string();
    let head = repo.integration_head()?;
    let cfg = repo.trusted_at(&head)?;
    let remote = cfg.git.remote.trim().to_string();

    // The branch is the integration branch, and caster may push it.
    let refs_ok = cfg.git.push_refs.iter().any(|p| {
        globset::Glob::new(p.trim())
            .map(|g| g.compile_matcher().is_match(&branch))
            .unwrap_or(false)
    });
    if !refs_ok {
        return Err(push_remote(format!("{branch} is not in git.push_refs")));
    }

    // The remote, and its URL.
    let url = repo
        .git
        .remote_url(&remote, true)
        .map_err(|_| push_remote(format!("there is no remote {remote}")))?;
    let pattern = cfg.git.remote_url.trim();
    if !pattern.is_empty() {
        let re = Regex::new(pattern)
            .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, "git.remote_url is not a valid regex"))?;
        if !re.is_match(&url) {
            return Err(push_remote(format!(
                "the URL of {remote} does not match git.remote_url; caster pushes only there"
            )));
        }
    }

    // The origin is private.
    let private = private_check(&repo, ctx, cfg.git.require_private, &remote, &url)?;

    // A gate pass for HEAD's tree.
    let tree = repo
        .git_text(&["rev-parse", "--verify", &format!("{head}^{{tree}}")])?
        .trim()
        .to_string();
    let common = repo.git.common_dir()?;
    if !verify_digests(&repo, &head)
        .iter()
        .any(|d| gatelog::find_pass(&common, &tree, d).is_some())
    {
        return Err(CasterError::new(
            ErrorCode::GateMissing,
            format!(
                "no gate pass for the tree of {} ({})",
                branch,
                &head[..7.min(head.len())]
            ),
        )
        .with_run("caster gate run --full"));
    }

    // A fast-forward of the remote branch.
    let from = remote_tip(&repo, &remote, &branch)?;
    let fast_forward = match &from {
        None => true,
        Some(tip) => repo.git.rev_parse(tip).is_ok() && repo.git.is_ancestor(tip, &head)?,
    };
    if !fast_forward {
        return Err(CasterError::new(
            ErrorCode::NotFastForward,
            format!("{remote}/{branch} has commits that {branch} does not; caster never forces a push"),
        ));
    }

    let mut out = PushResult::default();
    out.remote = remote.clone();
    out.branch = branch.clone();
    out.from = from.clone().unwrap_or_default();
    out.to = head.clone();
    out.fast_forward = true;
    out.private = private;
    if ctx.plan_only() || from.as_deref() == Some(head.as_str()) {
        return Ok(out);
    }
    let outcome = repo.git.push(&remote, &branch)?;
    out.pushed = true;
    if let Some(old) = &outcome.old {
        out.from = old.clone();
    }
    out.to = outcome.new;
    let mut ev = PushedEvent::default();
    ev.remote = remote;
    ev.branch = branch;
    ev.from = out.from.clone();
    ev.to = out.to.clone();
    repo.record("push", Event::Pushed(ev))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_github_repo_reads_the_url_forms() {
        for url in [
            "https://github.com/acme/api.git",
            "https://user:tok@github.com/acme/api",
            "https://GitHub.com/acme/api/",
            "git@github.com:acme/api.git",
            "ssh://git@github.com/acme/api.git",
            "ssh://git@github.com:22/acme/api",
        ] {
            assert_eq!(github_repo(url).as_deref(), Some("acme/api"), "{url}");
        }
        for url in [
            "https://gitlab.com/acme/api.git",
            "https://github.com.evil.example/acme/api",
            "https://github.com/acme",
            "https://github.com/acme/api/tree/main",
            "/srv/git/api.git",
            "file:///srv/git/api.git",
            "git@gitlab.com:acme/api.git",
        ] {
            assert_eq!(github_repo(url), None, "{url}");
        }
    }

    #[test]
    fn merge_visibility_parse_and_privacy() {
        assert_eq!(
            parse_visibility("{\"visibility\":\"PRIVATE\"}\n").as_deref(),
            Some("PRIVATE")
        );
        assert_eq!(
            parse_visibility("{\"visibility\":\"internal\"}").as_deref(),
            Some("INTERNAL")
        );
        assert_eq!(parse_visibility("not json"), None);
        assert!(visibility_is_private("PRIVATE"));
        assert!(visibility_is_private("INTERNAL"));
        assert!(!visibility_is_private("PUBLIC"));
    }

    #[test]
    fn merge_private_origin_cache_is_keyed_by_url_and_expires() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let now = caster_op::fakes::epoch();
        let url = "https://user:secret-token@github.com/acme/api.git";
        let e = PrivateOriginEntry {
            url: scrub_urls(url),
            private: true,
            visibility: "PRIVATE".into(),
            via: "gh".into(),
            checked_at: now,
        };
        store_private(ops, url, e).unwrap();
        let text = std::fs::read_to_string(private_origin_path(ops)).unwrap();
        assert!(!text.contains("secret-token"), "the cache holds a credential: {text}");
        assert!(cached_private(ops, url, now + Duration::hours(23)).is_some());
        assert!(cached_private(ops, url, now + Duration::hours(24)).is_none());
        assert!(cached_private(ops, url, now - Duration::hours(1)).is_none());
        assert!(cached_private(ops, "https://github.com/acme/other.git", now).is_none());
    }

    #[test]
    fn merge_forge_verdict_becomes_a_cache_entry_or_refuses() {
        let tmp = tempfile::tempdir().unwrap();
        let ops = tmp.path();
        let now = caster_op::fakes::epoch();
        let url = "https://user:secret-token@github.com/acme/api.git";
        let slug = github_repo(url).unwrap();
        let e = forge_verdict(&slug, url, "PUBLIC".into(), now).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotPrivate);
        assert!(e.message.contains("acme/api is public"), "{}", e.message);
        for visibility in ["PRIVATE", "INTERNAL"] {
            let entry = forge_verdict(&slug, url, visibility.into(), now).unwrap();
            assert_eq!(
                (
                    entry.private,
                    entry.via.as_str(),
                    entry.visibility.as_str(),
                    entry.checked_at
                ),
                (true, "gh", visibility, now)
            );
            assert!(!entry.url.contains("secret-token"), "{}", entry.url);
            store_private(ops, url, entry.clone()).unwrap();
            assert_eq!(cached_private(ops, url, now + Duration::hours(1)), Some(entry));
        }
    }
}
