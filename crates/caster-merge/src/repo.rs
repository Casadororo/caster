//! The repository the review, merge and push ops work in: the main root, the integration worktree, the git
//! environment of the context, the trusted config at the integration branch's head (architecture §4.3) and the
//! project's ledger.
//!
//! **Git environment.** Every git call here runs with the git-relevant variables of `ctx.env`: each `GIT_*`
//! variable, `HOME` and `XDG_CONFIG_HOME` the context captured is passed to the child, and each variable of
//! [`GIT_REDIRECTS`] it did not capture is removed. In production `ctx.env` is the process environment, so this
//! changes nothing; a test builds `ctx.env` from `caster_op::fakes::git_test_env`, so every git call of an op runs
//! under the hermetic environment of architecture §17.

use caster_contracts::config::{GateVerify, ProjectConfig};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::{Event, LedgerLine, Role, Source};
use caster_contracts::report::LaneReport;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{Project, Trusted};
use caster_core::conventions::Conventions;
use caster_core::ids::IdGrammar;
use caster_io::gitx::{Git, GitEnv, scrub_urls};
use caster_io::ledger::{Filter, Ledger};
use caster_io::opsfs::OpsLock;
use caster_io::proc::{self, EnvPolicy, Output, RunOpts};
use caster_io::receipts::{KillTables, Receipts};
use caster_io::text::one_line;
use caster_op::{ConfigSource, Ctx, ProjectHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The variables that would point git at another repository, inject config or fix an identity. A context that
/// did not capture one of them runs git without it (module docs).
pub const GIT_REDIRECTS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_ATTR_NOSYSTEM",
    "GIT_TEMPLATE_DIR",
    "GIT_QUARANTINE_PATH",
    "GIT_REFLOG_ACTION",
    "GIT_EDITOR",
    "GIT_SEQUENCE_EDITOR",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
    "XDG_CONFIG_HOME",
];

/// How long one plain git call may take before it is killed.
const GIT_TIMEOUT: Duration = Duration::from_secs(300);

