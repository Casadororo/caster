//! The engine's own commits (docs/design/specialists.md §3.4, §7.5) and their first writer, a specialist's debt
//! over existing work (§6.2).
//!
//! - **The commit path.** An engine commit goes through `caster_merge::merge::engine_commit`, the commit path of
//!   `merge finish`: in the integration worktree, under the merge lock, never while a merge is staged or the worktree
//!   holds a change, the gate run on its staged tree with `verify` from the integration head, then the commit through
//!   the main root's hooks (`Caster-Stage: engine`), recorded `engine.committed {sha, commit_kind, act}`. Only the
//!   kinds `engine.committed` names, each to its own paths. No op reaches it: only the engine's process commits so.
//! - **Batched per tick.** A step that ends with something to commit hands it to the tick's batch ([`Pending`]); the
//!   tick commits the batch once, after the steps that ended are read and before anything new starts, while no hold of
//!   the owner's is active. A commit that is refused fails its step with the reason.
//! - **Debt.** When the integration head holds a usable exam of a specialist with `[regression] items` and no
//!   `specialists/<id>/proof/debt.toml` ever was in its history ([`debts_due`]), the engine runs those items on the
//!   integration head itself in one proof job (`crate::proof::start_debt`; its step's slice part is `debt@<id>`), and
//!   commits what failed there as `debt.toml` (`crate::proof::measured_debt`), even when nothing failed: the file in
//!   the history is the record that the measurement was made, so it is made once. Afterwards a slice's regression run
//!   fails only on new debt (`crate::proof`), a class-required run stays absolute, and the merge's ratchet lets a
//!   slice only shrink the file. When the debt holds entries, the owner gets one question naming them and the
//!   `caster request` that asks for the backfill.
//! - **The environment's re-measure** (§6.5, SP19.e). A specialist whose goldens' record (`env.toml` at the
//!   integration head) holds another fingerprint than the newest receipt that counts is due for a re-measure
//!   ([`remeasure_due`]): one proof job for every such specialist (`crate::proof::start_remeasure`), unless a
//!   re-measure under that fingerprint already waits for the owner. Its end raises one card, old against new per
//!   golden and noise floor ([`ask_remeasure`]). The owner's `caster baseline accept --env <sha8>` (an `accept` act
//!   with no slice, the re-measured head in `sha`) recorded after that re-measure's receipt lets the engine commit what
//!   it captured ([`remeasure_commit`], `engine.committed` of kind `remeasure`, the act's time in `act`): each golden
//!   captured again, each re-measured specialist's `env.toml`, and the noise-floor citations of its exam that measured
//!   a variation (`remeasure@<sha8>`), nothing else of it: thresholds never move, and the commit path refuses an exam
//!   that differs otherwise (`caster_merge::merge::engine_commit`). The new record closes the hole: the receipts it
//!   excused are stale, and the proofs run again.

use crate::proof::Remeasured;
use caster_contracts::engine::StepRecord;
use caster_contracts::ledger::EngineCommitKind;
use caster_contracts::proof::{Debt, Fingerprint, GoldenEnv};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, ProjectHandle, Registry};
use caster_state::proof::{ProofView, REMEASURE, Receipts};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub use caster_merge::merge::EngineCommit;

/// One commit a step hands to the tick's batch: the step it ends, the commit, and the debt it writes (for the card).
#[derive(Debug, Clone)]
pub(crate) struct Pending {
    pub rec: StepRecord,
    pub commit: EngineCommit,
    pub specialist: String,
    pub debt: Debt,
    /// The step's result lines, as measured.
    pub lines: Vec<String>,
}

/// Makes the engine commit `c` ([`caster_merge::merge::engine_commit`], module docs) and returns its SHA.
pub fn land(ctx: &Ctx, c: &EngineCommit) -> Result<String, CasterError> {
    caster_merge::merge::engine_commit(ctx, c)
}

/// Resolves a merge lock an earlier engine's commit left ([`caster_merge::merge::engine_commit_recover`]): its record
/// written when the commit landed, else its files put back; the lock released.
pub fn recover(ctx: &Ctx) -> Result<bool, CasterError> {
    caster_merge::merge::engine_commit_recover(ctx)
}

