//! `caster specialist hire <ID> [--from build/hire/<ID>]`: the owner act that adopts a specialist from its draft
//! (docs/design/specialists.md §6.1). Opening the specialist's preparation slices is a later step (SP9.d).
//!
//! 1. Owner only: the owner capability (the `Effect::Owner` wrapper checks it first), no agent marker, and a surface
//!    whose provenance is known (the CLI's terminal, the desktop app's owner check).
//! 2. The draft is read only from `build/hire/<ID>/` of the main checkout: the ID passes the specialist ID grammar
//!    (CFG032) before it is joined to a path, `build`, `build/hire` and the draft are each a real directory (no
//!    link, no junction), and `--from`, when given, must name that same directory. The loader refuses links and
//!    other odd files inside it ([`crate::load_hire_draft`]).
//! 3. Every text the hire commits (the block and each file of the directory) passes the secret lint (R-SECRET-01).
//! 4. The writes go to the integration worktree, on the integration branch, with nothing else staged, `caster.toml`
//!    committed and unchanged, and no `specialists/<ID>` there yet. The block must add no error or warning to the
//!    project's validation ([`crate::validate_hire_draft`], then `caster_core::config::lint_project` of the new file,
//!    the checks `config validate` and `doctor` run). It is appended to `caster.toml` as the draft wrote it (its
//!    comments kept; `schema` raised to what the block needs), and the new file must parse to the old one plus
//!    exactly `specialists.<ID>`, so no line of the draft can land in another table.
//! 5. The plan (unified diffs of `caster.toml` and of every new file) is shown; it applies after `--yes` or a `y` on
//!    the terminal, as a journaled transaction, under the ops-dir lock.
//! 6. The paths are committed alone on the integration branch through the gate hook, which must exist (the lock
//!    released; the index is checked to hold nothing else first). When the commit fails, the index entries and the
//!    files are put back: nothing is hired. A failure reported after HEAD moved is never put back.
//! 7. The act `owner.act {act: hire, specialist: <ID>, sha: <the commit>}` is recorded.

