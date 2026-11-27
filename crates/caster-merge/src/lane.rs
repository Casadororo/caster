//! Where a slice's work is: its lane branch, the commits a merge picks, and the protected paths they touch
//! (architecture §3.4, §8.3 `merge stage`).
//!
//! A slice's work is found on a lane branch (`git.lane_branch_globs`) with a commit beyond the integration branch
//! that classifies as a lane commit of the slice (its trailers, else its subject), or, failing that, on a commit
//! named by a hint (the lane report's or the review's SHA) that still resolves, for example after the lane's
//! worktree and branch were removed.
//!
//! When several refs qualify, the one whose head is a hint wins, then one that contains a hint, then the newest.

use crate::repo::Repo;
use caster_contracts::ids::SliceId;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::CommitKind;
use chrono::{DateTime, Utc};
use globset::{GlobBuilder, GlobSetBuilder};

/// A slice's work, ready to pick.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LaneSource {
    /// The full SHA of the work's head.
    pub head: String,
    /// The commits beyond the integration branch, oldest first, without merge commits (their content is the
    /// integration branch's or a resolution of it).
    pub commits: Vec<String>,
    /// The lane branch; empty when only a hint named the commit.
    pub reference: String,
    /// Whether a merge commit is among the work's commits beyond the integration branch: an engine fix step merged
    /// the integration branch into the lane (E3), so the stage takes the work whole (`merge --squash`) and keeps
    /// the merge's resolution, which picking the other commits one by one would lose.
    pub merges: bool,
}

/// One ref that holds work for some slices.
#[derive(Debug, Clone)]
struct Candidate {
    head: String,
    when: Option<DateTime<Utc>>,
    reference: String,
    /// The slices it holds work for.
    ids: Vec<String>,
}

/// Every lane branch beyond the integration branch, scanned once.
pub(crate) struct Lanes {
    base: String,
    candidates: Vec<Candidate>,
}

impl Lanes {
    /// Scans the refs against `base`, the integration branch's head.
    pub fn scan(repo: &Repo, base: &str) -> Result<Self, CasterError> {
        let mut candidates = Vec::new();
        for r in repo.git.refs("refs/heads")? {
            let Some(branch) = r.name.strip_prefix("refs/heads/") else {
                continue;
            };
            if branch == repo.branch() || repo.conv.lane_kind(branch).is_none() {
                continue;
            }
            if repo.git.is_ancestor(&r.sha, base)? {
                continue;
            }
            let mut ids: Vec<String> = Vec::new();
            for c in repo.git.log(&format!("{base}..{}", r.sha), None, None)? {
                if let CommitKind::Lane { id } = repo.conv.classify(&c.subject, &c.trailers)
                    && !ids.contains(&id.raw)
                {
                    ids.push(id.raw);
                }
            }
            if !ids.is_empty() {
                candidates.push(Candidate {
                    head: r.sha.clone(),
                    when: r.when,
                    reference: branch.to_string(),
                    ids,
                });
            }
        }
        Ok(Self {
            base: base.to_string(),
            candidates,
        })
    }

    /// The work of `id`, or `None` when nothing holds any. `hints` are SHAs (full or abbreviated) the lane
    /// reported or a review covered, in order of preference; hints that do not resolve are ignored.
    pub fn source(&self, repo: &Repo, id: &SliceId, hints: &[String]) -> Result<Option<LaneSource>, CasterError> {
        let hints: Vec<String> = hints
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .filter_map(|h| repo.git.rev_parse(h).ok())
            .collect();
        let mine: Vec<&Candidate> = self.candidates.iter().filter(|c| c.ids.contains(&id.raw)).collect();
        let mut pick = hints.iter().find_map(|h| mine.iter().find(|c| &c.head == h).copied());
        if pick.is_none() {
            'outer: for h in &hints {
                for c in &mine {
                    if repo.git.is_ancestor(h, &c.head)? {
                        pick = Some(c);
                        break 'outer;
                    }
                }
            }
        }
        if pick.is_none() {
            pick = mine
                .iter()
                .max_by(|a, b| a.when.cmp(&b.when).then_with(|| b.reference.cmp(&a.reference)))
                .copied();
        }
        let (head, reference) = match pick {
            Some(c) => (c.head.clone(), c.reference.clone()),
            None => match hints.first() {
                Some(sha) => (sha.clone(), String::new()),
                None => return Ok(None),
            },
        };
        let (commits, merges) = self.commits(repo, &head)?;
        Ok(Some(LaneSource {
            head,
            commits,
            reference,
            merges,
        }))
    }

    /// The commits of `head` beyond the base, oldest first, without merge commits; and whether there were any.
    fn commits(&self, repo: &Repo, head: &str) -> Result<(Vec<String>, bool), CasterError> {
        let mut log = repo.git.log(&format!("{}..{head}", self.base), None, None)?;
        log.reverse();
        let merges = log.iter().any(|c| c.parents.len() > 1);
        Ok((
            log.into_iter()
                .filter(|c| c.parents.len() <= 1)
                .map(|c| c.sha)
                .collect(),
            merges,
        ))
    }
}

