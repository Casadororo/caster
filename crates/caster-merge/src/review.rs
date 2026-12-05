//! The review ops (architecture §6.6, §8.2): packets, records, decisions, checks and digests.
//!
//! Reviews live in the ops dir, outside every repository:
//!
//! - `<ops>/reviews/<key>.json` holds the `caster.review/1` record of a slice (`key` is `ids.review_key`);
//! - `<ops>/reviews/<key>.packet.json` holds the slice's last review packet (`caster.review.packet/1`). Its
//!   `prompt_sha256` is the SHA-256 (lowercase hex) of the exact `prompt` bytes, which the Agent hook compares with
//!   a reviewer's prompt (R-REV-03).
//!
//! A packet carries claims only: the brief's acceptance lines and the lane's report, never an opinion. A review
//! goes stale when the lane's head moves past the commit it covers (§3.3); `review check` reports that, and the
//! merge refuses it (`REVIEW_STALE`).

use crate::lane::Lanes;
use crate::repo::{Repo, usage};
use caster_contracts::flow::{AcceptanceKind, PacketAffected, PacketEvidence, PacketRubricItem, ReviewPacket};
use caster_contracts::ids::SliceId;
use caster_contracts::input::{
    ReviewCheckInput, ReviewDecideInput, ReviewPacketInput, ReviewRecordInput, ReviewShowInput,
};
use caster_contracts::ledger::{AskAdded, Event, FindingDecided, ReviewRecorded};
use caster_contracts::owner::NewQuestion;
use caster_contracts::proof::RubricSeverity;
use caster_contracts::review::{
    Decision, DecisionValue, Finding, Review, ReviewCheck, ReviewCheckRow, ReviewDecideOutput, ReviewRecordOutput,
    ReviewShow, Severity,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::specialist_of;
use caster_core::owner::charter_opened;
use caster_core::proof::Reason;
use caster_formats::{brief, review, rubric, secrets};
use caster_io::fsx::sha256_hex;
use caster_io::opsfs;
use caster_io::text::one_line;
use caster_op::{Ctx, RenderOpts};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The most a review input may hold (a reviewer's final message).
const MAX_INPUT: u64 = 4 * 1024 * 1024;

/// `<ops>/reviews`.
pub fn reviews_dir(ops_dir: &Path) -> PathBuf {
    ops_dir.join("reviews")
}

/// `<ops>/reviews/<key>.json`.
pub fn review_path(ops_dir: &Path, key: &str) -> PathBuf {
    reviews_dir(ops_dir).join(format!("{key}.json"))
}

/// `<ops>/reviews/<key>.packet.json`.
pub fn packet_path(ops_dir: &Path, key: &str) -> PathBuf {
    reviews_dir(ops_dir).join(format!("{key}.packet.json"))
}

/// A recorded review; `None` when there is none, `REVIEW_INVALID` when the file does not read as one.
pub fn load(path: &Path) -> Result<Option<Review>, CasterError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot read {}: {}", path.display(), e.kind()),
            ));
        }
    };
    let invalid = |why: String| {
        CasterError::new(
            ErrorCode::ReviewInvalid,
            format!("{} is not a review record: {why}", path.display()),
        )
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| invalid("not JSON".into()))?;
    review::from_json(&v).map(Some).map_err(|e| invalid(e.to_string()))
}

/// The recorded review of `id`, or `missing` when there is none.
pub(crate) fn load_for(repo: &Repo, key: &str, id: &str, missing: ErrorCode) -> Result<Review, CasterError> {
    load(&review_path(repo.ops_dir(), key))?.ok_or_else(|| {
        CasterError::new(missing, format!("no review recorded for {id}"))
            .with_run(&format!("caster review packet {id}"))
    })
}

/// The review score `total/max` over the review's lenses, on `scale`; `None` without lenses.
pub fn score(r: &Review, scale: u32) -> Option<String> {
    if r.lenses.is_empty() {
        return None;
    }
    let total: u32 = r.lenses.iter().map(|l| l.score).sum();
    let max = u32::try_from(r.lenses.len()).unwrap_or(u32::MAX).saturating_mul(scale);
    Some(format!("{total}/{max}"))
}

/// How many findings are decided `fix` and `later`.
pub fn decision_counts(r: &Review) -> (u32, u32) {
    let mut fixed = 0;
    let mut later = 0;
    for f in &r.findings {
        match f.decision.as_ref().map(|d| d.value) {
            Some(DecisionValue::Fix) => fixed += 1,
            Some(DecisionValue::Later) => later += 1,
            _ => {}
        }
    }
    (fixed, later)
}

/// The findings decided `fix`.
pub fn fix_list(r: &Review) -> Vec<Finding> {
    r.findings
        .iter()
        .filter(|f| matches!(f.decision.as_ref().map(|d| d.value), Some(DecisionValue::Fix)))
        .cloned()
        .collect()
}

fn severity(f: &Finding) -> &'static str {
    use caster_contracts::review::Severity;
    match f.severity {
        Severity::Must => "MUST",
        Severity::Should => "SHOULD",
        Severity::Nice => "NICE",
        _ => "NOTE",
    }
}

fn decision_word(d: Option<&Decision>) -> &'static str {
    match d.map(|d| d.value) {
        None => "undecided",
        Some(DecisionValue::Fix) => "fix",
        Some(DecisionValue::NoChange) => "no-change",
        Some(DecisionValue::Later) => "later",
        Some(_) => "decided",
    }
}