use crate::hire::{HireDraft, load_hire_draft, validate_hire_draft};
use crate::paths::{self, fwd, git_env, join_rel, project_journal};
use crate::ui;
use caster_contracts::adopt::SpecialistHireOutput;
use caster_contracts::config::FindingLevel;
use caster_contracts::input::SpecialistHireInput;
use caster_contracts::ledger::{
    ActKind, AppProvenance, Event, LedgerLine, OwnerAct, Provenance, Role, Source, TtyProvenance,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{PROJECT_FILE, Project, is_specialist_id, lint_project};
use caster_core::conventions::{CommitKind, Conventions};
use caster_io::fsx::{Txn, WriteMode};
use caster_io::gitx::Git;
use caster_io::ledger::Ledger;
use caster_io::opsfs;
use caster_op::{Capability, Ctx, EnvFacts, ProjectHandle, Surface};
use std::path::{Path, PathBuf};

/// The op name the act is recorded under.
const OP: &str = "specialist.hire";
/// Where drafts live, under the main checkout: `build/hire/<ID>/`.
const DRAFTS: [&str; 2] = ["build", "hire"];
/// The specialists' directories, under the integration worktree.
const SPECIALISTS_DIR: &str = "specialists";

fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// The name a terminal act records: the first of `USERNAME`, `USER` and `LOGNAME` that is set.
fn user_name(env: &EnvFacts) -> String {
    ["USERNAME", "USER", "LOGNAME"]
        .iter()
        .filter_map(|k| env.get(k))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("owner")
        .to_string()
}

/// The provenance and source of the act on this context's surface: `{tty: {user}}` and `{cli, role: owner}` from
/// the CLI, `{app: {}}` and `{app: true}` from the desktop app; any other surface is refused.
fn origin(ctx: &Ctx) -> Result<(Provenance, Source), CasterError> {
    match ctx.surface {
        Surface::Cli => {
            let mut tty = TtyProvenance::default();
            tty.user = user_name(&ctx.env);
            Ok((Provenance::Tty(tty), Source::cli(OP, Role::Owner)))
        }
        Surface::App => Ok((Provenance::App(AppProvenance::default()), Source::app())),
        other => Err(CasterError::new(
            ErrorCode::CapabilityDenied,
            format!("a hire is not recorded from the {other:?} surface"),
        )),
    }
}

/// A link: a symbolic link, or on Windows any reparse point (a junction, a mount point).
fn is_link(m: &std::fs::Metadata) -> bool {
    if m.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// The draft directory `build/hire/<id>` of the main checkout, each part a real directory; `from` (relative to
/// `cwd`) must name the same directory.
fn draft_dir(main_root: &Path, cwd: &Path, id: &str, from: Option<&str>) -> Result<PathBuf, CasterError> {
    let shown = format!("{}/{id}", DRAFTS.join("/"));
    let mut at = main_root.to_path_buf();
    for part in DRAFTS.iter().copied().chain([id]) {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.is_dir() && !is_link(&m) => {}
            Ok(_) => {
                return Err(usage(format!(
                    "{} in the main checkout is a link or a file, not a directory: a hire reads its draft only from \
                     the real directory {shown}",
                    fwd(at.strip_prefix(main_root).unwrap_or(&at))
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!(
                        "no hire draft at {shown} in the main checkout ({}): draft it there first",
                        fwd(main_root)
                    ),
                ));
            }
            Err(e) => {
                return Err(CasterError::new(
                    ErrorCode::Io,
                    format!("cannot read {}: {}", at.display(), e.kind()),
                ));
            }
        }
    }
    if let Some(from) = from.map(str::trim).filter(|f| !f.is_empty()) {
        let given = Path::new(from);
        let given = if given.is_absolute() {
            given.to_path_buf()
        } else {
            cwd.join(given)
        };
        let same = match (std::fs::canonicalize(&given), std::fs::canonicalize(&at)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if !same {
            return Err(usage(format!(
                "--from {from} is not {shown} of the main checkout ({}): a hire reads its draft only from there",
                fwd(main_root)
            )));
        }
    }
    Ok(at)
}

/// The integration worktree: `git.integration_worktree`, else the main root.
fn integration_dir(p: &ProjectHandle) -> PathBuf {
    let w = p.config.git.integration_worktree.trim();
    if w.is_empty() {
        return p.main_root.clone();
    }
    let path = PathBuf::from(w);
    if path.is_absolute() {
        path
    } else {
        p.main_root.join(path)
    }
}

/// Runs git in `dir`; stdout, or `GIT_FAILED` naming `what`.
fn git_text(ctx: &Ctx, dir: &Path, args: &[&str], what: &str) -> Result<String, CasterError> {
    let out = paths::git(&ctx.env, dir, args)?;
    if out.code == Some(0) {
        Ok(out.stdout)
    } else {
        Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "git {what} failed: {}",
                out.stderr
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("no output")
            ),
        ))
    }
}

/// The secret lint over every text the hire commits (R-SECRET-01): the block and each file, named on a hit.
fn lint_texts(draft: &HireDraft) -> Result<(), CasterError> {
    let named = std::iter::once(("specialist.toml".to_string(), &draft.config_block)).chain(
        draft
            .files
            .iter()
            .map(|f| (format!("{SPECIALISTS_DIR}/{}/{}", draft.id, f.path), &f.content)),
    );
    for (name, text) in named {
        caster_formats::secrets::guard(text).map_err(|mut e| {
            e.message = format!("{name} of the hire: {}; take it out of the draft", e.message);
            e
        })?;
    }
    Ok(())
}

/// `<what>: <id> <key>: <message>` for each finding, joined.
fn findings_text(findings: &[caster_contracts::config::ConfigFinding]) -> String {
    findings
        .iter()
        .map(|f| format!("{} {}: {}", f.id, f.key, f.message))
        .collect::<Vec<_>>()
        .join("; ")
}

