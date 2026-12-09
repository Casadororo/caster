//! The reviewer's evidence copy (docs/design/specialists.md §7.4): what a review step of a slice with a receipt reads
//! of its proof, staged outside the lane's worktree and the ops dir, and checked before the review starts and again
//! before the review is recorded.
//!
//! - **When.** Before a review step's agent starts ([`stage`], from `Engine::launch_agent`, so a step started again
//!   after a restart stages afresh), when the slice has a receipt that counts at the lane worktree's head
//!   (`caster_io::receipts::Receipts::index`, the newest one). Without one nothing is staged, and the review starts as
//!   it did before.
//! - **Where.** `<worktrees>/.evidence/<nonce>/` (`[engine] worktrees`, `caster_adopt::try_nonce`), never the lane's
//!   scratch. No link or junction may lie below the worktrees dir on the way to a directory made or a file written
//!   ([`caster_io::fsx::link_below`]).
//! - **What.** Per receipt run with evidence, its directory `<run>/` as the ops dir keeps it
//!   (`@ops/evidence/<ID>/<subject>/<run>/`, [`crate::proof`]): `manifest.json` and every file it lists (none when the
//!   run was over the cap). The source directory must hold exactly that, with no link, and each file must hash to its
//!   manifest line; anything else fails the review step. Then the goldens the rubric of each specialist with a run
//!   names (`caster_formats::rubric`), read at the receipt's integration head as regular files (`git cat-file blob`; a
//!   Git LFS pointer is read from the repository's LFS store and checked against its oid), at their repository paths
//!   `specialists/<id>/proof/<golden>`. Every file is written create-new, then made read-only.
//! - **Checked twice.** The copy's listing, every file with its SHA-256, goes to
//!   `@ops/engine/steps/<step>.evidence.json` ([`Staged`]), which no agent writes. [`recheck`] lists and hashes the
//!   copy against it right after staging and again before `review record` applies the review
//!   (`ClaudeAgents::apply_review`, and the scripted fake's review): a missing, extra or changed file, or a link,
//!   fails the review step with nothing recorded.
//! - **Removed.** When the review step ends for good (done, failed, or cancelled with no resume), its copy goes
//!   ([`remove`]: the read-only attribute cleared first); at the engine's start, every copy no live review step names
//!   goes too ([`sweep`]). The listing stays beside the step's record: what the reviewer was given.
//! - **Retention** (`evidence gc`, no op). Once a day at a tick ([`gc_daily`]), the evidence the ops dir keeps is cut
//!   to what may still be read ([`gc`]): an unmerged slice keeps its latest bundle, a merged one keeps all of its
//!   bundles for `[proof] evidence_keep_days`; a job that measures the integration head itself (the night job's
//!   `nightly`, a debt job's `debt@<specialist>`) keeps its newest bundle, and the others for `evidence_keep_days`;
//!   nothing of a directory a proof or review step that may still run writes or reads goes.

use crate::proof::{EVIDENCE_DIR, MANIFEST_FILE, full_sha, plain_part};
use caster_contracts::engine::{StepKind, StepRecord, StepState};
use caster_contracts::proof::{EvidenceManifest, Receipt};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::fsx;
use caster_io::gitx::Git;
use caster_op::{Ctx, ProjectHandle};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The directory of the reviewers' copies under `[engine] worktrees`.
pub const STAGE_DIR: &str = ".evidence";

/// The listing of a copy, `steps/<step>.evidence.json`: one type for the engine, which writes and checks it, and
/// the review packet, which names the copy's files from it.
pub use caster_io::staged::{Staged, StagedFile, listing_path, read_listing};

/// A file's last write time, in nanoseconds since the Unix epoch; 0 when it cannot be read.
fn modified_ns(m: &fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn sha7(s: &str) -> &str {
    s.get(..7).unwrap_or(s)
}

fn io_err(what: &str, p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("cannot {what} {}: {}", slash(p), e.kind()))
}

/// The evidence copy is not what it must be: a link, a file missing, extra or changed.
fn conflict(why: String) -> CasterError {
    CasterError::new(ErrorCode::TxnConflict, why)
}

fn refuse_link(root: &Path, path: &Path) -> Result<(), CasterError> {
    match fsx::link_below(root, path) {
        Some(at) => Err(conflict(format!(
            "{} goes through the link {}; the evidence is copied only into real directories",
            slash(path),
            slash(&at)
        ))),
        None => Ok(()),
    }
}

/// A file of a copy: one of an evidence directory's, checked against its manifest line as it is read, or bytes
/// already read (a manifest, a golden).
enum Source {
    File { path: PathBuf, sha256: String, bytes: u64 },
    Bytes(Vec<u8>),
}

