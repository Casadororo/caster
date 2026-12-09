//! The static ratchet, `RATCHET` (docs/design/specialists.md §7.6, lock 4 of §7.7, R-PROOF-01): a slice's change to
//! a specialist's exam never weakens it, unless the owner's Allow for that commit names the item, the field and the
//! new value.
//!
//! When a slice changes `specialists/<id>/proof/exam.toml`, the exam the merge would carry is compared with the
//! integration head's, both parsed (`caster_formats::exam::parse`, strict) and normalized: defaults applied, sets
//! sorted, values compared and never text, so a reordered list or a respelled glob hides nothing. Nothing runs. The
//! exams are read where `EXAM_INVALID` reads them ([`crate::proof`]): at the lane head for `merge stage` and `merge
//! plan`, in the integration worktree for `merge finish`, which judges the commit itself, so a stage whose
//! integration head's exam moved after the lane forked can refuse more than finish would, never less. The check runs
//! after `PROTECTED_PATH_TOUCHED`, since it reads the Allow that lifted it.
//!
//! What weakens:
//!
//! - an item removed, or renamed (which removes it);
//! - an item's `kind`, `tier`, `instrument`, `uses`, `inputs`, `args`, `from` or `threshold_from` changed, or its
//!   lease (`quiet` when `[nightly]` lists it, so moving an item to the night takes it out of every slice's proof);
//!   a field the integration head's item leaves empty may be filled while that item is not armed (no threshold, no
//!   arguments, or `{scene}` and no scenes), since it passes nothing yet and the preparation slices fill the
//!   skeletons a hire commits (§6.2), but its lease never;
//! - `scenes` or `affected_by` losing an entry (`affected_by` with its default, the specialist's `owns` and the
//!   Head's, globs compared case ignored and a trailing `/` read as `/**`: exact entries, no containment, so
//!   rewriting two globs into a wider one is refused, failing closed);
//! - a threshold's metric removed or renamed, its direction changed, its value moved against its direction or
//!   dropped, a band widened or losing an end;
//! - a class removed, or its `required` or `fail_to_pass` losing an item; `[regression]` losing an item or a value of
//!   `args`, or its `budget_min` moving other than up (a budget given where none was, or none where one was, is a
//!   change too);
//! - a field of the exam this caster does not know, changed;
//! - a noise floor that cites no `proof.ran` receipt that counts (`caster_io::receipts`: backed by its done proof step
//!   record, as `PROOF_MISSING` reads receipts), or one whose measured variation is zero: at least
//!   two runs of the citing item with the same arguments must give different values (a deterministic run is not a
//!   noise model). Only a citation new to the item's metric is checked.
//!
//! An integration head's exam that is not a regular file or does not parse is refused too: nothing can be compared
//! with it. A slice deleting the exam removes every item and class.
//!
//! A loosening, `<item>.<field>=<value>`, lifts the per-item weakenings of that item and field when `<value>` is the
//! lane's new value of the field ([`Value::named_by`]), and counts only on the owner's Allow that lifted this
//! commit's `PROTECTED_PATH_TOUCHED` ([`caster_core::owner::bound_loosen`]), so one bound to an older commit never
//! lifts a later weakening. A removal, a class or `[regression]` shrink, a threshold's metric or direction, a field
//! this caster does not know and a noise floor are never loosened: the owner commits such a change on the
//! integration branch.
//!
//! **What the exam is measured against** (§7.6, lock 6 of §7.7), the other files of `specialists/<id>/proof/` the
//! slice changes, read where the exam is read and spelled exactly (a part read otherwise on Windows or a
//! case-insensitive file system, or an 8.3 short name for the specialist's directory or a part below `proof/`, is
//! refused unread, and so is a path such a file system reads as another the merge carries):
//!
//! - `rubric.toml` (`caster_formats::rubric`, strict): items may be added; an item removed is lifted only by
//!   `<id>.question=none`, a `question`, `severity` or `golden` changed only by `<id>.<field>=<new value>`; every
//!   item the slice adds or changes must lint clean, its id included (one binary question, no imperative, nothing
//!   that steers the verdict, never loosened; an item the integration head holds as it is is not judged again), and
//!   a golden such an item names must be a file in what the merge carries;
//! - `mutants.toml` (`caster_formats::exam::parse_mutants`, strict): every spec of the integration head's stays as it
//!   is, as often as it is there (removed or retargeted is refused, never loosened); specs may be added;
//! - `known-bad/**`: every file stays, with the same content; files may be added;
//! - `debt.toml` (`caster_formats::exam::parse_debt`, strict; §6.2): only shrinks, never loosened. An entry may be
//!   removed, and a failing path from an entry that lists paths; an entry added, a value changed, a path added, an
//!   entry turned between per path and per item, the measured head or step changed, or the file created is refused
//!   (the engine alone writes debt, through its own commit);
//! - `env.toml` (§6.5): never created, changed or deleted by a slice, never loosened: the engine writes it on the
//!   owner's accept of a re-measure, and a record of another fingerprint would make the specialist's baseline items
//!   non-gating;
//! - `golden/**`: every file stays, with the same content (only the owner's accept replaces one: the merge writes it
//!   and counts it as the accept's, never this check's, `crate::proof::accepted_paths`, SP19.d); a new golden
//!   is never empty nor the content of one of the specialist's known-bads at the integration head, and needs its
//!   provenance from ledger records, never commit metadata: its content equals a file of the evidence of a passed
//!   `proof.ran` receipt that counts, of an item of the specialist's (its manifest under the ops dir naming the same
//!   slice, step, subject, item and arguments as the run), or an integration commit no `merged` and no
//!   `engine.committed` line names (the owner's own, or anything that commits as the owner in the main checkout,
//!   §7.9) brought the same blob to a path that is no known-bad, as it is or as the Git LFS pointer of its content.
//!   A golden or known-bad that is a Git LFS pointer compares by the content it names, never by the pointer's bytes.
//!   A new file a case-insensitive file system reads as a file of the integration head is refused: it would
//!   overwrite that one.
//!
//! **The kill table** (§7.6, lock 5 of §7.7): once nothing above weakens, a slice whose merge would carry exam data
//! (an exam, a rubric, mutant specs, a golden or a known-bad: `caster_core::proof::kill_table_dir`) needs the newest
//! `ratchet.ran` that counts for its lane head to pass (`caster_io::receipts::KillTables`, backed by the done proof
//! step record holding its digest), every judge of the candidate exam having passed each golden and failed each
//! known-bad and mutant. A slice that changes an instrument path needs it too, for every specialist's exam: the
//! engine runs that table, and the slice's proof, with the slice's instruments only once the owner's Allow binds its
//! lane head (SP17.b), which the protected-path check before this one asks for. Never loosened.
//!
//! The ledger, the step records and the evidence manifests are all writable by lane code (§7.9): these reads raise
//! the bar, they do not close it.

use crate::proof::{Carried, Entry, at_commit, exam_path, in_worktree, shown};
use crate::repo::Repo;
use caster_contracts::config::ProjectConfig;
use caster_contracts::ledger::Event;
use caster_contracts::proof::{
    Debt, EvidenceManifest, Exam, ExamItem, ExamLease, ExamThreshold, ItemResult, MutantSpec, Receipt, ReceiptLabel,
    Rubric, RubricItem, ThresholdDirection,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::CharterScope;
use caster_core::owner::{HEAD, bound_loosen, loosen_well_formed};
use caster_io::ledger::Filter;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// The most weakenings a refusal names; the rest are counted.
const SHOWN: usize = 12;

/// One weakening of a changed exam.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Weakening {
    /// The exam, as git names it.
    pub path: String,
    /// What weakens, one line.
    pub what: String,
    /// The loosening that lifts it, when one may.
    pub lift: Option<Lift>,
    /// It is the kill table's (lock 5 of §7.7): no passing table for the judged commit, or one that cannot run.
    pub kill: bool,
}

/// The item and field a loosening names to lift a weakening, and the lane's new value it must name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Lift {
    pub item: String,
    pub field: &'static str,
    pub value: Value,
}

impl Lift {
    /// The loosening as the owner writes it: `<item>.<field>=<value>`.
    fn text(&self) -> String {
        format!("{}.{}={}", self.item, self.field, self.value.text())
    }
}

/// A field's normalized value, as a loosening names it ([`Value::text`]). `none` names an empty one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// A name or a path, trimmed.
    Text(String),
    /// Whitespace-separated words (`args`).
    Words(Vec<String>),
    /// Entries in no order, sorted and deduplicated; globs compared case ignored, a trailing `/` read as `/**`.
    Set { entries: Vec<String>, globs: bool },
    /// Entries in order (`inputs`, which `{input:N}` indexes).
    List(Vec<String>),
    /// A threshold's value.
    Number(f64),
    /// A band's ends.
    Band(f64, f64),
}

impl Value {
    fn set(entries: &[String], globs: bool) -> Self {
        Self::Set {
            entries: norm_set(entries.iter().map(String::as_str), globs),
            globs,
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Self::Text(s) => s.is_empty(),
            Self::Words(w) | Self::List(w) => w.is_empty(),
            Self::Set { entries, .. } => entries.is_empty(),
            Self::Number(_) | Self::Band(..) => false,
        }
    }

    /// The value as a loosening names it: lists joined by `,`, words by a space, a band `<min>..<max>`, `none` when
    /// empty.
    pub(crate) fn text(&self) -> String {
        if self.is_empty() {
            return "none".into();
        }
        match self {
            Self::Text(s) => s.clone(),
            Self::Words(w) => w.join(" "),
            Self::Set { entries, .. } => entries.join(","),
            Self::List(l) => l.join(","),
            Self::Number(v) => v.to_string(),
            Self::Band(a, b) => format!("{a}..{b}"),
        }
    }

    /// Whether a loosening's `<value>`, `given`, names this value: `none` for an empty one; otherwise the same text,
    /// the same words, the same entries (split at the commas outside braces, normalized alike), or the same number.
    pub(crate) fn named_by(&self, given: &str) -> bool {
        let given = given.trim();
        if self.is_empty() {
            return given == "none";
        }
        match self {
            Self::Text(s) => given == s,
            Self::Words(w) => given.split_whitespace().eq(w.iter().map(String::as_str)),
            Self::Set { entries, globs } => *entries == norm_set(top_commas(given).into_iter(), *globs),
            Self::List(l) => given.split(',').map(str::trim).eq(l.iter().map(String::as_str)),
            Self::Number(v) => number(given) == Some(*v),
            Self::Band(a, b) => given
                .split_once("..")
                .is_some_and(|(x, y)| number(x) == Some(*a) && number(y) == Some(*b)),
        }
    }
}

/// A finite number, as a loosening writes it.
fn number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// `s` split at the commas outside `{...}` (a glob's alternatives), each piece trimmed.
fn top_commas(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, 0usize);
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

/// One glob as the merge's matcher reads it: trimmed, case ignored, a trailing `/` as `/**`.
fn norm_glob(g: &str) -> String {
    let mut g = g.trim().to_ascii_lowercase();
    if g.ends_with('/') {
        g.push_str("**");
    }
    g
}

/// Entries, trimmed (globs also [`norm_glob`]), blanks dropped, sorted and deduplicated.
fn norm_set<'a>(entries: impl Iterator<Item = &'a str>, globs: bool) -> Vec<String> {
    let set: BTreeSet<String> = entries
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| if globs { norm_glob(e) } else { e.to_string() })
        .collect();
    set.into_iter().collect()
}

