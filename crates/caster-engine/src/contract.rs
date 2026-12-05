//! A step's contract: the text its system prompt appends (`--append-system-prompt-file`, docs/design/engine.md
//! §3.2), written under `@ops/engine/contracts/` (docs/design/specialists.md §3.5, §9.2).
//!
//! - A step of no specialist, a control (`<TRACK>0-C<n>`, a baseline rebuilt without the block), and a step of the
//!   Head that never had a canon (specialists §4: no file of `specialists/head/canon/` at the integration head nor
//!   in its history, no `hire` act of `head` in the ledger, [`takes_block`]) get caster's plain contract of their
//!   kind, `<kind>.md`, rewritten at every start as in 0.2, with no nonce to echo. The engine decides it once per
//!   start ([`takes_block`]), and the contract and the echo ask both follow that one answer.
//! - A specialist's step gets `<kind>-<id>-<rev8>.md`: the plain contract plus the specialist block
//!   ([`caster_templates::specialist_contract`]), rendered from `specialists/<id>/canon/` at the integration branch's
//!   head commit, read through git and never from a working copy (the lane's or the integration worktree's). The
//!   block holds the charter's `Never` list and `No-penalty exit` (its `##` sections, [`parse_charter`]), the
//!   standards index (one line per `##` section of `standards.md`, naming the file) and `notes.md` as the owner's
//!   notes, each with every display name replaced by its specialist's ID (R-SPEC-04), and last the contract nonce
//!   ([`nonce_for`]: derived from the text without it and the Claude Code version the step starts on), which a step
//!   the engine asks echoes as the first line of its final message (specialists §9.2). For a step of a slice whose
//!   plan entry has a class, the block also lists that class's required items from `specialists/<id>/proof/exam.toml`
//!   at the same commit ([`required_items`], through `caster_flow::exam`, the reader the brief lint's BR010 shares);
//!   without a class or a usable exam the section is left out and the step goes on (the merge refuses later).
//!   `rev8` is the first 8 hex characters of the SHA-256 of the whole text, the nonce included: one name is one
//!   text, so a file never changes under a step that has yet to read it, and the name holds across commits that
//!   leave the block's text as it was, on one Claude Code version.
//! - A specialist's step whose block cannot be rendered does not start (no charter at the head, no `Never` list or
//!   exit, a canon file over [`CANON_MAX_BYTES`] or not a regular file, git failing): it never runs without its
//!   rules. That holds for every hired specialist, and for the Head once it has had a canon or was hired: a Head
//!   whose canon has a standards or notes file but no charter, or whose canon is gone, is refused.
//! - The step records the rev (`StepAgent.contract_rev`). A session rebuilt after a restart points at that file
//!   again without rendering anything ([`recorded`]): its runs are resumes, which never pass the contract, since the
//!   session keeps its system prompt. At engine start, [`prune`] removes every specialist contract no step that may
//!   still run names.

use crate::mech::git;
use caster_contracts::engine::{StepAgent, StepKind, StepRecord, StepState};
use caster_contracts::ledger::{ActKind, Event};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::ledger::{Filter, Ledger};
use caster_op::{Ctx, ProjectHandle};
use caster_state::engine::{DisplayNames, HEAD, is_control_slice, is_specialist_id};
use caster_templates::SpecialistBlock;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The canon files the block reads, under `specialists/<id>/canon/`.
const CHARTER: &str = "charter.md";
const STANDARDS: &str = "standards.md";
const NOTES: &str = "notes.md";

/// The largest canon file the block reads; the block itself is at most 8,000 characters.
pub const CANON_MAX_BYTES: u64 = 256 * 1024;

/// The charter sections the block quotes, by their heading.
const NEVER: &str = "Never";
const EXIT: &str = "No-penalty exit";

/// The agent step kinds, the ones a contract is written for.
const AGENT_KINDS: [StepKind; 6] = [
    StepKind::Plan,
    StepKind::Brief,
    StepKind::Build,
    StepKind::Review,
    StepKind::Decide,
    StepKind::Fix,
];

/// A contract written for a step: its file, and the rev of a specialist contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    /// `None` for the plain `<kind>.md`.
    pub rev: Option<String>,
}

