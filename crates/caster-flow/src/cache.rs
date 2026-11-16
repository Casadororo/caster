//! The build caches of merged slices, which `lane clean --merged` removes from the main checkout.
//!
//! A slice's scratch dir is `paths.scratch` (`build/{id}` by default): its own target dir, and beside it the
//! reviewer's (`build/<ID>-review`). Each holds a cargo target dir of several GB, and nothing else removes them.
//!
//! **What counts as a cache.** Only directories directly under the scratch template's parent (`build/`), whose
//! name is a slice ID or a slice ID followed by a character that is not a letter or a digit (`Q3`, `Q3-review`,
//! never `Q30`). The name belongs to the longest such prefix that is an ID under the project's grammar, so
//! `G2-S3-review` is `G2-S3`'s even when `G2` is merged. A template whose last component is not exactly `{id}`,
//! that is absolute, or that has no parent dir inside the repository, has no caches here.
//!
//! **What is removed.** A cache of a slice that caster's own evidence says is merged (a `merged` line in the
//! ledger, or a merge commit for it on the integration branch), that no live lane of `lanes.json` is building,
//! that is a real directory (not a link or a junction), that holds no file git tracks, and that does not hold the
//! running executable. Everything else is left alone.

use crate::lane::{is_live, read_lanes};
use crate::site::{Site, git_raw, slash};
use caster_contracts::CasterError;
use caster_contracts::flow::BuildCache;
use caster_contracts::ledger::Event;
use caster_core::conventions::CommitKind;
use caster_core::ids::IdGrammar;
use caster_io::fsx::dir_size;
use caster_io::ledger::Filter;
use caster_op::same_path;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The directory that holds the scratch dirs (`<main root>/build` for `build/{id}`), when the template has one.
pub(crate) fn scratch_base(main_root: &Path, template: &str) -> Option<PathBuf> {
    let t = template.trim().replace('\\', "/");
    if t.starts_with('/') || t.contains(':') {
        return None;
    }
    let parts: Vec<&str> = t.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let (last, parent) = parts.split_last()?;
    if *last != "{id}" || parent.is_empty() {
        return None;
    }
    if parent.iter().any(|p| *p == ".." || p.contains(['{', '}', '*', '?'])) {
        return None;
    }
    Some(parent.iter().fold(main_root.to_path_buf(), |p, c| p.join(c)))
}

/// The slice a cache dir's name belongs to: the longest prefix that is the whole name, or ends before a character
/// that is not an ASCII letter or digit, and parses as a slice ID.
pub(crate) fn owner_of(g: &IdGrammar, name: &str) -> Option<String> {
    let mut cuts: Vec<usize> = name
        .char_indices()
        .filter(|(_, c)| !c.is_ascii_alphanumeric())
        .map(|(i, _)| i)
        .collect();
    cuts.push(name.len());
    cuts.into_iter()
        .rev()
        .map(|i| &name[..i])
        .find(|p| !p.is_empty() && g.parse(p).is_some_and(|id| id.raw == *p))
        .map(str::to_string)
}

/// The slices caster's own evidence says are merged: a `merged` line in the ledger, or a merge commit for the
/// slice on the integration branch.
pub(crate) fn merged_ids(site: &Site) -> Result<BTreeSet<String>, CasterError> {
    let mut ids = BTreeSet::new();
    let mut f = Filter::default();
    f.kinds = vec!["merged".into()];
    for l in site.events(&f)? {
        if let Event::Merged(m) = &l.event
            && !m.id.trim().is_empty()
        {
            ids.insert(m.id.trim().to_string());
        }
    }
    let out = git_raw(
        site.ctx,
        site.main_root(),
        &[
            "log",
            "-n",
            "5000",
            "--format=%s%x1f%(trailers:only=true,unfold=true)%x1e",
            &site.branch_ref(),
            "--",
        ],
    )?;
    if out.success() {
        for rec in out.stdout.split('\u{1e}') {
            let rec = rec.trim_matches(['\n', '\r']);
            if rec.is_empty() {
                continue;
            }
            let (subject, trailers) = rec.split_once('\u{1f}').unwrap_or((rec, ""));
            let trailers: Vec<(String, String)> = trailers
                .lines()
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect();
            if let CommitKind::Merge { id, .. } = site.conv.classify(subject, &trailers) {
                ids.insert(id.raw);
            }
        }
    }
    Ok(ids)
}