/// The entries of `old` that `new` lacks, both trimmed, in `old`'s order.
fn dropped(old: &[String], new: &[String]) -> Vec<String> {
    let have: BTreeSet<&str> = new.iter().map(|s| s.trim()).collect();
    let mut out: Vec<String> = Vec::new();
    for o in old.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !have.contains(o) && !out.iter().any(|x| x == o) {
            out.push(o.to_string());
        }
    }
    out
}

/// An enum value as the exam writes it (`snake_case`); empty when unset.
fn word<T: Serialize>(v: &Option<T>) -> String {
    match v.as_ref().map(serde_json::to_value) {
        Some(Ok(serde_json::Value::String(s))) => s,
        Some(_) => "?".into(),
        None => String::new(),
    }
}

/// The weakenings of a comparison: what, and the loosening that lifts it.
type Found = Vec<(String, Option<Lift>)>;

/// The fields of `old` and `new` outside `known` that differ: each a weakening no loosening lifts, as is a value that
/// cannot be compared.
fn unknown<T: Serialize>(old: &T, new: &T, known: &[&str], at: &str, out: &mut Found) {
    let fields = |v: &T| match serde_json::to_value(v) {
        Ok(serde_json::Value::Object(m)) => Some(
            m.into_iter()
                .filter(|(k, _)| !known.contains(&k.as_str()))
                .collect::<BTreeMap<String, serde_json::Value>>(),
        ),
        _ => None,
    };
    match (fields(old), fields(new)) {
        (Some(a), Some(b)) => {
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys.into_iter().filter(|k| a.get(*k) != b.get(*k)) {
                out.push((format!("{at}: {k} changes, a field this caster does not know"), None));
            }
        }
        _ => out.push((format!("{at} cannot be compared"), None)),
    }
}

/// Whether an item is armed: a threshold, arguments, and scenes when its arguments take `{scene}`. An item that is
/// not fails every run (`not_armed`).
fn armed(i: &ExamItem) -> bool {
    !i.threshold.is_empty()
        && !i.args.trim().is_empty()
        && !(i.args.contains("{scene}") && i.scenes.iter().all(|s| s.trim().is_empty()))
}

/// The item's lease as a run sees it: `quiet` when `[nightly]` lists it or its lease is quiet, its lease otherwise.
fn lease(exam: &Exam, name: &str, i: &ExamItem) -> String {
    if i.lease == Some(ExamLease::Quiet) || exam.nightly.items.iter().any(|n| n.trim() == name) {
        "quiet".into()
    } else {
        word(&i.lease)
    }
}

/// `threshold_from` as a loosening names it: `<path>#<key>`.
fn threshold_from(i: &ExamItem) -> String {
    i.threshold_from
        .as_ref()
        .map(|t| format!("{}#{}", t.path.trim(), t.key.trim()))
        .unwrap_or_default()
}

/// The `affected_by` an item is read with: its globs, or by default its specialist's `owns` and the Head's.
fn affected(i: &ExamItem, defaults: &[String]) -> BTreeSet<String> {
    let own: Vec<String> = norm_set(i.affected_by.iter().map(String::as_str), true);
    if own.is_empty() {
        norm_set(defaults.iter().map(String::as_str), true)
            .into_iter()
            .collect()
    } else {
        own.into_iter().collect()
    }
}

/// A change of a field that changes only with a loosening: none when equal, nor when the old item leaves the field
/// empty and is not armed (a skeleton filled in).
fn change(out: &mut Found, name: &str, field: &'static str, was: Value, now: Value, fill: bool) {
    if was == now || (fill && was.is_empty()) {
        return;
    }
    out.push((
        format!("{name}: {field} changes from {} to {}", was.text(), now.text()),
        Some(Lift {
            item: name.to_string(),
            field,
            value: now,
        }),
    ));
}

/// Whether moving a threshold's value from `a` to `b` loosens it under `direction`: any move when the direction is
/// unknown, and any value that is not finite.
fn against(direction: Option<ThresholdDirection>, a: f64, b: f64) -> bool {
    if !a.is_finite() || !b.is_finite() {
        return true;
    }
    match direction {
        Some(ThresholdDirection::LowerIsTighter) => b > a,
        Some(ThresholdDirection::HigherIsTighter) => b < a,
        _ => b != a,
    }
}

/// The weakenings of one metric's threshold, `o` to `n`, of item `name`.
fn threshold(out: &mut Found, name: &str, metric: &str, o: &ExamThreshold, n: &ExamThreshold) {
    let at = format!("{name}: threshold {metric}");
    if o.direction != n.direction {
        out.push((
            format!(
                "{at} changes its direction from {} to {}; a direction never changes",
                Value::Text(word(&o.direction)).text(),
                Value::Text(word(&n.direction)).text()
            ),
            None,
        ));
        return;
    }
    let bound = n.value.map(Value::Number).or(match (n.min, n.max) {
        (Some(a), Some(b)) => Some(Value::Band(a, b)),
        _ => None,
    });
    let lift = bound.map(|value| Lift {
        item: name.to_string(),
        field: "threshold",
        value,
    });
    let dir = Value::Text(word(&n.direction)).text();
    match (o.value, n.value) {
        (Some(a), Some(b)) if against(n.direction, a, b) => {
            out.push((format!("{at} moves from {a} to {b}, against {dir}"), lift.clone()));
        }
        (Some(a), None) => out.push((format!("{at} loses its value {a}"), None)),
        (None, Some(b)) => out.push((
            format!("{at} takes the value {b} where threshold_from gave it"),
            lift.clone(),
        )),
        _ => {}
    }
    match (o.min, n.min) {
        (Some(a), Some(b)) if b < a || !b.is_finite() => {
            out.push((format!("{at}: the band widens, min from {a} to {b}"), lift.clone()));
        }
        (Some(a), None) => out.push((format!("{at}: the band loses its min {a}"), None)),
        _ => {}
    }
    match (o.max, n.max) {
        (Some(a), Some(b)) if b > a || !b.is_finite() => {
            out.push((format!("{at}: the band widens, max from {a} to {b}"), lift.clone()));
        }
        (Some(a), None) => out.push((format!("{at}: the band loses its max {a}"), None)),
        _ => {}
    }
    unknown(o, n, &["value", "direction", "min", "max", "noise_floor"], &at, out);
}

/// The weakenings of item `name`, `o` in `old` to `n` in `new`.
fn item(out: &mut Found, name: &str, (old, o): (&Exam, &ExamItem), (new, n): (&Exam, &ExamItem), defaults: &[String]) {
    let fill = !armed(o);
    let text = |s: &str| Value::Text(s.trim().to_string());
    let words = |s: &str| Value::Words(s.split_whitespace().map(str::to_string).collect());
    let list = |l: &[String]| {
        Value::List(
            l.iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        )
    };
    change(out, name, "kind", text(&word(&o.kind)), text(&word(&n.kind)), fill);
    change(out, name, "tier", text(&word(&o.tier)), text(&word(&n.tier)), fill);
    change(out, name, "instrument", text(&o.instrument), text(&n.instrument), fill);
    change(
        out,
        name,
        "uses",
        Value::set(&o.uses, false),
        Value::set(&n.uses, false),
        fill,
    );
    change(out, name, "inputs", list(&o.inputs), list(&n.inputs), fill);
    change(out, name, "args", words(&o.args), words(&n.args), fill);
    change(out, name, "from", text(&o.from), text(&n.from), fill);
    change(
        out,
        name,
        "threshold_from",
        text(&threshold_from(o)),
        text(&threshold_from(n)),
        fill,
    );
    // Never filled freely: `quiet` takes the item out of every slice's proof.
    change(
        out,
        name,
        "lease",
        text(&lease(old, name, o)),
        text(&lease(new, name, n)),
        false,
    );

    let lost = dropped(&o.scenes, &n.scenes);
    if !lost.is_empty() {
        out.push((
            format!("{name}: scenes drops {}", lost.join(", ")),
            Some(Lift {
                item: name.to_string(),
                field: "scenes",
                value: Value::set(&n.scenes, false),
            }),
        ));
    }
    let (was, now) = (affected(o, defaults), affected(n, defaults));
    let lost: Vec<&String> = was.difference(&now).collect();
    if !lost.is_empty() {
        out.push((
            format!(
                "{name}: affected_by drops {}",
                lost.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ),
            Some(Lift {
                item: name.to_string(),
                field: "affected_by",
                value: Value::set(&n.affected_by, true),
            }),
        ));
    }
    for (metric, ot) in &o.threshold {
        match n.threshold.get(metric) {
            Some(nt) => threshold(out, name, metric, ot, nt),
            None => out.push((format!("{name}: threshold {metric} is removed or renamed"), None)),
        }
    }
    unknown(
        o,
        n,
        &[
            "kind",
            "tier",
            "label",
            "instrument",
            "uses",
            "inputs",
            "args",
            "scenes",
            "from",
            "lease",
            "affected_by",
            "threshold",
            "threshold_from",
            "severity",
        ],
        name,
        out,
    );
}

/// Every weakening from `old`, the integration head's exam, to `new`, the one the merge would carry; `defaults` are
/// the globs an item with no `affected_by` is read with.
fn compare(old: &Exam, new: &Exam, defaults: &[String]) -> Found {
    let mut out = Found::new();
    for (name, o) in &old.items {
        match new.items.get(name) {
            Some(n) => item(&mut out, name, (old, o), (new, n), defaults),
            None => out.push((format!("item {name} is removed (a renamed item is removed too)"), None)),
        }
    }
    for (class, oc) in &old.classes {
        let Some(nc) = new.classes.get(class) else {
            out.push((format!("class {class} is removed"), None));
            continue;
        };
        for (field, o, n) in [
            ("required", &oc.required, &nc.required),
            ("fail_to_pass", &oc.fail_to_pass, &nc.fail_to_pass),
        ] {
            let lost = dropped(o, n);
            if !lost.is_empty() {
                out.push((format!("class {class}: {field} drops {}", lost.join(", ")), None));
            }
        }
        unknown(
            oc,
            nc,
            &["required", "fail_to_pass"],
            &format!("class {class}"),
            &mut out,
        );
    }
    let (o, n) = (&old.regression, &new.regression);
    let lost = dropped(&o.items, &n.items);
    if !lost.is_empty() {
        out.push((format!("[regression] items drops {}", lost.join(", ")), None));
    }
    for (key, values) in &o.args {
        let lost = dropped(values, n.args.get(key).map_or(&[][..], Vec::as_slice));
        if !lost.is_empty() {
            out.push((format!("[regression] args.{key} drops {}", lost.join(", ")), None));
        }
    }
    if !(o.budget_min == n.budget_min || (o.budget_min != 0 && n.budget_min > o.budget_min)) {
        out.push((
            format!(
                "[regression] budget_min changes from {} to {}; a budget only grows, and 0 (none given) stays 0",
                o.budget_min, n.budget_min
            ),
            None,
        ));
    }
    unknown(o, n, &["items", "args", "budget_min"], "[regression]", &mut out);
    unknown(&old.nightly, &new.nightly, &["items"], "[nightly]", &mut out);
    unknown(
        old,
        new,
        &["items", "classes", "regression", "nightly"],
        "the exam",
        &mut out,
    );
    out
}

/// The noise floors of `new` to check against the ledger: `(item, metric, citation)` for each citation new to its
/// item's metric (an unchanged one was checked when it merged).
fn citations(old: &Exam, new: &Exam) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (name, n) in &new.items {
        for (metric, t) in &n.threshold {
            let Some(cited) = t.noise_floor.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
                continue;
            };
            let was = old
                .items
                .get(name)
                .and_then(|o| o.threshold.get(metric))
                .and_then(|t| t.noise_floor.as_deref())
                .map(str::trim);
            if was != Some(cited) {
                out.push((name.clone(), metric.clone(), cited.to_string()));
            }
        }
    }
    out
}