/// The contracts directory, `@ops/engine/contracts/`.
fn dir(ops: &Path) -> PathBuf {
    caster_state::engine::dir(ops).join("contracts")
}

/// The line of a specialist contract that names its nonce.
pub const NONCE_LINE: &str = "Contract nonce: ";

/// The Claude Code version a nonce is derived from when the version is not known.
const UNKNOWN_VERSION: &str = "unknown";

/// Writes the contract of a step of `kind` that starts now for `slice`, of `specialist` when it has one: the plain
/// `<kind>.md`, or the specialist's `<kind>-<id>-<rev8>.md` rendered from the integration head, its nonce derived
/// with `claude_version` (`None`: not known) (module docs). Given a specialist (not on a control), it renders the
/// block or refuses, the Head's included: whether a step takes the block is [`takes_block`]'s answer, which the
/// caller passes as `specialist` (`None` for a step that does not).
pub fn write(
    ctx: &Ctx,
    kind: StepKind,
    specialist: Option<&str>,
    slice: &str,
    claude_version: Option<&str>,
) -> Result<Written, CasterError> {
    let p = ctx.project()?;
    let Some(id) = specialist else {
        return write_plain(&p.ops_dir, kind);
    };
    if is_control_slice(&p.config, slice) {
        return write_plain(&p.ops_dir, kind);
    }
    let text = specialist_text(ctx, p, kind, id, slice, claude_version)?;
    let rev = rev_of(&text);
    let path = dir(&p.ops_dir).join(file_name(kind, id, &rev));
    put(&path, &text)?;
    Ok(Written { path, rev: Some(rev) })
}

/// Whether a step of `specialist` for `slice` takes the specialist block (module docs): `false` for a step of no
/// specialist, a control, and a Head that never had a canon, which runs as in 0.2 (specialists §4): no file of
/// `specialists/head/canon/` at the integration head nor in any commit it reaches (any case), and no `hire` act of
/// `head` in the ledger. So the Head's block comes with the first canon file that lands on the integration branch
/// and never goes again: a Head whose canon was there once, or that was hired (the hire commits its canon), takes the
/// block like every other specialist and is refused without its charter, whatever this machine's ledger holds. Read
/// fresh at every start, never cached; the canon is read in full, as the block reads it, so a canon file the block
/// would refuse refuses here first. An error (git, the canon or the ledger cannot be read) means the step does not
/// start.
pub fn takes_block(ctx: &Ctx, specialist: Option<&str>, slice: &str) -> Result<bool, CasterError> {
    let Some(id) = specialist else {
        return Ok(false);
    };
    let p = ctx.project()?;
    if is_control_slice(&p.config, slice) {
        return Ok(false);
    }
    if id != HEAD {
        return Ok(true);
    }
    let canon = read_canon(ctx, p, id)?;
    if canon.charter.is_some() || canon.standards.is_some() || canon.notes.is_some() {
        return Ok(true);
    }
    Ok(hired(p, id)? || canon_ever(ctx, p, id, &canon)?)
}

/// Whether the ledger records a `hire` act of specialist `id`, for any commit.
fn hired(p: &ProjectHandle, id: &str) -> Result<bool, CasterError> {
    let mut f = Filter::default();
    f.kinds = vec!["owner.act".to_string()];
    Ok(Ledger::open(&p.ops_dir)?.read(&f)?.into_iter().any(
        |l| matches!(&l.event, Event::OwnerAct(a) if a.act == ActKind::Hire && a.specialist.as_deref() == Some(id)),
    ))
}

/// Whether a commit `canon.head` reaches (itself included) touched `specialists/<id>/canon/`, in any case: a canon
/// that was there once, even if no file of it is there now.
fn canon_ever(ctx: &Ctx, p: &ProjectHandle, id: &str, canon: &Canon) -> Result<bool, CasterError> {
    let spec = format!(":(icase)specialists/{id}/canon");
    let out = git(
        ctx,
        &p.main_root,
        &["rev-list", "-1", canon.head.as_str(), "--", spec.as_str()],
    )?;
    if !out.success() {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!(
                "cannot tell whether specialists/{id}/canon was ever on {}: git rev-list failed",
                canon.at
            ),
        ));
    }
    Ok(!out.stdout.trim().is_empty())
}