/// The engine commit of `specialist`'s measured `debt`: `specialists/<id>/proof/debt.toml`, no act.
pub fn debt_commit(specialist: &str, debt: &Debt) -> Result<EngineCommit, CasterError> {
    let text = caster_formats::exam::render_debt(debt).map_err(|e| e.into_error(ErrorCode::Internal))?;
    let n = debt.debt.len();
    let mut c = EngineCommit::default();
    c.kind = EngineCommitKind::Debt;
    c.subject = format!(
        "engine: debt of {specialist}'s first exam over existing work ({n} regression run{} fail{})",
        if n == 1 { "" } else { "s" },
        if n == 1 { "s" } else { "" }
    );
    c.files = vec![(caster_formats::exam::debt_path(specialist), text.into_bytes())];
    Ok(c)
}

/// The specialists whose debt is due (module docs): the integration head holds a usable exam of theirs whose
/// `[regression] items` give a run, and its history never held their `debt.toml` (every branch merged into it
/// searched, `--full-history`). A history that cannot be read makes none due.
pub(crate) fn debts_due(ctx: &Ctx, p: &ProjectHandle, view: &ProofView) -> Vec<String> {
    if !crate::proof::full_sha(&view.integration) {
        return Vec::new();
    }
    view.exams
        .iter()
        .filter(|(id, _)| !view.invalid.contains_key(*id) && p.config.specialists.contains_key(*id))
        .filter(|(id, exam)| !caster_state::proof::regression_runs(exam, id).runs.is_empty())
        .filter(|(id, _)| {
            let path = caster_formats::exam::debt_path(id);
            // Held at the head: the cheap answer, every tick once the debt is recorded.
            let at_head = format!("{}:{path}", view.integration);
            if crate::mech::git(ctx, &p.main_root, &["cat-file", "-e", &at_head]).is_ok_and(|o| o.success()) {
                return false;
            }
            crate::mech::git_ok(
                ctx,
                &p.main_root,
                &["rev-list", "-1", "--full-history", &view.integration, "--", &path],
            )
            .is_ok_and(|out| out.trim().is_empty())
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// Whether `specialist`'s measured `debt` may still be committed: the integration worktree's HEAD still holds the
/// head it measured, and `debt.toml` was never in its history (another commit may have brought one since). `Err`
/// says why not.
pub(crate) fn still_due(ctx: &Ctx, specialist: &str, debt: &Debt) -> Result<(), String> {
    let p = ctx.project().map_err(|e| e.message)?;
    let dir = caster_state::paths::integration_dir(p);
    let head = crate::mech::git_ok(ctx, &dir, &["rev-parse", "--verify", "HEAD"]).map_err(|e| e.message)?;
    let holds =
        crate::mech::git(ctx, &dir, &["merge-base", "--is-ancestor", &debt.measured, &head]).is_ok_and(|o| o.success());
    if !holds {
        return Err(format!(
            "the integration head {} no longer holds the measured head {}",
            head.get(..7).unwrap_or_default(),
            debt.measured.get(..7).unwrap_or_default()
        ));
    }
    let path = caster_formats::exam::debt_path(specialist);
    match crate::mech::git_ok(ctx, &dir, &["rev-list", "-1", "--full-history", &head, "--", &path]) {
        Ok(out) if out.trim().is_empty() => Ok(()),
        Ok(out) => Err(format!(
            "{path} is already in the integration branch's history (commit {})",
            out.trim().get(..7).unwrap_or_default()
        )),
        Err(e) => Err(e.message),
    }
}

/// Why an engine commit could not start now, before a job measures what it would commit: a merge is staged (or
/// another engine commit holds the lock), or the integration worktree holds a change. `None` when it can.
pub(crate) fn blocked(ctx: &Ctx, p: &ProjectHandle) -> Option<String> {
    match caster_merge::merge::read_lock(&p.ops_dir) {
        Ok(Some(l)) if l.engine.is_some() => return Some("an engine commit holds the merge lock".into()),
        Ok(Some(l)) => return Some(format!("the merge of {} is staged", l.id)),
        Ok(None) => {}
        Err(e) => return Some(e.message),
    }
    let dir = caster_state::paths::integration_dir(p);
    match crate::mech::git_ok(ctx, &dir, &["status", "--porcelain=v1", "--untracked-files=normal"]) {
        Ok(out) if out.trim().is_empty() => None,
        Ok(_) => Some(format!("the integration worktree {} holds changes", dir.display())),
        Err(e) => Some(e.message),
    }
}

/// The owner's card for a committed debt (module docs): one question naming the runs in debt and the request that
/// asks for the backfill. Best effort: a question that cannot be written is not asked again.
pub(crate) fn ask_backfill(reg: &Registry, ctx: &Ctx, specialist: &str, sha: &str, debt: &Debt) -> Option<u32> {
    if debt.debt.is_empty() {
        return None;
    }
    let sha7 = sha.get(..7).unwrap_or(sha);
    let path = caster_formats::exam::debt_path(specialist);
    let runs: Vec<String> = debt
        .debt
        .iter()
        .take(8)
        .map(|e| {
            let paths = if e.failing.is_empty() {
                String::new()
            } else {
                format!(
                    " ({} failing path{})",
                    e.failing.len(),
                    if e.failing.len() == 1 { "" } else { "s" }
                )
            };
            format!("{}{paths}", caster_state::proof::run_text(&e.item, &e.args))
        })
        .collect();
    let more = debt.debt.len().saturating_sub(runs.len());
    let text = format!("Backfill the debt {path} records: make each listed run pass, then remove its entry");
    let input = json!({
        "title": format!("{specialist}: debt over existing work at {sha7}"),
        "question": format!(
            "The first exam of specialist `{specialist}` found {} regression run{} failing on the work already there; \
             commit {sha7} records them in {path}. Slices now fail only on new debt. To ask for the backfill, run: \
             caster request {specialist} \"{text}\". Answer anything to close this card.",
            debt.debt.len(),
            if debt.debt.len() == 1 { "" } else { "s" },
        ),
        "context": format!(
            "In debt: {}{}.",
            runs.join("; "),
            if more > 0 { format!(" and {more} more") } else { String::new() }
        ),
    });
    let out = reg.run_json(ctx, "ask.add", input).ok()?;
    out.json.get("n")?.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// A refusal an engine commit's step fails with, in one line.
pub(crate) fn refusal(e: &CasterError) -> String {
    format!("{}: {}", e.code.as_str(), e.message)
}

// ───────────────────────────── the environment's re-measure (§6.5)

/// The goldens' records at `view`'s integration head (`env.toml`), by specialist: of every specialist with a usable
/// exam there, configured, with a baseline item, whose record is a file that parses.
pub(crate) fn env_records(ctx: &Ctx, p: &ProjectHandle, view: &ProofView) -> BTreeMap<String, GoldenEnv> {
    let mut out = BTreeMap::new();
    if !crate::proof::full_sha(&view.integration) {
        return out;
    }
    let Ok(git) = caster_io::gitx::Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env)) else {
        return out;
    };
    for (id, exam) in &view.exams {
        if view.invalid.contains_key(id)
            || !p.config.specialists.contains_key(id)
            || !exam
                .items
                .values()
                .any(|i| i.tier == Some(caster_contracts::proof::ExamTier::Baseline))
        {
            continue;
        }
        let text = git.show_file(&view.integration, &caster_formats::exam::env_path(id));
        if let Ok(Some(env)) = text.map(|t| t.and_then(|t| caster_formats::exam::parse_env(&t).ok())) {
            out.insert(id.clone(), env);
        }
    }
    out
}

/// The specialists whose re-measure is due (module docs), with the digest of the newest receipt's fingerprint: each
/// of [`env_records`] whose record differs from it. None when no receipt counts yet.
pub(crate) fn remeasure_due(records: &BTreeMap<String, GoldenEnv>, receipts: &Receipts) -> (Vec<String>, String) {
    let Some(newest) = receipts.newest() else {
        return (Vec::new(), String::new());
    };
    let digest = caster_state::proof::fingerprint_digest(&newest.fingerprint);
    let due = records
        .iter()
        .filter(|(_, env)| caster_state::proof::fingerprint_digest(&env.fingerprint) != digest)
        .map(|(id, _)| id.clone())
        .collect();
    (due, digest)
}

/// The re-measure that waits for the owner under fingerprint `digest`: the newest receipt that counts of a re-measure
/// step measured under it, unless that step is in `spent` (its accepted commit was refused).
pub(crate) fn remeasure_waiting<'a>(
    receipts: &'a Receipts,
    digest: &str,
    spent: &BTreeSet<String>,
) -> Option<&'a caster_contracts::proof::Receipt> {
    receipts
        .of(REMEASURE)
        .iter()
        .rev()
        .find(|r| caster_state::proof::fingerprint_digest(&r.fingerprint) == digest && !spent.contains(&r.step))
}