/// Whether a receipt measured a variation of `item`: two runs of it with the same arguments whose finite values
/// differ.
fn varies(r: &Receipt, item: &str) -> bool {
    let mut runs: BTreeMap<&BTreeMap<String, String>, Vec<f64>> = BTreeMap::new();
    for run in r.items.iter().filter(|run| run.item.trim() == item) {
        if let Some(v) = run.value.filter(|v| v.is_finite()) {
            runs.entry(&run.args).or_default().push(v);
        }
    }
    runs.values().any(|v| v.iter().any(|x| *x != v[0]))
}

/// Why the noise floor `cited` (`<slice>@<sha8>`) of `item` does not count, against the ledger's receipts: it must
/// name the receipts of one lane head of that slice, one of which measured a variation of the item ([`varies`]).
fn noise_problem(cited: &str, item: &str, receipts: &[Receipt]) -> Option<String> {
    let Some((slice, sha8)) = cited.split_once('@').filter(|(s, h)| !s.is_empty() && h.len() >= 8) else {
        return Some("is not <slice>@<sha8>".into());
    };
    let of = |r: &&Receipt| {
        r.id.trim() == slice
            && r.lane_head
                .trim()
                .get(..sha8.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(sha8))
    };
    let heads: BTreeSet<String> = receipts
        .iter()
        .filter(of)
        .map(|r| r.lane_head.trim().to_ascii_lowercase())
        .collect();
    if heads.is_empty() {
        return Some(format!("cites no proof.ran receipt of {slice} at {sha8} in the ledger"));
    }
    if heads.len() > 1 {
        return Some(format!("{sha8} begins more than one lane head of {slice}'s receipts"));
    }
    if !receipts.iter().filter(of).any(|r| varies(r, item)) {
        return Some(format!(
            "the receipt measured no variation of {item}: a noise floor needs two runs of the item with the same \
             arguments whose values differ (a deterministic run is not a noise model)"
        ));
    }
    None
}

/// An exam read at the integration head or where the merge carries it: absent reads as an exam with nothing in it,
/// and `None` is one that cannot be read (not a regular file, or not parsing).
fn readable(entry: Entry) -> Option<Exam> {
    match entry {
        Entry::Absent => Some(Exam::default()),
        Entry::NotFile => None,
        Entry::Text(text) => caster_formats::exam::parse(&text).ok(),
    }
}

// ───────────────────────────── the rubric, the known-bads, the mutant specs and the goldens (§7.6, lock 6 of §7.7)

/// A file of a specialist's `proof/` directory the ratchet guards besides the exam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guarded {
    /// `rubric.toml`: items are added; a change or a removal needs a loosening; each is one binary question.
    Rubric,
    /// `mutants.toml`: a spec is never removed or retargeted.
    Mutants,
    /// `golden/**`: replaced only by the owner's accept; a new one needs its provenance.
    Golden,
    /// `known-bad/**`: never removed or changed.
    KnownBad,
    /// `debt.toml`: the engine's record of a first exam's failures over existing work (§6.2), which only shrinks.
    Debt,
    /// `env.toml`: the engine's record of the environment the goldens were captured in (§6.5): no slice creates,
    /// changes or deletes it, since a record of another fingerprint would open the environment's hole.
    Env,
}

/// The largest rubric or mutant specs the ratchet reads, as an exam.
const SPEC_MAX_BYTES: usize = 256 * 1024;

/// The largest golden or known-bad the ratchet reads, held in memory twice at most; a bigger one cannot be judged.
const ARTIFACT_MAX_BYTES: u64 = 128 * 1024 * 1024;

/// The largest evidence manifest read for a golden's provenance.
const MANIFEST_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Whether `part` (one path part) is spelled as a Windows 8.3 short name (`KNOWN-~1`, `G2LOOK~1.PNG`): up to six
/// characters, a `~` and digits, up to eight in all, then an extension of up to three. Such a name may read as
/// another file than its spelling says; a `~` elsewhere (`hero~v2.png`) is a plain name.
pub(crate) fn short_name(part: &str) -> bool {
    let (base, ext) = part.split_once('.').unwrap_or((part, ""));
    let Some((head, tail)) = base.rsplit_once('~') else {
        return false;
    };
    base.chars().count() <= 8
        && ext.chars().count() <= 3
        && !ext.contains('.')
        && (1..=6).contains(&head.chars().count())
        && !head.contains('~')
        && !tail.is_empty()
        && tail.bytes().all(|b| b.is_ascii_digit())
}

/// The guarded proof file `path` (`/`-separated) reads as, read as the charter scope reads it (Windows' reading,
/// case ignored): its kind, the path spelled exactly (`specialists/<id>/proof/` then `rubric.toml`, `mutants.toml`,
/// `golden/<rest>` or `known-bad/<rest>`, `<id>` as `caster.toml` writes it, the rest as Windows reads it) and the
/// specialist. A path with an 8.3 short name ([`short_name`]) for the specialist's directory or a part below `proof/`
/// gives an empty exact spelling: it may alias another file there (`KNOWN-~1`, `G2LOOK~1.PNG`). `None` for any other
/// path; an exam, or a short name in its place, is [`exam_path`]'s.
fn guarded(cfg: &ProjectConfig, scope: &CharterScope, path: &str) -> Option<(Guarded, String, String)> {
    let read = scope.reading(path)?;
    let parts: Vec<&str> = read.split('/').collect();
    let [top, dir, proof, rest @ ..] = parts.as_slice() else {
        return None;
    };
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if !is(top, "specialists") || !is(proof, "proof") || dir.is_empty() || rest.is_empty() {
        return None;
    }
    let first = rest[0].to_ascii_lowercase();
    let (kind, name) = match (first.as_str(), rest.len()) {
        ("rubric.toml", 1) => (Guarded::Rubric, "rubric.toml"),
        ("mutants.toml", 1) => (Guarded::Mutants, "mutants.toml"),
        ("debt.toml", 1) => (Guarded::Debt, "debt.toml"),
        ("env.toml", 1) => (Guarded::Env, "env.toml"),
        ("golden", n) if n > 1 => (Guarded::Golden, "golden"),
        ("known-bad", n) if n > 1 => (Guarded::KnownBad, "known-bad"),
        // A short name for a directory below `proof/`: which one it reads as is not known, so it is refused.
        (f, n) if n > 1 && short_name(f) => (Guarded::KnownBad, ""),
        _ => return None,
    };
    let specialist = cfg
        .specialists
        .keys()
        .find(|k| is(k, dir))
        .map_or_else(|| (*dir).to_string(), Clone::clone);
    let exact = if name.is_empty() || short_name(dir) || rest.iter().any(|p| short_name(p)) {
        String::new()
    } else {
        let mut spelled = vec![name];
        spelled.extend_from_slice(&rest[1..]);
        format!("specialists/{specialist}/proof/{}", spelled.join("/"))
    };
    Some((kind, exact, specialist))
}

/// What a merge would carry, or the integration head holds, at a guarded path.
enum Blob {
    /// Nothing.
    Absent,
    /// A link, a directory or a submodule.
    NotFile,
    /// A regular file over [`ARTIFACT_MAX_BYTES`].
    TooLarge,
    /// A regular file: its bytes (empty when not read), the object name it has or `git add` would give it (when
    /// read), and whether that object holds other bytes than these (a worktree file the path's filters or line-ending
    /// rules change on the way in).
    File {
        bytes: Vec<u8>,
        oid: Option<String>,
        filtered: bool,
    },
}

/// The entry at `path` in commit `rev`, its bytes read when `read` (git's blob as it is: a Git LFS file reads as its
/// pointer).
fn blob_at(repo: &Repo, rev: &str, path: &str, read: bool) -> Result<Blob, CasterError> {
    let listed = repo.git_text(&[
        "--literal-pathspecs",
        "ls-tree",
        "-l",
        "-z",
        "--full-tree",
        rev,
        "--",
        path,
    ])?;
    let Some(meta) = listed
        .split('\0')
        .filter_map(|e| e.split_once('\t'))
        .find(|(_, p)| *p == path)
        .map(|(meta, _)| meta)
    else {
        return Ok(Blob::Absent);
    };
    match meta.split_whitespace().collect::<Vec<_>>().as_slice() {
        [mode, "blob", oid, size] if matches!(*mode, "100644" | "100755") => {
            if !size.parse::<u64>().is_ok_and(|n| n <= ARTIFACT_MAX_BYTES) {
                return Ok(Blob::TooLarge);
            }
            let bytes = if read {
                repo.git
                    .show_bytes(rev, path)?
                    .ok_or_else(|| CasterError::new(ErrorCode::GitFailed, format!("git cannot read {path} at {rev}")))?
            } else {
                Vec::new()
            };
            Ok(Blob::File {
                bytes,
                oid: Some(oid.to_ascii_lowercase()),
                filtered: false,
            })
        }
        _ => Ok(Blob::NotFile),
    }
}

/// The entry at `path` that `merge finish` would commit: the integration worktree's file, as [`in_worktree`] reads
/// it, its bytes read when `read`, with the object name `git add` would store it under (`git hash-object`, the
/// path's filters and line-ending rules applied, nothing written): the bytes on disk may be a Git LFS file's content
/// or text with other line endings than the blob's.
fn blob_in_worktree(repo: &Repo, path: &str, read: bool) -> Result<Blob, CasterError> {
    let full = repo.dir.join(path);
    let io =
        |e: std::io::Error| CasterError::new(ErrorCode::Io, format!("cannot read {}: {}", full.display(), e.kind()));
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Blob::Absent),
        Err(e) => return Err(io(e)),
    };
    if !meta.file_type().is_file() {
        return Ok(Blob::NotFile);
    }
    let indexed = repo.git_text(&["--literal-pathspecs", "ls-files", "-s", "-z", "--", path])?;
    let kept = indexed
        .split('\0')
        .filter_map(|e| e.split_once('\t'))
        .filter(|(_, p)| *p == path)
        .any(|(meta, _)| !matches!(meta.split_whitespace().next(), Some("100644" | "100755")));
    if kept {
        return Ok(Blob::NotFile);
    }
    if meta.len() > ARTIFACT_MAX_BYTES {
        return Ok(Blob::TooLarge);
    }
    if !read {
        return Ok(Blob::File {
            bytes: Vec::new(),
            oid: None,
            filtered: false,
        });
    }
    let bytes = std::fs::read(&full).map_err(io)?;
    let oid = repo.git_text(&["hash-object", "--", path])?.trim().to_ascii_lowercase();
    if oid.is_empty() || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CasterError::new(
            ErrorCode::GitFailed,
            format!("git hash-object gave no object name for {path}"),
        ));
    }
    let filtered = repo.blob_name(&bytes)? != oid;
    Ok(Blob::File {
        bytes,
        oid: Some(oid),
        filtered,
    })
}

/// Whether two files of a guarded path hold the same content: the same object (a worktree file's as `git add` would
/// store it, its filters and line-ending rules applied), or the same [`content`], so a Git LFS pointer and the file
/// it names compare alike.
fn same_content(was: (&[u8], Option<&str>), now: (&[u8], Option<&str>)) -> bool {
    (was.1.is_some() && was.1 == now.1) || content(was.0).0 == content(now.0).0
}