/// The build caches of merged slices in the main checkout (module docs), each with its size, in name order.
///
/// `leaving` are the lane worktrees this clean removes (or, under `--plan`, would remove): a lane recorded in one
/// of them is not live, so `--plan` lists exactly what the real run removes, whose lanes.json no longer has them.
pub(crate) fn merged_caches(site: &Site, leaving: &[PathBuf]) -> Result<Vec<BuildCache>, CasterError> {
    let Some(base) = scratch_base(site.main_root(), &site.cfg.paths.scratch) else {
        return Ok(Vec::new());
    };
    let Ok(rd) = std::fs::read_dir(&base) else {
        return Ok(Vec::new());
    };
    let merged = merged_ids(site)?;
    let live: BTreeSet<String> = read_lanes(site.ops_dir())
        .into_iter()
        .filter(is_live)
        .filter(|l| {
            !l.worktree
                .as_deref()
                .is_some_and(|p| leaving.iter().any(|r| slash(r) == p || same_path(Path::new(p), r)))
        })
        .filter_map(|l| l.id)
        .collect();
    let exe = std::env::current_exe().ok();
    let mut out: Vec<BuildCache> = Vec::new();
    for e in rd.flatten() {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let Some(id) = owner_of(site.grammar(), &name) else {
            continue;
        };
        if !merged.contains(&id) || live.contains(&id) {
            continue;
        }
        let path = e.path();
        if exe.as_deref().is_some_and(|x| caster_op::is_within(x, &path)) {
            continue;
        }
        if tracks_files(site, &path)? {
            continue;
        }
        let mut c = BuildCache::default();
        c.id = id;
        c.path = slash(&path);
        c.bytes = dir_size(&path, None).0;
        out.push(c);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Whether git tracks any file under `dir` (in the main checkout): a dir with tracked files is not a cache.
fn tracks_files(site: &Site, dir: &Path) -> Result<bool, CasterError> {
    let rel = dir.strip_prefix(site.main_root()).unwrap_or(dir);
    let out = git_raw(
        site.ctx,
        site.main_root(),
        &["ls-files", "-z", "--", &format!("{}/", slash(rel))],
    )?;
    Ok(!out.success() || !out.stdout.trim_matches('\0').is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::IdsSection;

    #[test]
    fn cache_scratch_base_needs_a_parent_and_an_id_component() {
        let root = Path::new("/r");
        assert_eq!(scratch_base(root, "build/{id}"), Some(root.join("build")));
        assert_eq!(
            scratch_base(root, "./out/tmp/{id}/"),
            Some(root.join("out").join("tmp"))
        );
        for bad in [
            "{id}",
            "build/{id}/x",
            "build/x-{id}",
            "/abs/{id}",
            "C:/b/{id}",
            "../b/{id}",
            "b/*/{id}",
            "",
        ] {
            assert_eq!(scratch_base(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn cache_owner_is_the_longest_id_prefix() {
        let mut ids = IdsSection::default();
        ids.track = "[A-Z][0-9]+[a-z]?".into();
        let g = IdGrammar::from_cfg(&ids).unwrap();
        assert_eq!(owner_of(&g, "Q3").as_deref(), Some("Q3"));
        assert_eq!(owner_of(&g, "Q3-review").as_deref(), Some("Q3"));
        assert_eq!(owner_of(&g, "Q3_old.bak").as_deref(), Some("Q3"));
        assert_eq!(owner_of(&g, "G2-S3-review").as_deref(), Some("G2-S3"));
        assert_eq!(owner_of(&g, "Q30").as_deref(), Some("Q30"), "never Q3's");
        assert_eq!(owner_of(&g, "target"), None);
        assert_eq!(owner_of(&g, "q3"), None);
        assert_eq!(owner_of(&g, "-Q3"), None);
    }
}