/// `old` with the draft's block appended after a blank line, in the file's line endings, and `schema` set to
/// `raise_to` when given (its comments kept).
fn with_block(old: &str, block: &str, raise_to: Option<u32>) -> Result<String, CasterError> {
    let mut text = old.to_string();
    if let Some(n) = raise_to {
        let mut doc: toml_edit::DocumentMut = old.parse().map_err(|e: toml_edit::TomlError| {
            CasterError::new(ErrorCode::ConfigInvalid, format!("caster.toml: {}", e.message()))
        })?;
        let decor = doc.get("schema").and_then(|i| i.as_value()).map(|v| v.decor().clone());
        let mut v = toml_edit::Value::from(i64::from(n));
        if let Some(d) = decor {
            *v.decor_mut() = d;
        }
        doc["schema"] = toml_edit::Item::Value(v);
        text = doc.to_string();
    }
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let body = block.replace("\r\n", "\n");
    let body = body.trim_matches('\n');
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push_str(nl);
        }
        text.push_str(nl);
    }
    text.push_str(&body.replace('\n', nl));
    text.push_str(nl);
    Ok(text)
}

/// Refuses a new `caster.toml` that is not the old one plus exactly `specialists.<id>` (and `schema` raised to
/// `raise_to`): a draft line before its own header, or a header the file already has, would otherwise land
/// elsewhere.
fn check_only_the_block(old: &str, new: &str, block: &str, id: &str, raise_to: Option<u32>) -> Result<(), CasterError> {
    let invalid = |m: String| CasterError::new(ErrorCode::ConfigInvalid, m);
    let old_t: toml::Table = old
        .parse()
        .map_err(|e: toml::de::Error| invalid(format!("caster.toml: {}", e.message())))?;
    let new_t: toml::Table = new.parse().map_err(|e: toml::de::Error| {
        invalid(format!(
            "the draft's block does not fit into caster.toml ({}): write it as [specialists.{id}] and its own \
             subtables only",
            e.message()
        ))
    })?;
    let block_t: toml::Table = block
        .parse()
        .map_err(|e: toml::de::Error| usage(format!("specialist.toml does not parse: {}", e.message())))?;
    let section = block_t
        .get("specialists")
        .and_then(|s| s.get(id))
        .cloned()
        .ok_or_else(|| usage(format!("specialist.toml has no [specialists.{id}] table")))?;
    let mut expected = old_t;
    if let Some(n) = raise_to {
        expected.insert("schema".into(), toml::Value::Integer(i64::from(n)));
    }
    let specialists = expected
        .entry("specialists")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    match specialists.as_table_mut() {
        Some(t) if !t.contains_key(id) => {
            t.insert(id.to_string(), section);
        }
        _ => {
            return Err(invalid(format!(
                "caster.toml's [specialists] cannot take [specialists.{id}]"
            )));
        }
    }
    if new_t != expected {
        return Err(invalid(format!(
            "appended to caster.toml, the draft's block changes more than [specialists.{id}]: start it with the \
             [specialists.{id}] header, with no key before it"
        )));
    }
    Ok(())
}