fn verdict_word(r: &Review) -> String {
    serde_json::to_value(r.verdict)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// A finding's severity in its tone: `MUST` red, `SHOULD` the accent, the others faint.
fn severity_painted(f: &Finding, o: &RenderOpts) -> String {
    use caster_contracts::review::Severity;
    let word = severity(f);
    match f.severity {
        Severity::Must => o.alarm(word),
        Severity::Should => o.accent(word),
        _ => o.dim(word),
    }
}

/// A finding's decision word in its tone: undecided in the accent (it holds the merge), any decision green.
fn decision_painted(d: Option<&Decision>, o: &RenderOpts) -> String {
    match d {
        None => o.accent(decision_word(None)),
        Some(_) => o.good(decision_word(d)),
    }
}

/// A finding on one line: `N. MUST path:line — summary`.
pub fn finding_line(f: &Finding) -> String {
    finding_line_painted(f, &RenderOpts::default())
}

/// [`finding_line`] with the number faint and the severity in its tone (nothing painted without colour).
pub fn finding_line_painted(f: &Finding, o: &RenderOpts) -> String {
    let at = match (f.file.trim(), f.line) {
        ("", _) => String::new(),
        (file, Some(l)) => format!(" {file}:{l}"),
        (file, None) => format!(" {file}"),
    };
    format!(
        "{} {}{at} — {}",
        o.dim(&format!("{}.", f.n)),
        severity_painted(f, o),
        one_line(&f.summary, 160)
    )
}

/// The digest of a review: one line with the score and verdict, then one line per finding with its decision.
pub fn digest(r: &Review, scale: u32) -> String {
    let mut out = digest_head(r, scale, &RenderOpts::default());
    out.push_str(&digest_findings(r, &RenderOpts::default()));
    out
}

/// The first line of a digest: the slice ID (bold), the commit, the reviewer, the score and the verdict.
fn digest_head(r: &Review, scale: u32, o: &RenderOpts) -> String {
    let sha7: String = r.sha.chars().take(7).collect();
    let mut out = format!("{} at {}", o.strong(&r.id), if sha7.is_empty() { "-" } else { &sha7 });
    if !r.reviewer.trim().is_empty() {
        out.push_str(&format!(" by {}", one_line(&r.reviewer, 40)));
    }
    out.push_str(": ");
    if let Some(s) = score(r, scale) {
        out.push_str(&format!("{s}, "));
    }
    out.push_str(&format!("verdict {}", verdict_word(r)));
    let undecided = review::undecided(r).len();
    out.push_str(&format!(
        "; {} finding{}, {undecided} undecided\n",
        r.findings.len(),
        if r.findings.len() == 1 { "" } else { "s" }
    ));
    out
}

/// The finding lines of a digest, each with its `[decision]`, painted from the review itself.
pub fn digest_findings(r: &Review, o: &RenderOpts) -> String {
    let mut out = String::new();
    for f in &r.findings {
        out.push_str(&format!(
            "{} [{}]\n",
            finding_line_painted(f, o),
            decision_painted(f.decision.as_ref(), o)
        ));
    }
    out
}

/// A digest's first line with its leading slice ID painted bold.
pub fn digest_head_painted(head: &str, id: &str, o: &RenderOpts) -> String {
    match head.strip_prefix(id) {
        Some(rest) if !id.is_empty() => format!("{}{rest}", o.strong(id)),
        _ => head.to_string(),
    }
}

/// The claims a brief makes: its acceptance lines, but its `proof:` lines, which name exam items the engine runs
/// and its receipt answers for (docs/design/specialists.md §7.3), not claims a reviewer checks.
fn brief_claims(text: &str) -> Vec<String> {
    let Ok(b) = brief::parse(text) else {
        return Vec::new();
    };
    brief::acceptance(&b)
        .iter()
        .filter(|c| !c.text.trim().is_empty() && c.kind != AcceptanceKind::Proof)
        .map(|c| match c.kind {
            AcceptanceKind::Run => format!("The acceptance command passes: `{}`.", c.text.trim()),
            AcceptanceKind::Entry => format!("This test goes through the real entry point: {}.", c.text.trim()),
            AcceptanceKind::Bar => format!("The bar holds: {}.", c.text.trim()),
            _ => c.text.trim().to_string(),
        })
        .collect()
}

/// `review packet <ID> [--sha SHA]`.
pub fn packet(ctx: &Ctx, input: ReviewPacketInput) -> Result<ReviewPacket, CasterError> {
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    let head = repo.integration_head()?;
    let report = repo.last_report(&id)?;
    let sha = match input.sha.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => repo.git.rev_parse(s).map_err(|_| {
            CasterError::new(
                ErrorCode::NotFound,
                format!("{} is not a commit of this repository", one_line(s, 60)),
            )
        })?,
        None => {
            let mut hints = Vec::new();
            if let Some(r) = &report {
                hints.push(r.sha.clone());
            }
            Lanes::scan(&repo, &head)?
                .source(&repo, &id, &hints)?
                .map(|l| l.head)
                .ok_or_else(|| {
                    CasterError::new(
                        ErrorCode::NotFound,
                        format!(
                            "no lane commit of {} found beyond {}; pass --sha",
                            id.raw,
                            repo.branch()
                        ),
                    )
                })?
        }
    };
    let base = repo.merge_base(&head, &sha)?.unwrap_or_else(|| head.clone());
    let brief_path = repo.brief_path(&id);
    let brief_commit = repo.last_commit_touching(&head, &brief_path)?.ok_or_else(|| {
        CasterError::new(
            ErrorCode::BriefUncommitted,
            format!("the brief {brief_path} is not committed on {}", repo.branch()),
        )
        .with_run(&format!("caster brief commit {} -m \"brief\"", id.raw))
    })?;
    let brief_text = repo.git.show_file(&brief_commit, &brief_path)?.unwrap_or_default();

    let mut p = ReviewPacket::default();
    p.id = id.raw.clone();
    p.whole_tree = base == sha;
    // A brief written after the code it specifies is after-the-fact acceptance for a slice; for a release review
    // of an existing tree it is the normal order. Either way the reviewer is told.
    p.brief_after_sha = brief_commit != sha && !repo.git.is_ancestor(&brief_commit, &sha)?;
    if p.brief_after_sha {
        p.warnings.push(format!(
            "W_BRIEF_AFTER: the brief {brief_path} was committed in {} after the reviewed commit {}",
            &brief_commit[..brief_commit.len().min(7)],
            &sha[..sha.len().min(7)]
        ));
    }
    // What the proof asks of the review (specialists §5.3, §7.4, §7.8), all of it inside the hashed prompt.
    if let Some(step) = input.evidence_step.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (p.evidence, p.evidence_unlisted) = evidence_of(&repo, step, &sha)?;
    }
    let asks = proof_asks(&repo, &id, &head, &sha)?;
    for specialist in &asks.rubrics {
        p.rubric.extend(rubric_at(&repo, &head, specialist)?);
    }
    p.lenses = repo.lenses(&asks.cfg, &id, &owners(&asks.affected));
    p.affected = asks.affected;
    p.sha = sha;
    p.base = base;
    p.brief_path = brief_path;
    p.brief_commit = brief_commit;
    p.max_findings = repo.cfg.review.max_findings;
    p.goal = brief::parse(&brief_text)
        .ok()
        .and_then(|b| brief::section(&b, "Goal").map(|s| s.body.trim().to_string()))
        .unwrap_or_default();
    p.claims = brief_claims(&brief_text);
    p.report = report;
    p.prompt = review::packet_prompt(&p);
    secrets::guard(&p.prompt)?;
    p.prompt_sha256 = sha256_hex(p.prompt.as_bytes());
    if !ctx.plan_only() {
        let key = repo.review_key(&id);
        let _lock = opsfs::lock(repo.ops_dir())?;
        opsfs::write_json(&packet_path(repo.ops_dir(), &key), &p)?;
    }
    Ok(p)
}

/// What the proof of slice `id`'s commit `sha` asks of its review at the integration head `head`.
struct ProofAsks {
    /// The config the merge's proof gate reads: committed at the integration head (`Repo::trusted_at`), or, in a
    /// project with neither specialists nor exams, the one the review ops always read.
    cfg: caster_contracts::config::ProjectConfig,
    /// The selected items whose `affected_by` the diff touches, with their specialists, in item order (§5.3).
    affected: Vec<PacketAffected>,
    /// The specialists whose rubric the review answers (§7.8), sorted by ID: the slice's own and each one whose exam
    /// item its proof runs.
    rubrics: Vec<String>,
}

/// [`ProofAsks`] for slice `id`'s commit `sha` at the integration head `head`, from the selection the merge's proof
/// gate makes there (`crate::proof::selection` under the config committed at `head`, as `merge stage` judges: the
/// exams there, the slice's diff, its plan entry's class and `rebaseline` items and its brief's `proof:` lines). A
/// project with no exam affects nothing and asks its own specialist's rubric only. An exam at `head` that cannot be
/// used selects nothing here, as at the gate, which refuses every slice it guards (`EXAM_INVALID`).
fn proof_asks(repo: &Repo, id: &SliceId, head: &str, sha: &str) -> Result<ProofAsks, CasterError> {
    let exams = crate::proof::exams_at(&repo.git, head)?;
    let cfg = if exams.is_empty() && repo.cfg.specialists.is_empty() {
        repo.cfg.clone()
    } else {
        repo.trusted_at(head)?
    };
    let mut rubrics: BTreeSet<String> = specialist_of(&cfg, &id.raw).map(str::to_string).into_iter().collect();
    let mut affected: Vec<PacketAffected> = Vec::new();
    if !exams.is_empty() {
        let entry = crate::proof::entry_of(repo, head, &id.raw)?;
        let sel = crate::proof::selection(repo, &cfg, &exams, &id.raw, head, sha, &entry)?;
        for run in &sel.runs {
            rubrics.insert(run.specialist.clone());
            if run.reasons.contains(&Reason::Affected) && !affected.iter().any(|a| a.item == run.item) {
                let mut a = PacketAffected::default();
                a.item = run.item.clone();
                a.specialist = run.specialist.clone();
                affected.push(a);
            }
        }
    }
    Ok(ProofAsks {
        cfg,
        affected,
        rubrics: rubrics.into_iter().collect(),
    })
}

/// The specialists of `affected`, each once, in its order: the lenses they add (§5.3).
fn owners(affected: &[PacketAffected]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in affected {
        if !out.contains(&a.specialist) {
            out.push(a.specialist.clone());
        }
    }
    out
}