/// The contents `bytes` may stand for ([`content`]): as they are, and, for a worktree file its filters change on the
/// way in (`filtered`) that holds `\r\n`, with each read as `\n` (text a checkout wrote with other line endings than
/// its blob's).
fn contents(bytes: &[u8], filtered: bool) -> Vec<(String, u64)> {
    let mut out = vec![content(bytes)];
    if filtered && bytes.windows(2).any(|w| w == b"\r\n") {
        let mut lf = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
                continue;
            }
            lf.push(bytes[i]);
            i += 1;
        }
        out.push(content(&lf));
    }
    out
}

/// The entry at `path` a merge would carry, read `at` the lane head or in the integration worktree.
fn carried(repo: &Repo, at: Carried<'_>, path: &str, read: bool) -> Result<Blob, CasterError> {
    match at {
        Carried::Commit(rev) => blob_at(repo, rev, path, read),
        Carried::Worktree => blob_in_worktree(repo, path, read),
    }
}

/// A Git LFS pointer's content: the SHA-256 its `oid` line names and its `size`, when `bytes` are one.
fn lfs_pointer(bytes: &[u8]) -> Option<(String, u64)> {
    if bytes.len() > 1024 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.starts_with("version https://git-lfs.github.com/spec/")
        && !text.starts_with("version https://hawser.github.com/spec/")
    {
        return None;
    }
    let oid = text
        .lines()
        .find_map(|l| l.strip_prefix("oid sha256:"))
        .map(str::trim)
        .filter(|o| o.len() == 64 && o.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))?;
    let size = text
        .lines()
        .find_map(|l| l.strip_prefix("size "))?
        .trim()
        .parse()
        .ok()?;
    Some((oid.to_string(), size))
}

/// The content of a file as git holds it, `(SHA-256, bytes)`: a Git LFS pointer by the content it names, never by
/// its own bytes, so a golden compares alike as a pointer and as the file (§7.6).
fn content(bytes: &[u8]) -> (String, u64) {
    lfs_pointer(bytes).unwrap_or_else(|| (caster_io::fsx::sha256_hex(bytes), bytes.len() as u64))
}

/// The format a file's reading failed against, for a reason `why` that it does not parse: ` (<format>)`, else
/// nothing. A slice's fixer, or the owner, learns from the refusal what the file should hold.
fn format_hint(why: &str, format: &str) -> String {
    if why.starts_with("does not parse") {
        format!(" ({format})")
    } else {
        String::new()
    }
}

/// A rubric or mutant specs as read, or why they cannot be: absent reads as empty.
fn spec_text(blob: Blob) -> Result<String, String> {
    match blob {
        Blob::Absent => Ok(String::new()),
        Blob::NotFile => Err("is not a regular file: a link, a directory or a submodule".into()),
        Blob::TooLarge => Err(format!("is larger than {} KiB", SPEC_MAX_BYTES / 1024)),
        Blob::File { bytes, .. } if bytes.len() > SPEC_MAX_BYTES => {
            Err(format!("is larger than {} KiB", SPEC_MAX_BYTES / 1024))
        }
        Blob::File { bytes, .. } => String::from_utf8(bytes).map_err(|_| "is not UTF-8 text".to_string()),
    }
}

/// The weakenings of a changed rubric, `path` of `specialist`: an item removed (lifted by `<id>.question=none`), an
/// item's `question`, `severity` or `golden` changed (lifted by `<id>.<field>=<new value>`), and, never lifted, the
/// lint's findings on every item the slice adds or changes (`caster_formats::rubric`: its id, unique, and what it
/// says), and a golden such an item names that is no file in what the merge carries.
fn rubric(repo: &Repo, at: Carried<'_>, head: &str, path: &str, specialist: &str) -> Result<Found, CasterError> {
    use caster_formats::rubric::{FORMAT, changed, golden_ok, lint_changed, parse};
    let mut out = Found::new();
    let read = |blob: Blob| spec_text(blob).and_then(|t| parse(&t).map_err(|e| format!("does not parse: {e}")));
    let old = match read(blob_at(repo, head, path, true)?) {
        Ok(r) => r,
        Err(why) => {
            out.push((
                format!(
                    "the integration head's rubric {why}, so no change to it can be judged; the owner fixes it on \
                     the integration branch"
                ),
                None,
            ));
            return Ok(out);
        }
    };
    let new = match read(carried(repo, at, path, true)?) {
        Ok(r) => r,
        Err(why) => {
            out.push((
                format!("the rubric the merge would carry {why}{}", format_hint(&why, FORMAT)),
                None,
            ));
            return Ok(out);
        }
    };
    let find = |r: &'_ Rubric, id: &str| r.item.iter().find(|i| i.id.trim() == id).cloned();
    let severity = |i: &RubricItem| i.severity.map(|s| s.as_str().to_string()).unwrap_or_default();
    for o in &old.item {
        let id = o.id.trim();
        let lift = |field: &'static str, value: &str| {
            Some(Lift {
                item: id.to_string(),
                field,
                value: Value::Text(value.trim().to_string()),
            })
        };
        let Some(n) = find(&new, id) else {
            out.push((format!("rubric item {id} is removed"), lift("question", "")));
            continue;
        };
        if o.question.trim() != n.question.trim() {
            out.push((
                format!("rubric item {id}: its question changes"),
                lift("question", &n.question),
            ));
        }
        for (field, was, now) in [
            ("severity", severity(o), severity(&n)),
            ("golden", o.golden.trim().to_string(), n.golden.trim().to_string()),
        ] {
            if was != now {
                out.push((
                    format!(
                        "rubric item {id}: {field} changes from {} to {}",
                        Value::Text(was).text(),
                        Value::Text(now.clone()).text()
                    ),
                    lift(field, &now),
                ));
            }
        }
    }
    // The lint judges only what the slice adds or changes (`lint_changed`, which `lane commit` runs too, so a lane
    // hears of it before its merge): an item the integration head holds as it is, each matched once, never blocks a
    // merge; an id is judged again when an item of it is added or changed.
    for f in lint_changed(&old, &new, specialist) {
        out.push((format!("rubric {f}"), None));
    }
    for n in changed(&old, &new) {
        let item = &new.item[n];
        let golden = item.golden.trim();
        if !golden.is_empty() && golden_ok(golden) {
            let file = format!("specialists/{specialist}/proof/{golden}");
            if !matches!(carried(repo, at, &file, false)?, Blob::File { .. }) {
                out.push((
                    format!(
                        "rubric item {}: its golden {golden} is no file in what the merge carries",
                        item.id.trim()
                    ),
                    None,
                ));
            }
        }
    }
    Ok(out)
}

/// The weakenings of changed mutant specs, `path`: each spec of the integration head's that the merge would not carry
/// as it is (removed, or its item, operator, parameters or golden changed), never lifted. Specs may be added.
fn mutants(repo: &Repo, at: Carried<'_>, head: &str, path: &str) -> Result<Found, CasterError> {
    let mut out = Found::new();
    let read = |blob: Blob| {
        spec_text(blob)
            .and_then(|t| caster_formats::exam::parse_mutants(&t).map_err(|e| format!("does not parse: {e}")))
    };
    let old = match read(blob_at(repo, head, path, true)?) {
        Ok(m) => m,
        Err(why) => {
            out.push((
                format!(
                    "the integration head's mutant specs {why}, so no change to them can be judged; the owner fixes \
                     them on the integration branch"
                ),
                None,
            ));
            return Ok(out);
        }
    };
    let new = match read(carried(repo, at, path, true)?) {
        Ok(m) => m,
        Err(why) => {
            out.push((
                format!(
                    "the mutant specs the merge would carry {why}{}",
                    format_hint(&why, caster_formats::exam::MUTANTS_FORMAT)
                ),
                None,
            ));
            return Ok(out);
        }
    };
    // Compared on parsed values (the parameters sorted by name, a range as its numbers), each spec as often as the
    // integration head holds it: a repeated spec dropped once is a spec removed.
    let key = |m: &MutantSpec| serde_json::to_string(m).unwrap_or_default();
    let mut kept: BTreeMap<String, usize> = BTreeMap::new();
    for m in &new.mutant {
        *kept.entry(key(m)).or_default() += 1;
    }
    for (n, m) in old.mutant.iter().enumerate() {
        let left = kept.get_mut(&key(m)).filter(|c| **c > 0);
        if let Some(c) = left {
            *c -= 1;
        } else {
            out.push((
                format!(
                    "mutant spec {} ({} by {} from {}) is removed or retargeted; a mutant spec never changes",
                    n + 1,
                    m.item.trim(),
                    m.op.trim(),
                    m.golden.trim()
                ),
                None,
            ));
        }
    }
    Ok(out)
}

/// The weakenings of a changed `debt.toml`, `path` (§6.2): the engine writes it once, and a slice may only shrink it.
/// An entry may be removed, and a failing path removed from an entry that lists paths; anything else is refused and
/// never lifted: an entry added (debt the engine did not measure), an entry's value changed, a path added, an entry
/// listing paths turned into one that lists none (which would excuse every path), the measured head or step
/// changed, or the file created where the integration head holds none (it would stop the engine's measurement). A
/// deleted file removes every entry. Entries are matched by item and arguments, each as often as the
/// integration head holds it.
fn debt(repo: &Repo, at: Carried<'_>, head: &str, path: &str) -> Result<Found, CasterError> {
    use caster_core::proof::run_text;
    let mut out = Found::new();
    let read = |blob: Blob| -> Result<Option<Debt>, String> {
        if matches!(blob, Blob::Absent) {
            return Ok(None);
        }
        spec_text(blob).and_then(|t| {
            caster_formats::exam::parse_debt(&t)
                .map(Some)
                .map_err(|e| format!("does not parse: {e}"))
        })
    };
    let old = match read(blob_at(repo, head, path, true)?) {
        Ok(Some(d)) => Some(d),
        Ok(None) => None,
        Err(why) => {
            out.push((
                format!(
                    "the integration head's debt {why}, so no change to it can be judged; the owner fixes it on the \
                     integration branch"
                ),
                None,
            ));
            return Ok(out);
        }
    };
    let new = match read(carried(repo, at, path, true)?) {
        Ok(Some(d)) => d,
        // Deleted: every entry removed, which only shrinks the debt.
        Ok(None) => return Ok(out),
        Err(why) => {
            out.push((format!("the debt the merge would carry {why}"), None));
            return Ok(out);
        }
    };
    // Created: the file in the history is the record that the engine measured, so a slice's file would stop it.
    let Some(old) = old else {
        out.push((
            "the slice creates the debt; only the engine records debt, once, when the first exam merges".into(),
            None,
        ));
        return Ok(out);
    };
    if new.measured != old.measured || new.step != old.step {
        out.push((
            "the debt's measured head or step changes; only the engine writes them".into(),
            None,
        ));
    }
    let mut used = vec![false; old.debt.len()];
    for d in &new.debt {
        let run = run_text(&d.item, &d.args);
        let Some(i) =
            (0..old.debt.len()).find(|i| !used[*i] && old.debt[*i].item == d.item && old.debt[*i].args == d.args)
        else {
            out.push((
                format!("the debt adds {run}; only the engine records debt, and a slice may only remove it"),
                None,
            ));
            continue;
        };
        used[i] = true;
        let was = &old.debt[i];
        if d.value != was.value {
            out.push((
                format!("the debt of {run} changes its value; a slice may only remove debt"),
                None,
            ));
        }
        if was.failing.is_empty() && !d.failing.is_empty() || !was.failing.is_empty() && d.failing.is_empty() {
            out.push((
                format!("the debt of {run} changes between per path and per item; a slice may only remove debt"),
                None,
            ));
            continue;
        }
        let added: Vec<&str> = d
            .failing
            .iter()
            .filter(|p| !was.failing.contains(p))
            .map(String::as_str)
            .collect();
        if !added.is_empty() {
            out.push((
                format!(
                    "the debt of {run} adds failing path{} {}; a slice may only remove debt",
                    if added.len() == 1 { "" } else { "s" },
                    added.join(", ")
                ),
                None,
            ));
        }
    }
    Ok(out)
}