/// `caster specialist hire`.
pub(crate) fn run(ctx: &Ctx, input: SpecialistHireInput) -> Result<SpecialistHireOutput, CasterError> {
    ctx.caps.require(Capability::OwnerAct)?;
    caster_op::refuse_agent_writer(&ctx.env, "specialist hire")?;
    let (provenance, source) = origin(ctx)?;
    let p = ctx.project()?;
    let id = input.id.as_str();
    if !is_specialist_id(id) {
        return Err(usage(format!(
            "{id:?} is not a specialist ID: a lower-case letter, then up to 31 lower-case letters, digits or `-` \
             (CFG032)"
        )));
    }
    let dir = draft_dir(&p.main_root, &ctx.cwd, id, input.from.as_deref())?;
    let draft = load_hire_draft(&dir, id)?;
    // Again once read: a directory swapped for a link while the loader read it is refused too.
    draft_dir(&p.main_root, &ctx.cwd, id, None)?;
    lint_texts(&draft)?;

    // The integration worktree, on its branch, with nothing staged and a committed, unchanged caster.toml.
    let root = integration_dir(p);
    if let (Ok(r), Ok(d)) = (std::fs::canonicalize(&root), std::fs::canonicalize(&dir))
        && r.starts_with(&d)
    {
        return Err(usage("the integration worktree lies inside the draft directory"));
    }
    // The trusted config: the integration worktree's file, the one the hire changes.
    let file = root.join(PROJECT_FILE);
    let base = Project::load(&file)?.cfg;
    let git = Git::open_with(&root, git_env(&ctx.env))?;
    let branch = base.git.integration_branch.trim().to_string();
    let current = git.current_branch()?;
    if current.as_deref() != Some(branch.as_str()) {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "the integration worktree is on {}, not {branch}; the hire commits on {branch}",
                current.as_deref().unwrap_or("a detached HEAD")
            ),
        ));
    }
    let staged = git.staged_paths()?;
    if !staged.is_empty() {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "other changes are staged in the integration worktree ({}); the hire's commit holds its own files only",
                caster_io::text::one_line(&staged.join(", "), 120)
            ),
        ));
    }
    let status = git_text(
        ctx,
        &root,
        &[
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--",
            PROJECT_FILE,
        ],
        "status",
    )?;
    if !status.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "{PROJECT_FILE} in the integration worktree is not committed as it is; commit or discard that change \
                 first, the hire commits its own block only"
            ),
        ));
    }
    let own = format!("{SPECIALISTS_DIR}/{id}");
    let own_dir = join_rel(&root, &own);
    match std::fs::symlink_metadata(&own_dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!("{own} exists in the integration worktree: a hire writes a new directory"),
            ));
        }
    }
    let tracked = git_text(ctx, &root, &["--literal-pathspecs", "ls-files", "--", &own], "ls-files")?;
    if !tracked.trim().is_empty() {
        return Err(CasterError::new(
            ErrorCode::TxnConflict,
            format!("{own} is tracked on {branch}: a hire writes a new directory"),
        ));
    }
    // The commit runs the gate through this hook; without it the hire would commit ungated (R-GATE-01).
    let hooks = join_rel(&p.main_root, &base.git.hooks_path);
    if !hooks.join("pre-commit").is_file() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!(
                "the gate hook {}/pre-commit is missing, and the hire commits only through the gate",
                fwd(&hooks)
            ),
        )
        .with_run("caster gate install"));
    }

    // The block, validated as the loader and the project's lint check it.
    let added: Vec<_> = validate_hire_draft(&draft, &base)?
        .into_iter()
        .filter(|f| f.level != FindingLevel::Info)
        .collect();
    if !added.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "the draft's block is not valid in this project: {}",
                findings_text(&added)
            ),
        ));
    }
    let old = std::fs::read_to_string(&file)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", file.display(), e.kind())))?;
    let mut after = base.clone();
    after.specialists.insert(id.to_string(), draft.section.clone());
    let raise_to = (base.schema < after.schema_needed()).then(|| after.schema_needed());
    let new = with_block(&old, &draft.config_block, raise_to)?;
    check_only_the_block(&old, &new, &draft.config_block, id, raise_to)?;
    let before = lint_project(&old, Some(&root));
    let added: Vec<_> = lint_project(&new, Some(&root))
        .into_iter()
        .filter(|f| f.level != FindingLevel::Info)
        .filter(|f| !before.contains(f))
        .collect();
    if !added.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            format!(
                "with the draft's block, caster.toml would not validate: {}",
                findings_text(&added)
            ),
        ));
    }

    // The plan: caster.toml and every new file, as unified diffs.
    let journal = project_journal(&p.ops_dir);
    let mut txn = Txn::begin(&journal, "hire")?
        .with_git_env(git_env(&ctx.env))
        .confine(&root);
    txn.write(&file, new.into_bytes(), WriteMode::Replace);
    let mut rels = vec![PROJECT_FILE.to_string()];
    for f in &draft.files {
        if f.path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == ".." || s.contains(['\\', ':']))
        {
            return Err(CasterError::new(
                ErrorCode::Internal,
                format!("{} is not a plain relative path", f.path),
            ));
        }
        let rel = format!("{own}/{}", f.path);
        txn.write(
            &join_rel(&root, &rel),
            f.content.clone().into_bytes(),
            WriteMode::Create,
        );
        rels.push(rel);
    }
    let mut plan = txn.try_plan()?;
    crate::init::relativise(&mut plan, &root);

    let conv = Conventions::from_project(&base)?;
    let kind = CommitKind::Owner;
    let mut out = SpecialistHireOutput::default();
    out.id = id.to_string();
    out.template = draft.template.clone();
    out.draft = fwd(dir.strip_prefix(&p.main_root).unwrap_or(&dir));
    out.from_template = draft.from_template.clone();
    out.plan = plan;
    out.subject = conv.subject_at(&kind, &format!("hire {id}"), None, ctx.now().date_naive());
    out.branch = branch.clone();
    if !ui::confirmed(
        ctx,
        &out.plan,
        &format!("Hire {id}: write these files and commit them on {}?", out.branch),
    ) {
        return Ok(out);
    }

    // What a failed commit puts back, read before anything is written: the index entries and HEAD.
    let mut entries = Vec::new();
    for rel in &rels {
        entries.push((rel.clone(), git.index_entry(rel)?));
    }
    let head = git.head()?;
    // Apply under the ops-dir lock (the journal lives there), then commit without it: the gate may take minutes.
    let txn_id = txn.id().to_string();
    let result = {
        let _lock = opsfs::lock(&p.ops_dir)?;
        txn.apply()?
    };
    let committed = commit_alone(ctx, &root, &git, &rels, &out.subject, &conv.trailers(&kind), &hooks);
    let sha = match committed {
        Ok(sha) => sha,
        Err(e) => {
            // A commit that reports a failure after HEAD moved is judged by what HEAD now holds, never undone.
            match git.head() {
                Ok(now) if now != head => {
                    let mut changed = git.changed_paths(&format!("{head}..{now}")).unwrap_or_default();
                    changed.sort();
                    let mut ours = rels.clone();
                    ours.sort();
                    if changed != ours || git.rev_parse(&format!("{now}~1")).ok().as_deref() != Some(head.as_str()) {
                        let mut e = e;
                        e.message = format!(
                            "the hire commit reported a failure ({}), but {branch} moved from {} to {}: nothing was \
                             put back and no act recorded; check `git log` in the integration worktree",
                            e.message,
                            head.get(..7).unwrap_or(&head),
                            now.get(..7).unwrap_or(&now)
                        );
                        return Err(e);
                    }
                    now
                }
                _ => return Err(put_back(ctx, &git, &entries, &journal, &txn_id, &own, e)),
            }
        }
    };
    out.result = Some(result);
    out.sha = sha.clone();
    record_act(ctx, &p.ops_dir, id, &sha, provenance, source).map(|act| {
        out.act = Some(act);
        out.recorded = true;
        out
    })
}