/// Writes the plain contract of a kind to `<kind>.md`. It is caster's own template text, with no word of the
/// owner's, so it carries no display name (R-SPEC-04) and is not rewritten: a display name that is also an ordinary
/// word of it (a modal verb, say) would only mangle it.
pub fn write_plain(ops: &Path, kind: StepKind) -> Result<Written, CasterError> {
    let text = caster_templates::engine_contract(kind.as_str())?;
    let path = dir(ops).join(format!("{}.md", kind.as_str()));
    put(&path, &text)?;
    Ok(Written { path, rev: None })
}

/// Writes a contract's text atomically, unless the file holds it already: a step that started from it may still be
/// reading it, and a replace under an open file can fail on Windows. A file that differs (changed by hand) is
/// replaced, so the step that starts now gets its own text.
fn put(path: &Path, text: &str) -> Result<(), CasterError> {
    if std::fs::read(path).is_ok_and(|b| b == text.as_bytes()) {
        return Ok(());
    }
    caster_io::fsx::atomic_write(path, text.as_bytes())
}

/// The specialist contract a step's agent recorded, `<kind>-<specialist>-<contract_rev>.md`, when it names one; the
/// file is not read. `None` for an agent of no specialist, a control, or a record whose fields do not make a name.
pub fn recorded(ops: &Path, kind: StepKind, agent: &StepAgent) -> Option<PathBuf> {
    let id = agent.specialist.as_deref().filter(|id| is_specialist_id(id))?;
    let rev = agent.contract_rev.as_deref().filter(|r| is_rev(r))?;
    Some(dir(ops).join(file_name(kind, id, rev)))
}

/// The nonce a contract file names: its last [`NONCE_LINE`], the one the engine writes after every word of the
/// owner's (a canon line of the same shape is quoted before it); `None` when the file cannot be read or names none
/// (a plain contract).
pub fn nonce_in(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(NONCE_LINE))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// The nonce of a specialist contract (specialists §9.2): the first 16 hex characters of the SHA-256 of a domain
/// tag, the contract's text without its nonce, and the Claude Code version (`unknown` when it is not known). It
/// changes with the text and with the version, so a step on a new Claude Code version gets a nonce no earlier step
/// was given; it names no secret, since the only place it is written is the contract file itself.
pub fn nonce_for(text_without_nonce: &str, claude_version: Option<&str>) -> String {
    let version = claude_version
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(UNKNOWN_VERSION);
    let input = format!("caster contract nonce\0{text_without_nonce}\0{version}");
    caster_io::fsx::sha256_hex(input.as_bytes())[..16].to_string()
}

/// Removes, at engine start, every specialist contract (`<kind>-<id>-<rev8>.md`) that no step that may still run or
/// resume names by its kind, its agent's specialist and its `contract_rev`: a step running, waiting on the owner,
/// held by a usage limit, queued, or cancelled and resumable. A step record the engine cannot read is not one: the
/// engine would neither follow nor resume it. The plain `<kind>.md` contracts and any other file stay. Best effort;
/// the names removed.
pub fn prune(ops: &Path, steps: &[StepRecord]) -> Vec<String> {
    let live: BTreeSet<String> = steps
        .iter()
        .filter(|s| may_run_again(s))
        .filter_map(|s| s.agent.as_ref().and_then(|a| recorded(ops, s.kind, a)))
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let Ok(rd) = std::fs::read_dir(dir(ops)) else {
        return Vec::new();
    };
    let mut removed: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| is_specialist_file(name) && !live.contains(name))
        .filter(|name| std::fs::remove_file(dir(ops).join(name)).is_ok())
        .collect();
    removed.sort();
    removed
}

/// Whether a step may still run or resume, and so may still need its contract.
fn may_run_again(s: &StepRecord) -> bool {
    match s.state {
        StepState::Cancelled => s.resumable,
        state => !state.is_final(),
    }
}

/// `<kind>-<id>-<rev8>.md`.
fn file_name(kind: StepKind, id: &str, rev: &str) -> String {
    format!("{}-{id}-{rev}.md", kind.as_str())
}

