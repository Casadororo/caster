//! The brief ops (architecture §6.6, §8.2): `brief new`, `brief lint`, `brief show`, `brief commit`, and the
//! committed brief that lanes, `accept` and `merge finish` read.
//!
//! **A brief counts only once committed.** [`committed`] reads it from the integration branch at the last commit
//! that changed it; an edited copy in a lane worktree is never read. `brief lint` and `brief commit` work on the
//! working copy in the integration worktree, where briefs are written before they are committed.
//!
//! **Secret lint.** A brief is free text that ends up committed: `brief new` and `brief commit` refuse a text
//! that matches a secret pattern (`SECRET_DETECTED`, naming the pattern class only), and `brief lint` reports it
//! as a `SECRET` finding.
//!
//! **Exam items** (docs/design/specialists.md §7.3). The lint reads the exams at the integration branch's head
//! through git ([`crate::exam`]), never a working copy: BR011 checks each `proof:` line against the items of the
//! exam its item names (`<specialist>.<name>`, a specialist of the trusted config), and BR010 asks for a line per
//! item the slice's class requires (its plan entry's class, in the exam of the slice's specialist). No class, no
//! specialist or no usable exam: no BR010. `brief new` writes those lines into the skeleton.

use crate::exam;
use crate::site::{Site, git_raw, git_text, short, slash, usage};
use caster_contracts::flow::{
    AcceptanceKind, Brief, BriefCommitOutput, BriefLint, BriefLintRow, BriefMode, BriefNewOutput, BriefShow,
    LintFinding, PlannedSlice,
};
use caster_contracts::input::{BriefCommitInput, BriefLintInput, BriefNewInput, BriefShowInput};
use caster_contracts::proof::ExamItem;
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::specialist_of;
use caster_core::conventions::CommitKind;
use caster_formats::brief::{self as fbrief, LintCtx};
use caster_formats::exam::{is_item_name, item_specialist};
use caster_formats::{plan, secrets};
use caster_io::fsx::atomic_write;
use caster_io::text::one_line;
use caster_op::Ctx;
use caster_policy::Actor;
use caster_templates::TemplateCtx;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The rule of a secret-pattern finding in `brief lint`.
pub const SECRET_RULE: &str = "SECRET";

/// The rule of a brief that does not parse.
pub const PARSE_RULE: &str = "PARSE";

/// The rule of a brief that still holds a placeholder of the skeleton `brief new` writes: a `<title>`, or an
/// acceptance line whose whole value is a `<...>` placeholder, which would otherwise lint clean and then run.
pub const PLACEHOLDER_RULE: &str = "PLACEHOLDER";

/// A brief committed on the integration branch.
#[derive(Debug, Clone)]
pub(crate) struct Committed {
    /// Repository-relative, with forward slashes.
    pub path: String,
    /// The last commit of the integration branch that changed it.
    pub commit: String,
    pub text: String,
    pub brief: Brief,
}

/// The brief of `id` as committed on the integration branch; `None` when it is not there. A committed brief that
/// does not parse is `BRIEF_LINT`.
pub(crate) fn committed(site: &Site, id: &str) -> Result<Option<Committed>, CasterError> {
    let Some(commit) = site.brief_commit(id)? else {
        return Ok(None);
    };
    let path = site.brief_rel(id);
    let git = site.git_at(site.main_root())?;
    let Some(text) = git.show_file(&commit, &path)? else {
        return Ok(None);
    };
    let brief = fbrief::parse(&text).map_err(|e| {
        CasterError::new(
            ErrorCode::BriefLint,
            format!("the brief {path} at {} does not parse: {e}", short(&commit, 7)),
        )
    })?;
    Ok(Some(Committed {
        path,
        commit,
        text,
        brief,
    }))
}

