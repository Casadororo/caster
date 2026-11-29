//! Where a slice's work is: its lane branch, the commits a merge picks, the protected paths they touch
//! (architecture §3.4, §8.3 `merge stage`) and the paths only a specialist's charter slice may change
//! (docs/design/specialists.md §7.5 `CHARTER_SCOPE`).
//!
//! A slice's work is found on a lane branch (`git.lane_branch_globs`) with a commit beyond the integration branch
//! that classifies as a lane commit of the slice (its trailers, else its subject), or, failing that, on a commit
//! named by a hint (the lane report's or the review's SHA) that still resolves, for example after the lane's
//! worktree and branch were removed.
//!
//! When several refs qualify, the one whose head is a hint wins, then one that contains a hint, then the newest.

use crate::repo::Repo;
use caster_contracts::config::ProjectConfig;
use caster_contracts::ids::SliceId;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{CharterScope, charter_exempt};
use caster_core::conventions::CommitKind;
use chrono::{DateTime, Utc};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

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

/// The merge's matcher for `patterns`: `*` stays inside one directory, `**` crosses them, a leading `./` is dropped
/// and case is ignored, so a differently cased spelling of a path is still caught on any file system. `key` names
/// the config key in the error for a pattern that does not compile.
fn glob_set<'a>(patterns: impl IntoIterator<Item = &'a str>, key: &str) -> Result<GlobSet, CasterError> {
    let mut set = GlobSetBuilder::new();
    for p in patterns {
        let glob = GlobBuilder::new(p.trim().trim_start_matches("./"))
            .literal_separator(true)
            .case_insensitive(true)
            .build()
            .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, format!("{key}: {p:?} is not a valid glob")))?;
        set.add(glob);
    }
    set.build()
        .map_err(|_| CasterError::new(ErrorCode::ConfigInvalid, format!("{key} does not compile")))
}

/// The paths of `paths` that `set` matches, with `\` read as `/`, each once, in order.
fn matching(set: &GlobSet, paths: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        let norm = p.replace('\\', "/");
        if set.is_match(&norm) && !out.contains(&norm) {
            out.push(norm);
        }
    }
    out
}

/// The paths of `paths` that match a protected pattern (`guard.protected_paths`, expanded). Matching ignores
/// case, so a differently cased spelling of a protected file is still caught on any file system.
pub(crate) fn protected_touched(patterns: &[String], paths: &[String]) -> Result<Vec<String>, CasterError> {
    let set = glob_set(patterns.iter().map(String::as_str), "guard.protected_paths")?;
    Ok(matching(&set, paths))
}

/// The paths of `paths` that `CHARTER_SCOPE` refuses for slice `id` under `cfg`, the config at the integration head
/// (docs/design/specialists.md §7.5, §7.7 lock 2, R-SPEC-01): those in [`CharterScope`] (every specialist
/// directory's canon and proof, and the instruments), each read as Windows reads it, that the slice may not change.
/// A slice may change only what
/// [`charter_exempt`] grants it, the same globs the hooks exempt (its own canon but the owner's notes, its own
/// proof, and for the Head the instruments that cannot reach a specialist's directory, but caster's process paths),
/// and only when `opened(specialist)` says an owner act opened the slice for that specialist ([`charter_granted`]; it
/// is asked only when the slice may change some of them). A trial, a control, another track's slice and every slice
/// of a project with no specialist get every scoped path refused. The owner's Allow plays no part here: it is the
/// protected-path check's, which comes after.
pub(crate) fn charter_refused(
    cfg: &ProjectConfig,
    id: &str,
    paths: &[String],
    opened: impl FnOnce(&str) -> Result<bool, CasterError>,
) -> Result<Vec<String>, CasterError> {
    let scoped = scoped(cfg, paths)?;
    let granted = granted(cfg, id, &scoped, opened)?;
    Ok(scoped
        .into_iter()
        .map(|(norm, _)| norm)
        .filter(|norm| !granted.contains(norm))
        .collect())
}

