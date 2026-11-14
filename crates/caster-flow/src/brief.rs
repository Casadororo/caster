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

use crate::site::{Site, git_raw, git_text, short, slash, usage};
use caster_contracts::config::ProjectExecutor;
use caster_contracts::flow::{
    Brief, BriefCommitOutput, BriefLint, BriefLintRow, BriefMode, BriefNewOutput, BriefShow, LintFinding, PlannedSlice,
};
use caster_contracts::input::{BriefCommitInput, BriefLintInput, BriefNewInput, BriefShowInput};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::conventions::CommitKind;
use caster_formats::brief::{self as fbrief, LintCtx};
use caster_formats::{plan, secrets};
use caster_io::fsx::atomic_write;
use caster_io::text::one_line;
use caster_op::Ctx;
use caster_templates::TemplateCtx;
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;

/// The rule of a secret-pattern finding in `brief lint`.
pub const SECRET_RULE: &str = "SECRET";

/// The rule of a brief that does not parse.
pub const PARSE_RULE: &str = "PARSE";

/// The rule of a brief that still holds a placeholder of the skeleton `brief new` writes: a `<title>`, or an
/// acceptance line whose whole value is a `<...>` placeholder, which would otherwise lint clean and then run.
pub const PLACEHOLDER_RULE: &str = "PLACEHOLDER";

/// The most a transcript read by `brief show --from-transcript` may hold.
const MAX_TRANSCRIPT: u64 = 256 * 1024 * 1024;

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

/// The leak terms of an executor brief besides the static ones: the ops root, the Claude home, the user config
/// dir and the primary repository's absolute path (architecture §12.4), in native and forward-slash forms.
fn primary_terms(site: &Site) -> Vec<String> {
    let ctx = site.ctx;
    let mut paths = vec![caster_core::config::ops_root(&ctx.user), site.main_root().to_path_buf()];
    if let Some(h) = &ctx.claude_home {
        paths.push(h.clone());
    }
    if let Some(dir) = ctx.user_file.as_deref().and_then(Path::parent) {
        paths.push(dir.to_path_buf());
    }
    let mut out: Vec<String> = Vec::new();
    for p in paths {
        for s in [p.to_string_lossy().into_owned(), slash(&p)] {
            let s = s.trim_end_matches(['/', '\\']).to_string();
            if s.len() > 3 && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// The executor a lint applies: the one asked for (which must be one of `[executors]`), else the brief's own when
/// the project allows it.
fn lint_executor<'a>(
    site: &'a Site,
    asked: Option<&str>,
    brief: &Brief,
) -> Result<Option<&'a ProjectExecutor>, CasterError> {
    if let Some(name) = asked.map(str::trim).filter(|n| !n.is_empty()) {
        return site.cfg.executors.get(name).map(Some).ok_or_else(|| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("no executor named {} in [executors] of caster.toml", one_line(name, 40)),
            )
        });
    }
    Ok(site.cfg.executors.get(brief.executor.trim()))
}

/// The findings of one brief: `BR001` … `BR009` under the project's `[brief]` and grammar, and the secret lint.
pub(crate) fn lint_brief(
    site: &Site,
    brief: &Brief,
    file_id: Option<&str>,
    executor: Option<&str>,
    text: &str,
) -> Result<Vec<LintFinding>, CasterError> {
    let g = site.grammar();
    let is_id = |s: &str| g.is_id(s);
    let exec = lint_executor(site, executor, brief)?;
    let terms = if exec.is_some() {
        primary_terms(site)
    } else {
        Vec::new()
    };
    let mut lc = LintCtx::new(&is_id);
    lc.file_id = file_id;
    lc.executor = exec;
    lc.forbidden = &terms;
    let mut findings = fbrief::lint(brief, &site.cfg.brief, &lc);
    findings.extend(placeholders(brief));
    for hit in secrets::scan(text) {
        findings.push(LintFinding::new(
            SECRET_RULE,
            format!("the text matches the {} pattern", hit.class),
            Some(hit.line),
        ));
    }
    Ok(findings)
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
fn lint_row(
    site: &Site,
    id: &str,
    path: &str,
    text: &str,
    executor: Option<&str>,
) -> Result<BriefLintRow, CasterError> {
    let mut row = BriefLintRow::default();
    row.id = id.to_string();
    row.path = path.to_string();
    match fbrief::parse(text) {
        Ok(b) => {
            row.words = b.words;
            row.findings = lint_brief(site, &b, Some(id), executor, text)?;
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
    let site = Site::open(ctx)?;
    let id = site.slice(&input.id)?;
    let executor = match input.executor.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        Some(name) => {
            if !site.cfg.executors.contains_key(name) {
                return Err(CasterError::new(
                    ErrorCode::NotFound,
                    format!("no executor named {} in [executors] of caster.toml", one_line(name, 40)),
                )
                .with_run("caster init --executor <N>"));
            }
            name.to_string()
        }
        None => fbrief::DEFAULT_EXECUTOR.to_string(),
    };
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
    let tctx = TemplateCtx::new()
        .with("id", json!(id.raw))
        .with("title", json!(title))
        .with("mode", json!(mode))
        .with("executor", json!(executor))
        .with("effort", json!(effort));
    let text = caster_templates::render("process/briefs/_TEMPLATE.md.j2", &tctx)?;
    secrets::guard(&text)?;
    let mut out = BriefNewOutput::default();
    out.id = id.raw.clone();
    out.path = rel;
    out.mode = input.mode;
    out.executor = executor;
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
    let executor = input.executor.as_deref();
    let mut out = BriefLint::default();
    if input.all {
        for (id, rel) in all_briefs(&site) {
            let text = std::fs::read_to_string(site.integration.join(&rel))
                .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {rel}: {}", e.kind())))?;
            out.briefs.push(lint_row(&site, &id, &rel, &text, executor)?);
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
        out.briefs.push(lint_row(&site, &id.raw, &rel, &text, executor)?);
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
        (brief_from_transcript(f, &id.raw)?, None)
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
// CR: caster_op::TranscriptSource::texts — a provider method returning a transcript's text values, so that only
// caster-claude reads transcript files (architecture §2). Until it lands, this reads the file the user names.
fn brief_from_transcript(path: &Path, id: &str) -> Result<String, CasterError> {
    let f = std::fs::File::open(path).map_err(|e| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("cannot read {}: {}", path.display(), e.kind()),
        )
    })?;
    let mut buf = Vec::new();
    f.take(MAX_TRANSCRIPT)
        .read_to_end(&mut buf)
        .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", path.display(), e.kind())))?;
    let text = String::from_utf8_lossy(&buf);
    let mut strings: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            collect_strings(&v, &mut strings);
        }
    }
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

fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if s.len() > 20 => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_strings(x, out)),
        Value::Object(m) => m.values().for_each(|x| collect_strings(x, out)),
        _ => {}
    }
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
        let row = lint_row(&site, &id.raw, &rel, &text, None)?;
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
    out.sha = git.commit(&subject, "", &trailers, &hooks)?;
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