/// Every item of `specialist`'s rubric as the integration head `head` has it (`specialists/<id>/proof/rubric.toml`,
/// specialists §7.8), in the file's order, so a lane's rubric rewrite is reviewed under the old one: none when there
/// is no such file. One that is not a regular file, is over `rubric::RUBRIC_MAX_BYTES` or does not parse (only an
/// owner's commit can leave one there: the merge's ratchet lints every rubric a slice changes) is `EXAM_INVALID`, so
/// no review starts without the questions it owes. An item that names no severity weighs MUST.
fn rubric_at(repo: &Repo, head: &str, specialist: &str) -> Result<Vec<PacketRubricItem>, CasterError> {
    let path = rubric::rubric_path(specialist);
    let Some(entry) = repo
        .git
        .children(head, &format!("specialists/{specialist}/proof"))?
        .into_iter()
        .find(|e| e.path == path)
    else {
        return Ok(Vec::new());
    };
    let invalid = |why: &str| {
        CasterError::new(
            ErrorCode::ExamInvalid,
            format!(
                "{path} at the integration head {} {why}, so no review can ask its questions; the owner fixes it on \
                 the integration branch",
                &head[..head.len().min(8)]
            ),
        )
    };
    if !matches!(entry.mode.as_str(), "100644" | "100755") {
        return Err(invalid("is not a regular file"));
    }
    if !entry.size.is_some_and(|n| n <= rubric::RUBRIC_MAX_BYTES) {
        return Err(invalid(&format!("is over {} bytes", rubric::RUBRIC_MAX_BYTES)));
    }
    let text = repo
        .git
        .show_file(head, &path)?
        .ok_or_else(|| invalid("cannot be read"))?;
    let parsed =
        rubric::parse(&text).map_err(|e| invalid(&format!("does not parse ({})", one_line(&e.to_string(), 200))))?;
    Ok(parsed
        .item
        .into_iter()
        .map(|i| {
            let mut r = PacketRubricItem::default();
            r.id = i.id.trim().to_string();
            r.specialist = specialist.to_string();
            r.question = i.question.trim().to_string();
            r.severity = match i.severity {
                Some(RubricSeverity::Should) => Severity::Should,
                Some(RubricSeverity::Nice) => Severity::Nice,
                _ => Severity::Must,
            };
            let golden = i.golden.trim();
            if !golden.is_empty() {
                r.golden = format!("specialists/{specialist}/proof/{golden}");
            }
            r
        })
        .collect())
}

/// Whether `p` is a path of an evidence copy as the engine writes one (the rule its staging holds every manifest
/// line to): `/`-separated parts, none empty, `.` or `..`, with no backslash, colon or control character.
fn copy_path_ok(p: &str) -> bool {
    !p.is_empty()
        && !p.contains(['\\', ':'])
        && !p.chars().any(char::is_control)
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The files of review step `step`'s evidence copy the packet names, and how many it leaves to their manifests
/// (`caster_formats::review::packet_evidence`, specialists §7.4, fact F-IMG), from the listing the engine wrote when
/// it staged the copy (`caster_io::staged`), the one it checks the copy against before the review is recorded.
/// Refused (`TXN_CONFLICT`, the engine's code for a copy that is not what it must be) when the step has no listing
/// that reads, when the listing holds the proof of another lane head than the reviewed commit `sha`, or when it names
/// a path or a hash the engine does not write.
fn evidence_of(repo: &Repo, step: &str, sha: &str) -> Result<(Vec<PacketEvidence>, u32), CasterError> {
    let conflict = |why: String| CasterError::new(ErrorCode::TxnConflict, why);
    let shown = one_line(step, 80);
    let listing = Some(step)
        .filter(|s| caster_io::staged::step_ok(s))
        .and_then(|s| caster_io::staged::read_listing(repo.ops_dir(), s))
        .ok_or_else(|| conflict(format!("review step {shown} has no evidence listing that reads")))?;
    if !listing.lane_head.trim().eq_ignore_ascii_case(sha) {
        return Err(conflict(format!(
            "the evidence copy of review step {shown} is the proof of lane head {}, not of the reviewed commit {}",
            one_line(&listing.lane_head, 12),
            &sha[..sha.len().min(12)]
        )));
    }
    let mut files = BTreeMap::new();
    for (path, f) in &listing.files {
        let hex = f.sha256.len() == 64
            && f.sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !copy_path_ok(path) || !hex {
            return Err(conflict(format!(
                "the evidence listing of review step {shown} names a file or a hash the engine does not write"
            )));
        }
        files.insert(path.clone(), f.sha256.clone());
    }
    Ok(review::packet_evidence(&files))
}

/// The lenses a review of slice `id` at `sha` may score: [`Repo::lenses`] with the items its diff affects at the
/// integration head now, and the lenses of the packet recorded for that commit when it is whole, so an integration
/// head that moved between the packet and the record refuses no lens the reviewer was given. A selection that cannot
/// be made (no integration head, a git error) adds no affected specialist and the main root's config is read, as
/// before: lenses only score a review, and a review is never refused for that.
fn review_lenses(repo: &Repo, id: &SliceId, sha: &str) -> Vec<String> {
    let mut lenses = match repo
        .integration_head()
        .and_then(|head| proof_asks(repo, id, &head, sha))
    {
        Ok(asks) => repo.lenses(&asks.cfg, id, &owners(&asks.affected)),
        Err(_) => repo.lenses(&repo.cfg, id, &[]),
    };
    if let Some(p) = stored_packet(repo, id, sha) {
        for l in p.lenses {
            if !lenses.iter().any(|x| x.eq_ignore_ascii_case(&l)) {
                lenses.push(l);
            }
        }
    }
    lenses
}

/// The packet recorded for slice `id`'s commit `sha` (`<ops>/reviews/<key>.packet.json`), when it is whole: its
/// prompt hashes to its `prompt_sha256` and is the prompt its own fields print, so what it holds is what the
/// reviewer was told. `None` for no packet, another commit's, or one that is not whole.
fn stored_packet(repo: &Repo, id: &SliceId, sha: &str) -> Option<ReviewPacket> {
    let stored: ReviewPacket = std::fs::read(packet_path(repo.ops_dir(), &repo.review_key(id)))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())?;
    (stored.id == id.raw
        && stored.sha.eq_ignore_ascii_case(sha)
        && sha256_hex(stored.prompt.as_bytes()) == stored.prompt_sha256
        && review::packet_prompt(&stored) == stored.prompt)
        .then_some(stored)
}

/// The rubric a review of slice `id` at `sha` answers (docs/design/specialists.md §7.8): the rubric of the packet
/// recorded for that commit ([`stored_packet`]), the questions its reviewer was given; none without one. A packet is
/// built before every review (the engine's review step, `caster review packet` before a reviewer subagent, which the
/// Agent hook holds to its hash, R-REV-03), so a review with no packet for its commit answered no rubric.
fn review_rubric(repo: &Repo, id: &SliceId, sha: &str) -> Vec<PacketRubricItem> {
    stored_packet(repo, id, sha).map(|p| p.rubric).unwrap_or_default()
}

/// The questions file's default group, as `caster ask add` files a question that names no specialist.
const DEFAULT_GROUP: &str = "Open";

/// The title of the owner card of a `cant_tell` verdict on rubric item `item` in the review of slice `id` at `sha`:
/// the slice, the commit and the item, so one review's verdict is one card, and a later review's is a new one.
fn cant_tell_title(id: &str, sha: &str, item: &str) -> String {
    let sha7: String = sha.trim().chars().take(7).collect();
    format!(
        "{id} at {sha7}: the review cannot tell rubric item {}",
        one_line(item, usize::MAX)
    )
}

/// The questions file of the project: `paths.questions`, in the ops dir for `@ops/<rest>`, else in the integration
/// worktree (as `caster ask add` writes it).
fn questions_path(repo: &Repo) -> PathBuf {
    let rel = repo.cfg.paths.questions.trim();
    let (base, rest) = match rel.strip_prefix("@ops/") {
        Some(rest) => (repo.ops_dir(), rest),
        None => (repo.dir.as_path(), rel),
    };
    rest.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .fold(base.to_path_buf(), |p, s| p.join(s))
}