/// The brief at a given commit (`git show <commit>:<path>`), for `accept` and `merge finish`.
pub(crate) fn at_commit(site: &Site, id: &str, commit: &str) -> Result<Committed, CasterError> {
    let path = site.brief_rel(id);
    let git = site.git_at(site.main_root())?;
    let Some(text) = git.show_file(commit, &path)? else {
        return Err(CasterError::new(
            ErrorCode::BriefUncommitted,
            format!("{path} is not in commit {}", short(commit, 7)),
        ));
    };
    let brief = fbrief::parse(&text).map_err(|e| {
        CasterError::new(
            ErrorCode::BriefLint,
            format!("the brief {path} at {} does not parse: {e}", short(commit, 7)),
        )
    })?;
    Ok(Committed {
        path,
        commit: commit.to_string(),
        text,
        brief,
    })
}

/// The working copy of a brief in the integration worktree, when it exists.
pub(crate) fn working_copy(site: &Site, id: &str) -> Option<String> {
    std::fs::read_to_string(site.integration.join(site.brief_rel(id))).ok()
}

/// The plan entry of a slice (`paths.plan` in the integration worktree), when it is planned there.
pub(crate) fn plan_entry(site: &Site, id: &str) -> Option<PlannedSlice> {
    let text = std::fs::read_to_string(site.integration.join(site.cfg.paths.plan.trim())).ok()?;
    plan::parse(&text).ok()?.slice.into_iter().find(|s| s.id == id)
}

/// The integration branch's head commit, in full; `None` when the branch has none or git fails.
fn integration_head(site: &Site) -> Option<String> {
    let rev = format!("{}^{{commit}}", site.branch_ref());
    git_raw(site.ctx, site.main_root(), &["rev-parse", "--verify", "--quiet", &rev])
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string())
        .filter(|h| !h.is_empty())
}

/// The class of slice `id`, from its plan entry; `None` for none.
fn class_of(site: &Site, id: &str) -> Option<String> {
    plan_entry(site, id)
        .map(|p| p.class.trim().to_string())
        .filter(|c| !c.is_empty())
}

/// The items the class of slice `id` requires in its specialist's exam at `head` (BR010), by name, in the class's
/// order: the plan entry's class, the slice's specialist under the trusted config. `None` when the slice has no
/// class or no specialist, or the exam cannot be used ([`exam::required_at`]).
fn required_names(site: &Site, id: &str, class: &str, head: &str) -> Option<Vec<String>> {
    let specialist = specialist_of(&site.cfg, id)?;
    let items = exam::required_at(site.ctx, site.main_root(), head, specialist, class)?;
    Some(items.into_iter().map(|(name, _)| name).collect())
}

/// The items the `proof:` lines of `brief` may name (BR011): every item of the exam at `head` of each specialist of
/// the trusted config a line's item names. An exam that cannot be used, or no head, adds none.
fn proof_items(site: &Site, brief: &Brief, head: Option<&str>) -> BTreeMap<String, ExamItem> {
    let named: BTreeSet<&str> = brief
        .acceptance
        .iter()
        .filter(|c| c.kind == AcceptanceKind::Proof)
        .filter_map(|c| c.text.split_whitespace().next())
        .filter_map(item_specialist)
        .filter(|s| site.cfg.specialists.contains_key(*s))
        .collect();
    let mut out = BTreeMap::new();
    let Some(head) = head else {
        return out;
    };
    for specialist in named {
        let Some(exam) = exam::exam_at(site.ctx, site.main_root(), head, specialist) else {
            continue;
        };
        out.extend(
            exam.items
                .into_iter()
                .filter(|(name, _)| is_item_name(name, specialist)),
        );
    }
    out
}

/// The findings of one brief: `BR001` … `BR011` under the project's `[brief]`, grammar and exams at the integration
/// head (module docs), and the secret lint.
pub(crate) fn lint_brief(
    site: &Site,
    brief: &Brief,
    file_id: Option<&str>,
    text: &str,
) -> Result<Vec<LintFinding>, CasterError> {
    let g = site.grammar();
    let is_id = |s: &str| g.is_id(s);
    let mut lc = LintCtx::new(&is_id);
    lc.file_id = file_id;
    let has_proof = brief.acceptance.iter().any(|c| c.kind == AcceptanceKind::Proof);
    let class = class_of(site, file_id.unwrap_or(&brief.id));
    let head = if has_proof || class.is_some() {
        integration_head(site)
    } else {
        None
    };
    let items = has_proof.then(|| proof_items(site, brief, head.as_deref()));
    let required = match (&class, &head) {
        (Some(class), Some(head)) => required_names(site, file_id.unwrap_or(&brief.id), class, head),
        _ => None,
    };
    lc.items = items.as_ref();
    lc.required = required.as_deref();
    let mut findings = fbrief::lint(brief, &site.cfg.brief, &lc);
    findings.extend(placeholders(brief));
    findings.extend(policy_refused(site, brief));
    for hit in secrets::scan(text) {
        findings.push(LintFinding::new(
            SECRET_RULE,
            format!("the text matches the {} pattern", hit.class),
            Some(hit.line),
        ));
    }
    Ok(findings)
}