/// Stages `rels` and commits them through the gate hook in `hooks`, refused when anything else is staged by then.
fn commit_alone(
    ctx: &Ctx,
    root: &Path,
    git: &Git,
    rels: &[String],
    subject: &str,
    trailers: &[(String, String)],
    hooks: &Path,
) -> Result<String, CasterError> {
    let mut add: Vec<&str> = vec!["--literal-pathspecs", "add", "--"];
    add.extend(rels.iter().map(String::as_str));
    git_text(ctx, root, &add, "add")?;
    let staged = git.staged_paths()?;
    let others: Vec<&str> = staged
        .iter()
        .map(String::as_str)
        .filter(|s| !rels.iter().any(|r| r == s))
        .collect();
    if !others.is_empty() {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "other changes were staged in the integration worktree while the hire ran ({})",
                caster_io::text::one_line(&others.join(", "), 120)
            ),
        ));
    }
    git.commit(subject, "", trailers, hooks)
}

/// After a commit that did not happen: the index entries and the transaction put back. The error says what is left.
fn put_back(
    ctx: &Ctx,
    git: &Git,
    entries: &[(String, Option<caster_io::gitx::IndexEntry>)],
    journal: &Path,
    txn_id: &str,
    own: &str,
    mut e: CasterError,
) -> CasterError {
    for (rel, entry) in entries {
        let _ = git.restore_index_entry(rel, entry.as_ref());
    }
    let back = Txn::rollback_with_env(journal, txn_id, &git_env(&ctx.env));
    e.message = match back {
        Ok(_) => format!(
            "the hire commit failed: {}; nothing was hired: caster.toml and {own}/ are as they were",
            e.message
        ),
        Err(r) => format!(
            "the hire commit failed: {}; putting caster.toml and {own}/ back failed too ({}): run `caster rollback \
             {txn_id}`",
            e.message, r.message
        ),
    };
    e
}