/// The owner cards of the `cant_tell` verdicts of review `r` of slice `id` (docs/design/specialists.md §7.8), added to
/// the questions file text `text` as `ask add` adds a question: one question per item, grouped under the item's
/// specialist (its ID), blocking the slice with no step waiting on it, so it holds nothing back (no penalty), each text
/// made inert ([`caster_formats::questions::neutral`]). An item whose card is already in `text` (by its title: the same
/// review recorded again) adds none. Returns the new text and the `ask.added` events, in item order; nothing is
/// written.
fn cant_tell_cards(
    repo: &Repo,
    id: &str,
    r: &Review,
    rubric: &[PacketRubricItem],
    text: &str,
) -> Result<(String, Vec<AskAdded>), CasterError> {
    let loc = caster_core::locale::resolve(&repo.cfg);
    let inert = |t: &str| caster_formats::questions::neutral(&one_line(t, usize::MAX), &loc);
    let known: Vec<String> = caster_formats::questions::parse(text, &loc)
        .into_iter()
        .map(|q| q.title.trim().to_string())
        .collect();
    let sha7: String = r.sha.trim().chars().take(7).collect();
    let mut text = text.to_string();
    let mut events = Vec::new();
    for (item, note) in review::cant_tell(r, rubric) {
        let title = inert(&cant_tell_title(id, &r.sha, &item.id));
        if known.contains(&title) || events.iter().any(|e: &AskAdded| e.title == title) {
            continue;
        }
        let mut q = NewQuestion::default();
        // The item's specialist by its ID; anything else (a packet the ops dir was given by hand) files under the
        // default group, never under a heading it names.
        let specialist = item.specialist.trim();
        q.group = if caster_core::config::is_specialist_id(specialist) {
            specialist.to_string()
        } else {
            DEFAULT_GROUP.to_string()
        };
        q.title = title;
        let against = if item.golden.trim().is_empty() {
            String::new()
        } else {
            format!(", against the golden {}", serde_json::Value::from(item.golden.trim()))
        };
        q.question = inert(&format!(
            "The review of {id} at {sha7} could not tell from the evidence the rubric item {} of the specialist \
             {}{against}: {}. Look at the evidence (caster proof show {id}) and answer what you see; the review \
             records no finding for it, and nothing waits on your answer.",
            serde_json::Value::from(item.id.trim()),
            item.specialist.trim(),
            serde_json::Value::from(item.question.trim()),
        ));
        if !note.trim().is_empty() {
            q.context = inert(&format!("The reviewer's note: {}", note.trim()));
        }
        q.blocks = vec![id.to_string()];
        let (next, n) = caster_formats::questions::add_checked(&text, &q, &loc)
            .map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
        text = next;
        let mut ev = AskAdded::default();
        ev.n = n;
        ev.title = q.title.clone();
        ev.group = q.group.clone();
        ev.blocks = q.blocks.clone();
        events.push(ev);
    }
    Ok((text, events))
}

/// The text of a review input: `--file F` (relative to the working directory) or `--stdin`.
fn read_input(ctx: &Ctx, input: &ReviewRecordInput) -> Result<String, CasterError> {
    let mut bytes = Vec::new();
    if let Some(file) = &input.file {
        let path = if file.is_absolute() {
            file.clone()
        } else {
            ctx.cwd.join(file)
        };
        let f = std::fs::File::open(&path).map_err(|e| {
            let code = if e.kind() == std::io::ErrorKind::NotFound {
                ErrorCode::NotFound
            } else {
                ErrorCode::Io
            };
            CasterError::new(code, format!("cannot read {}: {}", path.display(), e.kind()))
        })?;
        f.take(MAX_INPUT + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", path.display(), e.kind())))?;
    } else if input.stdin {
        std::io::stdin()
            .lock()
            .take(MAX_INPUT + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| CasterError::new(ErrorCode::Io, format!("cannot read stdin: {}", e.kind())))?;
    } else {
        return Err(usage("give the review with --stdin or --file F"));
    }
    if bytes.len() as u64 > MAX_INPUT {
        return Err(CasterError::new(
            ErrorCode::ReviewInvalid,
            "the review input is over 4 MiB",
        ));
    }
    String::from_utf8(bytes).map_err(|_| CasterError::new(ErrorCode::ReviewInvalid, "the review input is not UTF-8"))
}

/// `review record <ID> --stdin|--file F`: reads a reviewer's `caster.review/1` JSON (fenced or bare, inside a
/// final message or alone), checks it against `[review]`, and records it. Never in an agent's environment (an
/// engine step's, a sandbox's, a subagent role's: [`caster_op::refuse_agent_writer`], E3): the engine records its
/// reviewers' output in its own process, and the orchestrator the rest.
///
/// After the reviewer's own findings it adds the engine's (docs/design/specialists.md §5.4): one MUST finding with
/// `source = "proof"` per run that did not pass in the newest receipt that counts for the reviewed commit and judged
/// it (`caster_io::receipts`, the reading `next`, the engine and the merge's proof gate use; a ledger or steps
/// directory that cannot be read refuses the record). A reviewer's finding that carries a source is refused (`REVIEW_INVALID`): only caster writes one.
///
/// The review answers the rubric of the packet recorded for its commit ([`review_rubric`], specialists §7.8): exactly
/// one verdict in `items` per rubric item, none for anything else, or `REVIEW_INVALID`. Each `fail` adds a finding of
/// the item's severity with `source = "rubric"`, after the proof's; each `cant_tell` raises an owner card
/// (`ask.added`, grouped under the item's specialist, blocking the slice with no step waiting on it), with no finding
/// and no penalty; a `pass` adds nothing, and passes no proof item: the merge's proof gate reads receipts only.
pub fn record(ctx: &Ctx, input: ReviewRecordInput) -> Result<ReviewRecordOutput, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "review record")?;
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    let text = read_input(ctx, &input)?;
    let value = review::extract_json(&text)
        .ok_or_else(|| CasterError::new(ErrorCode::ReviewInvalid, "no caster.review/1 JSON object in the input"))?;
    let mut r = review::from_json(&value).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    // Only the engine records a fix of a review (`record_fix`); a reviewer's output never carries one, nor a
    // finding's source (specialists §5.4).
    r.fixed = None;
    review::refuse_sourced(&r).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    let claimed = r.id.trim().to_string();
    if claimed.is_empty() {
        r.id = id.raw.clone();
    } else if claimed != id.raw {
        return Err(CasterError::new(
            ErrorCode::ReviewInvalid,
            format!("the review is for {}, not {}", one_line(&claimed, 40), id.raw),
        ));
    }
    let invalid = |problems: Vec<String>| {
        CasterError::new(
            ErrorCode::ReviewInvalid,
            format!("the review does not follow [review]: {}", problems.join("; ")),
        )
    };
    // Its shape first, then its lenses, which depend on the commit it reviews.
    let problems = review::validate_lenses(&r, &repo.cfg.review, &[]);
    if !problems.is_empty() {
        return Err(invalid(problems));
    }
    r.sha = repo.git.rev_parse(r.sha.trim()).map_err(|_| {
        CasterError::new(
            ErrorCode::ReviewInvalid,
            format!(
                "the review's sha {} is not a commit of this repository",
                one_line(&r.sha, 60)
            ),
        )
    })?;
    let problems = review::validate_lenses(&r, &repo.cfg.review, &review_lenses(&repo, &id, &r.sha));
    if !problems.is_empty() {
        return Err(invalid(problems));
    }
    // One verdict per rubric item of the packet the reviewer was given (specialists §7.8), and none for another.
    let rubric = review_rubric(&repo, &id, &r.sha);
    if rubric.is_empty() && !r.items.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ReviewInvalid,
            format!(
                "the review gives rubric verdicts, but no whole review packet recorded for {} asks a rubric: build \
                 the packet again (`caster review packet {}`) and review against it",
                &r.sha[..r.sha.len().min(7)],
                id.raw
            ),
        ));
    }
    let problems = review::rubric_problems(&r, &rubric);
    if !problems.is_empty() {
        return Err(CasterError::new(
            ErrorCode::ReviewInvalid,
            format!(
                "the review does not answer its packet's rubric: {}",
                problems.join("; ")
            ),
        ));
    }
    // The engine's findings from the receipt for the reviewed commit, after the reviewer's (specialists §5.4), then
    // one per rubric item the reviewer answers `fail` (§7.8).
    let receipts = repo.receipts()?;
    review::add_proof_findings(&mut r, receipts.of(&id.raw)).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    review::add_rubric_findings(&mut r, &rubric).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    // Every free text of the record passes the secret lint before it reaches the ops dir.
    review::render_md_checked(&r, &repo.cfg.review).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    let json = serde_json::to_string(&r)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the review does not serialise"))?;
    secrets::guard(&json)?;

    let key = repo.review_key(&id);
    let path = review_path(repo.ops_dir(), &key);
    let mut out = ReviewRecordOutput::default();
    out.id = id.raw.clone();
    out.sha = r.sha.clone();
    out.key = key.clone();
    out.path = path.to_string_lossy().replace('\\', "/");
    out.findings = u32::try_from(r.findings.len()).unwrap_or(u32::MAX);
    out.undecided = review::undecided(&r);
    if ctx.plan_only() {
        return Ok(out);
    }
    let lock = opsfs::lock(repo.ops_dir())?;
    // The owner's cards of the `cant_tell` verdicts are made before anything is written, so a card that cannot be
    // made refuses the record whole. A write that fails after the review's leaves it recorded without its cards:
    // recording it again raises them (a card is found by its title).
    let questions = questions_path(&repo);
    let before = match std::fs::read_to_string(&questions) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(CasterError::new(
                ErrorCode::Io,
                format!("cannot read {}: {}", questions.display(), e.kind()),
            ));
        }
    };
    let (cards_text, cards) = cant_tell_cards(&repo, &id.raw, &r, &rubric, &before)?;
    opsfs::write_json(&path, &r)?;
    let mut ev = ReviewRecorded::default();
    ev.id = id.raw.clone();
    ev.key = key;
    ev.sha = r.sha.clone();
    ev.reviewer = r.reviewer.clone();
    ev.findings = out.findings;
    repo.record_held(&lock, "review.record", Event::ReviewRecorded(ev))?;
    if !cards.is_empty() {
        caster_io::fsx::atomic_write(&questions, cards_text.as_bytes())?;
        for card in cards {
            repo.record_held(&lock, "review.record", Event::AskAdded(card))?;
        }
    }
    Ok(out)
}

