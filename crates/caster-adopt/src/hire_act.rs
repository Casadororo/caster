//! `caster specialist hire <ID> [--from build/hire/<ID>]`: the owner act that adopts a specialist from its draft
//! (docs/design/specialists.md §6.1) and opens its preparation slices.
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
//! 5. The charter slices it opens are worked out ([`preparation_slices`]): the Head's slice for each instrument or
//!    operator of the draft's preparation that the integration worktree lacks, then the preparation's own slices with
//!    their `depends`. The charter path opens them once without writing (`--plan`), against the config with the
//!    block in, so whatever it would refuse is refused before anything is written.
//! 6. The plan (unified diffs of `caster.toml` and of every new file, and the slices) is shown; it applies after
//!    `--yes` or a `y` on the terminal, as a journaled transaction, under the ops-dir lock.
//! 7. The paths are committed alone on the integration branch through the gate hook, which must exist (the lock
//!    released; the index is checked to hold nothing else first). When the commit fails, the index entries and the
//!    files are put back: nothing is hired. A failure reported after HEAD moved is never put back.
//! 8. Through the charter path (`ctx.providers.charter`, caster-state's `CharterOpening`, the only way a charter
//!    slice enters the plan), under one hold of the ops-dir lock: the act `owner.act {act: hire, specialist: <ID>,
//!    sha: <the commit>}`, one `charter.opened` record per slice naming the act's `ts`, then the plan; then the plan
//!    file is committed alone through the gate.
//!
//! The act needs the commit's SHA, so it comes after the commit; a failure between the two leaves the block and the
//! directory committed with no act and no slice, which changes nothing a lane may do (no record, no charter
//! exemption, CHARTER_SCOPE at merge). Running the same command again resumes it ([`resume`]): when the committed
//! block is the draft's, its directory is tracked and no hire act names its commit, it records the act and opens the
//! slices.

use crate::hire::{HireDraft, load_hire_draft, validate_hire_draft};
use crate::paths::{self, fwd, git_env, join_rel, project_journal};
use crate::ui;
use caster_contracts::adopt::SpecialistHireOutput;
use caster_contracts::config::{FindingLevel, ProjectConfig};
use caster_contracts::flow::Plan;
use caster_contracts::input::SpecialistHireInput;
use caster_contracts::ledger::{ActKind, Event, OwnerAct};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::{PROJECT_FILE, Project, is_charter_slice, is_specialist_id, lint_project, specialist_of};
use caster_core::conventions::{CommitKind, Conventions};
use caster_core::owner::HEAD;
use caster_io::fsx::{Txn, WriteMode};
use caster_io::gitx::Git;
use caster_io::ledger::{Filter, Ledger};
use caster_io::opsfs;
use caster_op::{Capability, CharterSlice, Ctx, OpenedCharter, ProjectHandle, Surface};
use caster_templates::PreparationNeed;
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