/// The paths of `paths` that match a protected pattern (`guard.protected_paths`, expanded). Matching ignores
/// case, so a differently cased spelling of a protected file is still caught on any file system.
pub(crate) fn protected_touched(patterns: &[String], paths: &[String]) -> Result<Vec<String>, CasterError> {
    let mut set = GlobSetBuilder::new();
    for p in patterns {
        let glob = GlobBuilder::new(p.trim().trim_start_matches("./"))
            .literal_separator(true)
            .case_insensitive(true)
            .build()
            .map_err(|_| {
                CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!("guard.protected_paths: {p:?} is not a valid glob"),
                )
            })?;
        set.add(glob);
    }
    let set = set
        .build()
        .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, "guard.protected_paths does not compile"))?;
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        let norm = p.replace('\\', "/");
        if set.is_match(&norm) && !out.contains(&norm) {
            out.push(norm);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn merge_protected_touched_matches_globs_and_case() {
        let patterns = s(&[
            "caster.toml",
            ".caster/**",
            ".claude/settings*.json",
            "docs/process/briefs/**",
            "docs/process/STATUS.md",
        ]);
        let paths = s(&[
            "src/lib.rs",
            "caster.toml",
            "sub/caster.toml",
            ".caster/hooks/pre-commit",
            ".claude/settings.local.json",
            ".claude/agents/x.md",
            "docs/process/briefs/G1-S2.md",
            "Docs/Process/status.md",
        ]);
        let hit = protected_touched(&patterns, &paths).unwrap();
        assert_eq!(
            hit,
            s(&[
                "caster.toml",
                ".caster/hooks/pre-commit",
                ".claude/settings.local.json",
                "docs/process/briefs/G1-S2.md",
                "Docs/Process/status.md",
            ])
        );
        assert!(protected_touched(&patterns, &s(&["README.md"])).unwrap().is_empty());
        assert_eq!(
            protected_touched(&s(&["a/[b"]), &[]).unwrap_err().code,
            ErrorCode::ConfigInvalid
        );
    }

    /// The merge's and `fix_scope`'s check, fed by the config's protected paths: a specialist's canon and proof and
    /// the instruments stay protected when the owner empties `guard.protected_paths` (docs/design/specialists.md
    /// §9.1), and the built-in defaults cover every specialist for a config that cannot be read.
    #[test]
    fn merge_protected_touched_holds_specialist_dirs_and_instruments() {
        use caster_contracts::config::{ProjectConfig, SpecialistSection};
        use caster_core::config::protected_paths;
        let mut cfg = ProjectConfig::default();
        cfg.schema = 2;
        cfg.guard.protected_paths = Vec::new();
        cfg.specialists.insert("alpha".into(), SpecialistSection::default());
        cfg.proof.instrument_paths = s(&["bench/judges/**"]);
        let paths = s(&[
            "specialists/alpha/canon/charter.md",
            "Specialists/Alpha/Proof/exam.toml",
            "specialists/alpha/playbook/lessons.md",
            "bench/judges/score.py",
            "tools/proof/judge.py",
            "src/lib.rs",
        ]);
        assert_eq!(
            protected_touched(&protected_paths(&cfg), &paths).unwrap(),
            s(&[
                "specialists/alpha/canon/charter.md",
                "Specialists/Alpha/Proof/exam.toml",
                "bench/judges/score.py",
            ])
        );
        let defaults = protected_paths(&ProjectConfig::default());
        assert_eq!(
            protected_touched(&defaults, &paths).unwrap(),
            s(&[
                "specialists/alpha/canon/charter.md",
                "Specialists/Alpha/Proof/exam.toml",
                "tools/proof/judge.py",
            ])
        );
    }
}