/// A known-bad at the integration head: its path, its object name and the SHA-256 of its [`content`] (none over the
/// cap).
type KnownBad = (String, String, Option<String>);

/// What the guarded artifacts read, each read once: the evidence files of the passed receipts, the integration
/// commits a `merged` or `engine.committed` line names, the integration head's paths, and each specialist's
/// known-bads there.
#[derive(Default)]
struct Provenance {
    evidence: Option<Vec<(String, String)>>,
    named: Option<Vec<String>>,
    paths: Option<BTreeMap<String, Vec<String>>>,
    known_bad: BTreeMap<String, Vec<KnownBad>>,
}

impl Provenance {
    /// `(item, SHA-256)` of every file the evidence manifests of the passed receipts that count list
    /// (`caster_io::receipts`: backed by a done proof step record), with the item the run measured: for each run with
    /// evidence that passed, not in report mode, the manifest of its directory `evidence/<ID>/<subject>/<run>/` under
    /// the ops dir, when it names the same slice, step, subject, item and arguments as the run, was not over the cap
    /// and is no candidate golden. A `claimed` or `failed` receipt gives none, and neither does a run in report mode
    /// (specialists §6.5): its evidence becomes a golden only by the owner's accept, never by a slice's commit.
    fn evidence(&mut self, repo: &Repo) -> Result<&[(String, String)], CasterError> {
        if self.evidence.is_none() {
            let mut out = Vec::new();
            for r in repo.receipts()?.all().filter(|r| r.label == ReceiptLabel::Passed) {
                for run in r
                    .items
                    .iter()
                    .filter(|run| !run.report && run.result == ItemResult::Pass)
                {
                    out.extend(manifest_hashes(repo, r, run).into_iter().map(|h| (run.item.clone(), h)));
                }
            }
            self.evidence = Some(out);
        }
        Ok(self.evidence.as_deref().unwrap_or_default())
    }

    /// The integration commits a `merged` or `engine.committed` ledger line names, lower case, each a prefix of the
    /// commit it names: a short one names more commits, never fewer.
    fn named(&mut self, repo: &Repo) -> Result<&[String], CasterError> {
        if self.named.is_none() {
            let mut f = Filter::default();
            f.kinds = vec!["merged".into(), "engine.committed".into()];
            let shas = repo
                .events(&f)?
                .into_iter()
                .filter_map(|l| match l.event {
                    Event::Merged(m) => Some(m.sha),
                    Event::EngineCommitted(c) => Some(c.sha),
                    _ => None,
                })
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            self.named = Some(shas);
        }
        Ok(self.named.as_deref().unwrap_or_default())
    }

    /// The integration head's paths other than `path` that a case-insensitive file system reads as `path`.
    fn alike(&mut self, repo: &Repo, head: &str, path: &str) -> Result<Vec<String>, CasterError> {
        if self.paths.is_none() {
            let listed = repo.git_text(&["ls-tree", "-r", "-z", "--name-only", "--full-tree", head])?;
            let mut paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for p in listed.split('\0').filter(|p| !p.is_empty()) {
                paths.entry(p.to_lowercase()).or_default().push(p.to_string());
            }
            self.paths = Some(paths);
        }
        Ok(self
            .paths
            .as_ref()
            .and_then(|m| m.get(&path.to_lowercase()))
            .map_or_else(Vec::new, |v| v.iter().filter(|p| *p != path).cloned().collect()))
    }

    /// Each known-bad of `specialist` at the integration head `head`: its path, its object name and the SHA-256 of
    /// its [`content`] (none over the cap).
    fn known_bads(&mut self, repo: &Repo, head: &str, specialist: &str) -> Result<&[KnownBad], CasterError> {
        if !self.known_bad.contains_key(specialist) {
            let dir = format!("specialists/{specialist}/proof/known-bad/");
            let listed = repo.git_text(&[
                "--literal-pathspecs",
                "ls-tree",
                "-r",
                "-l",
                "-z",
                "--full-tree",
                head,
                "--",
                &dir,
            ])?;
            let mut out = Vec::new();
            for (meta, p) in listed.split('\0').filter_map(|e| e.split_once('\t')) {
                let [mode, "blob", oid, size] = meta.split_whitespace().collect::<Vec<_>>()[..] else {
                    continue;
                };
                if !matches!(mode, "100644" | "100755") {
                    continue;
                }
                let hash = if size.parse::<u64>().is_ok_and(|n| n <= ARTIFACT_MAX_BYTES) {
                    repo.git.show_bytes(head, p)?.map(|b| content(&b).0)
                } else {
                    None
                };
                out.push((p.to_string(), oid.to_ascii_lowercase(), hash));
            }
            self.known_bad.insert(specialist.to_string(), out);
        }
        Ok(self.known_bad.get(specialist).map_or(&[][..], Vec::as_slice))
    }
}

/// The SHA-256 of each file the evidence manifest of `run`, a run of the receipt `r`, lists; none when the run kept
/// no evidence, its directory is not `evidence/<ID>/<subject>/<run>` of the receipt, its manifest is not a regular
/// file that reads, names another slice, step, subject, item or arguments, was over the cap, or is a candidate
/// golden (a run in report mode).
fn manifest_hashes(repo: &Repo, r: &Receipt, run: &caster_contracts::proof::ReceiptItem) -> Vec<String> {
    let parts: Vec<&str> = run.evidence.split('/').collect();
    let plain = |p: &&str| !p.is_empty() && *p != "." && *p != ".." && !p.contains(['\\', ':']);
    if parts.len() < 4
        || !parts.iter().all(plain)
        || parts[0] != "evidence"
        || parts[1] != r.id.trim()
        || parts[2] != r.subject.trim()
    {
        return Vec::new();
    }
    let file = parts
        .iter()
        .fold(repo.ops_dir().to_path_buf(), |p, s| p.join(s))
        .join("manifest.json");
    let fits = std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= MANIFEST_MAX_BYTES);
    let Some(m) = fits
        .then(|| std::fs::read(&file).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice::<EvidenceManifest>(&b).ok())
    else {
        return Vec::new();
    };
    if m.over_cap
        || m.candidate
        || m.id != r.id
        || m.step != r.step
        || m.subject != r.subject
        || m.item != run.item
        || m.args != run.args
    {
        return Vec::new();
    }
    m.files
        .iter()
        .map(|f| f.sha256.trim().to_ascii_lowercase())
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect()
}

/// The commits on the integration head `head`'s first-parent history that bring the blob `oid` (its count grows
/// against the first parent: added, or copied to another path) to a path that is no known-bad, newest first. A
/// known-bad the owner committed is no golden's provenance.
fn bringing(repo: &Repo, head: &str, oid: &str) -> Result<Vec<String>, CasterError> {
    let find = format!("--find-object={oid}");
    let out = repo.git_text(&[
        "log",
        "--first-parent",
        "-m",
        "--no-renames",
        "--no-textconv",
        "--no-ext-diff",
        "--raw",
        "--no-abbrev",
        "--format=commit %H",
        &find,
        head,
        "--",
    ])?;
    let mut commit: Option<&str> = None;
    let mut found: Vec<String> = Vec::new();
    for line in out.lines() {
        if let Some(c) = line.strip_prefix("commit ") {
            commit = Some(c.trim());
        } else if let Some((raw, to)) = line.strip_prefix(':').and_then(|l| l.split_once('\t'))
            && raw
                .split_whitespace()
                .nth(3)
                .is_some_and(|n| n.eq_ignore_ascii_case(oid))
            && !to.to_lowercase().contains("/proof/known-bad/")
            && let Some(c) = commit
            && !found.iter().any(|f| f == c)
        {
            found.push(c.to_ascii_lowercase());
        }
    }
    Ok(found)
}

/// The first of `files` (an accepted candidate golden's, by the SHA-256 of their bytes, SP19.d) holding the content of
/// one of `specialist`'s known-bads at the integration head `head`, as a Git LFS pointer's content too: the known-bad's
/// path and the file's.
pub(crate) fn known_bad_among(
    repo: &Repo,
    head: &str,
    specialist: &str,
    files: &[caster_contracts::proof::EvidenceFile],
) -> Result<Option<(String, String)>, CasterError> {
    let mut seen = Provenance::default();
    let bads = seen.known_bads(repo, head, specialist)?;
    Ok(files.iter().find_map(|f| {
        bads.iter()
            .find(|(_, _, h)| h.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(f.sha256.trim())))
            .map(|(bad, _, _)| (bad.clone(), f.path.clone()))
    }))
}

/// Why a new golden of `specialist` holding `bytes` (with the object name `oid` the merge carries it under;
/// `filtered` when that object holds other bytes, [`Blob::File`]) cannot be one (§7.6, lock 6 of §7.7), or `None`
/// when it can. It cannot when it is empty, or holds the content of one of the specialist's known-bads at the
/// integration head. Otherwise it needs its provenance: its content equals a file of the evidence of a passed
/// receipt the engine recorded for an item of the specialist's, or an integration commit no `merged` and no
/// `engine.committed` line names (the owner's own) brought the same blob to a path that is no known-bad, as it is or
/// as the Git LFS pointer of its content. Ledger records only: an author, a committer or a trailer is never read. The
/// goldens the owner's accept (`caster baseline accept`) takes are the merge's own writes, judged by their bytes
/// against the candidate's manifest before this check (SP19.d), so they never reach it.
fn golden_problem(
    repo: &Repo,
    head: &str,
    specialist: &str,
    (bytes, oid, filtered): (&[u8], Option<&str>, bool),
    seen: &mut Provenance,
) -> Result<Option<String>, CasterError> {
    let read = contents(bytes, filtered);
    if read.iter().all(|(_, size)| *size == 0) {
        return Ok(Some("a new golden that is empty".into()));
    }
    let mut blobs: Vec<String> = match oid {
        Some(o) => vec![o.to_string()],
        None => vec![repo.blob_name(bytes)?],
    };
    for (hash, size) in &read {
        let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{hash}\nsize {size}\n");
        let canonical = repo.blob_name(pointer.as_bytes())?;
        if !blobs.contains(&canonical) {
            blobs.push(canonical);
        }
    }
    let same = |h: &str| read.iter().any(|(r, _)| r == h);
    if let Some((bad, _, _)) = seen
        .known_bads(repo, head, specialist)?
        .iter()
        .find(|(_, o, h)| blobs.contains(o) || h.as_deref().is_some_and(same))
    {
        return Ok(Some(format!(
            "a new golden with the content of the known-bad {bad}: what is known bad is never golden"
        )));
    }
    let measured = format!("{specialist}.");
    if seen
        .evidence(repo)?
        .iter()
        .any(|(item, h)| item.starts_with(&measured) && same(h))
    {
        return Ok(None);
    }
    for blob in &blobs {
        let brought = bringing(repo, head, blob)?;
        let named = seen.named(repo)?;
        if brought.iter().any(|c| !named.iter().any(|n| c.starts_with(n.as_str()))) {
            return Ok(None);
        }
    }
    let hash = &read[0].0;
    Ok(Some(format!(
        "a new golden whose content (SHA-256 {}) is no evidence file of a passed proof.ran receipt the engine \
         recorded for an item of {specialist}'s, and no file an owner's own commit brought to the integration branch",
        &hash[..hash.len().min(12)]
    )))
}