/// Whether a file name is a specialist contract's, `<kind>-<id>-<rev8>.md` with an agent kind and a specialist ID.
fn is_specialist_file(name: &str) -> bool {
    let Some((front, rev)) = name.strip_suffix(".md").and_then(|s| s.rsplit_once('-')) else {
        return false;
    };
    let Some((kind, id)) = front.split_once('-') else {
        return false;
    };
    is_rev(rev) && is_specialist_id(id) && AGENT_KINDS.iter().any(|k| k.as_str() == kind)
}

/// The rev of a contract's text: the first 8 hex characters of its SHA-256.
fn rev_of(text: &str) -> String {
    caster_io::fsx::sha256_hex(text.as_bytes())[..8].to_string()
}

/// Whether `s` is a rev: 8 lower-case hex characters.
fn is_rev(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The contract of a step of `kind` of `slice` for the specialist `id`, from its canon and its exam at the
/// integration head, with its nonce ([`nonce_for`] of the text without it and `claude_version`).
fn specialist_text(
    ctx: &Ctx,
    p: &ProjectHandle,
    kind: StepKind,
    id: &str,
    slice: &str,
    claude_version: Option<&str>,
) -> Result<String, CasterError> {
    let canon = read_canon(ctx, p, id)?;
    let names = DisplayNames::new(&p.config.specialists);
    let mut block = block_of(id, &canon, &names)?;
    block.required_items = required_items(ctx, p, id, &canon.head, slice, &names);
    let render = |block: &SpecialistBlock| {
        caster_templates::specialist_contract(kind.as_str(), block).map_err(|e| {
            CasterError::new(
                e.code,
                format!("the contract of specialist `{id}` at {}: {}", canon.at, e.message),
            )
        })
    };
    block.nonce = nonce_for(&render(&block)?, claude_version);
    render(&block)
}

/// A specialist's charter at the integration branch's head, for intake's prompt (specialists §5.1): where it was read
/// (`main 0123abc`) and its text, `None` when the head has none; read as the block reads it, never from a working
/// copy.
pub fn charter_at_head(ctx: &Ctx, id: &str) -> Result<(String, Option<String>), CasterError> {
    let p = ctx.project()?;
    let canon = read_canon(ctx, p, id)?;
    Ok((canon.at, canon.charter))
}

/// A specialist's canon files at one commit of the integration branch; `None` for a file that is not there.
#[derive(Debug, Clone, Default)]
struct Canon {
    /// The branch and the commit, as an error names them: `main 0123abc`.
    at: String,
    /// The commit, in full.
    head: String,
    charter: Option<String>,
    standards: Option<String>,
    notes: Option<String>,
}

/// Reads `specialists/<id>/canon/{charter,standards,notes}.md` at the integration branch's head commit, all three at
/// the same commit, through git: blobs of regular files, at most [`CANON_MAX_BYTES`] each.
fn read_canon(ctx: &Ctx, p: &ProjectHandle, id: &str) -> Result<Canon, CasterError> {
    if !is_specialist_id(id) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("{id:?} is not a specialist ID, so it names no canon"),
        ));
    }
    let branch = p.config.git.integration_branch.trim();
    let root = &p.main_root;
    let none = || {
        CasterError::new(
            ErrorCode::GitFailed,
            format!("specialist `{id}`'s canon is read at the integration branch's head, and `{branch}` has none"),
        )
    };
    if branch.is_empty() {
        return Err(none());
    }
    let head = git(
        ctx,
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
    )?;
    if !head.success() {
        return Err(none());
    }
    let head = head.stdout.trim().to_string();
    let mut canon = Canon {
        at: format!("{branch} {}", &head[..head.len().min(7)]),
        head: head.clone(),
        ..Canon::default()
    };
    let base = format!("specialists/{id}/canon");
    let paths: Vec<String> = [CHARTER, STANDARDS, NOTES]
        .iter()
        .map(|f| format!("{base}/{f}"))
        .collect();
    let mut args = vec!["ls-tree", "-l", "-z", "--full-tree", head.as_str(), "--"];
    args.extend(paths.iter().map(String::as_str));
    let listed = git(ctx, root, &args)?;
    if !listed.success() {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("cannot list {base} at {}: git ls-tree failed", canon.at),
        ));
    }
    for entry in listed.stdout.split('\0').filter(|e| !e.is_empty()) {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let Some(file) = path.strip_prefix(&format!("{base}/")) else {
            continue;
        };
        let meta: Vec<&str> = meta.split_whitespace().collect();
        let (mode, kind, object, size) = match meta.as_slice() {
            [mode, kind, object, size] => (*mode, *kind, *object, *size),
            _ => continue,
        };
        if kind != "blob" || !matches!(mode, "100644" | "100755") {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("{path} is not a regular file at {}", canon.at),
            ));
        }
        if size.parse::<u64>().map_or(true, |n| n > CANON_MAX_BYTES) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "{path} at {} is over {} KiB, the most the specialist block reads",
                    canon.at,
                    CANON_MAX_BYTES / 1024
                ),
            ));
        }
        let blob = git(ctx, root, &["cat-file", "blob", object])?;
        if !blob.success() {
            return Err(CasterError::new(
                ErrorCode::GitFailed,
                format!("cannot read {path} at {}", canon.at),
            ));
        }
        let text = Some(blob.stdout);
        match file {
            CHARTER => canon.charter = text,
            STANDARDS => canon.standards = text,
            NOTES => canon.notes = text,
            _ => {}
        }
    }
    Ok(canon)
}