/// The paths of `paths` that slice `id`'s charter step may change under `cfg`, the config at the integration head
/// (docs/design/specialists.md §9.3, R-SPEC-02): exactly what [`charter_refused`] keeps, so `fix_scope` and
/// `CHARTER_SCOPE` never disagree, and what the hooks exempt for the lane and fixer of that step: [`charter_exempt`]'s
/// globs (its own canon but the owner's notes in any spelling, its own proof, and for the Head the instruments but
/// caster's process paths), each path read as Windows reads it, and only when `opened(specialist)` says an owner act
/// opened the slice for that specialist. `opened` is asked only when some path is one the globs grant. Every other
/// slice, and every other path, gets none.
pub(crate) fn charter_granted(
    cfg: &ProjectConfig,
    id: &str,
    paths: &[String],
    opened: impl FnOnce(&str) -> Result<bool, CasterError>,
) -> Result<Vec<String>, CasterError> {
    granted(cfg, id, &scoped(cfg, paths)?, opened)
}

/// Each path of `paths` in the charter scope ([`CharterScope`]) as given (with `/`), and as Windows reads it, which
/// both the scope and the exemption match; each once, in order. What the exemption grants lies in the scope, so a
/// path outside it is granted nothing.
fn scoped(cfg: &ProjectConfig, paths: &[String]) -> Result<Vec<(String, String)>, CasterError> {
    let scope = CharterScope::of(cfg)?;
    let mut out: Vec<(String, String)> = Vec::new();
    for p in paths {
        let norm = p.replace('\\', "/");
        if let Some(read) = scope.reading(&norm)
            && !out.iter().any(|(n, _)| *n == norm)
        {
            out.push((norm, read));
        }
    }
    Ok(out)
}