/// The weakenings of a changed golden or known-bad of `specialist`, `path`, of `kind`: one the integration head holds
/// that the merge would remove, replace or change (compared by content, a Git LFS pointer by the content it names),
/// never lifted; a new one a case-insensitive file system reads as another file of the integration head; and a new
/// golden that cannot be one ([`golden_problem`]). A known-bad may be added.
fn artifact(
    repo: &Repo,
    at: Carried<'_>,
    head: &str,
    (path, kind, specialist): (&str, Guarded, &str),
    seen: &mut Provenance,
) -> Result<Found, CasterError> {
    let noun = if kind == Guarded::Golden { "golden" } else { "known-bad" };
    let never = if kind == Guarded::Golden {
        "a golden changes only by the owner's accept"
    } else {
        "a known-bad never changes"
    };
    let mut out = Found::new();
    let old = blob_at(repo, head, path, true)?;
    let new = carried(repo, at, path, true)?;
    match (old, new) {
        (Blob::Absent, Blob::Absent) => {}
        (Blob::TooLarge, _) | (_, Blob::TooLarge) => out.push((
            format!(
                "the {noun} is larger than {} MiB, so its change cannot be judged",
                ARTIFACT_MAX_BYTES / 1024 / 1024
            ),
            None,
        )),
        (Blob::NotFile, _) => out.push((
            format!("the integration head's {noun} is not a regular file, so no change to it can be judged"),
            None,
        )),
        (
            Blob::File {
                bytes: was, oid: wo, ..
            },
            Blob::File {
                bytes: now, oid: no, ..
            },
        ) => {
            if !same_content((&was, wo.as_deref()), (&now, no.as_deref())) {
                out.push((format!("the {noun} is replaced: {never}"), None));
            }
        }
        (Blob::File { .. }, Blob::Absent) => out.push((format!("the {noun} is removed: {never}"), None)),
        (Blob::File { .. }, Blob::NotFile) => out.push((
            format!("the {noun} is replaced by a link, a directory or a submodule: {never}"),
            None,
        )),
        (Blob::Absent, Blob::NotFile) => {
            out.push((format!("a new {noun} that is not a regular file"), None));
        }
        (Blob::Absent, Blob::File { bytes, oid, filtered }) => {
            if let Some(other) = seen.alike(repo, head, path)?.first() {
                out.push((
                    format!("reads as {other} on a case-insensitive file system, which it would overwrite: {never}"),
                    None,
                ));
            } else if kind == Guarded::Golden
                && let Some(problem) = golden_problem(repo, head, specialist, (&bytes, oid.as_deref(), filtered), seen)?
            {
                out.push((problem, None));
            }
        }
    }
    Ok(out)
}

/// The weakenings of the guarded proof files of `others` (each the path as git names it, its kind, its exact
/// spelling and its specialist, [`guarded`]) that a merge would carry changed, read `at` the lane head or in the
/// integration worktree, against the integration head `head`. A path spelled otherwise than exactly, or that a
/// case-insensitive file system reads as another path the merge carries, is refused unread.
fn guarded_weakenings(
    repo: &Repo,
    at: Carried<'_>,
    head: &str,
    others: &[(String, Guarded, String, String)],
) -> Result<Vec<Weakening>, CasterError> {
    let mut out = Vec::new();
    let mut seen = Provenance::default();
    let mut carried: BTreeMap<String, &str> = BTreeMap::new();
    for (path, kind, exact, specialist) in others {
        let alike = carried.get(&path.to_lowercase()).copied();
        let found = if exact.is_empty() {
            vec![(
                "holds an 8.3 short name (a `~` and digits) for the specialist's directory or a part below proof/, \
                 which may read as another proof file; a proof file is spelled exactly"
                    .to_string(),
                None,
            )]
        } else if let Some(other) = alike {
            vec![(
                format!("reads as {other}, which the merge also carries, on a case-insensitive file system"),
                None,
            )]
        } else if path != exact {
            vec![(
                format!(
                    "reads as {exact} on Windows or a case-insensitive file system; a proof file is spelled exactly so"
                ),
                None,
            )]
        } else {
            match kind {
                Guarded::Rubric => rubric(repo, at, head, path, specialist)?,
                Guarded::Mutants => mutants(repo, at, head, path)?,
                Guarded::Debt => debt(repo, at, head, path)?,
                // Any change: a record of another fingerprint makes the specialist's baseline items non-gating.
                Guarded::Env => vec![(
                    "the slice changes the goldens' environment record; only the engine writes it, on the owner's \
                     accept of a re-measure (caster baseline accept --env)"
                        .to_string(),
                    None,
                )],
                Guarded::Golden | Guarded::KnownBad => artifact(repo, at, head, (path, *kind, specialist), &mut seen)?,
            }
        };
        carried.entry(path.to_lowercase()).or_insert(path);
        out.extend(found.into_iter().map(|(what, lift)| Weakening {
            path: path.clone(),
            what,
            lift,
            kill: false,
        }));
    }
    Ok(out)
}

/// One loosening of the owner's Allow, split: `<item>.<field>=<value>`.
struct Loosening {
    item: String,
    field: String,
    value: String,
    /// Whether it lifted a weakening.
    used: bool,
}

fn loosening(s: &str) -> Option<Loosening> {
    let (key, value) = s.split_once('=')?;
    let (item, field) = key.trim().rsplit_once('.')?;
    Some(Loosening {
        item: item.to_string(),
        field: field.to_string(),
        value: value.trim().to_string(),
        used: false,
    })
}

/// What [`weakenings`] found: the weakenings no loosening lifts, and the owner's loosenings for the commit that
/// lifted nothing.
#[derive(Debug, Default)]
pub(crate) struct Ratchet {
    pub weak: Vec<Weakening>,
    pub idle: Vec<String>,
}

/// The weakenings of the exams of `paths` (the paths a merge would carry) that slice `id` changes, read `at` the lane
/// head or in the integration worktree, against the exams at the integration head `head`, under `cfg` (the
/// integration head's config), less those the owner's loosenings for the judged commit `sha` lift. Empty for a slice
/// that changes no exam. Paths that only read as an exam (another spelling) are `EXAM_INVALID`'s, checked first.
pub(crate) fn weakenings(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    paths: &[String],
    at: Carried<'_>,
    head: &str,
    sha: &str,
) -> Result<Ratchet, CasterError> {
    let scope = CharterScope::of(cfg)?;
    let mut found: Vec<Weakening> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut receipts: Option<Vec<Receipt>> = None;
    let mut others: Vec<(String, Guarded, String, String)> = Vec::new();
    for p in paths {
        let path = p.trim_start_matches("./").to_string();
        let Some((exact, specialist)) = exam_path(cfg, &scope, &path.replace('\\', "/")) else {
            if let Some((kind, exact, specialist)) = guarded(cfg, &scope, &path.replace('\\', "/"))
                && seen.insert(path.clone())
            {
                others.push((path, kind, exact, specialist));
            }
            continue;
        };
        if path != exact || !seen.insert(path.clone()) {
            continue;
        }
        let mut add = |what: String, lift: Option<Lift>| {
            found.push(Weakening {
                path: path.clone(),
                what,
                lift,
                kill: false,
            })
        };
        let Some(old) = readable(at_commit(repo, head, &exact)?) else {
            add(
                "the integration head's exam is not a regular file or does not parse, so no change to it can be \
                 judged; the owner fixes it on the integration branch"
                    .into(),
                None,
            );
            continue;
        };
        let carried = match at {
            Carried::Commit(rev) => at_commit(repo, rev, &exact)?,
            Carried::Worktree => in_worktree(repo, &exact)?,
        };
        let Some(new) = readable(carried) else {
            add(
                "the exam the merge would carry is not a regular file or does not parse".into(),
                None,
            );
            continue;
        };
        let mut defaults: Vec<String> = Vec::new();
        match cfg.specialists.get(&specialist) {
            Some(s) => {
                defaults.extend(s.owns.iter().cloned());
                defaults.extend(cfg.specialists.get(HEAD).map_or(&[][..], |h| &h.owns).iter().cloned());
            }
            // An exam of no configured specialist has no `owns` to default to: any change moves its items.
            None => defaults.push("**".into()),
        }
        for (what, lift) in compare(&old, &new, &defaults) {
            add(what, lift);
        }
        let cited = citations(&old, &new);
        if !cited.is_empty() && receipts.is_none() {
            receipts = Some(repo.receipts()?.all().cloned().collect());
        }
        for (item, metric, c) in cited {
            if let Some(problem) = noise_problem(&c, &item, receipts.as_deref().unwrap_or_default()) {
                add(format!("{item}: threshold {metric}'s noise floor {c} {problem}"), None);
            }
        }
    }
    found.extend(guarded_weakenings(repo, at, head, &others)?);
    if found.is_empty() {
        return Ok(Ratchet {
            weak: kill_weakenings(repo, cfg, id, paths, head, sha)?,
            idle: Vec::new(),
        });
    }
    let mut loosen: Vec<Loosening> = bound_loosen(&repo.allow_events()?, id, sha)
        .iter()
        .filter_map(|l| loosening(l))
        .collect();
    let mut weak = Vec::new();
    for w in found {
        let lifted = w.lift.as_ref().is_some_and(|lift| {
            let mut hit = false;
            for l in loosen
                .iter_mut()
                .filter(|l| l.item == lift.item && l.field == lift.field && lift.value.named_by(&l.value))
            {
                l.used = true;
                hit = true;
            }
            hit
        });
        if !lifted {
            weak.push(w);
        }
    }
    if weak.is_empty() {
        return Ok(Ratchet {
            weak: kill_weakenings(repo, cfg, id, paths, head, sha)?,
            idle: Vec::new(),
        });
    }
    let idle = loosen
        .iter()
        .filter(|l| !l.used)
        .map(|l| format!("{}.{}={}", l.item, l.field, l.value))
        .collect();
    Ok(Ratchet { weak, idle })
}