/// `review decide <ID> <N> fix|no-change|later [--reason T]`.
pub fn decide(ctx: &Ctx, input: ReviewDecideInput) -> Result<ReviewDecideOutput, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "review decide")?;
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    if input.n == 0 {
        return Err(usage("give the finding number (1 or more)"));
    }
    let key = repo.review_key(&id);
    let path = review_path(repo.ops_dir(), &key);
    let decision = Decision::new(input.decision, input.reason.unwrap_or_default().trim());
    let lock = if ctx.plan_only() {
        None
    } else {
        Some(opsfs::lock(repo.ops_dir())?)
    };
    let mut r = load_for(&repo, &key, &id.raw, ErrorCode::NotFound)?;
    review::decide(&mut r, input.n, decision.clone()).map_err(|e| e.into_error(ErrorCode::ReviewInvalid))?;
    if let Some(lock) = &lock {
        opsfs::write_json(&path, &r)?;
        let mut ev = FindingDecided::default();
        ev.id = id.raw.clone();
        ev.n = input.n;
        ev.decision = decision.clone();
        repo.record_held(lock, "review.decide", Event::FindingDecided(ev))?;
    }
    let mut out = ReviewDecideOutput::default();
    out.id = id.raw;
    out.n = input.n;
    out.decision = decision;
    out.undecided = review::undecided(&r);
    Ok(out)
}

/// What [`record_fix`] made of the engine's fix of a review.
#[derive(Debug, Clone, PartialEq)]
pub enum FixRecord {
    /// The fix is recorded: the review as written, which covers the lane's head now.
    Recorded(Box<Review>),
    /// The lane's head is still the reviewed commit: the fix changed nothing (its fixer rejected every FIX item),
    /// so nothing is recorded and the review stands as decided.
    Unchanged,
    /// The fix changed these paths, each to content that is neither the reviewed commit's nor the integration
    /// branch's, and none is a FIX item's file, a test beside one, or a path the stage left conflicted: nothing is
    /// recorded, so the lane's head is stale against the review and the slice goes back to review.
    Beyond(Vec<String>),
    /// A FIX item names a file no fix may change, each given with why ([`fix_scope`]): outside the lane's own
    /// changes, or a file no fix changes whatever a review says. Nothing is recorded: the review cannot be fixed, so
    /// the engine fails the step, and the lane goes back to review once its head moved past the reviewed commit.
    OutOfScope(Vec<String>),
}