/// The specialist block of `id` from its canon, every display name replaced (R-SPEC-04). The charter must be there
/// with a `Never` list and a `No-penalty exit`; the standards and the notes may be missing.
fn block_of(id: &str, canon: &Canon, names: &DisplayNames) -> Result<SpecialistBlock, CasterError> {
    let charter_path = format!("specialists/{id}/canon/{CHARTER}");
    let Some(charter) = canon.charter.as_deref() else {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!(
                "specialist `{id}` has no {charter_path} at {}: its steps do not run without its rules",
                canon.at
            ),
        ));
    };
    let (never, exit) = parse_charter(charter);
    let missing = match (never.is_empty(), exit.is_empty()) {
        (true, true) => Some(format!("a `## {NEVER}` list and a `## {EXIT}`")),
        (true, false) => Some(format!("a `## {NEVER}` list")),
        (false, true) => Some(format!("a `## {EXIT}`")),
        (false, false) => None,
    };
    if let Some(missing) = missing {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!(
                "{charter_path} at {} lacks {missing}: specialist `{id}`'s steps do not run without its rules",
                canon.at
            ),
        ));
    }
    let standards_path = format!("specialists/{id}/canon/{STANDARDS}");
    let mut block = SpecialistBlock::default();
    block.never_list = never.iter().map(|s| names.substitute(s)).collect();
    block.no_penalty_exit = names.substitute(&exit);
    block.standards_index = canon
        .standards
        .as_deref()
        .map(|text| standards_index(text, &standards_path, names))
        .unwrap_or_default();
    block.owner_notes = canon
        .notes
        .as_deref()
        .map(|n| names.substitute(n.trim()))
        .unwrap_or_default();
    Ok(block)
}

/// The required items of the class of `slice` in the exam of `id` at `head` (specialists §3.3, §3.5), one line
/// each in the class's order: `` `<item>`: "<label>" ``, the label (text a charter lane wrote for the owner) quoted
/// as a JSON string, one line, every display name replaced (R-SPEC-04); an item with no label is its name alone.
/// The class is the slice's plan entry's; the exam and the class's items are read as the brief lint reads them for
/// BR010 (`caster_flow::exam::required_at`: through git at `head`, a regular file of at most 256 KiB that parses, a
/// class whose every item the exam defines as `<id>.<name>`, a repeat once). None, so the block leaves the section
/// out and the step goes on (the merge refuses later), for a slice with no class or an exam or class that cannot be
/// used: an exam that cannot be used lists nothing, rather than some of its items.
fn required_items(
    ctx: &Ctx,
    p: &ProjectHandle,
    id: &str,
    head: &str,
    slice: &str,
    names: &DisplayNames,
) -> Vec<String> {
    let Some(class) = class_of(ctx, slice) else {
        return Vec::new();
    };
    let Some(items) = caster_flow::exam::required_at(ctx, &p.main_root, head, id, &class) else {
        return Vec::new();
    };
    items
        .into_iter()
        .map(|(name, item)| {
            let label = names.substitute(item.label.trim());
            if label.is_empty() {
                format!("`{name}`")
            } else {
                format!("`{name}`: {}", serde_json::Value::String(label))
            }
        })
        .collect()
}