/// Stages the evidence of `slice`'s receipt at the head of its lane worktree `lane` for review step `step` (module
/// docs): `None` when no receipt counts there, and nothing is staged. Any earlier copy of the step is removed first.
/// An error fails the review step before its agent starts; nothing it made is left.
pub(crate) fn stage(
    ctx: &Ctx,
    p: &ProjectHandle,
    ops: &Path,
    step: &str,
    slice: &str,
    lane: &Path,
) -> Result<Option<PathBuf>, CasterError> {
    remove(ops, step);
    let listing = listing_path(ops, step);
    let _ = fs::remove_file(&listing);
    let Some(receipt) = receipt_of(ctx, ops, slice, lane)? else {
        return Ok(None);
    };
    let files = sources(ctx, p, ops, &receipt)?;
    let root = crate::mech::worktrees_dir(p);
    let dir = make_dir(&root)?;
    let staged = match copy_all(&root, &dir, ops, files) {
        Ok(files) => Staged {
            root: slash(&root),
            dir: slash(&dir),
            receipt: receipt.step.clone(),
            lane_head: receipt.lane_head.clone(),
            files,
        },
        Err(e) => {
            remove_tree(&dir);
            return Err(e);
        }
    };
    let text = serde_json::to_vec_pretty(&staged)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "cannot serialise an evidence listing"))?;
    if let Err(e) = fsx::atomic_write(&listing, &text) {
        remove_tree(&dir);
        return Err(e);
    }
    // Re-hashed before the review starts: nothing wrote into the copy while it was made.
    if let Err(why) = recheck(ops, step) {
        remove_tree(&dir);
        let _ = fs::remove_file(&listing);
        return Err(conflict(why));
    }
    Ok(Some(dir))
}

/// The newest receipt that counts of `slice` at the head of its lane worktree.
fn receipt_of(ctx: &Ctx, ops: &Path, slice: &str, lane: &Path) -> Result<Option<Receipt>, CasterError> {
    let head = crate::mech::git_ok(ctx, lane, &["rev-parse", "HEAD"])?;
    let mut filter = caster_io::ledger::Filter::default();
    filter.kinds = vec!["proof.ran".into()];
    let ledger = caster_io::ledger::Ledger::open(ops)?.read(&filter)?;
    let steps = caster_state::engine::read_steps(ops);
    Ok(caster_io::receipts::Receipts::index(&ledger, &steps)
        .latest(slice, &head)
        .cloned())
}

/// Every file of the copy, by its path in the copy: each run's evidence directory, then the goldens.
fn sources(ctx: &Ctx, p: &ProjectHandle, ops: &Path, r: &Receipt) -> Result<BTreeMap<String, Source>, CasterError> {
    let mut out = BTreeMap::new();
    let mut runs = BTreeSet::new();
    let mut specialists = BTreeSet::new();
    for it in &r.items {
        if let Some((id, _)) = it.item.split_once('.')
            && specialist_id(id)
        {
            specialists.insert(id.to_string());
        }
        if it.evidence.is_empty() {
            continue;
        }
        let run = run_of(r, &it.evidence)?;
        if runs.insert(run.clone()) {
            evidence_run(ops, r, &it.item, &it.evidence, &run, &mut out)?;
        }
    }
    goldens(ctx, p, r, &specialists, &mut out)?;
    Ok(out)
}

/// A specialist ID as an item names it: `[a-z][a-z0-9-]{0,31}`.
fn specialist_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The run of a receipt line's evidence directory, which must be `evidence/<ID>/<subject>/<run>` of the receipt.
fn run_of(r: &Receipt, evidence: &str) -> Result<String, CasterError> {
    let parts: Vec<&str> = evidence.split('/').collect();
    match parts.as_slice() {
        [EVIDENCE_DIR, id, subject, run]
            if *id == r.id && *subject == r.subject && full_sha(subject) && plain_part(run) =>
        {
            Ok((*run).to_string())
        }
        _ => Err(conflict(format!(
            "the receipt names the evidence directory {evidence:?}, which is not one of its runs"
        ))),
    }
}

/// A plain relative file path of a manifest: `/`-separated parts, none empty, `.` or `..`, with no backslash, colon
/// or control character.
fn rel_ok(p: &str) -> bool {
    !p.is_empty()
        && !p.contains(['\\', ':'])
        && !p.chars().any(char::is_control)
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The files and the directories under `dir`, by `/`-separated path; a link anywhere is an error, never followed.
fn list_tree(dir: &Path) -> Result<(BTreeMap<String, PathBuf>, BTreeSet<String>), CasterError> {
    let mut files = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    let mut todo = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, rel)) = todo.pop() {
        let rd = fs::read_dir(&d).map_err(|e| io_err("read", &d, &e))?;
        for entry in rd {
            let entry = entry.map_err(|e| io_err("read", &d, &e))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let m = fs::symlink_metadata(&path).map_err(|e| io_err("read", &path, &e))?;
            if fsx::is_link(&m) {
                return Err(conflict(format!("{} is a link", slash(&path))));
            }
            if m.is_dir() {
                dirs.insert(r.clone());
                todo.push((path, r));
            } else {
                files.insert(r, path);
            }
        }
    }
    Ok((files, dirs))
}

/// Why a listing differs from the files it must hold: a file missing, an extra file, or a directory that holds none
/// of them.
fn listing_differs(
    want: &BTreeSet<&str>,
    files: &BTreeMap<String, PathBuf>,
    dirs: &BTreeSet<String>,
) -> Option<String> {
    if let Some(missing) = want.iter().find(|w| !files.contains_key(**w)) {
        return Some(format!("{missing} is missing"));
    }
    if let Some(extra) = files.keys().find(|f| !want.contains(f.as_str())) {
        return Some(format!("{extra} is an extra file"));
    }
    let parents: BTreeSet<&str> = want
        .iter()
        .flat_map(|w| w.match_indices('/').map(move |(i, _)| &w[..i]))
        .collect();
    dirs.iter()
        .find(|d| !parents.contains(d.as_str()))
        .map(|d| format!("{d} is an extra directory"))
}