/// Records the engine's fix of a slice's review (engine §3.2, E3): its fix step ended with the lane at `head`, so
/// a merge takes the lane up to `head` as covered by the review ([`Review::covered`]). A library call of the
/// engine's, not an op: no agent can record a fix, and an agent's environment is refused
/// ([`caster_op::refuse_agent_writer`]), as is a repository that holds a replace ref.
///
/// The review must still be the one the fix step served (its commit `reviewed`); every FIX item's file must be one a
/// fix may change ([`fix_scope`], else [`FixRecord::OutOfScope`]); `head` must descend from the reviewed commit, and
/// the slice's lane branch must be at `head`, not only the fix's worktree; anything else is `REVIEW_STALE`. The fix
/// is recorded only when it carries no unreviewed content. Every path whose entry (blob, mode, type, a submodule's
/// commit, or presence) differs between the reviewed commit and `head` must hold at `head` what the integration
/// branch holds (at its tip, or at its commit the lane merged, the merge base of the two), so it came from merging
/// the integration branch; else it must be a file a finding decided `fix` names, a test beside one ([`test_beside`],
/// a regular file at `head`, mode `100644`), or one of `conflicts`, the paths the stage of the merge this fix serves
/// left conflicted. Otherwise nothing is recorded ([`FixRecord::Beyond`]); a fix that changed nothing records nothing
/// either ([`FixRecord::Unchanged`]).
pub fn record_fix(
    ctx: &Ctx,
    id: &str,
    reviewed: &str,
    head: &str,
    step: &str,
    conflicts: &[String],
) -> Result<FixRecord, CasterError> {
    caster_op::refuse_agent_writer(&ctx.env, "a fix record")?;
    let repo = Repo::open(ctx)?;
    repo.refuse_replace_refs("a fix record")?;
    let id = repo.slice(id)?;
    let key = repo.review_key(&id);
    let path = review_path(repo.ops_dir(), &key);
    let lock = opsfs::lock(repo.ops_dir())?;
    let mut r = load_for(&repo, &key, &id.raw, ErrorCode::ReviewMissing)?;
    if !r.sha.trim().eq_ignore_ascii_case(reviewed.trim()) {
        return Err(CasterError::new(
            ErrorCode::ReviewStale,
            format!(
                "the review of {} is at {} now, not at {}, the commit the fix served",
                id.raw,
                one_line(&r.sha, 12),
                one_line(reviewed, 12)
            ),
        ));
    }
    let sha = repo.git.rev_parse(r.sha.trim())?;
    let head = repo.git.rev_parse(head.trim())?;
    let base = repo.integration_head()?;
    let fixed_files: BTreeSet<String> = fix_list(&r)
        .iter()
        .map(|f| repo_path(&f.file))
        .filter(|f| !f.is_empty())
        .collect();
    let out = fix_scope(&repo, &base, &sha, &id.raw, &fixed_files)?;
    if !out.is_empty() {
        return Ok(FixRecord::OutOfScope(out));
    }
    if head == sha {
        return Ok(FixRecord::Unchanged);
    }
    if !repo.git.is_ancestor(&sha, &head)? {
        return Err(CasterError::new(
            ErrorCode::ReviewStale,
            format!(
                "the lane of {} at {} does not descend from the reviewed commit {}: the fix rewrote its history",
                id.raw,
                one_line(&head, 12),
                one_line(&sha, 12)
            ),
        ));
    }
    let lane = Lanes::scan(&repo, &base)?.source(&repo, &id, std::slice::from_ref(&head))?;
    match lane.filter(|l| !l.reference.is_empty()) {
        Some(l) if l.head == head => {}
        Some(l) => {
            return Err(CasterError::new(
                ErrorCode::ReviewStale,
                format!(
                    "the lane {} of {} is at {}, not at the fix's head {}",
                    l.reference,
                    id.raw,
                    one_line(&l.head, 12),
                    one_line(&head, 12)
                ),
            ));
        }
        None => {
            return Err(CasterError::new(
                ErrorCode::ReviewStale,
                format!(
                    "no lane branch of {} is at the fix's head {}",
                    id.raw,
                    one_line(&head, 12)
                ),
            ));
        }
    }
    // What the integration branch holds: at its tip, and at the commit of it the lane merged (when the tip moved on
    // since the fixer's merge).
    let from_tip = diff_names(&repo, &base, &head)?;
    let from_merged = match repo.merge_base(&base, &head)? {
        Some(m) if m != base => Some(diff_names(&repo, &m, &head)?),
        _ => None,
    };
    let conflicted: BTreeSet<String> = conflicts
        .iter()
        .map(|p| repo_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    let beyond: Vec<String> = diff_modes(&repo, &sha, &head)?
        .into_iter()
        .filter(|(p, _)| from_tip.contains(p) && from_merged.as_ref().is_none_or(|d| d.contains(p)))
        .filter(|(p, _)| !conflicted.contains(p) && !fixed_files.contains(p))
        .filter(|(p, mode)| !(mode == REGULAR_FILE && fixed_files.iter().any(|x| test_beside(p, x))))
        .map(|(p, _)| p)
        .collect();
    if !beyond.is_empty() {
        return Ok(FixRecord::Beyond(beyond));
    }
    r.fixed = Some(caster_contracts::review::ReviewFix::new(head, step.trim()));
    opsfs::write_json(&path, &r)?;
    drop(lock);
    Ok(FixRecord::Recorded(Box::new(r)))
}

/// The git mode of a regular, non-executable file: the only kind a test beside a FIX file may be at a fix's head.
const REGULAR_FILE: &str = "100644";

/// The FIX items' files a fix of slice `id` may not change (E3), each as `<file> (<why>)`: a file no fix changes
/// whatever a review says ([`never_fixable`], or a protected path of the integration branch's config), or a file
/// outside the lane's own changes, one that does not differ between the merge base of the integration branch and the
/// reviewed commit, and that commit. A reviewer's free text names a FIX item's file, so it opens no file the lane did
/// not change.
///
/// The one exception to the protected paths is a charter `S` slice an owner act opened (docs/design/specialists.md
/// §9.3, R-SPEC-02): its fix may change the protected paths its charter step may write, exactly what the hooks exempt
/// for its lane and fixer and what `CHARTER_SCOPE` keeps ([`crate::lane::charter_granted`]: its specialist's canon but
/// the owner's notes, its proof, and for the Head the instruments but caster's process paths), with the slice opened
/// as the merge decides it ([`charter_opened`]: its `charter.opened` record and the owner act it names; the ledger is
/// read only when a protected FIX file is one the exemption grants). [`never_fixable`] and the lane's own changes
/// still hold for those files, and the merge's `CHARTER_SCOPE` and the owner's Allow bound to the refused commit
/// still decide whether the fix lands.
pub(crate) fn fix_scope(
    repo: &Repo,
    base: &str,
    reviewed: &str,
    id: &str,
    files: &BTreeSet<String>,
) -> Result<Vec<String>, CasterError> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let own = match repo.merge_base(base, reviewed)? {
        Some(m) => diff_names(repo, &m, reviewed)?,
        None => BTreeSet::new(),
    };
    let listed: Vec<String> = files.iter().cloned().collect();
    let cfg = repo.trusted_at(base)?;
    let mut protected = crate::lane::protected_touched(&caster_core::config::protected_paths(&cfg), &listed)?;
    if !protected.is_empty() {
        let granted = crate::lane::charter_granted(&cfg, id, &protected, |specialist| {
            Ok(charter_opened(&repo.charter_events()?, id, specialist))
        })?;
        protected.retain(|p| !granted.contains(p));
    }
    let mut out = Vec::new();
    for f in files {
        let why = match never_fixable(f) {
            Some(why) => why,
            None if protected.iter().any(|p| p == f) => "a protected path",
            None if !own.contains(f) => "not among the lane's own changes",
            None => continue,
        };
        out.push(format!("{f} ({why})"));
    }
    Ok(out)
}