/// BR009 as the merge reads it: the `run:` lines the merger's policy refuses in the integration worktree, with the
/// check the acceptance runs before anything is spawned ([`crate::accept::policy_refusal`]), a line the policy's
/// parser cannot read included, in the worktree and on the branch where `merge finish` runs it. A line BR009 already
/// refuses on its own text, or a placeholder, is not reported twice.
fn policy_refused(site: &Site, brief: &Brief) -> Vec<LintFinding> {
    let lines: Vec<_> = brief
        .acceptance
        .iter()
        .filter(|c| c.kind == AcceptanceKind::Run && !is_placeholder(&c.text))
        .filter(|c| fbrief::run_line_violation(&c.text).is_none())
        .collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let dir = site.integration.as_path();
    let spec = site.ctx.providers.policy.spec(site.ctx, Actor::Merger, Some(dir));
    let branch = site.git_at(dir).ok().and_then(|g| g.current_branch().ok().flatten());
    lines
        .into_iter()
        .filter_map(|c| {
            let why = crate::accept::policy_refusal(&spec, &c.text, dir, branch.as_deref())?;
            Some(LintFinding::new(
                fbrief::BR009,
                format!(
                    "`run:` line is refused by the merger's policy ({why}); keep `run:` lines plain commands and \
                     put any logic in a script under the slice's paths"
                ),
                Some(c.line),
            ))
        })
        .collect()
}

/// Whether a value is a whole skeleton placeholder such as `<title>` or `<a command that must pass>`.
fn is_placeholder(v: &str) -> bool {
    let v = v.trim();
    v.len() > 2 && v.starts_with('<') && v.ends_with('>')
}

/// The skeleton placeholders a brief still holds ([`PLACEHOLDER_RULE`]).
fn placeholders(brief: &Brief) -> Vec<LintFinding> {
    let mut out = Vec::new();
    if is_placeholder(&brief.title) {
        out.push(LintFinding::new(
            PLACEHOLDER_RULE,
            format!("the title is still the placeholder {}", brief.title.trim()),
            Some(1),
        ));
    }
    for c in brief.acceptance.iter().filter(|c| is_placeholder(&c.text)) {
        out.push(LintFinding::new(
            PLACEHOLDER_RULE,
            format!(
                "the acceptance line is still the placeholder {}",
                one_line(c.text.trim(), 80)
            ),
            Some(c.line),
        ));
    }
    out
}

/// The lint row of one brief text.
fn lint_row(site: &Site, id: &str, path: &str, text: &str) -> Result<BriefLintRow, CasterError> {
    let mut row = BriefLintRow::default();
    row.id = id.to_string();
    row.path = path.to_string();
    match fbrief::parse(text) {
        Ok(b) => {
            row.words = b.words;
            row.findings = lint_brief(site, &b, Some(id), text)?;
        }
        Err(e) => {
            let line = match &e {
                caster_formats::FormatError::Syntax { line, .. } => Some(*line),
                _ => None,
            };
            row.findings.push(LintFinding::new(PARSE_RULE, e.to_string(), line));
        }
    }
    Ok(row)
}