/// The new citation of a noise floor the re-measure at `head` measured a variation of: `remeasure@<sha8>`.
pub fn remeasure_citation(head: &str) -> String {
    format!("{REMEASURE}@{}", head.get(..8).unwrap_or(head))
}

/// The noise floors of `m` whose two values differ, by specialist: `(item, metric, old citation)`.
fn varied(m: &Remeasured) -> BTreeMap<String, Vec<(String, String, String)>> {
    let mut out: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
    for (f, read) in &m.floors {
        if let Ok((a, b)) = read
            && a != b
            && let Some((sp, _)) = f.item.split_once('.')
        {
            out.entry(sp.to_string())
                .or_default()
                .push((f.item.clone(), f.metric.clone(), f.cited.clone()));
        }
    }
    out
}

/// `exam_text` with the noise floors `updates` (`(item, metric, old citation)`) citing `new` instead, when it can be
/// done exactly: every threshold citing an old citation is among the updates (a citation is replaced wherever it is
/// written, so none other may hold it), and the exam read back differs from the old in those citations only.
/// `Err` says why the exam is left as it is.
pub fn recite(exam_text: &str, updates: &[(String, String, String)], new: &str) -> Result<String, String> {
    let old = caster_formats::exam::parse(exam_text).map_err(|e| format!("the exam does not parse: {e}"))?;
    let wanted: BTreeSet<(&str, &str)> = updates.iter().map(|(i, m, _)| (i.as_str(), m.as_str())).collect();
    let cited: BTreeSet<&str> = updates.iter().map(|(_, _, c)| c.as_str()).collect();
    for (name, item) in &old.items {
        for (metric, t) in &item.threshold {
            if let Some(c) = t.noise_floor.as_deref().map(str::trim)
                && cited.contains(c)
                && !wanted.contains(&(name.as_str(), metric.as_str()))
            {
                return Err(format!(
                    "{name}'s {metric} cites {c} too and measured no variation, so the citation stays"
                ));
            }
        }
    }
    let mut text = exam_text.to_string();
    for c in &cited {
        for q in ['"', '\''] {
            text = text.replace(&format!("{q}{c}{q}"), &format!("{q}{new}{q}"));
        }
    }
    let read = caster_formats::exam::parse(&text).map_err(|e| format!("the exam read back does not parse: {e}"))?;
    let ok = caster_merge::merge::citations_only(&old, &read)
        && read.items.iter().all(|(name, item)| {
            item.threshold.iter().all(|(metric, t)| {
                let now = t.noise_floor.as_deref().map(str::trim);
                let was = old
                    .items
                    .get(name)
                    .and_then(|o| o.threshold.get(metric))
                    .and_then(|o| o.noise_floor.as_deref())
                    .map(str::trim);
                if wanted.contains(&(name.as_str(), metric.as_str())) {
                    now == Some(new)
                } else {
                    now == was
                }
            })
        });
    if ok {
        Ok(text)
    } else {
        Err("the citations are not written so that only they change".into())
    }
}