/// Why no fix may change `path`, whatever a review says (E3): build configuration (a `Cargo.toml`, a `Cargo.lock` or
/// a `build.rs` anywhere, anything under a `.cargo/` directory), CI configuration (under `.github/`), or caster's and
/// Claude Code's own files (under `.caster/` or `.claude/`). Names compare case-insensitively. `None` for any other
/// path; the config's protected paths are [`fix_scope`]'s.
pub(crate) fn never_fixable(path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = path.split('/').collect();
    let (name, dirs) = parts.split_last()?;
    let is = |c: &&str, n: &str| c.eq_ignore_ascii_case(n);
    if ["Cargo.toml", "Cargo.lock", "build.rs"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
        || dirs.iter().any(|c| is(c, ".cargo"))
    {
        return Some("build configuration");
    }
    if dirs.iter().any(|c| is(c, ".github")) {
        return Some("CI configuration");
    }
    if dirs.iter().any(|c| is(c, ".caster") || is(c, ".claude")) {
        return Some("caster's or Claude Code's own files");
    }
    None
}

/// The paths whose tree entry differs between commits `a` and `b`: content, mode, type (a symlink included), a
/// submodule's commit, or presence; a rename as a deletion and an addition. The `-z` records are taken whole, only
/// empty ones dropped.
fn diff_names(repo: &Repo, a: &str, b: &str) -> Result<BTreeSet<String>, CasterError> {
    let out = repo.git_text(&[
        "diff",
        "--name-only",
        "--no-renames",
        "--no-ext-diff",
        "--ignore-submodules=none",
        "-z",
        a,
        b,
        "--",
    ])?;
    Ok(out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// The paths of [`diff_names`], each with its git mode at `b` (`100644`, `100755`, `120000` for a symlink, `160000`
/// for a submodule, `000000` when `b` lacks it), from `git diff --raw -z`.
fn diff_modes(repo: &Repo, a: &str, b: &str) -> Result<BTreeMap<String, String>, CasterError> {
    let out = repo.git_text(&[
        "diff",
        "--raw",
        "--no-renames",
        "--no-ext-diff",
        "--ignore-submodules=none",
        "--no-abbrev",
        "-z",
        a,
        b,
        "--",
    ])?;
    let mut map = BTreeMap::new();
    let mut fields = out.split('\0');
    while let Some(meta) = fields.next() {
        let Some(meta) = meta.strip_prefix(':') else {
            continue;
        };
        let Some(path) = fields.next() else {
            break;
        };
        let mode = meta.split(' ').nth(1).unwrap_or_default();
        if !path.is_empty() {
            map.insert(path.to_string(), mode.to_string());
        }
    }
    Ok(map)
}

/// A finding's file as a repository path: forward slashes, no leading `./`.
fn repo_path(file: &str) -> String {
    let p = file.trim().replace('\\', "/");
    p.trim_start_matches("./").to_string()
}

/// The extensions a file under a crate's `tests/` may have to be a test beside a FIX file: Rust sources and their
/// fixtures.
const TESTS_DIR_EXTENSIONS: &[&str] = &[
    ".rs", ".json", ".toml", ".txt", ".md", ".snap", ".jsonl", ".yaml", ".yml",
];

/// Whether `path` is a test beside `fixed`, a FIX item's file (E3). When `fixed` has a crate root, the non-empty part
/// of its path before its nearest `src` directory: a Rust source or a fixture ([`TESTS_DIR_EXTENSIONS`]) under
/// `<root>/tests/`, or a test-named file ([`test_named`]) under `<root>/src/`. Without one (a file at the
/// repository's root, or under a top-level `src`): a test-named file in `fixed`'s own directory only. Never a file
/// no fix may change ([`never_fixable`]), a path with a component that starts with `.git` (`.gitattributes`,
/// `.github/`, `.gitmodules` ...), anything under `src/bin/`, nor a shell script (`*.sh`, `*.ps1`, `*.cmd`, `*.bat`).
/// [`record_fix`] also requires a regular file at the fix's head (mode `100644`: no symlink, submodule or executable).
pub(crate) fn test_beside(path: &str, fixed: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let Some((name, dirs)) = parts.split_last() else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if never_fixable(path).is_some()
        || parts.iter().any(|c| c.starts_with(".git"))
        || dirs.windows(2).any(|w| w[0] == "src" && w[1] == "bin")
        || [".sh", ".ps1", ".cmd", ".bat"].iter().any(|x| lower.ends_with(x))
    {
        return false;
    }
    let fixed_parts: Vec<&str> = fixed.split('/').collect();
    let fixed_dirs = &fixed_parts[..fixed_parts.len().saturating_sub(1)];
    let root = fixed_dirs
        .iter()
        .rposition(|d| *d == "src")
        .map(|i| &fixed_dirs[..i])
        .filter(|r| !r.is_empty());
    match root {
        Some(root) => match dirs.strip_prefix(root).and_then(|rest| rest.first()) {
            Some(&"tests") => TESTS_DIR_EXTENSIONS.iter().any(|x| lower.ends_with(x)),
            Some(&"src") => test_named(name),
            _ => false,
        },
        None => dirs == fixed_dirs && test_named(name),
    }
}

/// Whether a file name is a test's: `test_*`, `*_test.*`, `*_tests.*`, `*_spec.*`, `*.test.*`, `*.spec.*`, `*Test.*`,
/// `*Tests.*`, `test.*` or `tests.*`.
pub(crate) fn test_named(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    let low_stem = stem.to_ascii_lowercase();
    low_stem == "test"
        || low_stem == "tests"
        || lower.starts_with("test_")
        || low_stem.ends_with("_test")
        || low_stem.ends_with("_tests")
        || low_stem.ends_with("_spec")
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
}

/// Whether a review is stale: the slice's lane head moved past the commit the review covers (the reviewed one, or
/// the engine's fix of it).
pub(crate) fn is_stale(repo: &Repo, lanes: &Lanes, r: &Review) -> Result<bool, CasterError> {
    let Some(id) = repo.grammar().parse(r.id.trim()) else {
        return Ok(false);
    };
    let hints = [r.covered().to_string(), r.sha.clone()];
    Ok(lanes
        .source(repo, &id, &hints)?
        .is_some_and(|l| !l.head.eq_ignore_ascii_case(r.covered())))
}

fn check_row(repo: &Repo, lanes: &Lanes, r: &Review) -> Result<ReviewCheckRow, CasterError> {
    let mut row = ReviewCheckRow::default();
    row.id = r.id.clone();
    row.sha = r.sha.clone();
    row.undecided = review::undecided(r);
    row.stale = is_stale(repo, lanes, r)?;
    row.ok = row.undecided.is_empty() && !row.stale;
    Ok(row)
}

/// `review check [<ID>|--all]`: every finding decided, and the review not stale. Exit 10 when a row is not ok.
pub fn check(ctx: &Ctx, input: ReviewCheckInput) -> Result<ReviewCheck, CasterError> {
    let repo = Repo::open(ctx)?;
    let head = repo.integration_head()?;
    let lanes = Lanes::scan(&repo, &head)?;
    let mut rows = Vec::new();
    match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) if !input.all => {
            let id = repo.slice(raw)?;
            let r = load_for(&repo, &repo.review_key(&id), &id.raw, ErrorCode::ReviewMissing)?;
            rows.push(check_row(&repo, &lanes, &r)?);
        }
        _ if input.all => {
            let mut reviews = Vec::new();
            let dir = reviews_dir(repo.ops_dir());
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if !name.ends_with(".json") || name.ends_with(".packet.json") {
                        continue;
                    }
                    if let Some(r) = load(&e.path())? {
                        reviews.push(r);
                    }
                }
            }
            let g = repo.grammar();
            reviews.sort_by(|a, b| match (g.parse(&a.id), g.parse(&b.id)) {
                (Some(x), Some(y)) => g.sort_key(&x).cmp(&g.sort_key(&y)),
                _ => a.id.cmp(&b.id),
            });
            for r in &reviews {
                rows.push(check_row(&repo, &lanes, r)?);
            }
        }
        _ => return Err(usage("give a slice ID or --all")),
    }
    let mut out = ReviewCheck::default();
    out.ok = rows.iter().all(|r| r.ok);
    out.rows = rows;
    Ok(out)
}

/// `review show <ID> [--digest]`.
pub fn show(ctx: &Ctx, input: ReviewShowInput) -> Result<ReviewShow, CasterError> {
    let repo = Repo::open(ctx)?;
    let id = repo.slice(&input.id)?;
    let r = load_for(&repo, &repo.review_key(&id), &id.raw, ErrorCode::NotFound)?;
    let mut out = ReviewShow::default();
    out.digest = input.digest.then(|| digest(&r, repo.cfg.review.scale));
    out.review = r;
    Ok(out)
}

/// The whole review as text, without needing the project's scale: the lens scores and their total, the verdict,
/// what was confirmed, and each finding with its details and decision.
pub fn detail_text(r: &Review) -> String {
    detail_text_painted(r, &RenderOpts::default())
}