/// The class of `slice`, from its entry in the plan file; `None` for a slice with none, one the plan does not have,
/// or a plan that cannot be read.
fn class_of(ctx: &Ctx, slice: &str) -> Option<String> {
    crate::mech::planned(ctx)
        .ok()?
        .into_iter()
        .find(|s| s.id == slice)
        .map(|s| s.class.trim().to_string())
        .filter(|c| !c.is_empty())
}

/// One line of a Markdown file: its text, and its heading's level and title when it is one.
struct Line<'a> {
    text: &'a str,
    heading: Option<(usize, String)>,
}

/// The lines of a Markdown text, headings marked: an ATX heading (`#` to `######`, at most 3 spaces in) outside a
/// fenced code block (CommonMark's: at most 3 spaces in, 3 or more backticks or tildes, a backtick fence's info
/// string without a backtick; closed by the same character, at least as many, and nothing else).
fn lines(text: &str) -> Vec<Line<'_>> {
    let mut fence: Option<(char, usize)> = None;
    text.lines()
        .map(|l| {
            let indent = l.len() - l.trim_start_matches(' ').len();
            let t = l.trim_start();
            if indent <= 3 {
                let marker = ['`', '~'].into_iter().find(|c| t.starts_with(*c));
                let run = marker.map_or(0, |c| t.chars().take_while(|x| *x == c).count());
                if let Some(c) = marker.filter(|_| run >= 3) {
                    let rest = &t[run..];
                    match fence {
                        None if !(c == '`' && rest.contains('`')) => {
                            fence = Some((c, run));
                            return Line { text: l, heading: None };
                        }
                        Some((open, n)) if open == c && run >= n && rest.trim().is_empty() => {
                            fence = None;
                            return Line { text: l, heading: None };
                        }
                        _ => {}
                    }
                }
            }
            let heading = if fence.is_none() && indent <= 3 {
                heading(t)
            } else {
                None
            };
            Line { text: l, heading }
        })
        .collect()
}

/// An ATX heading's level and title (the closing `#`s dropped).
fn heading(t: &str) -> Option<(usize, String)> {
    let level = t.bytes().take_while(|b| *b == b'#').count();
    let rest = &t[level..];
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    Some((level, rest.trim().trim_end_matches('#').trim_end().to_string()))
}

/// The bodies of every section whose heading is `title` (case aside), at any level: the lines after the heading up
/// to the next heading of its level or above. A deeper heading inside stays in the body; one with the same title
/// there is not a section again.
fn sections<'a, 'b>(lines: &'b [Line<'a>], title: &str) -> Vec<&'b [Line<'a>]> {
    let mut out = Vec::new();
    let mut covered = 0;
    for (i, l) in lines.iter().enumerate() {
        let Some((level, t)) = &l.heading else {
            continue;
        };
        if i < covered || !t.eq_ignore_ascii_case(title) {
            continue;
        }
        let end = lines[i + 1..]
            .iter()
            .position(|x| x.heading.as_ref().is_some_and(|(l2, _)| l2 <= level))
            .map_or(lines.len(), |n| i + 1 + n);
        out.push(&lines[i + 1..end]);
        covered = end;
    }
    out
}

