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

use crate::proof::{Carried, Entry, at_commit, exam_path, in_worktree, shown};
use crate::repo::Repo;
use caster_contracts::config::ProjectConfig;
use caster_contracts::proof::{Exam, ExamItem, ExamLease, ExamThreshold, Receipt, ThresholdDirection};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::CharterScope;
use caster_core::owner::{HEAD, bound_loosen, loosen_well_formed};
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
    for p in paths {
        let path = p.trim_start_matches("./").to_string();
        let Some((exact, specialist)) = exam_path(cfg, &scope, &path.replace('\\', "/")) else {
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
    if found.is_empty() {
        return Ok(Ratchet::default());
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
    let idle = if weak.is_empty() {
        Vec::new()
    } else {
        loosen
            .iter()
            .filter(|l| !l.used)
            .map(|l| format!("{}.{}={}", l.item, l.field, l.value))
            .collect()
    };
    Ok(Ratchet { weak, idle })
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
    let mut message = format!(
        "{id} at {sha8} weakens an exam against the integration branch's head (R-PROOF-01): {}.",
        summary(&r.weak)
    );
    if r.weak.iter().all(|w| w.lift.is_some()) {
        message.push_str(&format!(
            " Only the owner can loosen an exam, for that commit: an allow-protected act at {sha8} naming each \
             change as --loosen <item>.<field>=<value>, the value the exam now holds"
        ));
    } else {
        message.push_str(&format!(
            " An item removed or renamed, a class, its required or fail_to_pass, or [regression] shrunk, a \
             threshold's metric or direction changed or a bound dropped, a noise floor no engine receipt measured, \
             and a field this caster does not know are never loosened: drop that change from {id}, or the owner \
             commits it on the integration branch"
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