/// The engine commit of the accepted re-measure `m` (module docs), carrying out the owner act recorded at `act`, on
/// the integration worktree's HEAD, which must still hold the head it measured with no change since to the
/// re-measured specialists' `proof/` directories or the instrument paths: each golden captured again, each
/// re-measured specialist's `env.toml`, and the citations [`recite`] can rewrite. Also the lines that say what it
/// commits. `Err` says why it cannot be committed.
pub fn remeasure_commit(ctx: &Ctx, m: &Remeasured, act: &str) -> Result<(EngineCommit, Vec<String>), String> {
    let p = ctx.project().map_err(|e| e.message)?;
    let dir = caster_state::paths::integration_dir(p);
    let head = crate::mech::git_ok(ctx, &dir, &["rev-parse", "--verify", "HEAD"]).map_err(|e| e.message)?;
    let holds =
        crate::mech::git(ctx, &dir, &["merge-base", "--is-ancestor", &m.head, &head]).is_ok_and(|o| o.success());
    if !holds {
        return Err(format!(
            "the integration head {} no longer holds the re-measured head {}",
            head.get(..7).unwrap_or_default(),
            m.head.get(..7).unwrap_or_default()
        ));
    }
    // What it captured must still be what the head would give: nothing changed since in the re-measured specialists'
    // `proof/` directories (an accepted rebaseline, the owner's own edit), nor among the instruments. Else the
    // re-measure is spent and a new one runs on the head.
    let changed = crate::mech::git_ok(
        ctx,
        &dir,
        &["diff", "--name-only", "--no-renames", "-z", &m.head, &head],
    )
    .map_err(|e| e.message)?;
    let changed: Vec<String> = changed
        .split('\0')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut moved: Vec<String> = changed
        .iter()
        .filter(|path| {
            m.specialists
                .iter()
                .any(|sp| path.starts_with(&format!("specialists/{sp}/proof/")))
        })
        .cloned()
        .collect();
    moved.extend(caster_state::proof::under_instruments(&p.config.proof, &changed));
    moved.sort();
    moved.dedup();
    if let Some(first) = moved.first() {
        return Err(format!(
            "{first}{} changed on the integration branch since the re-measure ran at {}",
            match moved.len() {
                1 => String::new(),
                n => format!(" and {} more path{}", n - 1, if n == 2 { "" } else { "s" }),
            },
            m.head.get(..7).unwrap_or_default()
        ));
    }
    let git = caster_io::gitx::Git::open_with(&dir, caster_state::paths::git_env(&ctx.env)).map_err(|e| e.message)?;
    let mut c = EngineCommit::default();
    c.kind = EngineCommitKind::Remeasure;
    c.act = act.to_string();
    let mut lines = Vec::new();
    for g in &m.goldens {
        c.files.extend(g.files.iter().cloned());
        lines.push(format!("captured again: specialists/{}/proof/{}", g.specialist, g.dir));
    }
    for (at, why) in &m.kept {
        lines.push(format!("kept as it is: {at}: {why}"));
    }
    let new = remeasure_citation(&m.head);
    let varied = varied(m);
    let mut recited = 0;
    for sp in &m.specialists {
        if let Some(updates) = varied.get(sp) {
            let path = caster_formats::exam::exam_path(sp);
            match git.show_file(&head, &path) {
                Ok(Some(text)) => match recite(&text, updates, &new) {
                    Ok(t) if t != text => {
                        recited += updates.len();
                        c.files.push((path, t.into_bytes()));
                    }
                    Ok(_) => {}
                    Err(why) => lines.push(format!("{sp}'s noise floors keep their citations: {why}")),
                },
                _ => lines.push(format!(
                    "{sp}'s noise floors keep their citations: {path} does not read"
                )),
            }
        }
        let mut env = GoldenEnv::default();
        env.measured = m.head.clone();
        env.step = m.step.clone();
        env.golden = m
            .goldens
            .iter()
            .filter(|g| &g.specialist == sp)
            .map(|g| g.dir.clone())
            .collect();
        env.golden.sort();
        env.fingerprint = m.fingerprint.clone();
        let text = caster_formats::exam::render_env(&env).map_err(|e| e.to_string())?;
        c.files.push((caster_formats::exam::env_path(sp), text.into_bytes()));
    }
    for (f, read) in &m.floors {
        match read {
            Ok((a, b)) if a != b && recited > 0 => {
                lines.push(format!("{} {}: {a} and {b}, cites {new}", f.item, f.metric))
            }
            Ok((a, b)) => lines.push(format!("{} {}: {a} and {b}, keeps {}", f.item, f.metric, f.cited)),
            Err(why) => lines.push(format!("{} {}: keeps {}: {why}", f.item, f.metric, f.cited)),
        }
    }
    c.subject = format!(
        "engine: the accepted re-measure at {} ({} golden{} captured again, {recited} noise floor{} cited)",
        m.head.get(..7).unwrap_or_default(),
        m.goldens.len(),
        if m.goldens.len() == 1 { "" } else { "s" },
        if recited == 1 { "" } else { "s" }
    );
    Ok((c, lines))
}