/// One run's evidence directory: its manifest, and every file it lists unless the run was over the cap. The
/// directory must hold exactly those, with no link.
fn evidence_run(
    ops: &Path,
    r: &Receipt,
    item: &str,
    evidence: &str,
    run: &str,
    out: &mut BTreeMap<String, Source>,
) -> Result<(), CasterError> {
    let dir = ops.join(evidence);
    refuse_link(ops, &dir)?;
    if !fsx::real_dir(&dir) {
        return Err(conflict(format!("the evidence of {run} is not in {}", slash(&dir))));
    }
    let manifest = dir.join(MANIFEST_FILE);
    let bytes = fs::read(&manifest).map_err(|e| io_err("read", &manifest, &e))?;
    let m: EvidenceManifest = serde_json::from_slice(&bytes)
        .map_err(|_| conflict(format!("{} is not an evidence manifest", slash(&manifest))))?;
    if m.id != r.id || m.subject != r.subject || m.item != item {
        return Err(conflict(format!(
            "{} names {} {} on {}, not the receipt's run",
            slash(&manifest),
            m.id,
            m.item,
            sha7(&m.subject)
        )));
    }
    let mut want: BTreeSet<&str> = BTreeSet::from([MANIFEST_FILE]);
    if !m.over_cap {
        for f in &m.files {
            if !rel_ok(&f.path) || f.path == MANIFEST_FILE || !want.insert(f.path.as_str()) {
                return Err(conflict(format!(
                    "{} lists the file {:?}, which is no plain path of its own",
                    slash(&manifest),
                    f.path
                )));
            }
        }
    }
    let (files, dirs) = list_tree(&dir)?;
    if let Some(why) = listing_differs(&want, &files, &dirs) {
        return Err(conflict(format!(
            "the evidence of {run} is not what its manifest lists: {why}"
        )));
    }
    if !m.over_cap {
        for f in &m.files {
            out.insert(
                format!("{run}/{}", f.path),
                Source::File {
                    path: dir.join(&f.path),
                    sha256: f.sha256.clone(),
                    bytes: f.bytes,
                },
            );
        }
    }
    out.insert(format!("{run}/{MANIFEST_FILE}"), Source::Bytes(bytes));
    Ok(())
}

/// A tree entry's mode of a regular file.
fn regular(mode: &str) -> bool {
    matches!(mode, "100644" | "100755")
}

/// The goldens the rubric of each of `specialists` names at the receipt's integration head, at their repository
/// paths. A rubric that is not a regular file of at most `RUBRIC_MAX_BYTES`, or does not read, or a golden that is no
/// regular file there or is over `[proof] evidence_cap_mb`, is an error.
fn goldens(
    ctx: &Ctx,
    p: &ProjectHandle,
    r: &Receipt,
    specialists: &BTreeSet<String>,
    out: &mut BTreeMap<String, Source>,
) -> Result<(), CasterError> {
    use caster_formats::rubric::{RUBRIC_MAX_BYTES, goldens, rubric_path};
    if specialists.is_empty() {
        return Ok(());
    }
    let at = sha7(&r.integration);
    let cap = u64::from(p.config.proof.evidence_cap_mb.max(1)) * 1024 * 1024;
    let git = Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env))?;
    for id in specialists {
        let proof = format!("specialists/{id}/proof");
        let path = rubric_path(id);
        let Some(entry) = git
            .children(&r.integration, &proof)?
            .into_iter()
            .find(|e| e.path == path)
        else {
            continue;
        };
        if !regular(&entry.mode) || entry.size.is_none_or(|n| n > RUBRIC_MAX_BYTES) {
            return Err(conflict(format!(
                "the rubric {path} at {at} is no regular file of at most {} KiB",
                RUBRIC_MAX_BYTES / 1024
            )));
        }
        let text = git.show_file(&r.integration, &path)?.unwrap_or_default();
        let names = goldens(&text)
            .map_err(|e| CasterError::new(ErrorCode::ExamInvalid, format!("the rubric {path} at {at}: {e}")))?;
        for g in names {
            let repo = format!("{proof}/{g}");
            let parent = repo.rsplit_once('/').map_or(proof.as_str(), |(d, _)| d);
            let size = git
                .children(&r.integration, parent)?
                .into_iter()
                .find(|e| e.path == repo && regular(&e.mode))
                .map(|e| e.size.unwrap_or(u64::MAX));
            if size.is_some_and(|n| n > cap) {
                return Err(conflict(format!("the golden {repo} at {at} is over {} bytes", cap)));
            }
            let bytes = match size {
                Some(_) => git.show_bytes(&r.integration, &repo)?,
                None => None,
            };
            let Some(bytes) = bytes else {
                return Err(conflict(format!(
                    "the rubric {path} names the golden {g}, which is no file at {at}"
                )));
            };
            let bytes = match lfs_oid(&bytes) {
                Some(oid) => lfs_object(&git, &oid, &repo, cap)?,
                None => bytes,
            };
            out.insert(repo, Source::Bytes(bytes));
        }
    }
    Ok(())
}