/// Refuses a surface whose provenance the act could not record: the charter path records it as `{tty: {user}}` from
/// the CLI and `{app: {}}` from the desktop app, and refuses any other, which the hire checks before it writes.
fn check_surface(ctx: &Ctx) -> Result<(), CasterError> {
    match ctx.surface {
        Surface::Cli | Surface::App => Ok(()),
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
    // What the preparation puts in the plan: the slices' titles and goals, and the needs' names, paths and purposes.
    let prep = &draft.preparation;
    let planned = prep
        .slice
        .iter()
        .flat_map(|s| [&s.title, &s.goal])
        .chain(prep.need.iter().flat_map(|n| [&n.name, &n.path, &n.purpose]));
    for text in planned {
        caster_formats::secrets::guard(text).map_err(|mut e| {
            e.message = format!("slices.toml of the hire: {}; take it out of the draft", e.message);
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
    check_surface(ctx)?;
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
    // The commits run the gate through this hook; without it the hire would commit ungated (R-GATE-01).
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

    let own = format!("{SPECIALISTS_DIR}/{id}");
    if base.specialists.contains_key(id) {
        let hired = Hired {
            root: &root,
            base: &base,
            draft: &draft,
            dir: &dir,
            own: &own,
        };
        return resume(ctx, p, &hired);
    }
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

    // The charter slices, opened once without writing against the config with the block in: what the charter path
    // refuses is refused now, before anything is written.
    let ctx_after = with_config(ctx, &after);
    let slices = preparation_slices(&draft, &after, &root, &planned(p, &after, &root)?);
    let mut rehearsal = ctx_after.clone();
    rehearsal.opts.plan = true;
    let would = open_slices(&rehearsal, id, None, &slices)?;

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
    out.slices = would.slices;
    out.plan_subject = would.subject;
    if !ui::confirmed(
        ctx,
        &out.plan,
        &format!(
            "{}Hire {id}: write these files and commit them on {}, then record the act and open these slices?",
            slices_text(&out.slices),
            out.branch
        ),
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
    let opened = open_slices(&ctx_after, id, Some(&sha), &slices).map_err(|e| not_opened(p, id, &sha, e))?;
    fill(&mut out, opened);
    Ok(out)
}

/// What a hire whose commit is made has, for [`resume`].
struct Hired<'a> {
    root: &'a Path,
    /// The integration worktree's config, which holds the specialist already.
    base: &'a ProjectConfig,
    draft: &'a HireDraft,
    dir: &'a Path,
    /// `specialists/<id>`.
    own: &'a str,
}

/// A hire whose commit was made but whose act and slices were not recorded (the charter path failed after the
/// commit), run again: the committed block must be the draft's, the integration branch must hold the commit this hire
/// made ([`hire_commit`]), and the ledger no hire act of the specialist for that commit (the charter path writes the
/// act before any record, so no act means nothing of the opening was written; it checks again under its lock). Then
/// the act is recorded, naming that commit, and the slices are opened, as the hire would have done; nothing is
/// written to the work tree. Anything else is a specialist the project has already.
fn resume(ctx: &Ctx, p: &ProjectHandle, h: &Hired) -> Result<SpecialistHireOutput, CasterError> {
    let id = h.draft.id.as_str();
    let hired_already = |m: String| CasterError::new(ErrorCode::TxnConflict, m);
    if h.base.specialists.get(id) != Some(&h.draft.section) {
        return Err(usage(format!(
            "{id} is already a specialist of the project, and its block in {PROJECT_FILE} is not the draft's"
        )));
    }
    let Some(sha) = hire_commit(ctx, h.root, h.draft, h.own)? else {
        return Err(hired_already(format!(
            "{id} is already a specialist of the project, and no commit of the integration branch is this draft's \
             hire ({PROJECT_FILE} and exactly the draft's files under {})",
            h.own
        )));
    };
    if hire_recorded(&p.ops_dir, id, Some(&sha))? {
        return Err(hired_already(format!(
            "{id} is hired already: the hire act of commit {} is recorded (caster charter open {id} \"<goal>\" opens \
             another charter slice)",
            sha.get(..7).unwrap_or(&sha)
        )));
    }
    let ctx_after = with_config(ctx, h.base);
    let slices = preparation_slices(h.draft, h.base, h.root, &planned(p, h.base, h.root)?);
    let mut rehearsal = ctx_after.clone();
    rehearsal.opts.plan = true;
    let would = open_slices(&rehearsal, id, Some(&sha), &slices)?;
    let mut out = SpecialistHireOutput::default();
    out.id = id.to_string();
    out.template = h.draft.template.clone();
    out.draft = fwd(h.dir.strip_prefix(&p.main_root).unwrap_or(h.dir));
    out.resumed = true;
    out.branch = h.base.git.integration_branch.trim().to_string();
    out.sha = sha.clone();
    out.subject = git_text(ctx, h.root, &["log", "-1", "--format=%s", &sha], "log")?
        .trim()
        .to_string();
    out.slices = would.slices;
    out.plan_subject = would.subject;
    if !ui::confirmed_text(
        ctx,
        &slices_text(&out.slices),
        &format!(
            "{id} was committed in {} with no hire act: record the act and open these slices?",
            sha.get(..7).unwrap_or(&sha)
        ),
    ) {
        return Ok(out);
    }
    let opened = open_slices(&ctx_after, id, Some(&sha), &slices).map_err(|e| not_opened(p, id, &sha, e))?;
    fill(&mut out, opened);
    Ok(out)
}

/// The commit this hire made, if the integration branch holds it: among the latest commits on HEAD that added files
/// under `own` (`specialists/<id>`), the newest that changed nothing but `caster.toml` and exactly the draft's files
/// there, each as the draft has it (line endings aside). A later commit that added a file there (an owner's, a
/// charter slice's merge) is not the hire's.
fn hire_commit(ctx: &Ctx, root: &Path, draft: &HireDraft, own: &str) -> Result<Option<String>, CasterError> {
    let norm = |t: &str| t.replace("\r\n", "\n").trim_end_matches('\n').to_string();
    let log = git_text(
        ctx,
        root,
        &[
            "--literal-pathspecs",
            "log",
            "-n",
            "20",
            "--format=%H",
            "--diff-filter=A",
            "HEAD",
            "--",
            own,
        ],
        "log",
    )?;
    let mut want: Vec<String> = draft.files.iter().map(|f| format!("{own}/{}", f.path)).collect();
    want.push(PROJECT_FILE.to_string());
    want.sort();
    for sha in log.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let changed = git_text(
            ctx,
            root,
            &["diff-tree", "--no-commit-id", "--name-only", "-r", "-z", "--root", sha],
            "diff-tree",
        )?;
        let mut got: Vec<String> = changed
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect();
        got.sort();
        if got != want {
            continue;
        }
        let same = draft.files.iter().all(|f| {
            git_text(ctx, root, &["show", &format!("{sha}:{own}/{}", f.path)], "show")
                .is_ok_and(|t| norm(&t) == norm(&f.content))
        });
        if same {
            return Ok(Some(sha.to_string()));
        }
    }
    Ok(None)
}

/// `ctx` with the project's config as the hire leaves it, which the charter path reads the new specialist from.
fn with_config(ctx: &Ctx, cfg: &ProjectConfig) -> Ctx {
    let mut c = ctx.clone();
    if let Some(p) = c.project.as_mut() {
        p.config = cfg.clone();
    }
    c
}

/// The plan as the integration worktree (or the ops dir, for an `@ops/` plan) holds it; none when there is no file.
fn planned(p: &ProjectHandle, cfg: &ProjectConfig, root: &Path) -> Result<Plan, CasterError> {
    let rel = cfg.paths.plan.trim();
    let path = match rel.strip_prefix("@ops/") {
        Some(rest) => join_rel(&p.ops_dir, rest),
        None => join_rel(root, rel),
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => caster_formats::plan::parse(&text).map_err(|e| e.into_error(ErrorCode::ConfigInvalid)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Plan::default()),
        Err(e) => Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot read {}: {}", path.display(), e.kind()),
        )),
    }
}

/// The title of the Head's slice for a need: `Instrument <name>: <path>` or `Operator <name>: <path>`.
fn need_title(n: &PreparationNeed) -> String {
    let kind = if n.kind.trim() == "operator" {
        "Operator"
    } else {
        "Instrument"
    };
    format!("{kind} {}: {}", n.name.trim(), n.path.trim())
}

/// The Head's slice a preparation slice waits for: one planned already, or one of the list by index.
enum HeadSlice {
    Planned(String),
    Listed(usize),
}

/// The charter slices a hire opens (docs/design/specialists.md §6.1), in order: first the Head's slice for each
/// instrument or operator of the preparation that nothing holds at its path in the integration worktree and that no
/// planned slice of the Head's charter track builds already (one with the same title, which the slice waits for
/// instead), then the preparation's own slices, each waiting for the earlier ones its `depends` name and for the
/// Head's slices of the needs it is `needed_by`. The draft's slice IDs fix only the order and the depends: each slice
/// takes the next step of its track (on a new track, the IDs the draft names). Each carries its goal for its brief:
/// a preparation slice its own `goal`, a Head's slice the `purpose` of the need it opens for.
fn preparation_slices(draft: &HireDraft, cfg: &ProjectConfig, root: &Path, plan: &Plan) -> Vec<CharterSlice> {
    let mut out: Vec<CharterSlice> = Vec::new();
    let mut waits: Vec<(&str, HeadSlice)> = Vec::new();
    for n in &draft.preparation.need {
        if std::fs::symlink_metadata(join_rel(root, &n.path)).is_ok() {
            continue;
        }
        let title = need_title(n);
        let head_slice = plan
            .slice
            .iter()
            .find(|s| {
                s.title.trim() == title && is_charter_slice(cfg, &s.id) && specialist_of(cfg, &s.id) == Some(HEAD)
            })
            .map(|s| HeadSlice::Planned(s.id.trim().to_string()));
        let wait = match head_slice {
            Some(planned) => planned,
            None => match out.iter().position(|c| c.title == title) {
                Some(i) => HeadSlice::Listed(i),
                None => {
                    let mut c = CharterSlice::default();
                    c.specialist = HEAD.to_string();
                    c.title = title;
                    c.goal = n.purpose.trim().to_string();
                    out.push(c);
                    HeadSlice::Listed(out.len() - 1)
                }
            },
        };
        waits.push((n.needed_by.trim(), wait));
    }
    let first = out.len();
    let listed = &draft.preparation.slice;
    for (k, s) in listed.iter().enumerate() {
        let mut c = CharterSlice::default();
        c.specialist = draft.id.clone();
        c.title = s.title.trim().to_string();
        c.goal = s.goal.trim().to_string();
        for d in &s.depends {
            if let Some(j) = listed[..k].iter().position(|e| e.id == *d) {
                c.after.push(first + j);
            }
        }
        for (by, wait) in &waits {
            if *by != s.id {
                continue;
            }
            match wait {
                HeadSlice::Planned(id) if !c.depends.contains(id) => c.depends.push(id.clone()),
                HeadSlice::Listed(i) if !c.after.contains(i) => c.after.push(*i),
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

/// Opens `slices` through the charter path as the act `hire {id, sha}` (no SHA yet when the hire only shows what it
/// would open), the plan file committed after unless it lives in the ops dir (`@ops/`), which no commit holds.
fn open_slices(ctx: &Ctx, id: &str, sha: Option<&str>, slices: &[CharterSlice]) -> Result<OpenedCharter, CasterError> {
    let mut act = OwnerAct::default();
    act.act = ActKind::Hire;
    act.specialist = Some(id.to_string());
    act.sha = sha.map(str::to_string);
    let commit = ctx
        .project()
        .is_ok_and(|p| !p.config.paths.plan.trim().starts_with("@ops/"));
    ctx.providers.charter.open(ctx, OP, act, slices, commit)
}

/// The output's act, slices and plan commit from what the charter path opened.
fn fill(out: &mut SpecialistHireOutput, opened: OpenedCharter) {
    out.recorded = opened.recorded;
    out.act = Some(opened.act);
    out.slices = opened.slices;
    out.plan_subject = opened.subject;
    out.plan_sha = opened.sha;
}

/// Whether the ledger holds a hire act of `id`: for commit `sha` when given, else for any commit.
fn hire_recorded(ops_dir: &Path, id: &str, sha: Option<&str>) -> Result<bool, CasterError> {
    let mut f = Filter::default();
    f.kinds = vec!["owner.act".into()];
    Ok(Ledger::open(ops_dir)?.read(&f)?.into_iter().any(|l| {
        matches!(&l.event, Event::OwnerAct(a) if a.act == ActKind::Hire
            && a.specialist.as_deref() == Some(id)
            && sha.is_none_or(|sha| a.sha.as_deref() == Some(sha)))
    }))
}

/// The error of a charter path that failed after the hire commit. When the act is not recorded, nothing of the
/// opening is (the act comes first): the error says to run the hire again, which resumes it. When it is, the charter
/// path's own error says what is left (a plan commit the gate refused, say), and `charter open` opens a slice the
/// failure left out.
fn not_opened(p: &ProjectHandle, id: &str, sha: &str, mut e: CasterError) -> CasterError {
    let short = sha.get(..7).unwrap_or(sha);
    if hire_recorded(&p.ops_dir, id, Some(sha)).unwrap_or(false) {
        e.message = format!(
            "{id} is hired in commit {short} and its hire act is recorded, but opening its slices did not finish: {} \
             (`caster specialist show {id}` lists its charter slices; `caster charter open {id} \"<goal>\"` opens one)",
            e.message
        );
        return e;
    }
    e.message = format!(
        "{id} is hired in commit {}, but its act and preparation slices were not recorded: {}; run `caster specialist \
         hire {id}` again to record them",
        sha.get(..7).unwrap_or(sha),
        e.message
    );
    e
}

/// The slices a hire opens, one per line, with what each waits for, and under it its goal, each line after `> `
/// as the slice's brief step quotes it; then a blank line.
fn slices_text(slices: &[caster_contracts::flow::PlannedSlice]) -> String {
    let mut text = String::new();
    for s in slices {
        text.push_str(&format!("  open {} {}", s.id, s.title));
        if !s.depends.is_empty() {
            text.push_str(&format!(" (after {})", s.depends.join(", ")));
        }
        text.push('\n');
        for line in s.goal.lines() {
            text.push_str(format!("    > {line}").trim_end());
            text.push('\n');
        }
    }
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// Stages `rels` and commits them through the gate hook in `hooks`, refused when anything else is staged by then;
/// with caster's hook, also when the worktree holds anything else, and put back when no pass is recorded for the
/// commit's tree (`Git::commit_gated`).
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
    git.commit_gated(subject, "", trailers, hooks)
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