/// `brief new <ID>`: writes the brief skeleton into the integration worktree.
pub(crate) fn new_op(ctx: &Ctx, input: BriefNewInput) -> Result<BriefNewOutput, CasterError> {
    // The engine's brief step writes no brief itself: the engine commits its output (E3).
    caster_op::refuse_agent_writer(&ctx.env, "brief new")?;
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let rel = site.brief_rel(&id.raw);
    let path = site.integration.join(&rel);
    if path.exists() {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!("{rel} exists; edit it, or remove it first"),
        )
        .with_run(&format!("caster brief show {}", id.raw)));
    }
    let title = plan_entry(&site, &id.raw)
        .map(|p| p.title.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "<title>".to_string());
    let effort = site
        .cfg
        .roles
        .lane
        .effort
        .clone()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| "high".to_string());
    let mode = match input.mode {
        BriefMode::Spike => "SPIKE",
        _ => "FULL",
    };
    // The `proof:` lines BR010 asks for, one per item the slice's class requires at the integration head.
    let proof = class_of(&site, &id.raw)
        .and_then(|class| Some((class, integration_head(&site)?)))
        .and_then(|(class, head)| required_names(&site, &id.raw, &class, &head))
        .unwrap_or_default();
    let tctx = TemplateCtx::new()
        .with("id", json!(id.raw))
        .with("title", json!(title))
        .with("mode", json!(mode))
        .with("executor", json!(fbrief::DEFAULT_EXECUTOR))
        .with("effort", json!(effort))
        .with("proof", json!(proof));
    let text = caster_templates::render("process/briefs/_TEMPLATE.md.j2", &tctx)?;
    secrets::guard(&text)?;
    let mut out = BriefNewOutput::default();
    out.id = id.raw.clone();
    out.path = rel;
    out.mode = input.mode;
    if ctx.plan_only() {
        return Ok(out);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CasterError::new(
                ErrorCode::Io,
                format!("cannot create {}: {}", parent.display(), e.kind()),
            )
        })?;
    }
    atomic_write(&path, text.as_bytes())?;
    Ok(out)
}

/// The briefs under `paths.briefs` in the integration worktree: `(id, relative path)`, sorted, without the
/// `_TEMPLATE.md` and other files whose name starts with `_`.
fn all_briefs(site: &Site) -> Vec<(String, String)> {
    let dir = site.integration.join(site.cfg.paths.briefs.trim());
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".md")?;
            (!stem.starts_with('_') && !stem.is_empty()).then(|| (stem.to_string(), site.brief_rel(stem)))
        })
        .collect();
    out.sort();
    out
}

/// `brief lint [<ID>|--all]`: the findings of the working copies in the integration worktree (the committed copy
/// when a brief has no working copy).
pub(crate) fn lint_op(ctx: &Ctx, input: BriefLintInput) -> Result<BriefLint, CasterError> {
    let site = Site::open(ctx)?;
    let mut out = BriefLint::default();
    if input.all {
        for (id, rel) in all_briefs(&site) {
            let text = std::fs::read_to_string(site.integration.join(&rel))
                .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {rel}: {}", e.kind())))?;
            out.briefs.push(lint_row(&site, &id, &rel, &text)?);
        }
    } else {
        let raw = input.id.as_deref().unwrap_or("").trim();
        if raw.is_empty() {
            return Err(usage("give a slice ID, or --all"));
        }
        let id = site.slice(raw)?;
        let rel = site.brief_rel(&id.raw);
        let text = match working_copy(&site, &id.raw) {
            Some(t) => t,
            None => match committed(&site, &id.raw) {
                Ok(Some(c)) => c.text,
                Ok(None) => {
                    return Err(
                        CasterError::new(ErrorCode::NotFound, format!("no brief for {} ({rel})", id.raw))
                            .with_run(&format!("caster brief new {}", id.raw)),
                    );
                }
                Err(e) => return Err(e),
            },
        };
        out.briefs.push(lint_row(&site, &id.raw, &rel, &text)?);
    }
    out.ok = out.briefs.iter().all(|b| b.findings.is_empty());
    Ok(out)
}