/// The SHA-256 a Git LFS pointer names, when the bytes are one: a spec line, then an `oid sha256:` line.
fn lfs_oid(bytes: &[u8]) -> Option<String> {
    const HEADS: [&str; 2] = [
        "version https://git-lfs.github.com/spec/",
        "version https://hawser.github.com/spec/",
    ];
    if bytes.len() > 1024 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !HEADS.iter().any(|h| text.starts_with(h)) {
        return None;
    }
    text.lines()
        .find_map(|l| l.strip_prefix("oid sha256:"))
        .map(str::trim)
        .filter(|o| o.len() == 64 && o.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .map(str::to_string)
}

/// A Git LFS object from the repository's store (`<git common dir>/lfs/objects/`), which must be a regular file of at
/// most `cap` bytes that hashes to its oid.
fn lfs_object(git: &Git, oid: &str, repo: &str, cap: u64) -> Result<Vec<u8>, CasterError> {
    let path = git
        .common_dir()?
        .join("lfs")
        .join("objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(oid);
    let size = fs::symlink_metadata(&path)
        .ok()
        .filter(|m| m.is_file() && !fsx::is_link(m))
        .map(|m| m.len());
    if size.is_some_and(|n| n > cap) {
        return Err(conflict(format!("the golden {repo} is over {cap} bytes")));
    }
    let bytes = if size.is_some() { fs::read(&path).ok() } else { None };
    match bytes {
        Some(b) if fsx::sha256_hex(&b) == oid => Ok(b),
        Some(_) => Err(conflict(format!(
            "the Git LFS object of the golden {repo} does not hash to its oid"
        ))),
        None => Err(conflict(format!(
            "the golden {repo} is a Git LFS object this repository has not fetched"
        ))),
    }
}

/// Makes a fresh `<root>/.evidence/<nonce>/`.
fn make_dir(root: &Path) -> Result<PathBuf, CasterError> {
    fs::create_dir_all(root).map_err(|e| io_err("create", root, &e))?;
    let base = root.join(STAGE_DIR);
    match fs::create_dir(&base) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_err("create", &base, &e)),
    }
    refuse_link(root, &base)?;
    if !fsx::real_dir(&base) {
        return Err(conflict(format!("{} is not a directory", slash(&base))));
    }
    let dir = base.join(caster_adopt::try_nonce()?);
    fs::create_dir(&dir).map_err(|e| io_err("create", &dir, &e))?;
    refuse_link(root, &dir)?;
    Ok(dir)
}

/// Writes every file into `dir`, create-new and read-only, its parents made one by one with no link on the way;
/// an evidence file is checked against its manifest line as it is read. Returns each file's hash and write time.
fn copy_all(
    root: &Path,
    dir: &Path,
    ops: &Path,
    files: BTreeMap<String, Source>,
) -> Result<BTreeMap<String, StagedFile>, CasterError> {
    let real = fs::canonicalize(dir).map_err(|e| io_err("read", dir, &e))?;
    let mut out = BTreeMap::new();
    for (rel, src) in files {
        let bytes = match src {
            Source::Bytes(b) => b,
            Source::File { path, sha256, bytes } => {
                refuse_link(ops, &path)?;
                let b = fs::read(&path).map_err(|e| io_err("read", &path, &e))?;
                if b.len() as u64 != bytes || fsx::sha256_hex(&b) != sha256 {
                    return Err(conflict(format!(
                        "{} changed since the proof: it does not hash to its manifest line",
                        slash(&path)
                    )));
                }
                b
            }
        };
        let mut at = dir.to_path_buf();
        let parts: Vec<&str> = rel.split('/').collect();
        for part in &parts[..parts.len() - 1] {
            at.push(part);
            match fs::create_dir(&at) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io_err("create", &at, &e)),
            }
            refuse_link(root, &at)?;
        }
        at.push(parts[parts.len() - 1]);
        let modified_ns = write_read_only(root, &real, &at, &bytes)?;
        out.insert(
            rel,
            StagedFile {
                sha256: fsx::sha256_hex(&bytes),
                modified_ns,
            },
        );
    }
    Ok(out)
}

/// Writes a new file (never one that is there, nor through a link in its place), then makes it read-only through its
/// own handle; returns its write time. The file is opened empty first, and nothing is written unless it is inside
/// `real` (the copy, canonical) with no link below `root` on the way: a directory swapped for a link meanwhile gets at
/// most an empty file, removed again.
fn write_read_only(root: &Path, real: &Path, path: &Path, bytes: &[u8]) -> Result<u64, CasterError> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| io_err("create", path, &e))?;
    let inside = fs::canonicalize(path).is_ok_and(|c| c.starts_with(real));
    if !inside || fsx::link_below(root, path).is_some() {
        drop(f);
        let _ = fs::remove_file(path);
        return Err(conflict(format!(
            "{} is not inside the evidence copy: a directory on its way changed while it was made",
            slash(path)
        )));
    }
    f.write_all(bytes).map_err(|e| io_err("write", path, &e))?;
    f.sync_all().map_err(|e| io_err("write", path, &e))?;
    let mut perm = f.metadata().map_err(|e| io_err("read", path, &e))?.permissions();
    perm.set_readonly(true);
    f.set_permissions(perm).map_err(|e| io_err("protect", path, &e))?;
    drop(f);
    // Read after the handle is closed: a file system may set the write time at the close.
    let m = fs::symlink_metadata(path).map_err(|e| io_err("read", path, &e))?;
    Ok(modified_ns(&m))
}