/// [`detail_text`] with the slice ID, each finding's number and severity, and each decision in their tones.
pub fn detail_text_painted(r: &Review, o: &RenderOpts) -> String {
    let sha7: String = r.sha.chars().take(7).collect();
    let mut out = format!(
        "{} blind review ({})",
        o.strong(&r.id),
        if sha7.is_empty() { "-" } else { &sha7 }
    );
    if !r.reviewer.trim().is_empty() {
        out.push_str(&format!(", {}", one_line(&r.reviewer, 40)));
    }
    out.push('\n');
    let total: u32 = r.lenses.iter().map(|l| l.score).sum();
    let lenses: Vec<String> = r
        .lenses
        .iter()
        .map(|l| format!("{} {}", one_line(&l.name, 40), l.score))
        .collect();
    out.push_str(&format!(
        "Scores: {} (total {total}). Verdict: {}.\n",
        if lenses.is_empty() {
            "none".to_string()
        } else {
            lenses.join(", ")
        },
        verdict_word(r)
    ));
    if !r.confirmed.trim().is_empty() {
        out.push_str(&format!("Confirmed: {}\n", one_line(&r.confirmed, 400)));
    }
    for f in &r.findings {
        out.push_str(&finding_line_painted(f, o));
        match &f.decision {
            Some(d) if !d.reason.trim().is_empty() => {
                out.push_str(&format!(
                    " -> {}: {}\n",
                    decision_painted(Some(d), o),
                    one_line(&d.reason, 200)
                ));
            }
            d => out.push_str(&format!(" -> {}\n", decision_painted(d.as_ref(), o))),
        }
        for (k, v) in [
            ("Lens", &f.lens),
            ("Evidence", &f.evidence),
            ("Failure", &f.failure_scenario),
            ("Fix", &f.fix),
        ] {
            if !v.trim().is_empty() {
                out.push_str(&format!("   {k}: {}\n", one_line(v, 400)));
            }
        }
    }
    for a in &r.also {
        out.push_str(&format!("Also: {}\n", one_line(a, 400)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::review::{LensScore, Severity};

    fn finding(n: u32, d: Option<DecisionValue>) -> Finding {
        let mut f = Finding::default();
        f.n = n;
        f.severity = Severity::Should;
        f.file = "src/x.rs".into();
        f.line = Some(n * 10);
        f.summary = format!("finding {n}");
        f.decision = d.map(|v| Decision::new(v, "because"));
        f
    }

    fn sample() -> Review {
        let mut r = Review::default();
        r.id = "G1-S2".into();
        r.sha = "9c1e2d4aa".into();
        r.reviewer = "sonnet".into();
        r.lenses = vec![LensScore::new("correctness", 8), LensScore::new("tests", 7)];
        r.findings = vec![
            finding(1, Some(DecisionValue::Fix)),
            finding(2, Some(DecisionValue::Later)),
            finding(3, None),
            finding(4, Some(DecisionValue::NoChange)),
        ];
        r
    }

    #[test]
    fn merge_review_fix_may_touch_tests_beside_its_items_only() {
        for name in [
            "greeting_test.go",
            "view.test.ts",
            "test_view.py",
            "tests.rs",
            "ViewTest.java",
            "flow_spec.rb",
        ] {
            assert!(test_named(name), "{name}");
        }
        for name in ["greeting.rs", "contest.rs", "testing.md", "latest.rs"] {
            assert!(!test_named(name), "{name}");
        }
        // A crate FIX file: `<root>/tests/**`, and test-named files under `<root>/src/**`.
        let fixed = "crates/x/src/review.rs";
        assert!(test_beside("crates/x/tests/flow.rs", fixed));
        assert!(test_beside("crates/x/tests/fixtures/data.json", fixed));
        assert!(test_beside("crates/x/src/review_test.rs", fixed));
        assert!(test_beside("crates/x/src/deep/view.test.ts", fixed));
        assert!(!test_beside("crates/x/src/other.rs", fixed), "not test-named");
        assert!(!test_beside("crates/y/tests/flow.rs", fixed), "another crate");
        assert!(
            !test_beside("crates/x/benches/flow_test.rs", fixed),
            "neither tests/ nor src/"
        );
        assert!(!test_beside("crates/x/build.rs", fixed));
        assert!(!test_beside("crates/x/tests/run.sh", fixed), "a script");
        assert!(!test_beside("crates/x/tests/run.PS1", fixed), "a script");
        assert!(!test_beside("crates/x/tests/run.cmd", fixed), "a script");
        assert!(!test_beside("crates/x/tests/run.bat", fixed), "a script");
        // A root-level FIX file, or one under a top-level `src`: test-named files in its own directory only.
        assert!(test_beside("readme_test.md", "README.md"));
        assert!(!test_beside("tests/readme.rs", "README.md"));
        assert!(!test_beside("docs/readme_test.md", "README.md"));
        assert!(test_beside("src/greeting_test.txt", "src/greeting.txt"));
        assert!(
            !test_beside("tests/greeting.txt", "src/greeting.txt"),
            "no crate root: not every test"
        );
        assert!(!test_beside("src/sub/greeting_test.txt", "src/greeting.txt"));
        assert!(!test_beside("src/greeting_test.sh", "src/greeting.txt"));
        // A FIX file outside any `src`: its own directory only.
        assert!(test_beside("app/lib/view.test.ts", "app/lib/view.ts"));
        assert!(!test_beside("app/tests/view.ts", "app/lib/view.ts"));
        assert!(!test_beside("app/lib/__tests__/view.ts", "app/lib/view.ts"));
        assert_eq!(repo_path(" ./src\\x.rs "), "src/x.rs");
    }

    /// E3 (A3): what a test beside a FIX file may never be: a Rust source or a fixture is all `<root>/tests/` holds,
    /// and no `.git*` path, nothing under `src/bin/`, no build or CI configuration, whatever its name.
    #[test]
    fn merge_review_a_test_beside_is_never_config_a_binary_or_a_git_file() {
        let fixed = "crates/x/src/review.rs";
        for ok in [
            "crates/x/tests/flow.rs",
            "crates/x/tests/data/case.json",
            "crates/x/tests/data/case.jsonl",
            "crates/x/tests/data/case.toml",
            "crates/x/tests/data/case.txt",
            "crates/x/tests/data/case.md",
            "crates/x/tests/snapshots/flow.snap",
            "crates/x/tests/data/case.yaml",
            "crates/x/tests/data/case.yml",
        ] {
            assert!(test_beside(ok, fixed), "{ok}");
        }
        for not in [
            "crates/x/tests/helper.py",
            "crates/x/tests/data/blob.bin",
            "crates/x/tests/run.exe",
            "crates/x/tests/Cargo.toml",
            "crates/x/tests/data/Cargo.lock",
            "crates/x/tests/build.rs",
            "crates/x/tests/.cargo/config.toml",
            "crates/x/tests/.github/flow.yml",
            "crates/x/tests/.gitattributes",
            "crates/x/tests/.gitmodules",
            "crates/x/tests/.git/hooks/pre-commit.rs",
            "crates/x/tests/.claude/settings.json",
            "crates/x/tests/.caster/hooks/flow.rs",
            "crates/x/src/bin/tool_test.rs",
            "crates/x/src/bin/test.rs",
        ] {
            assert!(!test_beside(not, fixed), "{not}");
        }
        assert!(
            !test_beside("src/bin/main_test.rs", "src/bin/main.rs"),
            "under src/bin/ at the top too"
        );
        assert!(!test_beside(".github/flow_test.yml", ".github/flow.yml"));
        for (path, why) in [
            ("Cargo.toml", Some("build configuration")),
            ("crates/x/Cargo.toml", Some("build configuration")),
            ("cargo.lock", Some("build configuration")),
            ("crates/x/build.rs", Some("build configuration")),
            (".cargo/config.toml", Some("build configuration")),
            (".github/workflows/ci.yml", Some("CI configuration")),
            (".caster/hooks/pre-commit", Some("caster's or Claude Code's own files")),
            (".claude/settings.json", Some("caster's or Claude Code's own files")),
            ("crates/x/src/review.rs", None),
            ("docs/build.rs.md", None),
        ] {
            assert_eq!(never_fixable(path), why, "{path}");
        }
    }

    #[test]
    fn merge_review_score_counts_and_fix_list() {
        let r = sample();
        assert_eq!(score(&r, 10).as_deref(), Some("15/20"));
        assert_eq!(decision_counts(&r), (1, 1));
        assert_eq!(fix_list(&r).iter().map(|f| f.n).collect::<Vec<_>>(), vec![1]);
        assert_eq!(score(&Review::default(), 10), None);
    }

    #[test]
    fn merge_review_digest_lists_each_finding() {
        let d = digest(&sample(), 10);
        let lines: Vec<&str> = d.lines().collect();
        assert_eq!(
            lines[0],
            "G1-S2 at 9c1e2d4 by sonnet: 15/20, verdict rework; 4 findings, 1 undecided"
        );
        assert_eq!(lines[1], "1. SHOULD src/x.rs:10 — finding 1 [fix]");
        assert_eq!(lines[3], "3. SHOULD src/x.rs:30 — finding 3 [undecided]");
        assert_eq!(lines[4], "4. SHOULD src/x.rs:40 — finding 4 [no-change]");
    }

    #[test]
    fn merge_review_brief_claims_are_the_acceptance_lines() {
        // A `proof:` line is the engine's to run, not a claim the reviewer checks.
        let text =
            caster_testkit_free_brief().replace("bar: p95_ms <= 50\n", "bar: p95_ms <= 50\nproof: alpha.render\n");
        assert!(text.contains("proof: alpha.render"));
        let claims = brief_claims(&text);
        assert_eq!(
            claims,
            vec![
                "The acceptance command passes: `cargo test -p parser`.".to_string(),
                "This test goes through the real entry point: tests/cli.rs::parses_through_main.".to_string(),
                "The bar holds: p95_ms <= 50.".to_string(),
            ]
        );
        assert!(brief_claims("not a brief").is_empty());
    }

    fn caster_testkit_free_brief() -> String {
        "# G1-S2: Parse the config file\n<!-- caster mode=FULL executor=claude effort=high -->\n## Goal\nParse.\n\
         ## Acceptance\n```acceptance\nrun: cargo test -p parser\nentry: tests/cli.rs::parses_through_main\n\
         bar: p95_ms <= 50\n```\n"
            .to_string()
    }
}