/// `brief show <ID>`: the brief committed on the integration branch (else the working copy, with no commit), or
/// one of its sections.
pub(crate) fn show_op(ctx: &Ctx, input: BriefShowInput) -> Result<BriefShow, CasterError> {
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let rel = site.brief_rel(&id.raw);
    let (text, commit) = if let Some(f) = &input.from_transcript {
        (brief_from_transcript(ctx, f, &id.raw)?, None)
    } else if let Some(c) = committed(&site, &id.raw)? {
        (c.text, Some(c.commit))
    } else if let Some(t) = working_copy(&site, &id.raw) {
        (t, None)
    } else {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no brief for {} ({rel})", id.raw),
        ));
    };
    let brief = fbrief::parse(&text)
        .map_err(|e| CasterError::new(ErrorCode::BriefLint, format!("the brief {rel} does not parse: {e}")))?;
    let mut out = BriefShow::default();
    out.id = id.raw.clone();
    out.path = rel;
    out.commit = commit;
    out.text = match input.section.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            let s = fbrief::section(&brief, name).ok_or_else(|| {
                CasterError::new(
                    ErrorCode::NotFound,
                    format!("the brief of {} has no section `{}`", id.raw, one_line(name, 40)),
                )
            })?;
            format!("## {}\n{}", s.name, s.body)
        }
        None => text,
    };
    out.brief = brief;
    Ok(out)
}

/// The newest copy of `id`'s brief in a transcript: the last string in it that holds a `# <ID>: ...` title and
/// parses as that slice's brief, cut at the end of an enclosing code fence.
fn brief_from_transcript(ctx: &Ctx, path: &Path, id: &str) -> Result<String, CasterError> {
    let strings = ctx.providers.transcripts.texts(path);
    let title = format!("# {id}:");
    strings
        .iter()
        .rev()
        .filter_map(|s| extract_brief(s, &title))
        .find(|b| fbrief::parse(b).is_ok_and(|p| p.id == id))
        .ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("no brief for {id} in the transcript {}", path.display()),
            )
        })
}