/// Whether `dir` is a copy's place under `root`: `<root>/.evidence/<nonce>`, the nonce 32 lowercase hex characters.
fn copy_dir_ok(root: &Path, dir: &Path) -> bool {
    dir.parent() == Some(root.join(STAGE_DIR).as_path())
        && dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Lists and hashes review step `step`'s copy against its listing (module docs): `Err(why)` when it is not exactly
/// what was staged (a file missing, extra or changed, a link, a listing that does not read). A step with no listing
/// had nothing staged: `Ok`.
pub(crate) fn recheck(ops: &Path, step: &str) -> Result<(), String> {
    let path = listing_path(ops, step);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("its listing {} cannot be read: {}", slash(&path), e.kind())),
    };
    let s: Staged =
        serde_json::from_slice(&bytes).map_err(|_| format!("its listing {} does not read", slash(&path)))?;
    let (root, dir) = (PathBuf::from(&s.root), PathBuf::from(&s.dir));
    if !copy_dir_ok(&root, &dir) {
        return Err(format!("its listing names {}, which is no evidence copy", s.dir));
    }
    if let Some(at) = fsx::link_below(&root, &dir) {
        return Err(format!("{} goes through the link {}", s.dir, slash(&at)));
    }
    if !fsx::real_dir(&dir) {
        return Err(format!("{} is gone", s.dir));
    }
    let (files, dirs) = list_tree(&dir).map_err(|e| e.message)?;
    let want: BTreeSet<&str> = s.files.keys().map(String::as_str).collect();
    if let Some(why) = listing_differs(&want, &files, &dirs) {
        return Err(why);
    }
    for (rel, p) in &files {
        let Some(was) = s.files.get(rel) else {
            return Err(format!("{rel} is an extra file"));
        };
        // A write shows in the write time even when the bytes are put back, and needs the read-only mark lifted.
        let m = fs::symlink_metadata(p).map_err(|e| format!("{rel} cannot be read: {}", e.kind()))?;
        let written = was.modified_ns != 0 && modified_ns(&m) != was.modified_ns;
        let now = fs::read(p).map(|b| fsx::sha256_hex(&b)).ok();
        if written || !m.permissions().readonly() || now.as_deref() != Some(was.sha256.as_str()) {
            return Err(format!("{rel} changed"));
        }
    }
    Ok(())
}

/// Refuses review step `step`'s copy when the review pins another commit (`sha`, the review packet's) than the lane
/// head its receipt measured: the reviewer would judge one commit by another's evidence. A step with no copy passes.
pub(crate) fn same_commit(ops: &Path, step: &str, sha: Option<&str>) -> Result<(), CasterError> {
    let Some(s) = read_listing(ops, step) else {
        return Ok(());
    };
    let pinned = sha.map(str::trim).unwrap_or_default();
    if pinned.eq_ignore_ascii_case(&s.lane_head) {
        return Ok(());
    }
    Err(conflict(format!(
        "the evidence copy is the proof of lane head {}, but the review packet's commit is {}",
        sha7(&s.lane_head),
        if pinned.is_empty() { "none" } else { sha7(pinned) }
    )))
}

/// The error of a review whose copy [`recheck`] refused before `review record`: nothing is recorded.
pub(crate) fn changed(why: &str) -> CasterError {
    conflict(format!(
        "the review's evidence copy is not what the engine staged ({why}), so the review was not recorded"
    ))
}

/// Removes review step `step`'s copy, when its listing names one; the listing stays.
pub(crate) fn remove(ops: &Path, step: &str) {
    if let Some(s) = read_listing(ops, step) {
        let (root, dir) = (PathBuf::from(&s.root), PathBuf::from(&s.dir));
        if copy_dir_ok(&root, &dir) && fsx::link_below(&root, &dir).is_none() {
            remove_tree(&dir);
        }
    }
}

/// Whether a review step's copy stays: the step may still run (running, waiting on the owner or a limit, or
/// cancelled to resume).
pub(crate) fn live(rec: &StepRecord) -> bool {
    rec.kind == StepKind::Review
        && (matches!(
            rec.state,
            StepState::Queued | StepState::Running | StepState::WaitingOwner | StepState::Limited
        ) || (rec.state == StepState::Cancelled && rec.resumable))
}