/// Appends `owner.act {act: hire, specialist, sha}` with its provenance; a failure names the commit made.
fn record_act(
    ctx: &Ctx,
    ops_dir: &Path,
    id: &str,
    sha: &str,
    provenance: Provenance,
    source: Source,
) -> Result<OwnerAct, CasterError> {
    let mut act = OwnerAct::default();
    act.act = ActKind::Hire;
    act.specialist = Some(id.to_string());
    act.sha = Some(sha.to_string());
    act.provenance = Some(provenance);
    let line = LedgerLine::new(ctx.now(), source, Event::OwnerAct(act.clone()));
    Ledger::open(ops_dir)
        .and_then(|l| l.append_line(&line))
        .map_err(|mut e| {
            e.message = format!(
                "{id} is hired in commit {}, but the hire act was not recorded: {}",
                sha.get(..7).unwrap_or(sha),
                e.message
            );
            e
        })?;
    Ok(act)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "[specialists.alpha]\nname = \"Alpha\"\n";

    #[test]
    fn hire_with_block_appends_after_a_blank_line_and_raises_the_schema() {
        let old = "# the project\nschema = 1 # kept\n\n[project]\nid = \"p\"\n";
        let new = with_block(old, BLOCK, Some(2)).unwrap();
        assert_eq!(
            new,
            "# the project\nschema = 2 # kept\n\n[project]\nid = \"p\"\n\n[specialists.alpha]\nname = \"Alpha\"\n"
        );
        check_only_the_block(old, &new, BLOCK, "alpha", Some(2)).unwrap();
        // CRLF files keep CRLF; a file without a final newline gets one first.
        let new = with_block("schema = 2\r\n[project]\r\nid = \"p\"", BLOCK, None).unwrap();
        assert_eq!(
            new,
            "schema = 2\r\n[project]\r\nid = \"p\"\r\n\r\n[specialists.alpha]\r\nname = \"Alpha\"\r\n"
        );
    }

    #[test]
    fn hire_block_that_would_land_in_another_table_is_refused() {
        let old = "schema = 2\n\n[owner]\nvocative = false\n";
        // A dotted key before any header attaches to [owner] once appended.
        let block = "specialists.alpha.name = \"Alpha\"\n";
        let new = with_block(old, block, None).unwrap();
        let e = check_only_the_block(old, &new, block, "alpha", None).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
        // A [specialists] header the file already has does not parse.
        let old = "schema = 2\n\n[specialists]\n\n[specialists.head]\nname = \"Head\"\n";
        let block = "[specialists]\n[specialists.alpha]\nname = \"Alpha\"\n";
        let new = with_block(old, block, None).unwrap();
        let e = check_only_the_block(old, &new, block, "alpha", None).unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid, "{e:?}");
        // The plain block beside an existing specialist passes.
        let new = with_block(old, BLOCK, None).unwrap();
        check_only_the_block(old, &new, BLOCK, "alpha", None).unwrap();
    }
}