/// The brief inside a text: from its title line to the end, or to the fence that encloses it.
fn extract_brief(s: &str, title: &str) -> Option<String> {
    let s = s.replace("\r\n", "\n");
    let start = s
        .match_indices(title)
        .map(|(i, _)| i)
        .find(|i| *i == 0 || s.as_bytes()[i - 1] == b'\n')?;
    let before = &s[..start];
    let fence = before
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .filter(|l| l.starts_with("```") || l.starts_with("~~~"))
        .map(|l| l.chars().take_while(|c| *c == '`' || *c == '~').collect::<String>());
    let body = &s[start..];
    let mut out = String::new();
    let mut inner: Option<String> = None;
    for line in body.lines() {
        let t = line.trim();
        if let Some(f) = &fence {
            if inner.is_none() && t.starts_with(f.as_str()) && t.chars().all(|c| c == '`' || c == '~') {
                break;
            }
            if let Some(open) = &inner {
                if t.starts_with(open.as_str()) && t.chars().all(|c| c == '`' || c == '~') {
                    inner = None;
                }
            } else if t.starts_with("```") || t.starts_with("~~~") {
                inner = Some(t.chars().take_while(|c| *c == '`' || *c == '~').collect());
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    Some(out)
}

/// `brief commit <ID>... -m SUMMARY`: commits the briefs' working copies on the integration branch, with the brief
/// subject and trailers, through the main root's hooks.
pub(crate) fn commit_op(ctx: &Ctx, input: BriefCommitInput) -> Result<BriefCommitOutput, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "brief commit")?;
    let site = Site::open(ctx)?;
    let summary = input.summary.trim();
    if summary.is_empty() {
        return Err(usage("give the commit summary: -m \"<summary>\""));
    }
    secrets::guard(summary)?;
    let mut ids = Vec::new();
    for raw in input.ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let id = site.slice(raw)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(usage("give the slice IDs whose briefs to commit"));
    }
    let git = site.integration_git()?;
    let top = git.toplevel().to_path_buf();
    let current = git.current_branch()?;
    if current.as_deref() != Some(site.branch()) {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "the integration worktree {} is on {}, not {}",
                slash(&top),
                current.as_deref().unwrap_or("a detached HEAD"),
                site.branch()
            ),
        )
        .with_run(&format!("git -C {} switch {}", slash(&top), site.branch())));
    }
    let mut rels: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for id in &ids {
        let rel = site.brief_rel(&id.raw);
        let text = std::fs::read_to_string(top.join(&rel)).map_err(|_| {
            CasterError::new(ErrorCode::NotFound, format!("no brief for {} ({rel})", id.raw))
                .with_run(&format!("caster brief new {}", id.raw))
        })?;
        secrets::guard(&text)?;
        let row = lint_row(&site, &id.raw, &rel, &text)?;
        for f in &row.findings {
            problems.push(format!(
                "{} {}{}: {}",
                id.raw,
                f.rule,
                f.line.map(|l| format!(" line {l}")).unwrap_or_default(),
                f.message
            ));
        }
        rels.push(rel);
    }
    if !problems.is_empty() {
        return Err(CasterError::new(
            ErrorCode::BriefLint,
            format!(
                "the brief lint finds {} problem(s): {}",
                problems.len(),
                problems.join("; ")
            ),
        )
        .with_run(&format!(
            "caster brief lint {}",
            ids.iter().map(|i| i.raw.as_str()).collect::<Vec<_>>().join(" ")
        )));
    }
    let staged = git_text(ctx, &top, &["diff", "--cached", "--name-only", "-z", "--no-renames"])?;
    let others: Vec<&str> = staged
        .split('\0')
        .filter(|p| !p.is_empty() && !rels.iter().any(|r| r == p))
        .collect();
    if !others.is_empty() {
        return Err(CasterError::new(
            ErrorCode::DirtyTree,
            format!(
                "other changes are staged in the integration worktree ({}); a brief commit holds briefs only",
                one_line(&others.join(", "), 120)
            ),
        ));
    }
    let kind = CommitKind::Brief { ids: ids.clone() };
    let subject = site.conv.subject_at(&kind, summary, None, ctx.now().date_naive());
    let trailers = site.conv.trailers(&kind);
    let mut out = BriefCommitOutput::default();
    out.ids = ids.iter().map(|i| i.raw.clone()).collect();
    out.subject = subject.clone();
    if ctx.plan_only() {
        return Ok(out);
    }
    // The briefs' index entries before they are staged, put back when the commit does not happen or does not stay.
    let before = rels
        .iter()
        .map(|rel| git.index_entry(rel).map(|e| (rel.as_str(), e)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut add: Vec<&str> = vec!["add", "--"];
    add.extend(rels.iter().map(String::as_str));
    git_text(ctx, &top, &add)?;
    let mut quiet: Vec<&str> = vec!["diff", "--cached", "--quiet", "--no-ext-diff", "--"];
    quiet.extend(rels.iter().map(String::as_str));
    if git_raw(ctx, &top, &quiet)?.code == Some(0) {
        return Err(usage(format!(
            "nothing to commit: the briefs of {} are committed and unchanged",
            out.ids.join(", ")
        )));
    }
    let hooks = site.main_root().join(site.cfg.git.hooks_path.trim());
    // Through the gate hook, and only with a pass recorded for the commit's exact tree: another file in the
    // integration worktree (another slice's brief, say) refuses it before it runs. A commit that stayed though it
    // reports an error (HEAD moved) keeps its index.
    let head = git.head().ok();
    out.sha = git.commit_gated(&subject, "", &trailers, &hooks).inspect_err(|_| {
        if git.head().ok() == head {
            for (rel, entry) in &before {
                let _ = git.restore_index_entry(rel, entry.as_ref());
            }
        }
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_extract_from_fenced_and_plain_text() {
        let brief = "# G1-S2: Parse\n<!-- caster mode=FULL executor=claude effort=high -->\n## Goal\nx\n\
                     ## Acceptance\n```acceptance\nrun: cargo test\n```\n## Effort\nlow\n";
        let fenced = format!("Here it is:\n\n```markdown\n{brief}```\n\nDone.");
        assert_eq!(extract_brief(&fenced, "# G1-S2:").as_deref(), Some(brief));
        let plain = brief.to_string();
        assert_eq!(extract_brief(&plain, "# G1-S2:").as_deref(), Some(brief));
        assert!(extract_brief("see # G1-S2: inline", "# G1-S2:").is_none());
    }
}