/// Removes every copy under `<root>/.evidence/` that no live review step of `steps` names ([`live`]); a link there
/// is removed itself, never followed.
pub(crate) fn sweep(ops: &Path, root: &Path, steps: &[StepRecord]) {
    let base = root.join(STAGE_DIR);
    if fsx::link_below(root, &base).is_some() || !fsx::real_dir(&base) {
        return;
    }
    let keep: BTreeSet<PathBuf> = steps
        .iter()
        .filter(|s| live(s))
        .filter_map(|s| read_listing(ops, &s.step))
        .map(|s| PathBuf::from(s.dir))
        .collect();
    let Ok(rd) = fs::read_dir(&base) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let canon = fs::canonicalize(&path).ok();
        if keep.contains(&path) || (canon.is_some() && keep.iter().any(|k| fs::canonicalize(k).ok() == canon)) {
            continue;
        }
        match fs::symlink_metadata(&path) {
            Ok(m) if fsx::is_link(&m) => {
                let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir(&path));
            }
            Ok(m) if m.is_dir() => remove_tree(&path),
            Ok(_) => {
                let _ = fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
}

/// How often the engine runs [`gc`], in seconds: once a day, at the first tick after a day went by.
pub const GC_EVERY_SECS: i64 = 24 * 60 * 60;

/// When the engine last ran [`gc`], `@ops/engine/evidence-gc.json`: engine-only, no schema.
const GC_FILE: &str = "evidence-gc.json";

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct GcMark {
    at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Runs [`gc`] when it did not run in the day before `now` (by `@ops/engine/evidence-gc.json`), then records `now`
/// there, whatever came of it: retention is best effort, and a run that failed is tried again the next day. `None`
/// when it was not due. The file is in the ops dir, which lane code can write (§7.9): a forged time keeps more
/// evidence for a day, or runs [`gc`] again, which removes only what it may.
pub(crate) fn gc_daily(
    ops: &Path,
    keep_days: u32,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Result<Vec<String>, CasterError>> {
    let mark = caster_state::engine::dir(ops).join(GC_FILE);
    let last: GcMark = caster_io::opsfs::read_json(&mark).unwrap_or_default();
    if last
        .at
        .is_some_and(|at| at <= now && now - at < chrono::Duration::seconds(GC_EVERY_SECS))
    {
        return None;
    }
    let out = gc(ops, keep_days, now);
    let _ = caster_io::opsfs::write_json(&mark, &GcMark { at: Some(now) });
    Some(out)
}

/// Whether `rec` may still read or write the evidence of its directory ([`evidence_dir_of`]): a proof step that may
/// run (its worker writes the bundle before its receipt is recorded), or a review step that may (it stages a copy from
/// the bundle at its start, and a resumed one stages afresh).
fn reads_evidence(rec: &StepRecord) -> bool {
    matches!(rec.kind, StepKind::Proof | StepKind::Review)
        && (matches!(
            rec.state,
            StepState::Queued | StepState::Running | StepState::WaitingOwner | StepState::Limited
        ) || (rec.state == StepState::Cancelled && rec.resumable))
}

/// The directory under `@ops/evidence/` whose bundles `rec`'s job writes or reads (`<dir>/<sha>/`,
/// `crate::proof`): its slice part, a slice ID or a job's own name (a debt job's `debt@<specialist>`), else, for a
/// proof step with no slice, the night job's (`caster_state::proof::NIGHTLY`). `None` for any other step with no slice.
fn evidence_dir_of(rec: &StepRecord) -> Option<&str> {
    match rec.slice.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => Some(s),
        _ if rec.kind == StepKind::Proof => Some(caster_state::proof::NIGHTLY),
        _ => None,
    }
}

/// Whether `dir`, an entry of `@ops/evidence/`, is the directory of a job that measures the integration head itself,
/// no slice's: the night job's (`caster_state::proof::NIGHTLY`), or one whose name holds `@` (a debt job's
/// `debt@<specialist>`, `crate::proof::DEBT_PREFIX`), which no slice ID holds.
fn job_dir(dir: &str) -> bool {
    dir == caster_state::proof::NIGHTLY || dir.contains('@')
}

/// The bundles of job directory `dir` ([`job_dir`]) that stay: no receipt of a slice names them, and the merge never
/// reads them. Its done proof steps ([`evidence_dir_of`]) measured them, each the commit it ran on (its `subject`, the
/// integration head it measured): the newest done step's bundle stays whatever its age (the night job's newest
/// receipt, which the failure card reports, or the measure a debt commit holds), and every other one until `keep_for`
/// after its step ended (a step with no end stays). A bundle no done step measured is read by nothing and goes.
fn job_keep(
    dir: &str,
    steps: &[StepRecord],
    now: chrono::DateTime<chrono::Utc>,
    keep_for: chrono::Duration,
) -> BTreeSet<String> {
    let done: Vec<&StepRecord> = steps
        .iter()
        .filter(|s| s.kind == StepKind::Proof && s.state == StepState::Done && evidence_dir_of(s) == Some(dir))
        .collect();
    let bundle = |s: &StepRecord| {
        s.proof.as_ref().map(|p| {
            let subject = p.subject.trim();
            if subject.is_empty() {
                p.integration.trim()
            } else {
                subject
            }
            .to_string()
        })
    };
    let mut keep: BTreeSet<String> = done.last().and_then(|s| bundle(s)).into_iter().collect();
    keep.extend(
        done.iter()
            .filter(|s| s.ended_at.is_none_or(|at| now < at + keep_for))
            .filter_map(|s| bundle(s)),
    );
    keep.retain(|b| !b.is_empty());
    keep
}

/// Every step record, each read whole: a record that is there and does not read (a sharing violation while it is
/// rewritten, a record lane code broke) is an error, never a step that is not there, since a step [`gc`] does not see
/// is a slice whose evidence it would take as idle. A missing steps directory has no step. A step's other files
/// (its listing `<step>.evidence.json`, its scratch `<step>.review.json`) are no records.
fn steps_whole(ops: &Path) -> Result<Vec<StepRecord>, CasterError> {
    let dir = caster_io::opsfs::steps_dir(ops);
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err("list", &dir, &e)),
    };
    let mut steps = Vec::new();
    for entry in rd {
        let path = entry.map_err(|e| io_err("list", &dir, &e))?.path();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(stem) = name.strip_suffix(".json").filter(|s| !s.is_empty()) else {
            continue;
        };
        match caster_io::opsfs::read_json::<StepRecord>(&path) {
            Some(rec) if rec.step == stem => steps.push(rec),
            // A step's other files beside its record are `<step>.<what>.json` (its listing, its scratch).
            _ if stem.contains('.') => {}
            _ => return Err(conflict(format!("the step record {} does not read now", slash(&path)))),
        }
    }
    steps.sort_by_key(|s| caster_io::opsfs::step_order(&s.step));
    Ok(steps)
}