/// The git variables of a context: the ones to set and the ones to remove (module docs).
pub(crate) fn git_overlay(ctx: &Ctx) -> (Vec<(String, String)>, Vec<String>) {
    let mut set: Vec<(String, String)> = ctx
        .env
        .vars
        .iter()
        .filter(|(k, _)| {
            let up = k.to_ascii_uppercase();
            up.starts_with("GIT_") || up == "HOME" || up == "XDG_CONFIG_HOME"
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // Replace refs never stand in for an object: a `git replace` of a reviewed commit would make every diff, merge
    // and ancestry check read another commit in its place.
    set.retain(|(k, _)| !k.eq_ignore_ascii_case(NO_REPLACE.0));
    set.push((NO_REPLACE.0.to_string(), NO_REPLACE.1.to_string()));
    let remove = GIT_REDIRECTS
        .iter()
        .filter(|k| ctx.env.get(k).is_none())
        .map(|k| (*k).to_string())
        .collect();
    (set, remove)
}

/// The variable, set on every git child, that keeps replace refs (`refs/replace/`) from standing in for objects.
pub(crate) const NO_REPLACE: (&str, &str) = ("GIT_NO_REPLACE_OBJECTS", "1");

/// The [`GitEnv`] of a context.
pub(crate) fn git_env(ctx: &Ctx) -> GitEnv {
    let (set, remove) = git_overlay(ctx);
    GitEnv::new(set, remove)
}

/// The process environment for a child that may run git (`merge.regen`): the context's git variables.
pub(crate) fn child_env(ctx: &Ctx) -> EnvPolicy {
    let (set, remove) = git_overlay(ctx);
    EnvPolicy::Overlay { set, remove }
}

/// The command string of `gate.verify`: the command itself, or the steps joined with ` && `, so the gate stops
/// at the first failing step. Its digest keys `gate.log` (architecture §6.6).
pub fn verify_command(v: &GateVerify) -> String {
    v.command()
}

/// The role a ledger line written by this invocation names: `CASTER_ROLE`'s hint, else `interactive`.
pub(crate) fn caller_role(ctx: &Ctx) -> Role {
    ctx.env.role_hint.unwrap_or(Role::Interactive)
}

/// A `USAGE` error for an empty or malformed argument.
pub(crate) fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// The integration worktree of a config: `git.integration_worktree` (absolute, or relative to the main root), or
/// the main root when it is empty.
pub(crate) fn integration_dir(cfg: &ProjectConfig, main_root: &Path) -> PathBuf {
    let iw = cfg.git.integration_worktree.trim();
    if iw.is_empty() {
        main_root.to_path_buf()
    } else if Path::new(iw).is_absolute() {
        PathBuf::from(iw)
    } else {
        main_root.join(iw)
    }
}

/// The repository an op works in.
pub(crate) struct Repo<'a> {
    pub ctx: &'a Ctx,
    pub project: &'a ProjectHandle,
    /// The location config: the main root's trusted copy (§4.3), never a lane worktree's.
    pub cfg: ProjectConfig,
    /// The integration worktree.
    pub dir: PathBuf,
    /// Git at the integration worktree, under the context's git environment.
    pub git: Git,
    pub conv: Conventions,
}

impl<'a> Repo<'a> {
    /// The project of the context, its location config and its integration worktree.
    ///
    /// A context discovered inside a lane worktree carries that worktree's own `caster.toml`, which the lane may
    /// have edited; the location (integration branch and worktree, remote, hooks path) then comes from the main
    /// root's trusted config instead (§4.3).
    pub fn open(ctx: &'a Ctx) -> Result<Self, CasterError> {
        let project = ctx.project()?;
        let cfg = match project.config_source {
            ConfigSource::Worktree => match Project::discover_trusted(&project.main_root)? {
                Trusted::Project(p) => p.cfg,
                Trusted::KnownInvalid { error, .. } => return Err(error),
                _ => project.config.clone(),
            },
            _ => project.config.clone(),
        };
        let conv = Conventions::from_project(&cfg)?;
        let dir = integration_dir(&cfg, &project.main_root);
        let git = Git::open_with(&dir, git_env(ctx))
            .map_err(|e| {
                CasterError::new(
                    e.code,
                    format!("the integration worktree {}: {}", dir.display(), e.message),
                )
            })?
            .with_timeout(GIT_TIMEOUT);
        Ok(Self {
            ctx,
            project,
            cfg,
            dir,
            git,
            conv,
        })
    }

    pub fn grammar(&self) -> &IdGrammar {
        self.conv.grammar()
    }

    /// The integration branch.
    pub fn branch(&self) -> &str {
        &self.cfg.git.integration_branch
    }

    pub fn ops_dir(&self) -> &Path {
        &self.project.ops_dir
    }

    pub fn main_root(&self) -> &Path {
        &self.project.main_root
    }

    /// A slice ID argument parsed with the project's grammar; `USAGE` when it is empty or is not an ID.
    pub fn slice(&self, raw: &str) -> Result<SliceId, CasterError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(usage("give the slice ID"));
        }
        self.grammar().parse(raw).ok_or_else(|| {
            usage(format!(
                "{} is not a slice ID of this project ([ids])",
                one_line(raw, 60)
            ))
        })
    }

    /// The review file key of a slice (`ids.review_key`).
    pub fn review_key(&self, id: &SliceId) -> String {
        self.grammar().review_key(id)
    }

    /// The full SHA of the integration branch's head; `NOT_FOUND`, naming the branch and the fix, when the
    /// branch does not exist.
    pub fn integration_head(&self) -> Result<String, CasterError> {
        self.git
            .rev_parse(&format!("refs/heads/{}", self.branch()))
            .map_err(|_| {
                CasterError::new(
                    ErrorCode::NotFound,
                    format!(
                        "the integration branch {} does not exist (git.integration_branch in caster.toml)",
                        self.branch()
                    ),
                )
                .with_run(&format!("git branch {} <commit>", self.branch()))
            })
    }

    /// Refuses unless the integration worktree has the integration branch checked out.
    pub fn require_on_integration(&self) -> Result<(), CasterError> {
        let current = self.git.current_branch()?;
        if current.as_deref() == Some(self.branch()) {
            return Ok(());
        }
        Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "the integration worktree {} is on {}, not {}",
                self.dir.display(),
                current.as_deref().unwrap_or("a detached HEAD"),
                self.branch()
            ),
        )
        .with_run(&format!("git -C {} switch {}", self.dir.display(), self.branch())))
    }

    /// The config committed at `sha` on the integration branch (`git show <sha>:caster.toml`), the config that
    /// enforcement reads (§4.3): a lane's edited copy never reaches it.
    pub fn trusted_at(&self, sha: &str) -> Result<ProjectConfig, CasterError> {
        let env = git_env(self.ctx);
        Ok(Project::load_from_git_with(self.main_root(), sha, &|c| env.apply(c))?.cfg)
    }

    /// The plan entry of a slice (`paths.plan` in the integration worktree), when it is planned there.
    pub fn planned(&self, id: &SliceId) -> Option<caster_contracts::flow::PlannedSlice> {
        let text = std::fs::read_to_string(self.dir.join(self.cfg.paths.plan.trim())).ok()?;
        caster_formats::plan::parse(&text)
            .ok()?
            .slice
            .into_iter()
            .find(|s| s.id == id.raw)
    }

    /// The lenses a slice is reviewed with (docs/design/specialists.md §3.5, §5.3): under `trusted` (the config the
    /// merge's proof gate reads, committed at the integration head), its specialist's `lenses` (`specialist_of`), the
    /// Head's, those of each specialist of `affected` (whose items its diff affects), then its plan entry's
    /// (`[[slice]] lenses`), each once (case ignored), in that order; `[review] lenses` when all of them are empty. A
    /// plan entry adds lenses and never takes one away; a project without specialists reviews a slice with its plan
    /// entry's lenses, else `[review] lenses`, as before.
    pub fn lenses(&self, trusted: &ProjectConfig, id: &SliceId, affected: &[String]) -> Vec<String> {
        let section = |s: &str| trusted.specialists.get(s).map(|s| s.lenses.clone()).unwrap_or_default();
        let mut out: Vec<String> = Vec::new();
        let mut add = |lenses: Vec<String>| {
            for l in lenses.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
                if !out.iter().any(|o| o.eq_ignore_ascii_case(l)) {
                    out.push(l.to_string());
                }
            }
        };
        if let Some(own) = caster_core::config::specialist_of(trusted, &id.raw) {
            add(section(own));
        }
        add(section(caster_core::owner::HEAD));
        for s in affected {
            add(section(s));
        }
        add(self.planned(id).map(|s| s.lenses).unwrap_or_default());
        if out.is_empty() {
            out = self.cfg.review.lenses.clone();
        }
        out
    }

    /// The brief's path for a slice, repository-relative.
    pub fn brief_path(&self, id: &SliceId) -> String {
        format!("{}/{}.md", self.cfg.paths.briefs.trim_end_matches('/'), id.raw)
    }

    /// Runs git in the integration worktree with the fixed options of every call (`--no-optional-locks`,
    /// `core.quotePath=false`, `LC_ALL=C`, no terminal prompt) and the context's git environment. A nonzero exit
    /// is not an error here; a git that cannot start is `GIT_FAILED`.
    pub fn git_raw(&self, args: &[&str]) -> Result<Output, CasterError> {
        self.git_run(args, None)
    }

    /// The object name git gives `bytes` as a blob, as they are (`git hash-object --no-filters --stdin`, nothing
    /// written).
    pub fn blob_name(&self, bytes: &[u8]) -> Result<String, CasterError> {
        let out = self.git_run(&["hash-object", "--no-filters", "--stdin"], Some(bytes.to_vec()))?;
        let name = out.stdout.trim();
        if !out.success() || name.is_empty() || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CasterError::new(ErrorCode::GitFailed, "git hash-object failed"));
        }
        Ok(name.to_ascii_lowercase())
    }

    /// [`Repo::git_raw`] with `stdin` written to git's input.
    fn git_run(&self, args: &[&str], stdin: Option<Vec<u8>>) -> Result<Output, CasterError> {
        let mut full: Vec<&str> = vec!["--no-optional-locks", "-c", "core.quotePath=false"];
        full.extend_from_slice(args);
        let (mut set, remove) = git_overlay(self.ctx);
        set.retain(|(k, _)| !k.eq_ignore_ascii_case("LC_ALL") && !k.eq_ignore_ascii_case("GIT_TERMINAL_PROMPT"));
        set.push(("LC_ALL".into(), "C".into()));
        set.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        let opts = RunOpts {
            cwd: Some(self.dir.clone()),
            timeout: Some(GIT_TIMEOUT),
            env: EnvPolicy::Overlay { set, remove },
            stdin,
        };
        proc::run("git", &full, &opts).map_err(|e| CasterError::new(ErrorCode::GitFailed, e.message))
    }

    /// Stdout of a git call that must succeed.
    pub fn git_text(&self, args: &[&str]) -> Result<String, CasterError> {
        let out = self.git_raw(args)?;
        if out.success() {
            return Ok(out.stdout);
        }
        let sub = args
            .iter()
            .find(|a| !a.starts_with('-') && !a.contains('='))
            .copied()
            .unwrap_or("git");
        let why = if out.timed_out {
            "timed out".to_string()
        } else {
            out.stderr
                .lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty())
                .map_or_else(|| "no output".to_string(), |l| one_line(&scrub_urls(l), 200))
        };
        Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git {sub} failed: {why}"),
        ))
    }

    /// The last commit reachable from `rev` that changed `path`; `None` when no commit did.
    pub fn last_commit_touching(&self, rev: &str, path: &str) -> Result<Option<String>, CasterError> {
        let out = self.git_text(&["log", "-1", "--format=%H", rev, "--", path])?;
        Ok(Some(out.trim().to_string()).filter(|s| !s.is_empty()))
    }

    /// The best common ancestor of two commits; `None` when they share none.
    pub fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, CasterError> {
        let out = self.git_raw(&["merge-base", a, b])?;
        match out.code {
            Some(0) => Ok(Some(out.stdout.trim().to_string()).filter(|s| !s.is_empty())),
            Some(1) => Ok(None),
            _ => self.git_text(&["merge-base", a, b]).map(|_| None),
        }
    }

    /// The replace refs of the repository (`refs/replace/…`), by name. caster's own git calls never let one stand in
    /// for an object (`GIT_NO_REPLACE_OBJECTS`); a merge and a fix record refuse while one exists
    /// ([`Repo::refuse_replace_refs`]).
    pub fn replace_refs(&self) -> Result<Vec<String>, CasterError> {
        let out = self.git_text(&["for-each-ref", "--format=%(refname)", "refs/replace/"])?;
        Ok(out
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Refuses `what` while the repository holds a replace ref (E3): `git replace` makes one commit read as another
    /// for every git that honours it, the reviewed commit of a fix or the lane of a merge included. `POLICY_DENIED`,
    /// naming the refs; the owner removes them (`git replace -d`).
    pub(crate) fn refuse_replace_refs(&self, what: &str) -> Result<(), CasterError> {
        const SHOWN: usize = 5;
        let refs = self.replace_refs()?;
        if refs.is_empty() {
            return Ok(());
        }
        let mut list = refs.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
        if refs.len() > SHOWN {
            list.push_str(&format!(" and {} more", refs.len() - SHOWN));
        }
        Err(CasterError::new(
            ErrorCode::PolicyDenied,
            format!(
                "{what} refuses while the repository holds replace refs ({list}): a replace ref makes one commit read \
                 as another; remove them with git replace -d"
            ),
        ))
    }

    /// The paths with unmerged index entries (a conflict not yet resolved).
    pub fn unmerged_paths(&self) -> Result<Vec<String>, CasterError> {
        let out = self.git_text(&["diff", "--name-only", "-z", "--diff-filter=U"])?;
        let mut paths: Vec<String> = Vec::new();
        for p in out.split('\0').filter(|p| !p.is_empty()) {
            if !paths.iter().any(|q| q == p) {
                paths.push(p.to_string());
            }
        }
        Ok(paths)
    }

    /// The paths a commit of every change of the integration worktree would change against HEAD: tracked
    /// changes, staged or not (a rename as both of its paths), and untracked files that are not ignored, which is
    /// what [`Repo::add_all`] then stages.
    pub fn pending_paths(&self) -> Result<Vec<String>, CasterError> {
        let mut paths = self.git.changed_paths("HEAD")?;
        let untracked = self.git_text(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        for p in untracked.split('\0').filter(|p| !p.is_empty()) {
            if !paths.iter().any(|q| q == p) {
                paths.push(p.to_string());
            }
        }
        Ok(paths)
    }

    /// Stages every change of the integration worktree, new files included.
    pub fn add_all(&self) -> Result<(), CasterError> {
        self.git_text(&["add", "--all", "--", "."]).map(|_| ())
    }

    /// The project's ledger.
    pub fn ledger(&self) -> Result<Ledger, CasterError> {
        Ledger::open(self.ops_dir())
    }

    /// The ledger lines that pass `filter`.
    pub fn events(&self, filter: &Filter) -> Result<Vec<LedgerLine>, CasterError> {
        self.ledger()?.read(filter)
    }

    /// The owner acts of the ledger, every one (readers check provenance themselves).
    pub fn owner_acts(&self) -> Result<Vec<LedgerLine>, CasterError> {
        let mut f = Filter::default();
        f.kinds = vec!["owner.act".into()];
        self.events(&f)
    }

    /// The owner acts and the `merge.refused` lines of the ledger, in ledger order: what
    /// [`caster_core::owner::allowed_protected`] reads, since an Allow for a specialist's directory or an instrument
    /// path binds to the slice's latest refusal.
    pub fn allow_events(&self) -> Result<Vec<LedgerLine>, CasterError> {
        let mut f = Filter::default();
        f.kinds = vec!["owner.act".into(), "merge.refused".into()];
        self.events(&f)
    }

    /// The owner acts, the `merge.refused` lines and the `proof.ran` receipts of the ledger, in ledger order: what
    /// [`caster_core::owner::accepted_rebaseline`] reads, since an accept binds to the slice's latest
    /// `REBASELINE_PENDING` refusal and counts only after the receipt that stands.
    pub fn accept_events(&self) -> Result<Vec<LedgerLine>, CasterError> {
        let mut f = Filter::default();
        f.kinds = vec!["owner.act".into(), "merge.refused".into(), "proof.ran".into()];
        self.events(&f)
    }

    /// The owner acts and the `charter.opened` records of the ledger, in ledger order: what
    /// [`caster_core::owner::charter_opened`] reads.
    pub fn charter_events(&self) -> Result<Vec<LedgerLine>, CasterError> {
        let mut f = Filter::default();
        f.kinds = vec!["owner.act".into(), "charter.opened".into()];
        self.events(&f)
    }

    /// The proof receipts that count (`proof.ran`, `caster.receipt/1`): each backed by a done proof step record of
    /// the same slice and pair that holds its digest ([`Receipts::index`], the one reading `next` and the engine use
    /// too, [`Receipts::read`]). A line lane code appended counts for nothing (specialists §7.9); a steps directory
    /// that cannot be listed is an error. What `PROOF_MISSING`, `PROOF_STALE`, the ratchet's noise floors and a
    /// review's proof findings read.
    pub fn receipts(&self) -> Result<Receipts, CasterError> {
        Receipts::read(self.ops_dir())
    }

    /// The kill tables that count (`ratchet.ran`, specialists §7.6), each backed by a done proof step record of the
    /// same slice and pair holding its digest ([`KillTables::read`]): what the ratchet's kill table check reads.
    pub fn kill_tables(&self) -> Result<KillTables, CasterError> {
        KillTables::read(self.ops_dir())
    }

    /// The last report a lane of `id` recorded, if any.
    pub fn last_report(&self, id: &SliceId) -> Result<Option<LaneReport>, CasterError> {
        let mut f = Filter::default();
        f.kinds = vec!["lane.reported".into()];
        f.id = Some(id.raw.clone());
        Ok(self.events(&f)?.into_iter().rev().find_map(|l| match l.event {
            Event::LaneReported(r) => Some(r.report),
            _ => None,
        }))
    }

    /// The source of a ledger line written by op `op`.
    pub fn source(&self, op: &str) -> Source {
        Source::cli(op, caller_role(self.ctx))
    }

    /// Appends one event, stamped with the context's clock.
    pub fn record(&self, op: &str, event: Event) -> Result<(), CasterError> {
        self.ledger()?.append_at(self.ctx.now(), event, self.source(op))
    }

    /// Appends one event while the caller holds the ops-dir lock.
    pub fn record_held(&self, lock: &OpsLock, op: &str, event: Event) -> Result<(), CasterError> {
        let line = LedgerLine::new(self.ctx.now(), self.source(op), event);
        self.ledger()?.append_line_held(lock, &line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_op::fakes;
    use std::collections::BTreeMap;

    #[test]
    fn merge_git_overlay_passes_captured_git_variables_and_drops_the_rest() {
        let mut vars = BTreeMap::new();
        vars.insert("GIT_CONFIG_GLOBAL".to_string(), "/dev/null".to_string());
        vars.insert("HOME".to_string(), "/scratch".to_string());
        vars.insert("PATH".to_string(), "/bin".to_string());
        let mut ctx = fakes::ctx(Path::new("."));
        ctx.env = caster_op::EnvFacts::from_vars(vars, false, false);
        let (set, remove) = git_overlay(&ctx);
        assert!(set.contains(&("GIT_CONFIG_GLOBAL".to_string(), "/dev/null".to_string())));
        assert!(set.contains(&("HOME".to_string(), "/scratch".to_string())));
        assert!(!set.iter().any(|(k, _)| k == "PATH"));
        assert!(remove.iter().any(|k| k == "GIT_DIR"));
        assert!(!remove.iter().any(|k| k == "GIT_CONFIG_GLOBAL"));
    }

    #[test]
    fn merge_verify_command_joins_steps() {
        assert_eq!(verify_command(&GateVerify::Command("make test".into())), "make test");
        assert_eq!(
            verify_command(&GateVerify::Steps(vec![
                "cargo build".into(),
                String::new(),
                "cargo test".into()
            ])),
            "cargo build && cargo test"
        );
    }

    #[test]
    fn merge_integration_dir_resolves_relative_and_empty() {
        let mut cfg = ProjectConfig::default();
        let main = Path::new("/repo");
        assert_eq!(integration_dir(&cfg, main), PathBuf::from("/repo"));
        cfg.git.integration_worktree = "../int".into();
        assert_eq!(integration_dir(&cfg, main), Path::new("/repo").join("../int"));
    }
}