/// The kill table's weakenings (§7.6, lock 5 of §7.7) of slice `id` at the judged commit `sha` (the lane head), whose
/// merge would carry `paths`, under `cfg`: when they change exam data ([`caster_core::proof::kill_table_dir`]: an
/// exam, a rubric, mutant specs, a golden or a known-bad) or an instrument path of a project with specialists, the
/// kill table that counts for `sha` on the integration head `head` (`caster_io::receipts::KillTables::for_pair`,
/// backed by its done proof step record; a failing one of the pair decides) must pass, since a table of an older head
/// ran other instruments and goldens. The engine runs the table of an instrument change with the slice's instruments
/// only once the owner's Allow binds `sha` (SP17.b), which `PROTECTED_PATH_TOUCHED` asks for first. Each is named on
/// the exam of each specialist whose exam data changes, every specialist's for an instrument change, and none is
/// loosened. Checked once the static ratchet holds, so a weakening the owner may loosen keeps its command.
fn kill_weakenings(
    repo: &Repo,
    cfg: &ProjectConfig,
    id: &str,
    paths: &[String],
    head: &str,
    sha: &str,
) -> Result<Vec<Weakening>, CasterError> {
    let mut exams: Vec<String> = Vec::new();
    for p in paths {
        if let Some(dir) = caster_core::proof::kill_table_dir(p) {
            let id = cfg
                .specialists
                .keys()
                .find(|k| k.eq_ignore_ascii_case(&dir))
                .cloned()
                .unwrap_or(dir);
            let exam = caster_formats::exam::exam_path(&id);
            if !exams.contains(&exam) {
                exams.push(exam);
            }
        }
    }
    let exam_data = !exams.is_empty();
    let instruments = caster_core::proof::instrument_changes(cfg, paths);
    if !instruments.is_empty() {
        for id in cfg.specialists.keys() {
            let exam = caster_formats::exam::exam_path(id);
            if !exams.contains(&exam) {
                exams.push(exam);
            }
        }
        exams.sort();
    }
    if exams.is_empty() {
        return Ok(Vec::new());
    }
    let sha8 = sha.get(..8).unwrap_or(sha);
    let (changes, with) = if instruments.is_empty() {
        ("exam data".to_string(), String::new())
    } else {
        (
            format!(
                "{}instruments ({})",
                if exam_data { "exam data and " } else { "" },
                shown(&instruments.join(", "))
            ),
            format!(", with the slice's instruments once the owner's Allow binds {sha8}"),
        )
    };
    let what = {
        match repo.kill_tables()?.for_pair(id, sha, head) {
            None => format!(
                "the slice changes {changes} and has no kill table for {sha8} on the integration head {}: the \
                 engine's proof job runs it (every judge against each golden, known-bad and mutant{with})",
                head.get(..8).unwrap_or(head)
            ),
            Some(t) if t.passed() => return Ok(Vec::new()),
            Some(t) => {
                let failing: Vec<String> = t
                    .rows
                    .iter()
                    .filter(|r| !r.ok)
                    .map(|r| {
                        let who = if r.item.is_empty() {
                            "the table"
                        } else {
                            r.item.as_str()
                        };
                        format!("{who} against {} (must {}): {}", r.against, r.expect.as_str(), r.note)
                    })
                    .collect();
                let more = failing.len().saturating_sub(SHOWN);
                let mut list = failing.into_iter().take(SHOWN).collect::<Vec<_>>().join("; ");
                if more > 0 {
                    list.push_str(&format!("; and {more} more"));
                }
                format!(
                    "its kill table at {sha8} (step {}) does not hold: {}",
                    t.step,
                    shown(&list)
                )
            }
        }
    };
    Ok(exams
        .into_iter()
        .map(|path| Weakening {
            path,
            what: what.clone(),
            lift: None,
            kill: true,
        })
        .collect())
}

/// The exams of `weak`, as a `merge.refused` line names them.
pub(crate) fn exam_paths(weak: &[Weakening]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in weak {
        if !out.contains(&w.path) {
            out.push(w.path.clone());
        }
    }
    out
}

/// One weakening as a refusal prints it, with the loosening that would lift it.
fn line(w: &Weakening) -> String {
    match &w.lift {
        Some(l) => shown(&format!("{} (loosen {})", w.what, l.text())),
        None => shown(&w.what),
    }
}