/// The engine's `evidence gc` (docs/design/specialists.md §7.4), no op: of each slice's bundles under
/// `@ops/evidence/<ID>/` (a directory `<sha>` per commit its proof ran on, `<ID>/<subject>/` and, for the runs on the
/// integration head, `<ID>/<integration>/`), it removes
///
/// - for a slice not merged (no `merged` ledger line), every bundle but its latest: those of its newest proof receipt
///   that counts (`caster_io::receipts`: its `subject` and its `integration`), whatever their age. A bundle no such
///   receipt names is read by nothing (a review stages, `caster evidence file` reads and the ratchet's provenance
///   checks only a counted receipt's runs), so a slice with no receipt keeps none;
/// - for a merged slice, every bundle once `keep_days` went by since its newest `merged` line (`[proof]
///   evidence_keep_days`), and none before;
/// - for a job that measures the integration head itself, no slice's ([`job_dir`]: the night job's `nightly`, a debt
///   job's `debt@<specialist>`), every bundle but its newest done step's and those of its other done steps that ended
///   less than `keep_days` ago ([`job_keep`]); a `merged` line or a receipt under such a name counts for nothing.
///
/// It removes nothing of a directory that a proof or review step may still write or read ([`reads_evidence`],
/// [`evidence_dir_of`]: a slice's, the night job's for a proof step with no slice, a debt job's), and nothing at all
/// while a step record does not read ([`steps_whole`]). Only a directory named by a full SHA is a bundle; any
/// other entry stays. It never follows a link: an `evidence` directory that is or lies under a link is left whole, a
/// slice directory that is a link is skipped (and looked at again, with its real path, before each removal), and a
/// bundle that is a link is removed itself; a bundle's read-only files are made writable first ([`remove_tree`]). A
/// slice directory left empty goes too. Returns the bundles removed, as `<ID>/<sha>`, sorted. A ledger that cannot be
/// read removes nothing.
pub fn gc(ops: &Path, keep_days: u32, now: chrono::DateTime<chrono::Utc>) -> Result<Vec<String>, CasterError> {
    let root = ops.join(EVIDENCE_DIR);
    if fsx::link_below(ops, &root).is_some() || !fsx::real_dir(&root) {
        return Ok(Vec::new());
    }
    let real_root = fs::canonicalize(&root).map_err(|e| io_err("resolve", &root, &e))?;
    let mut filter = caster_io::ledger::Filter::default();
    filter.kinds = vec!["proof.ran".into(), "merged".into()];
    let ledger = caster_io::ledger::Ledger::open(ops)?.read(&filter)?;
    let steps = steps_whole(ops)?;
    let receipts = caster_io::receipts::Receipts::index(&ledger, &steps);
    let mut merged: BTreeMap<String, chrono::DateTime<chrono::Utc>> = BTreeMap::new();
    for l in &ledger {
        if let caster_contracts::ledger::Event::Merged(m) = &l.event {
            let at = merged.entry(m.id.trim().to_string()).or_insert(l.ts);
            *at = (*at).max(l.ts);
        }
    }
    let busy: BTreeSet<&str> = steps
        .iter()
        .filter(|s| reads_evidence(s))
        .filter_map(evidence_dir_of)
        .collect();
    let keep_for = chrono::Duration::days(i64::from(keep_days));
    let mut removed = Vec::new();
    let rd = fs::read_dir(&root).map_err(|e| io_err("read", &root, &e))?;
    for entry in rd.flatten() {
        let slice = entry.file_name().to_string_lossy().into_owned();
        let dir = entry.path();
        if !fsx::real_dir(&dir) || busy.contains(slice.as_str()) {
            continue;
        }
        let keep: Option<BTreeSet<String>> = match merged.get(&slice) {
            _ if job_dir(&slice) => Some(job_keep(&slice, &steps, now, keep_for)),
            Some(at) if now < *at + keep_for => None,
            Some(_) => Some(BTreeSet::new()),
            None => Some(
                receipts
                    .of(&slice)
                    .last()
                    .map(|r| BTreeSet::from([r.subject.trim().to_string(), r.integration.trim().to_string()]))
                    .unwrap_or_default(),
            ),
        };
        let Some(keep) = keep else {
            continue;
        };
        let Ok(bundles) = fs::read_dir(&dir) else {
            continue;
        };
        for b in bundles.flatten() {
            let name = b.file_name().to_string_lossy().into_owned();
            if !full_sha(&name) || keep.contains(&name) {
                continue;
            }
            // Looked at again right before each removal: the way from the ops dir to the slice's directory holds no
            // link, and the directory is still the evidence directory's own child.
            let inside = fs::canonicalize(&dir).is_ok_and(|c| c == real_root.join(&slice));
            if fsx::link_below(ops, &dir).is_some() || !inside {
                break;
            }
            let path = b.path();
            match fs::symlink_metadata(&path) {
                Ok(m) if fsx::is_link(&m) => {
                    if fs::remove_file(&path).or_else(|_| fs::remove_dir(&path)).is_err() {
                        continue;
                    }
                }
                Ok(m) if m.is_dir() => {
                    remove_tree(&path);
                    if fs::symlink_metadata(&path).is_ok() {
                        continue;
                    }
                }
                _ => continue,
            }
            removed.push(format!("{slice}/{name}"));
        }
        if fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_none()) {
            let _ = fs::remove_dir(&dir);
        }
    }
    removed.sort();
    Ok(removed)
}