/// A list item's text, without its marker (`-`, `*`, `+`, `1.`, `1)`).
fn bullet(t: &str) -> Option<&str> {
    for m in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(m) {
            return Some(rest);
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &t[digits..];
    (digits > 0 && (rest.starts_with(". ") || rest.starts_with(") "))).then(|| &rest[2..])
}

/// The items of a section body: each list item with its continuation lines, each paragraph that is not in a list,
/// and each deeper heading's title, so no line of the section is lost (a rule may be written as a heading).
fn items(body: &[Line<'_>]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur: Option<String> = None;
    for l in body {
        let t = l.text.trim();
        if let Some((_, title)) = &l.heading {
            out.extend(cur.take());
            out.push(title.clone());
            continue;
        }
        if t.is_empty() {
            out.extend(cur.take());
            continue;
        }
        match (bullet(t), cur.as_mut()) {
            (Some(item), _) => {
                out.extend(cur.take());
                cur = Some(item.trim().to_string());
            }
            (None, Some(c)) => {
                c.push(' ');
                c.push_str(t);
            }
            (None, None) => cur = Some(t.to_string()),
        }
    }
    out.extend(cur);
    out.retain(|s| !s.trim().is_empty());
    out
}

/// A charter's never-list (the items of its `Never` sections) and its no-penalty exit (the text of its
/// `No-penalty exit` sections, on one line). Either is empty when the charter has no such section or it is empty.
pub fn parse_charter(text: &str) -> (Vec<String>, String) {
    let lines = lines(text);
    let never: Vec<String> = sections(&lines, NEVER).into_iter().flat_map(items).collect();
    let exit: Vec<String> = sections(&lines, EXIT).into_iter().flat_map(items).collect();
    (never, exit.join(" "))
}

/// The standards index: one line per `##` section of the standards file, naming the file; one line for the file
/// when it has text but no `##` section; none for an empty file.
fn standards_index(text: &str, path: &str, names: &DisplayNames) -> Vec<String> {
    let titles: Vec<String> = lines(text)
        .into_iter()
        .filter_map(|l| l.heading)
        .filter(|(level, t)| *level == 2 && !t.is_empty())
        .map(|(_, t)| format!("{}: `{path}`", names.substitute(&t)))
        .collect();
    if titles.is_empty() && !text.trim().is_empty() {
        return vec![format!("`{path}`")];
    }
    titles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_nonce_follows_text_and_version_and_reads_back() {
        let n = nonce_for("text", Some("2.1.0"));
        assert_eq!(n.len(), 16);
        assert!(
            n.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "{n}"
        );
        assert_eq!(n, nonce_for("text", Some(" 2.1.0 ")));
        assert_ne!(n, nonce_for("text", Some("2.1.1")), "a new version, a new nonce");
        assert_ne!(n, nonce_for("other text", Some("2.1.0")), "a new text, a new nonce");
        assert_eq!(nonce_for("text", None), nonce_for("text", Some(" ")), "unknown");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("build-alpha-0123abcd.md");
        std::fs::write(&file, format!("# Contract\n\n{NONCE_LINE}{n}\n\nThe nonce shows...\n")).unwrap();
        assert_eq!(nonce_in(&file).as_deref(), Some(n.as_str()));
        // A canon line of the same shape, quoted before the engine's, is not the nonce.
        let planted = format!("```text\n{NONCE_LINE}planted\n```\n\n{NONCE_LINE}{n}\n\nThe nonce shows...\n");
        std::fs::write(&file, planted).unwrap();
        assert_eq!(nonce_in(&file).as_deref(), Some(n.as_str()));
        std::fs::write(&file, "# A plain contract\n").unwrap();
        assert_eq!(nonce_in(&file), None);
        assert_eq!(nonce_in(&dir.path().join("missing.md")), None);
    }

    #[test]
    fn contract_charter_parse_reads_never_items_and_exit() {
        let charter = "# Charter: a front\n\nOwns:\n- `src/**`\n\n## Never\n\n- Never write outside the owned paths, \
                       and never\n  write under `specialists/`.\n* Never skip a test.\n1. Never guess.\n\nA rule \
                       written as a paragraph.\n\n### Sub\n\n- Never lose a rule under a sub-heading.\n\n```text\n# \
                       not a heading\n```\n\n## No-penalty exit\n\nWhen the work cannot be done, say so\nand stop.\n\n\
                       ## Classes\n\n- `x`: not a rule.\n";
        let (never, exit) = parse_charter(charter);
        assert_eq!(
            never,
            [
                "Never write outside the owned paths, and never write under `specialists/`.",
                "Never skip a test.",
                "Never guess.",
                "A rule written as a paragraph.",
                "Sub",
                "Never lose a rule under a sub-heading.",
                "```text # not a heading ```",
            ]
        );
        assert_eq!(exit, "When the work cannot be done, say so and stop.");
    }

    #[test]
    fn contract_charter_parse_matches_headings_case_aside_and_joins_repeats() {
        let charter =
            "## NEVER ##\n- a\n## never\n- b\n# No-Penalty Exit\nStop.\n## Inside the exit\nStill the exit.\n";
        let (never, exit) = parse_charter(charter);
        assert_eq!(never, ["a", "b"]);
        assert_eq!(exit, "Stop. Inside the exit Still the exit.");
        // Without the sections, or with empty ones, both are empty.
        assert_eq!(
            parse_charter("# Charter\n\n- Never anything.\n"),
            (vec![], String::new())
        );
        assert_eq!(
            parse_charter("## Never\n\n## No-penalty exit\n"),
            (vec![], String::new())
        );
        // A heading inside a fence is text; a line with inline backticks opens no fence; a fence closes only on its
        // own character, at least as long, with nothing after it.
        assert_eq!(parse_charter("```\n## Never\n- a\n```\n").0, Vec::<String>::new());
        let inline = "## Never\n- a\n```cargo publish``` is forbidden\n## Other\n- not a rule\n";
        assert_eq!(parse_charter(inline).0, ["a ```cargo publish``` is forbidden"]);
        let fenced = "## Never\n````\n```\n## x\n~~~\n```` text\n````\n- b\n## Other\n- c\n";
        assert_eq!(parse_charter(fenced).0, ["```` ``` ## x ~~~ ```` text ````", "b"]);
        // A rule written as a deeper heading is kept; a same-titled heading inside is not a second section.
        let headed = "## Never\n### Never push to the default branch\n- d\n### Never\n- e\n";
        assert_eq!(
            parse_charter(headed).0,
            ["Never push to the default branch", "d", "Never", "e"]
        );
    }

    #[test]
    fn contract_standards_index_names_the_file_per_section() {
        let names = DisplayNames::default();
        let path = "specialists/alpha/canon/standards.md";
        let text = "# Standards: a front\n\n## Tests\n\n- a rule\n\n### Detail\n\n## Lints and formatting\n";
        assert_eq!(
            standards_index(text, path, &names),
            [format!("Tests: `{path}`"), format!("Lints and formatting: `{path}`")]
        );
        assert_eq!(standards_index("Only text.\n", path, &names), [format!("`{path}`")]);
        assert!(standards_index(" \n", path, &names).is_empty());
    }

    #[test]
    fn contract_file_names_are_kind_specialist_and_rev() {
        assert!(is_specialist_file("build-alpha-0123abcd.md"));
        assert!(is_specialist_file("review-a-b-c-ffffffff.md"));
        for name in [
            "build.md",
            "build-alpha.md",
            "build-alpha-0123ABCD.md",
            "build-alpha-0123abc.md",
            "merge-alpha-0123abcd.md",
            "build-Alpha-0123abcd.md",
            "build-alpha-0123abcd.txt",
            "build--0123abcd.md",
        ] {
            assert!(!is_specialist_file(name), "{name}");
        }
        let mut agent = StepAgent::default();
        let ops = Path::new("ops");
        assert_eq!(recorded(ops, StepKind::Build, &agent), None);
        agent.specialist = Some("alpha".into());
        assert_eq!(recorded(ops, StepKind::Build, &agent), None);
        agent.contract_rev = Some("../../x".into());
        assert_eq!(recorded(ops, StepKind::Build, &agent), None);
        agent.contract_rev = Some("0123abcd".into());
        assert_eq!(
            recorded(ops, StepKind::Build, &agent),
            Some(dir(ops).join("build-alpha-0123abcd.md"))
        );
        agent.specialist = Some("../x".into());
        assert_eq!(recorded(ops, StepKind::Build, &agent), None);
        assert_eq!(rev_of("a").len(), 8);
        assert!(is_rev(&rev_of("a")));
    }
}