/// The first way fingerprint `new` differs from `old`, in a few words.
fn difference(old: &Fingerprint, new: &Fingerprint) -> String {
    let cut = |s: &str| caster_io::text::one_line(s, 60);
    if old.os != new.os {
        return format!("OS {} -> {}", cut(&old.os), cut(&new.os));
    }
    for (i, n) in new.commands.iter().enumerate() {
        match old.commands.get(i) {
            Some(o) if o.command == n.command && o.output == n.output => {}
            Some(o) if o.command == n.command => {
                return format!("`{}`: {} -> {}", cut(&n.command), cut(&o.output), cut(&n.output));
            }
            _ => return format!("the fingerprint commands changed (`{}`)", cut(&n.command)),
        }
    }
    if old.commands.len() != new.commands.len() {
        return "the fingerprint commands changed".into();
    }
    "the fingerprint changed".into()
}

/// The owner's card for a re-measure that ended (module docs): one question, old against new per golden directory
/// and noise floor, and the accept that commits them. Best effort: a question that cannot be written is not asked
/// again.
pub(crate) fn ask_remeasure(
    reg: &Registry,
    ctx: &Ctx,
    m: &Remeasured,
    records: &BTreeMap<String, GoldenEnv>,
) -> Option<u32> {
    let p = ctx.project().ok()?;
    let git = caster_io::gitx::Git::open_with(&p.main_root, caster_state::paths::git_env(&ctx.env)).ok()?;
    let sha7 = m.head.get(..7).unwrap_or_default();
    let sha8 = m.head.get(..8).unwrap_or_default();
    let mut what: Vec<String> = Vec::new();
    for sp in &m.specialists {
        if let Some(old) = records.get(sp) {
            what.push(format!("{sp}: {}", difference(&old.fingerprint, &m.fingerprint)));
        }
    }
    let mut per: Vec<String> = Vec::new();
    for g in &m.goldens {
        let changed: Vec<&str> = g
            .files
            .iter()
            .filter(|(path, bytes)| git.show_bytes(&m.head, path).ok().flatten().as_ref() != Some(bytes))
            .map(|(path, _)| path.rsplit('/').next().unwrap_or(path))
            .collect();
        per.push(format!(
            "specialists/{}/proof/{}: {}",
            g.specialist,
            g.dir,
            if changed.is_empty() {
                "the same bytes".to_string()
            } else {
                format!("new bytes for {}", changed.join(", "))
            }
        ));
    }
    per.extend(m.kept.iter().map(|(at, why)| format!("{at}: kept as it is ({why})")));
    for (f, read) in &m.floors {
        per.push(match read {
            Ok((a, b)) if a != b => format!(
                "{} {}: {a} and {b} now; cites {} instead of {}",
                f.item,
                f.metric,
                remeasure_citation(&m.head),
                f.cited
            ),
            Ok((a, b)) => format!("{} {}: {a} and {b}, no variation; keeps {}", f.item, f.metric, f.cited),
            Err(why) => format!("{} {}: keeps {} ({why})", f.item, f.metric, f.cited),
        });
    }
    let shown: Vec<String> = per.iter().take(12).cloned().collect();
    let more = per.len().saturating_sub(shown.len());
    let input = json!({
        "title": format!("Re-measure at {sha7}: the proof environment changed"),
        "question": format!(
            "The proof environment changed ({}). The engine captured the goldens and noise floors of {} again at \
             {sha7}; old against new is below. To commit them, run: caster baseline accept --env {sha8}. Until then \
             their baseline items are not judged (env_changed) and block nothing; thresholds never move. Answer \
             anything to close this card.",
            if what.is_empty() { "a new fingerprint".to_string() } else { what.join("; ") },
            m.specialists.join(", "),
        ),
        "context": format!(
            "{}{}.",
            shown.join("; "),
            if more > 0 { format!(" and {more} more") } else { String::new() }
        ),
    });
    let out = reg.run_json(ctx, "ask.add", input).ok()?;
    out.json.get("n")?.as_u64().and_then(|n| u32::try_from(n).ok())
}