/// Each exam of `weak` with its weakenings, the first [`SHOWN`] in full: `<path>: <weakening>; <weakening>`, exams
/// apart by ` | `.
pub(crate) fn summary(weak: &[Weakening]) -> String {
    exam_paths(weak)
        .iter()
        .map(|path| {
            let mine: Vec<&Weakening> = weak.iter().filter(|w| &w.path == path).collect();
            let mut s = format!(
                "{}: {}",
                shown(path),
                mine.iter().take(SHOWN).map(|w| line(w)).collect::<Vec<_>>().join("; ")
            );
            if mine.len() > SHOWN {
                s.push_str(&format!("; and {} more", mine.len() - SHOWN));
            }
            s
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// A word of a command line, quoted with `'` when it holds anything but letters, digits and `._/@:=,+-`; `None`
/// when it holds a `'` or is not one line.
fn quoted(word: &str) -> Option<String> {
    if word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._/@:=,+-".contains(c))
    {
        return Some(word.to_string());
    }
    (!word.contains('\'') && !word.chars().any(char::is_control)).then(|| format!("'{word}'"))
}

/// The `allow-protected` command that lifts every weakening of `weak` at `sha` (its sha8), when a loosening lifts
/// each one and the owner can type each: the exams' paths and one `--loosen` per item and field.
fn loosen_command(id: &str, sha: &str, weak: &[Weakening]) -> Option<String> {
    let mut cmd = format!("caster allow-protected {id} --sha {}", sha.get(..8).unwrap_or(sha));
    for p in exam_paths(weak) {
        cmd.push_str(&format!(" --path {}", quoted(&p)?));
    }
    let mut named: Vec<String> = Vec::new();
    for w in weak {
        let text = w.lift.as_ref()?.text();
        if !loosen_well_formed(&text) {
            return None;
        }
        if !named.contains(&text) {
            cmd.push_str(&format!(" --loosen {}", quoted(&text)?));
            named.push(text);
        }
    }
    Some(cmd)
}

/// The `RATCHET` refusal of slice `id` at the judged commit `sha`. When a loosening may lift every weakening, it
/// says only the owner loosens, and names the owner's `allow-protected` command for that commit when each value is
/// one the owner can type; otherwise it names what is never loosened. The owner's loosenings for the commit that
/// lifted nothing are listed, so a mistyped one does not pass unseen.
pub(crate) fn refusal(id: &str, sha: &str, r: &Ratchet) -> CasterError {
    let sha8 = sha.get(..8).unwrap_or(sha);
    if r.weak.iter().all(|w| w.kill) {
        return CasterError::new(
            ErrorCode::Ratchet,
            format!(
                "{id} at {sha8} has no passing kill table (R-PROOF-01, lock 5): {}. Every judge item of the \
                 candidate exam must pass each golden and fail each known-bad and mutant; the engine's proof job runs \
                 the table for the lane head, and a row that does not hold is fixed in the slice, or the owner commits \
                 the change on the integration branch",
                summary(&r.weak)
            ),
        );
    }
    let mut message = format!(
        "{id} at {sha8} weakens a specialist's exam or what it is measured against, against the integration \
         branch's head (R-PROOF-01): {}.",
        summary(&r.weak)
    );
    if r.weak.iter().all(|w| w.lift.is_some()) {
        message.push_str(&format!(
            " Only the owner can loosen an exam or a rubric, for that commit: an allow-protected act at {sha8} \
             naming each change as --loosen <item>.<field>=<value> (a rubric item by its id), the value the file \
             now holds"
        ));
    } else {
        message.push_str(&format!(
            " An item removed or renamed, a class, its required or fail_to_pass, or [regression] shrunk, a \
             threshold's metric or direction changed or a bound dropped, a noise floor no engine receipt measured, \
             a field this caster does not know, a rubric item that is not one binary question, a known-bad or a \
             mutant spec removed or changed, a golden replaced or removed, a new golden that is empty, holds a \
             known-bad's content or is neither engine evidence of a passed receipt nor the owner's own commit, debt \
             over existing work added or changed, and a proof file not spelled exactly are never loosened: drop that change from {id}, or the owner commits it \
             on the integration branch"
        ));
    }
    if !r.idle.is_empty() {
        message.push_str(&format!(
            "; the owner's loosenings for {sha8} that lift nothing: {}",
            shown(&r.idle.join(", "))
        ));
    }
    let e = CasterError::new(ErrorCode::Ratchet, message);
    match loosen_command(id, sha, &r.weak) {
        Some(cmd) => e.with_run(&cmd),
        None => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exam(text: &str) -> Exam {
        caster_formats::exam::parse(text).expect("the test exam parses")
    }

    /// The weakenings of `old` to `new`, as text, with the loosening that lifts each.
    fn found(old: &str, new: &str, defaults: &[&str]) -> Vec<String> {
        let defaults: Vec<String> = defaults.iter().map(|d| (*d).to_string()).collect();
        compare(&exam(old), &exam(new), &defaults)
            .into_iter()
            .map(|(what, lift)| match lift {
                Some(l) => format!("{what} [{}]", l.text()),
                None => what,
            })
            .collect()
    }

    const ARMED: &str = "[items.\"a.x\"]\nkind = \"judge\"\ntier = \"metric\"\ninstrument = \"t/x.py\"\n\
                         args = \"--go\"\nthreshold = { m = { value = 1.0, direction = \"lower_is_tighter\" } }\n";

    #[test]
    fn ratchet_loosen_value_is_read_as_the_field_reads() {
        let globs = Value::set(&["Game/**".into(), "src/{a,b}/".into()], true);
        assert_eq!(globs.text(), "game/**,src/{a,b}/**");
        assert!(globs.named_by(" src/{a,b}/** , GAME/** "));
        assert!(
            globs.named_by("game/,src/{a,b}/,game/**"),
            "duplicates and a trailing / read alike"
        );
        assert!(!globs.named_by("game/**"));
        let words = Value::Words(vec!["--a".into(), "{scene}".into()]);
        assert!(words.named_by("--a   {scene}") && !words.named_by("--a,{scene}"));
        let list = Value::List(vec!["b.toml".into(), "a.toml".into()]);
        assert!(
            list.named_by("b.toml, a.toml") && !list.named_by("a.toml,b.toml"),
            "inputs keep their order"
        );
        assert!(Value::Number(0.08).named_by("0.080") && Value::Number(0.08).named_by("8e-2"));
        assert!(!Value::Number(0.08).named_by("0.09") && !Value::Number(0.08).named_by("NaN"));
        assert!(Value::Band(0.1, 0.8).named_by("0.1..0.8") && !Value::Band(0.1, 0.8).named_by("0.1..0.9"));
        let empty = Value::Text(String::new());
        assert!(empty.named_by("none") && !empty.named_by("") && empty.text() == "none");
        assert!(!Value::Text("x".into()).named_by("none"));
        let l = loosening("a.x.threshold = 0.5").unwrap();
        assert_eq!(
            (l.item.as_str(), l.field.as_str(), l.value.as_str()),
            ("a.x", "threshold", "0.5")
        );
    }

    #[test]
    fn ratchet_fills_an_unarmed_item_freely() {
        // A skeleton: no args, no threshold. Filling both, and its tool chain, is no weakening.
        let skeleton = "[items.\"a.x\"]\nkind = \"judge\"\ntier = \"metric\"\ninstrument = \"t/x.py\"\n";
        let filled = format!(
            "{ARMED}uses = [\"t/x.py\"]\nfrom = \"a.y\"\n\n[items.\"a.y\"]\nkind = \"producer\"\ntier = \"baseline\"\ninstrument = \"t/y.py\"\n"
        );
        assert_eq!(found(skeleton, &filled, &[]), Vec::<String>::new());
        // An armed item's empty field is not filled freely, and emptying one is a change.
        let more = format!("{ARMED}uses = [\"t/x.py\"]\n");
        assert_eq!(
            found(ARMED, &more, &[]),
            ["a.x: uses changes from none to t/x.py [a.x.uses=t/x.py]"]
        );
        assert_eq!(
            found(&more, ARMED, &[]),
            ["a.x: uses changes from t/x.py to none [a.x.uses=none]"]
        );
        // Nor is a skeleton's set field changed freely.
        assert_eq!(
            found(skeleton, &skeleton.replace("t/x.py", "t/z.py"), &[]),
            ["a.x: instrument changes from t/x.py to t/z.py [a.x.instrument=t/z.py]"]
        );
    }

    #[test]
    fn ratchet_moving_an_item_to_the_night_is_a_lease_change() {
        let night = format!("{ARMED}\n[nightly]\nitems = [\"a.x\"]\n");
        assert_eq!(
            found(ARMED, &night, &[]),
            ["a.x: lease changes from none to quiet [a.x.lease=quiet]"]
        );
        let quiet = night.replace("args = \"--go\"", "args = \"--go\"\nlease = \"quiet\"");
        assert_eq!(found(&night, &quiet, &[]), Vec::<String>::new(), "still quiet");
        let display = ARMED.replace("args = \"--go\"", "args = \"--go\"\nlease = \"display\"");
        assert_eq!(
            found(&display, ARMED, &[]),
            ["a.x: lease changes from display to none [a.x.lease=none]"]
        );
    }

    #[test]
    fn ratchet_affected_by_reads_its_default() {
        let own = ARMED.replace("args =", "affected_by = [\"docs/\", \"src/**\"]\nargs =");
        // The default (the owned paths and the Head's) holds both globs: nothing is lost either way.
        assert_eq!(found(&own, ARMED, &["docs/**", "SRC/**"]), Vec::<String>::new());
        assert_eq!(found(ARMED, &own, &["docs/**", "src/**"]), Vec::<String>::new());
        // A default wider than the globs written is lost when the item names fewer.
        assert_eq!(
            found(ARMED, &own, &["docs/**", "src/**", "lib/**"]),
            ["a.x: affected_by drops lib/** [a.x.affected_by=docs/**,src/**]"]
        );
        // A glob rewritten as a wider one is refused: entries compare exactly, failing closed.
        let wider = ARMED.replace("args =", "affected_by = [\"**\"]\nargs =");
        assert_eq!(found(&own, &wider, &[]).len(), 1);
    }

    #[test]
    fn ratchet_regression_budget_only_grows() {
        let with = |n: u32| format!("{ARMED}\n[regression]\nitems = [\"a.x\"]\nbudget_min = {n}\n");
        assert_eq!(found(&with(10), &with(12), &[]), Vec::<String>::new());
        assert_eq!(found(&with(10), &with(8), &[]).len(), 1);
        assert_eq!(found(&with(10), &with(0), &[]).len(), 1);
        assert_eq!(found(&with(0), &with(5), &[]).len(), 1);
        assert_eq!(
            found(&with(10), &format!("{ARMED}\n[regression]\nbudget_min = 10\n"), &[]),
            ["[regression] items drops a.x"]
        );
    }

    #[test]
    fn ratchet_scenes_and_uses_compare_as_sets() {
        let scenes = |s: &str| ARMED.replace("args =", &format!("scenes = [{s}]\nargs ="));
        assert_eq!(
            found(&scenes("\"b\", \"a\""), &scenes("\"a\", \"b\", \"c\""), &[]),
            Vec::<String>::new()
        );
        assert_eq!(
            found(&scenes("\"b\", \"a\""), &scenes("\"a\""), &[]),
            ["a.x: scenes drops b [a.x.scenes=a]"]
        );
        let uses = |u: &str| ARMED.replace("args =", &format!("uses = [{u}]\nargs ="));
        assert_eq!(
            found(&uses("\"t/x.py\", \"t/l/**\""), &uses("\"t/l/**\", \"t/x.py\""), &[]),
            Vec::<String>::new()
        );
        // A threshold with no change but its noise floor's citation is no weakening here (the ledger judges it).
        let cited = ARMED.replace("direction", "noise_floor = \"A1-S1@abcdef12\", direction");
        assert_eq!(found(ARMED, &cited, &[]), Vec::<String>::new());
        assert_eq!(citations(&exam(ARMED), &exam(&cited)).len(), 1);
        assert!(citations(&exam(&cited), &exam(&cited)).is_empty());
    }

    fn receipt(slice: &str, head: &str, runs: &[(&str, f64)]) -> Receipt {
        let mut r = Receipt::default();
        r.id = slice.into();
        r.lane_head = head.into();
        for (item, value) in runs {
            let mut run = caster_contracts::proof::ReceiptItem::default();
            run.item = (*item).into();
            run.value = Some(*value);
            r.items.push(run);
        }
        r
    }

    #[test]
    fn ratchet_noise_floor_reads_one_lane_head_of_the_cited_slice() {
        let head = format!("abcdef12{}", "0".repeat(32));
        let measured = [receipt("A1-S1", &head, &[("a.x", 0.5), ("a.x", 0.6), ("a.y", 0.1)])];
        assert_eq!(noise_problem("A1-S1@abcdef12", "a.x", &measured), None);
        assert_eq!(
            noise_problem("A1-S1@ABCDEF12", "a.x", &measured),
            None,
            "hex digits in any case"
        );
        let problem = |c: &str, item: &str, rs: &[Receipt]| noise_problem(c, item, rs).unwrap_or_default();
        assert!(problem("A1-S2@abcdef12", "a.x", &measured).contains("cites no proof.ran receipt of A1-S2"));
        assert!(problem("A1-S1@abcdef13", "a.x", &measured).contains("cites no proof.ran receipt"));
        assert!(problem("A1-S1", "a.x", &measured).contains("is not <slice>@<sha8>"));
        assert!(problem("A1-S1@abcdef12", "a.y", &measured).contains("measured no variation of a.y"));
        // Digits that begin two lane heads of the slice's receipts count for neither.
        let other = format!("abcdef12{}", "1".repeat(32));
        let two = [
            measured[0].clone(),
            receipt("A1-S1", &other, &[("a.x", 0.5), ("a.x", 0.7)]),
        ];
        assert!(problem("A1-S1@abcdef12", "a.x", &two).contains("begins more than one lane head"));
    }

    /// The guarded proof files are read as the charter scope reads them: a respelling Windows or a case-insensitive
    /// file system reads as one gives the exact spelling it reads as, which differs, and a `~` below `proof/` gives
    /// none; anything else under the specialist's directory is not guarded here (the exam is `exam_path`'s).
    #[test]
    fn ratchet_guarded_files_are_spelled_exactly() {
        use caster_contracts::config::SpecialistSection;
        let mut cfg = ProjectConfig::default();
        cfg.schema = 2;
        for (id, charter) in [("head", "CORE0"), ("alpha", "DOC0")] {
            let mut sec = SpecialistSection::default();
            sec.charter = charter.into();
            cfg.specialists.insert(id.into(), sec);
        }
        let scope = CharterScope::of(&cfg).unwrap();
        let read = |p: &str| guarded(&cfg, &scope, p);
        let exact = |p: &str| read(p).map(|(_, e, _)| e);
        for p in [
            "specialists/alpha/proof/rubric.toml",
            "specialists/alpha/proof/mutants.toml",
            "specialists/alpha/proof/golden/g1.png",
            "specialists/alpha/proof/golden/sub/G2.PNG",
            "specialists/alpha/proof/known-bad/alpha.edge/thin.png",
        ] {
            assert_eq!(exact(p).as_deref(), Some(p), "{p}");
        }
        assert_eq!(
            read("specialists/alpha/proof/golden/g1.png").unwrap().0,
            Guarded::Golden
        );
        assert_eq!(
            read("specialists/alpha/proof/known-bad/x/y.png").unwrap().0,
            Guarded::KnownBad
        );
        assert_eq!(read("specialists/alpha/proof/rubric.toml").unwrap().0, Guarded::Rubric);
        for (p, reads) in [
            (
                "specialists/alpha/proof/Golden/g1.png",
                "specialists/alpha/proof/golden/g1.png",
            ),
            (
                "Specialists/ALPHA/proof/rubric.toml",
                "specialists/alpha/proof/rubric.toml",
            ),
            (
                "specialists/alpha/proof/RUBRIC.TOML",
                "specialists/alpha/proof/rubric.toml",
            ),
            (
                "specialists/alpha/proof/mutants.toml.",
                "specialists/alpha/proof/mutants.toml",
            ),
            (
                "specialists/alpha/proof/known-bad./x.png",
                "specialists/alpha/proof/known-bad/x.png",
            ),
            (
                "specialists/alpha/proof/golden/g1.png::$DATA",
                "specialists/alpha/proof/golden/g1.png",
            ),
        ] {
            assert_eq!(exact(p).as_deref(), Some(reads), "{p}");
        }
        for p in [
            "specialists/alpha/proof/KNOWN-~1/x.png",
            "specialists/alpha/proof/golden/G1LOOK~1.PNG",
            "specialists/ALPHA~1/proof/golden/g1.png",
            "specialists/alpha/proof/GOLDEN~1/g1.png",
        ] {
            assert_eq!(exact(p).as_deref(), Some(""), "{p}");
        }
        // A `~` that no 8.3 short name holds is a plain name.
        for p in [
            "specialists/alpha/proof/golden/hero~v2.png",
            "specialists/alpha/proof/known-bad/a~b/edge~thin.png",
        ] {
            assert_eq!(exact(p).as_deref(), Some(p), "{p}");
        }
        for (name, short) in [
            ("KNOWN-~1", true),
            ("ABCDE~10", true),
            ("AB~3.P", true),
            ("hero~v2.png", false),
            ("~1", false),
            ("ABCDEFG~1", false),
            ("AB~1.PNGS", false),
            ("AB~1.P.Q", false),
        ] {
            assert_eq!(short_name(name), short, "{name}");
        }
        for p in [
            "specialists/alpha/proof/exam.toml",
            "specialists/alpha/proof/golden",
            "specialists/alpha/proof/data/palette.toml",
            "specialists/alpha/canon/charter.md",
            "docs/golden/g1.png",
        ] {
            assert_eq!(read(p), None, "{p}");
        }
    }

    /// A Git LFS pointer reads as the content it names, so a golden compares alike as the file and as its pointer.
    #[test]
    fn ratchet_lfs_pointer_compares_by_its_content() {
        let file = b"the accepted look\n";
        let hash = caster_io::fsx::sha256_hex(file);
        let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{hash}\nsize 18\n");
        assert_eq!(content(file), (hash.clone(), 18));
        assert_eq!(content(pointer.as_bytes()), (hash.clone(), 18));
        let upper = pointer.replace(&hash, &hash.to_ascii_uppercase());
        assert_ne!(content(upper.as_bytes()).0, hash, "an oid is lower-case hex");
        assert_eq!(lfs_pointer(b"version 1\noid sha256:00\n"), None);
    }

    #[test]
    fn ratchet_refusal_reads_as_one_line_with_the_owner_command() {
        let lift = Lift {
            item: "a.x".into(),
            field: "affected_by",
            value: Value::set(&["game/**".into()], true),
        };
        let mut r = Ratchet::default();
        r.weak.push(Weakening {
            path: "specialists/a/proof/exam.toml".into(),
            what: "a.x: affected_by drops src/**".into(),
            lift: Some(lift),
            kill: false,
        });
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let e = refusal("A1-S1", sha, &r);
        assert!(!e.message.contains("  ") && !e.message.contains('\n'), "{}", e.message);
        assert!(e.message.contains("Only the owner can loosen"), "{}", e.message);
        assert_eq!(
            e.remediation.unwrap().command.unwrap(),
            "caster allow-protected A1-S1 --sha 01234567 --path specialists/a/proof/exam.toml \
             --loosen 'a.x.affected_by=game/**'"
        );
        r.weak.push(Weakening {
            path: "specialists/a/proof/exam.toml".into(),
            what: "item a.y is removed".into(),
            lift: None,
            kill: false,
        });
        r.idle.push("a.x.args=--x".into());
        let e = refusal("A1-S1", sha, &r);
        assert!(
            !e.message.contains("  ") && e.message.contains("never loosened"),
            "{}",
            e.message
        );
        assert!(e.message.contains("that lift nothing: a.x.args=--x"), "{}", e.message);
        assert!(e.remediation.is_none());
    }
}