/// Removes a copy: its files' read-only attribute cleared first (Windows refuses to delete a read-only file), never
/// through a link (a link inside is removed itself): each directory and file is looked at again, and must still be
/// inside the copy, right before it is read or its attribute changes.
fn remove_tree(dir: &Path) {
    let Ok(real) = fs::canonicalize(dir) else {
        return;
    };
    let inside = |p: &Path| {
        fs::symlink_metadata(p).is_ok_and(|m| !fsx::is_link(&m))
            && fs::canonicalize(p).is_ok_and(|c| c.starts_with(&real))
    };
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        if !inside(&d) {
            continue;
        }
        let Ok(rd) = fs::read_dir(&d) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(m) = fs::symlink_metadata(&path) else {
                continue;
            };
            if fsx::is_link(&m) {
                continue;
            }
            if m.is_dir() {
                todo.push(path);
            } else if inside(&path) {
                writable(&path, &m);
            }
        }
    }
    let _ = fs::remove_dir_all(dir);
}

#[cfg(windows)]
fn writable(path: &Path, m: &fs::Metadata) {
    let mut perm = m.permissions();
    if perm.readonly() {
        // Clears FILE_ATTRIBUTE_READONLY; the lint's concern (world-writable modes) is Unix's.
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        let _ = fs::set_permissions(path, perm);
    }
}

/// On Unix a read-only file in a writable directory is removed as it is.
#[cfg(not(windows))]
fn writable(_path: &Path, _m: &fs::Metadata) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_listing_differs_names_missing_extra_and_stray_dirs() {
        let want: BTreeSet<&str> = BTreeSet::from(["run/manifest.json", "run/sub/a.png"]);
        let file = |names: &[&str]| -> BTreeMap<String, PathBuf> {
            names.iter().map(|n| ((*n).to_string(), PathBuf::from(n))).collect()
        };
        let dirs = |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| (*n).to_string()).collect() };
        let all = file(&["run/manifest.json", "run/sub/a.png"]);
        assert_eq!(listing_differs(&want, &all, &dirs(&["run", "run/sub"])), None);
        assert_eq!(
            listing_differs(&want, &file(&["run/manifest.json"]), &dirs(&["run"])).as_deref(),
            Some("run/sub/a.png is missing")
        );
        let mut extra = all.clone();
        extra.insert("run/b.png".into(), PathBuf::new());
        assert_eq!(
            listing_differs(&want, &extra, &dirs(&["run", "run/sub"])).as_deref(),
            Some("run/b.png is an extra file")
        );
        assert_eq!(
            listing_differs(&want, &all, &dirs(&["run", "run/sub", "run/empty"])).as_deref(),
            Some("run/empty is an extra directory")
        );
    }

    #[test]
    fn evidence_lfs_pointer_names_its_oid_only_in_pointer_form() {
        let oid = "a".repeat(64);
        let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 12\n");
        assert_eq!(lfs_oid(pointer.as_bytes()), Some(oid.clone()));
        assert_eq!(lfs_oid(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(lfs_oid(format!("oid sha256:{oid}\n").as_bytes()), None, "no spec line");
        let short = "version https://git-lfs.github.com/spec/v1\noid sha256:abc\n";
        assert_eq!(lfs_oid(short.as_bytes()), None);
    }

    #[test]
    fn evidence_copy_dir_is_a_nonce_under_the_stage_dir() {
        let root = Path::new("/w");
        let nonce = "0123456789abcdef0123456789abcdef";
        assert!(copy_dir_ok(root, &root.join(STAGE_DIR).join(nonce)));
        assert!(!copy_dir_ok(root, &root.join(STAGE_DIR).join("x")));
        assert!(!copy_dir_ok(root, &root.join("G1-S1").join(nonce)));
        assert!(!copy_dir_ok(root, &root.join(STAGE_DIR)));
    }
}