/// The paths of `scoped` ([`scoped`]'s pairs) that [`charter_exempt`] grants slice `id`, by their Windows reading,
/// when `opened(specialist)` holds; `opened` is asked only when some path would be granted.
fn granted(
    cfg: &ProjectConfig,
    id: &str,
    scoped: &[(String, String)],
    opened: impl FnOnce(&str) -> Result<bool, CasterError>,
) -> Result<Vec<String>, CasterError> {
    if scoped.is_empty() {
        return Ok(Vec::new());
    }
    let Some((specialist, globs)) = charter_exempt(cfg, id) else {
        return Ok(Vec::new());
    };
    let (out, within): (Vec<&String>, Vec<&String>) = globs.iter().partition(|g| g.starts_with('!'));
    let within = glob_set(within.iter().map(|g| g.as_str()), "the charter exemption")?;
    let out = glob_set(out.iter().map(|g| &g[1..]), "the charter exemption")?;
    let granted: Vec<String> = scoped
        .iter()
        .filter(|(_, read)| within.is_match(read) && !out.is_match(read))
        .map(|(norm, _)| norm.clone())
        .collect();
    if granted.is_empty() || !opened(specialist)? {
        return Ok(Vec::new());
    }
    Ok(granted)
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

    /// The charter scope by path spelling: every case, the owner's notes under any name a file system reads as
    /// them, the Head's process paths inside an instrument glob; and the ledger is asked only when the slice is a
    /// charter `S` slice touching the scope.
    #[test]
    fn merge_charter_refused_agrees_with_the_charter_exemption() {
        use caster_contracts::config::SpecialistSection;
        let mut cfg = ProjectConfig::default();
        cfg.schema = 2;
        for (id, charter) in [("head", "CORE0"), ("alpha", "DOC0")] {
            let mut sec = SpecialistSection::default();
            sec.charter = charter.into();
            cfg.specialists.insert(id.into(), sec);
        }
        cfg.proof.instrument_paths = s(&["bench/**", "docs/**"]);
        let open = |_: &str| -> Result<bool, CasterError> { Ok(true) };
        let paths = s(&[
            "src/lib.rs",
            "specialists/alpha/playbook/a.md",
            "Specialists/Alpha/Canon/charter.md",
            "specialists\\alpha\\proof\\exam.toml",
            "specialists/alpha/canon/NOTES.md",
            "specialists/alpha/canon/notes.md.",
            "specialists/alpha/canon",
            "specialists/beta/canon/x.md",
            "bench/judge.py",
        ]);
        assert_eq!(
            charter_refused(&cfg, "DOC0-S1", &paths, open).unwrap(),
            s(&[
                "specialists/alpha/canon/NOTES.md",
                "specialists/alpha/canon/notes.md.",
                "specialists/alpha/canon",
                "specialists/beta/canon/x.md",
                "bench/judge.py",
            ])
        );
        let all_scoped = s(&[
            "Specialists/Alpha/Canon/charter.md",
            "specialists/alpha/proof/exam.toml",
            "specialists/alpha/canon/NOTES.md",
            "specialists/alpha/canon/notes.md.",
            "specialists/alpha/canon",
            "specialists/beta/canon/x.md",
            "bench/judge.py",
        ]);
        // Not opened by an owner act, or not a charter `S` slice: every scoped path.
        let closed = |_: &str| -> Result<bool, CasterError> { Ok(false) };
        assert_eq!(charter_refused(&cfg, "DOC0-S1", &paths, closed).unwrap(), all_scoped);
        let never = |_: &str| -> Result<bool, CasterError> { panic!("the ledger is not read") };
        for id in ["DOC0-T1", "DOC0-C1", "DOC0", "G1-S2"] {
            assert_eq!(charter_refused(&cfg, id, &paths, never).unwrap(), all_scoped, "{id}");
        }
        assert!(
            charter_refused(&cfg, "DOC0-S1", &s(&["src/lib.rs"]), never)
                .unwrap()
                .is_empty()
        );
        // The Head: its instruments, but caster's process paths an instrument glob covers.
        assert_eq!(
            charter_refused(
                &cfg,
                "CORE0-S1",
                &s(&[
                    "bench/judge.py",
                    "docs/guide.md",
                    "docs/process/plan.toml",
                    "docs/process/briefs/a.md"
                ]),
                open
            )
            .unwrap(),
            s(&["docs/process/plan.toml", "docs/process/briefs/a.md"])
        );
        // Windows spellings of a scoped directory (trailing dots and spaces, a stream suffix, the 8.3 short name
        // of `specialists`), and a file or link where a specialist's directory or `specialists` itself belongs, are
        // in the scope, and read as Windows reads them for the exemption too.
        let aliases = s(&[
            "specialists/alpha/canon./charter.md",
            "specialists/alpha/Proof /exam.toml",
            "specialists./alpha/canon/x.md",
            "SPECIA~1/alpha/canon/x.md",
            "specialists/alpha/canon::$DATA",
            "specialists/alpha/canon/notes.md::$DATA",
            "specialists/alpha",
            "specialists",
            "specialists/README.md",
        ]);
        assert_eq!(charter_refused(&cfg, "G1-S2", &aliases, never).unwrap(), aliases);
        assert_eq!(
            charter_refused(&cfg, "DOC0-S1", &aliases, open).unwrap(),
            s(&[
                "specialists/alpha/canon::$DATA",
                "specialists/alpha/canon/notes.md::$DATA",
                "specialists/alpha",
                "specialists",
                "specialists/README.md",
            ])
        );
        assert!(
            charter_refused(
                &cfg,
                "G1-S2",
                &s(&["specialistsx/alpha/canon/x.md", "specia~/alpha/canon/x"]),
                never
            )
            .unwrap()
            .is_empty()
        );
        // A ledger that cannot be read refuses the merge.
        let broken = |_: &str| -> Result<bool, CasterError> { Err(CasterError::new(ErrorCode::Io, "unreadable")) };
        assert_eq!(
            charter_refused(&cfg, "DOC0-S1", &paths, broken).unwrap_err().code,
            ErrorCode::Io
        );
    }

    /// `fix_scope`'s exemption (SP5.c) is exactly what `CHARTER_SCOPE` keeps: for every slice and path spelling, the
    /// scoped paths split into what `charter_granted` grants and what `charter_refused` refuses; a path outside the
    /// scope is granted nothing, and the ledger is asked only when a path would be granted.
    #[test]
    fn merge_charter_granted_is_what_charter_refused_keeps() {
        use caster_contracts::config::SpecialistSection;
        let mut cfg = ProjectConfig::default();
        cfg.schema = 2;
        for (id, charter) in [("head", "CORE0"), ("alpha", "DOC0")] {
            let mut sec = SpecialistSection::default();
            sec.charter = charter.into();
            cfg.specialists.insert(id.into(), sec);
        }
        cfg.proof.instrument_paths = s(&["bench/**", "docs/**"]);
        let paths = s(&[
            "src/lib.rs",
            "caster.toml",
            "Specialists/Alpha/Canon/charter.md",
            "specialists\\alpha\\proof\\exam.toml",
            "specialists/alpha/canon/NOTES.md",
            "specialists/alpha/canon/notes.md::$DATA",
            "specialists/alpha/canon./charter.md",
            "specialists/alpha",
            "specialists/beta/canon/x.md",
            "specialists/head/proof/exam.toml",
            "bench/judge.py",
            "docs/guide.md",
            "docs/process/plan.toml",
        ]);
        let open = |_: &str| -> Result<bool, CasterError> { Ok(true) };
        let scope = CharterScope::of(&cfg).unwrap();
        for id in ["DOC0-S1", "CORE0-S1", "DOC0-T1", "DOC1-S1", "G1-S2"] {
            let granted = charter_granted(&cfg, id, &paths, open).unwrap();
            let refused = charter_refused(&cfg, id, &paths, open).unwrap();
            for p in &paths {
                let norm = p.replace('\\', "/");
                let (g, r) = (granted.contains(&norm), refused.contains(&norm));
                assert_eq!(g || r, scope.holds(&norm), "{id} {p}");
                assert!(!(g && r), "{id} {p}");
            }
        }
        assert_eq!(
            charter_granted(&cfg, "DOC0-S1", &paths, open).unwrap(),
            s(&[
                "Specialists/Alpha/Canon/charter.md",
                "specialists/alpha/proof/exam.toml",
                "specialists/alpha/canon./charter.md",
            ])
        );
        assert_eq!(
            charter_granted(&cfg, "CORE0-S1", &paths, open).unwrap(),
            s(&["specialists/head/proof/exam.toml", "bench/judge.py", "docs/guide.md"])
        );
        let closed = |_: &str| -> Result<bool, CasterError> { Ok(false) };
        assert!(charter_granted(&cfg, "DOC0-S1", &paths, closed).unwrap().is_empty());
        let never = |_: &str| -> Result<bool, CasterError> { panic!("the ledger is not read") };
        for id in ["DOC0-T1", "DOC1-S1", "G1-S2"] {
            assert!(charter_granted(&cfg, id, &paths, never).unwrap().is_empty(), "{id}");
        }
        // Nothing the exemption grants: the owner's notes, another specialist's canon, a process path.
        let none = s(&[
            "specialists/alpha/canon/notes.md",
            "specialists/beta/canon/x.md",
            "caster.toml",
        ]);
        assert!(charter_granted(&cfg, "DOC0-S1", &none, never).unwrap().is_empty());
        // Nor is it asked by CHARTER_SCOPE then: every scoped path is refused without reading the ledger.
        assert_eq!(
            charter_refused(&cfg, "DOC0-S1", &none, never).unwrap(),
            s(&["specialists/alpha/canon/notes.md", "specialists/beta/canon/x.md"])
        );
    }
}
