//! The exam lint (docs/design/specialists.md §3.3; R-PROOF-02 enforces it at merge): what a parsed exam
//! (`caster_formats::exam::parse`) may hold, against the trusted config of the integration head.
//!
//! The lint keeps **incompleteness** apart from **weakening**. An item with no threshold, no scenes or no arguments
//! yet is legal: it fails closed when it runs (`not_armed`), so the skeletons a hire commits lint clean and the
//! preparation slices fill them in. What would let an exam pass work it should not is an error: a severity on an
//! item, a file it runs or reads that a lane could write, a threshold with no direction, a quiet item a slice
//! waits on, a class the config has and the exam does not.
//!
//! Paths compare as the merge's protection reads them, case ignored; a path or glob spelled so that Windows could
//! read it as another file (a `\`, a drive or stream `:`, a `.` or `..` segment, a component ending in a dot or a
//! space, an 8.3 `~` name, a device name) is refused outright, so no spelling stands between the lint and the merge.
//!
//! | ID | What |
//! |---|---|
//! | EX001 | a `severity` on an item: severity stays on rubric items |
//! | EX002 | an item name that is not `<specialist>.<name>` (`name` `[a-z0-9][a-z0-9_-]*`) |
//! | EX003 | an item with no `kind` or no `tier` |
//! | EX004 | a path or glob that is empty, absolute, spelled as another file, a glob where a file is due, or a glob that does not compile |
//! | EX005 | an item with no instrument, or one whose extension the runner does not know ([`INSTRUMENT_EXTENSIONS`]) |
//! | EX006 | an `instrument` or `uses` entry outside `[proof] instrument_paths` |
//! | EX007 | an `inputs` entry or a `threshold_from` path inside the measured specialist's `owns`, or neither protected nor handed to it by another specialist's `produces` |
//! | EX008 | a threshold with more than one metric, a bad metric name, no `direction` and no band, both, a band without both ends or with `min > max`, a number that is not finite, or a `threshold_from` that does not fit it |
//! | EX009 | a `noise_floor` that is not `<slice>@<sha8>` (or `remeasure@<sha8>`, the environment's re-measure, §6.5) |
//! | EX010 | a class, `[regression]` or `[nightly]` entry or a `from` that names no item of the exam; a `fail_to_pass` item outside its class's `required` |
//! | EX011 | a quiet item (`lease = "quiet"` or in `[nightly]`) in a class or in `[regression]`; a `lease = "quiet"` item not in `[nightly]` |
//! | EX012 | a `from` that names its own item or closes a cycle |
//! | EX013 | a class of the specialist in `caster.toml` with no `[classes.<name>]` in the exam |
//! | EX014 | the exam's specialist is not in `caster.toml` |

use crate::config::{PathScope, path_inside, paths_overlap, protected_paths};
use crate::ids::IdGrammar;
use caster_contracts::config::{ProjectConfig, SpecialistSection};
use caster_contracts::ledger::LedgerLine;
use caster_contracts::proof::{
    Exam, ExamItem, ExamLease, ExamThreshold, ExamTier, ItemResult, Receipt, ReceiptItem, ReceiptLabel,
    ThresholdDirection,
};
use std::collections::{BTreeMap, BTreeSet};

/// The instrument extensions the runner starts, and how: `.py` with `python -I`, `.ps1` with PowerShell, `.sh` with
/// `sh`, `.exe` directly. Any other is refused: an extensionless file does not run on Windows, and `.cmd` and
/// `.bat` quote their arguments unsafely.
pub const INSTRUMENT_EXTENSIONS: [&str; 4] = [".py", ".ps1", ".sh", ".exe"];

/// How the runner starts an instrument, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Runner {
    /// `.py`: `python -I <file>`.
    Python,
    /// `.ps1`: PowerShell, `-File <file>`.
    PowerShell,
    /// `.sh`: `sh <file>`.
    Shell,
    /// `.exe`: the file itself.
    Exe,
}

/// The runner of an instrument path, by its exact lower-case extension ([`INSTRUMENT_EXTENSIONS`]); `None` for any
/// other, for a file name that is only the extension, and for a path ending in `/`.
pub fn runner_of(instrument: &str) -> Option<Runner> {
    let file = instrument.rsplit('/').next().unwrap_or("");
    let (stem, ext) = file.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    Some(match ext {
        "py" => Runner::Python,
        "ps1" => Runner::PowerShell,
        "sh" => Runner::Shell,
        "exe" => Runner::Exe,
        _ => return None,
    })
}

/// One finding of the lint.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExamFinding {
    /// The rule, `EX001` to `EX014` (the module's table).
    pub id: &'static str,
    /// The exam key it is about, `items."<name>".<field>`, `classes.<name>`, `regression.items`, ...
    pub key: String,
    pub message: String,
}

impl std::fmt::Display for ExamFinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.id, self.key, self.message)
    }
}

/// Every finding of `exam`, the exam of `specialist` (`specialists/<specialist>/proof/exam.toml`), against `cfg`,
/// the trusted config of the integration head: the module's table, in item order, then classes, `[regression]`,
/// `[nightly]` and the config's classes. Empty when the exam may be used.
pub fn lint(exam: &Exam, cfg: &ProjectConfig, specialist: &str) -> Vec<ExamFinding> {
    let mut out = Vec::new();
    let mut add = |id: &'static str, key: String, message: String| out.push(ExamFinding { id, key, message });
    let empty = SpecialistSection::default();
    let section = match cfg.specialists.get(specialist) {
        Some(s) => s,
        None => {
            add(
                "EX014",
                "specialist".into(),
                format!("{specialist:?} is not a specialist of caster.toml"),
            );
            &empty
        }
    };
    let trust = Trust::of(cfg, specialist, section);
    let grammar = IdGrammar::from_cfg(&cfg.ids).ok();
    let quiet = |name: &str| {
        exam.nightly.items.iter().any(|n| n == name)
            || exam.items.get(name).is_some_and(|i| i.lease == Some(ExamLease::Quiet))
    };

    for (name, item) in &exam.items {
        let key = |field: &str| format!("items.{name:?}.{field}");
        item_name(name, specialist, &mut add);
        if item.severity.is_some() {
            add(
                "EX001",
                key("severity"),
                "an item has no severity: every required item must pass, and a failure is a MUST finding (severity \
                 stays on rubric items)"
                    .into(),
            );
        }
        if item.kind.is_none() {
            add("EX003", key("kind"), "an item needs a kind (producer or judge)".into());
        }
        if item.tier.is_none() {
            add(
                "EX003",
                key("tier"),
                "an item needs a tier (static, metric, baseline or simulation)".into(),
            );
        }
        instrument(item, &key, &trust, &mut add);
        for (i, p) in item.inputs.iter().enumerate() {
            trusted_file(p, &format!("{}[{i}]", key("inputs")), &trust, &mut add);
        }
        for (i, g) in item.affected_by.iter().enumerate() {
            // A trailing `/` reads as `/**` in an owns glob, which the templates copy here.
            if let Err(e) = spelled_plainly(g.strip_suffix('/').unwrap_or(g), true) {
                add("EX004", format!("{}[{i}]", key("affected_by")), e);
            }
        }
        threshold(item, &key, grammar.as_ref(), &trust, &mut add);
        if item.lease == Some(ExamLease::Quiet) && !exam.nightly.items.iter().any(|n| n == name) {
            add(
                "EX011",
                key("lease"),
                "a quiet item runs only at night: list it in [nightly]".into(),
            );
        }
        from(exam, name, item, &key, &mut add);
    }

    for (class, c) in &exam.classes {
        for (field, list) in [("required", &c.required), ("fail_to_pass", &c.fail_to_pass)] {
            let k = format!("classes.{class}.{field}");
            names_items(exam, list, &k, &mut add);
            for n in list.iter().filter(|n| exam.items.contains_key(n.as_str()) && quiet(n)) {
                add(
                    "EX011",
                    k.clone(),
                    format!("{n:?} is a quiet item: it runs at night and never gates a slice"),
                );
            }
        }
        for n in c.fail_to_pass.iter().filter(|n| !c.required.contains(n)) {
            add(
                "EX010",
                format!("classes.{class}.fail_to_pass"),
                format!("{n:?} is not in the class's required items"),
            );
        }
    }
    names_items(exam, &exam.regression.items, "regression.items", &mut add);
    for n in exam
        .regression
        .items
        .iter()
        .filter(|n| exam.items.contains_key(n.as_str()) && quiet(n))
    {
        add(
            "EX011",
            "regression.items".into(),
            format!("{n:?} is a quiet item: it runs at night, never per slice"),
        );
    }
    names_items(exam, &exam.nightly.items, "nightly.items", &mut add);
    for class in section.classes.keys().filter(|c| !exam.classes.contains_key(*c)) {
        add(
            "EX013",
            format!("classes.{class}"),
            format!("caster.toml gives {specialist} the class {class:?}, and the exam has no [classes.{class}]"),
        );
    }
    out
}

/// What the lint trusts, from the config: the instrument globs, the protected globs, the measured specialist's
/// `owns`, and the paths other specialists hand to it.
struct Trust {
    instruments: Vec<String>,
    protected: Vec<String>,
    owns: Vec<String>,
    handed: Vec<String>,
    specialist: String,
}

impl Trust {
    fn of(cfg: &ProjectConfig, specialist: &str, section: &SpecialistSection) -> Self {
        let clean = |v: &mut dyn Iterator<Item = &String>| -> Vec<String> {
            v.map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect()
        };
        let handed = cfg
            .specialists
            .iter()
            .filter(|(id, _)| id.as_str() != specialist)
            .flat_map(|(_, s)| &s.produces)
            .filter(|p| p.to.iter().any(|t| t.trim() == specialist))
            .map(|p| &p.path);
        Self {
            instruments: clean(&mut cfg.proof.instrument_paths.iter()),
            protected: clean(&mut protected_paths(cfg).iter()),
            owns: clean(&mut section.owns.iter()),
            handed: clean(&mut handed.into_iter()),
            specialist: specialist.to_string(),
        }
    }

    /// Whether the file `p` lies inside the measured specialist's `owns`, or may: an `owns` glob the merge's matcher
    /// matches it with, one that overlaps it in `CFG030`'s algebra (a trailing `/` reads as `/**` there), or one that
    /// does not compile.
    fn owned(&self, p: &str) -> bool {
        matches(&self.owns, p)
            || self
                .owns
                .iter()
                .any(|o| globset::Glob::new(o).is_err() || paths_overlap(o, p))
    }
}

/// Whether one of `globs` matches the file `p` as the merge's protection and `CharterScope` match a path: `*` stays
/// in one directory, `**` crosses them, a leading `./` is dropped, case is ignored. A glob that does not compile
/// matches nothing.
fn matches(globs: &[String], p: &str) -> bool {
    globs.iter().any(|g| {
        globset::GlobBuilder::new(g.trim().trim_start_matches("./"))
            .literal_separator(true)
            .case_insensitive(true)
            .build()
            .is_ok_and(|g| g.compile_matcher().is_match(p))
    })
}

/// Whether every path the `uses` glob `p` matches lies under one of `globs`. A `p` with no `*` and no braces is one
/// file, matched as [`matches`] does. Otherwise it is decided on `CFG033`'s glob algebra, case ignored, with only the
/// globs that algebra decides exactly for a `p` of literals, `*`, `**` and braces (which EX004 holds `p` to): none
/// with a `?`, a class, a `\` or a trailing `/` (which the merge's matcher reads otherwise).
fn covers(globs: &[String], p: &str) -> bool {
    if !p.contains(['*', '{']) {
        return matches(globs, p);
    }
    let exact: Vec<String> = globs
        .iter()
        .map(|g| g.trim().trim_start_matches("./").to_lowercase())
        .filter(|g| !g.is_empty() && !g.contains(['?', '[', ']', '\\']) && !g.ends_with('/'))
        .collect();
    !exact.is_empty() && path_inside(&exact, &p.to_lowercase())
}

/// `EX002`: `<specialist>.<name>`, `name` of `[a-z0-9][a-z0-9_-]*`. Items are named across exams (receipts, a
/// brief's `proof:` lines, an Allow's `--loosen <item>.<field>=<value>`), so the prefix keeps two exams apart and the
/// one dot keeps the field apart.
fn item_name(name: &str, specialist: &str, add: &mut dyn FnMut(&'static str, String, String)) {
    let ok = name
        .strip_prefix(specialist)
        .and_then(|r| r.strip_prefix('.'))
        .is_some_and(|r| {
            r.as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && r.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
        });
    if !ok {
        add(
            "EX002",
            format!("items.{name:?}"),
            format!("an item is named {specialist}.<name>, the name of a-z, 0-9, _ and - (no dot)"),
        );
    }
}

/// Why `p` is not one plain repository file path as `EX004` reads one (relative, `/`-separated, no `.` or `..`
/// part, no `\`, `:` or `~`, no part ending in a dot or a space, no Windows device, no glob character), or `Ok`.
/// The proof runner holds every path it hands an instrument to it.
pub fn plain_path(p: &str) -> Result<(), String> {
    spelled_plainly(p, false)
}

/// `EX004`: why `p` is not spelled as one plain repository path (a glob when `glob`), or `Ok`.
fn spelled_plainly(p: &str, glob: bool) -> Result<(), String> {
    const DEVICES: [&str; 7] = ["con", "prn", "aux", "nul", "conin$", "conout$", "clock$"];
    if p.trim().is_empty() {
        return Err("an entry is empty".into());
    }
    let bad = |why: &str| Err(format!("{p:?} {why}"));
    if p.trim() != p {
        return bad("has spaces around it");
    }
    if p.starts_with('/') {
        return bad("is absolute: a path is relative to the repository");
    }
    if p.contains('\\') {
        return bad("has a `\\`: write `/`");
    }
    if p.contains(':') {
        return bad("has a `:` (a drive or a stream)");
    }
    if p.contains('~') {
        return bad("has a `~` (a Windows short name reads as another file)");
    }
    if p.chars().any(char::is_control) {
        return bad("has a control character");
    }
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return bad("has an empty, `.` or `..` segment");
        }
        if seg.ends_with(['.', ' ']) {
            return bad("has a component ending in a dot or a space, which Windows drops");
        }
        // Windows reads the stem without its trailing spaces and dots (`con .py` is `con`), and `COM¹` to `COM³`
        // are devices too.
        let stem = seg
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches([' ', '.'])
            .to_lowercase();
        let numbered = ["com", "lpt"].iter().any(|d| {
            stem.strip_prefix(d).is_some_and(|n| {
                let mut c = n.chars();
                c.next()
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
                    && c.next().is_none()
            })
        });
        if DEVICES.contains(&stem.as_str()) || numbered {
            return bad("names a Windows device");
        }
    }
    if glob {
        if p.starts_with('!') {
            return bad("is a negation: list what is included");
        }
        if globset::GlobBuilder::new(p).literal_separator(true).build().is_err() {
            return bad("is not a valid glob");
        }
    } else if p.contains(['*', '?', '[', ']', '{', '}', '!']) {
        return bad("is a glob: name one file");
    }
    Ok(())
}

/// `EX004`-`EX006` on an item's `instrument` and `uses`.
fn instrument(
    item: &ExamItem,
    key: &dyn Fn(&str) -> String,
    trust: &Trust,
    add: &mut dyn FnMut(&'static str, String, String),
) {
    let outside = |what: &str| {
        if trust.instruments.is_empty() {
            format!("{what} is under no [proof] instrument_paths glob (caster.toml lists none)")
        } else {
            format!("{what} is not under [proof] instrument_paths")
        }
    };
    let p = item.instrument.as_str();
    if p.trim().is_empty() {
        add("EX005", key("instrument"), "an item runs an instrument".into());
    } else if let Err(e) = spelled_plainly(p, false) {
        add("EX004", key("instrument"), e);
    } else {
        if runner_of(p).is_none() {
            add(
                "EX005",
                key("instrument"),
                format!(
                    "{p:?} has no extension the runner starts ({})",
                    INSTRUMENT_EXTENSIONS.join(", ")
                ),
            );
        }
        if !matches(&trust.instruments, p) {
            add("EX006", key("instrument"), outside(&format!("{p:?}")));
        }
    }
    for (i, g) in item.uses.iter().enumerate() {
        let k = format!("{}[{i}]", key("uses"));
        match spelled_plainly(g, true) {
            Err(e) => add("EX004", k, e),
            Ok(()) if g.contains(['?', '[', ']']) => add(
                "EX004",
                k,
                format!("{g:?}: a tool chain glob holds only literals, `*`, `**` and `{{a,b}}`"),
            ),
            Ok(()) if !covers(&trust.instruments, g) => add("EX006", k, outside(&format!("{g:?}"))),
            Ok(()) => {}
        }
    }
}

/// `EX004`, `EX007`: a file the item reads (an input, a `threshold_from` path) is one file, outside the measured
/// specialist's `owns`, and either protected or handed to it by another specialist's `produces`.
fn trusted_file(p: &str, k: &str, trust: &Trust, add: &mut dyn FnMut(&'static str, String, String)) {
    if let Err(e) = spelled_plainly(p, false) {
        add("EX004", k.to_string(), e);
    } else if trust.owned(p) {
        add(
            "EX007",
            k.to_string(),
            format!(
                "{p:?} is inside the owns of {}: the specialist could write what judges it",
                trust.specialist
            ),
        );
    } else if !matches(&trust.protected, p) && !matches(&trust.handed, p) {
        add(
            "EX007",
            k.to_string(),
            format!(
                "{p:?} is neither protected nor handed to {} by another specialist's produces",
                trust.specialist
            ),
        );
    }
}

/// `EX007`-`EX009` on an item's `threshold` and `threshold_from`: one metric, named `[a-z][a-z0-9_]*`, either a
/// finite `value` with a `direction` or a band of finite `min <= max`; with `threshold_from`, a `direction` and no
/// value of its own (the file gives it). No threshold at all is legal: the item is not armed.
fn threshold(
    item: &ExamItem,
    key: &dyn Fn(&str) -> String,
    grammar: Option<&IdGrammar>,
    trust: &Trust,
    add: &mut dyn FnMut(&'static str, String, String),
) {
    let from = item.threshold_from.as_ref();
    if item.threshold.len() > 1 {
        add(
            "EX008",
            key("threshold"),
            "one metric per item: the instrument's result carries one value".into(),
        );
    }
    for (metric, t) in &item.threshold {
        let k = format!("{}.{metric}", key("threshold"));
        let named = metric.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && metric
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        if !named {
            add(
                "EX008",
                k.clone(),
                "a metric is named of a-z, 0-9 and _, from a letter".into(),
            );
        }
        if let Some(why) = bound_problem(t, from.is_some()) {
            add("EX008", k.clone(), why);
        }
        if let Some(n) = t.noise_floor.as_deref().filter(|n| !cites_receipt(n, grammar)) {
            add(
                "EX009",
                format!("{k}.noise_floor"),
                format!("{n:?} does not cite a receipt as <slice>@<sha8>"),
            );
        }
    }
    if let Some(f) = from {
        let k = key("threshold_from");
        if item.threshold.is_empty() {
            add(
                "EX008",
                k.clone(),
                "the file gives a value to the item's metric: add threshold = { <metric> = { direction = ... } }"
                    .into(),
            );
        }
        trusted_file(&f.path, &format!("{k}.path"), trust, add);
        let dotted = !f.key.is_empty()
            && f.key
                .split('.')
                .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'));
        if !dotted {
            add(
                "EX008",
                format!("{k}.key"),
                format!("{:?} is not a dotted key (a.b.c)", f.key),
            );
        }
    }
}

/// Why a metric's bound is not one the engine can compare, or `None`.
fn bound_problem(t: &ExamThreshold, from_file: bool) -> Option<String> {
    let band = t.min.is_some() || t.max.is_some();
    let valued = t.value.is_some() || t.direction.is_some();
    let finite = [t.value, t.min, t.max].iter().flatten().all(|v| v.is_finite());
    if !finite {
        return Some("a bound is a finite number".into());
    }
    if band && valued {
        return Some("a value with a direction, or a band { min, max }, not both".into());
    }
    if band {
        if from_file {
            return Some("threshold_from gives one value: the metric takes a direction, not a band".into());
        }
        return match (t.min, t.max) {
            (Some(lo), Some(hi)) if lo <= hi => None,
            (Some(_), Some(_)) => Some("the band's min is above its max".into()),
            _ => Some("a band gives both min and max".into()),
        };
    }
    if t.direction.is_none() {
        return Some("a threshold needs a direction (lower_is_tighter or higher_is_tighter) or a band".into());
    }
    match (t.value.is_some(), from_file) {
        (true, true) => Some("threshold_from gives the value: the metric holds none of its own".into()),
        (false, false) => Some("a direction needs a value".into()),
        _ => None,
    }
}

/// Whether `n` is `<slice>@<sha8>`: a slice ID of the project's grammar (any ID when the grammar does not compile)
/// and eight lower-case hex digits. The receipt it names, and its variation, are the ratchet's to check.
fn cites_receipt(n: &str, grammar: Option<&IdGrammar>) -> bool {
    let Some((slice, sha)) = n.split_once('@') else {
        return false;
    };
    let sha_ok = sha.len() == 8 && sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    let slice_ok = !slice.is_empty()
        && !slice.contains(char::is_whitespace)
        && (slice == REMEASURE || grammar.is_none_or(|g| g.is_id(slice)));
    sha_ok && slice_ok
}

/// The noise floors `new` cites that `old` does not (docs/design/specialists.md §7.6): `(item, metric, citation)` for
/// each citation new to its item's metric (an unchanged one was checked when it merged). The merge's ratchet and
/// `lane commit` check each against the ledger's receipts with [`noise_floor_problem`].
pub fn new_noise_floors(old: &Exam, new: &Exam) -> Vec<(String, String, String)> {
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

/// Why the noise floor `cited` (`<slice>@<sha8>`) of `item` does not count against `receipts`, the `proof.ran`
/// receipts that count (`caster_io::receipts`): it must name the receipts of one lane head of that slice (the commit
/// its proof step measured, never a base or merge commit), one of which measured a variation of the item
/// ([`varies`]). Never loosened: the merge's ratchet refuses it (R-PROOF-01), and `lane commit` before it.
pub fn noise_floor_problem(cited: &str, item: &str, receipts: &[Receipt]) -> Option<String> {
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

/// `EX010`, `EX012` on an item's `from`: an item of the exam, not itself, and no cycle.
fn from(
    exam: &Exam,
    name: &str,
    item: &ExamItem,
    key: &dyn Fn(&str) -> String,
    add: &mut dyn FnMut(&'static str, String, String),
) {
    let f = item.from.trim();
    if f.is_empty() {
        return;
    }
    if !exam.items.contains_key(f) {
        add("EX010", key("from"), format!("{f:?} is no item of this exam"));
        return;
    }
    let mut seen = BTreeSet::from([name]);
    let mut at = f;
    loop {
        if !seen.insert(at) {
            add(
                "EX012",
                key("from"),
                format!("following from from {name:?} comes back to {at:?}: an item never analyzes its own artifacts"),
            );
            return;
        }
        match exam.items.get(at).map(|i| i.from.trim()) {
            Some(next) if !next.is_empty() && exam.items.contains_key(next) => at = next,
            _ => return,
        }
    }
}

/// `EX010`: each entry of `list` names an item of the exam.
fn names_items(exam: &Exam, list: &[String], k: &str, add: &mut dyn FnMut(&'static str, String, String)) {
    for n in list.iter().filter(|n| !exam.items.contains_key(n.as_str())) {
        add("EX010", k.to_string(), format!("{n:?} is no item of this exam"));
    }
}

// ───────────────────────────── item selection

/// The one placeholder a value from outside the exam fills (`caster_formats::exam::SETTABLE`): a brief's `proof:`
/// line or `[regression] args` gives `{scene}` its value.
pub const SCENE: &str = "scene";

/// A brief's `proof:` line as plain data, `proof: <item> [<key>=<value>]...` (docs/design/specialists.md §7.3 step
/// 3): an item to run, and the values of its settable placeholders by key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProofLine {
    pub item: String,
    pub values: BTreeMap<String, String>,
}

/// Why a run is selected.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Reason {
    /// A required item of this class of its exam, whose `paths` in `caster.toml` the diff touches.
    Class(String),
    /// A required item of the plan entry's class, which is a lower bound: it runs whatever the diff touches.
    Planned(String),
    /// The diff touches its `affected_by` (undeclared: its specialist's `owns` and the Head's), whoever owns it.
    Affected,
    /// A brief's `proof:` line asks for it.
    Brief,
    /// A selected judge reads its artifacts through `from` (this judge, by name), so it runs first.
    Feeds(String),
    /// The plan entry rebaselines it (docs/design/specialists.md §6.5): it runs whatever the diff touches, and every
    /// run of the item is in report mode ([`Selection::report`]).
    Rebaseline,
    /// A quiet item of the night job ([`select_nightly`], specialists §8): `[nightly]` lists it, or its lease is
    /// quiet.
    Nightly,
    /// The environment's re-measure ([`remeasure_runs`], specialists §6.5) captures a golden of the item again, or
    /// measures the noise floor one of its thresholds cites.
    Remeasure,
}

/// One run the selection gives: an item and the value of each settable placeholder of its `args`. A receipt's run
/// (`caster_contracts::proof::ReceiptItem`) covers it when it names the same item and arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SelectedRun {
    /// The item, `<specialist>.<name>`. A class may require a name its exam does not define (`EX010`): the run is
    /// still listed, and it can only end `missing`.
    pub item: String,
    /// The specialist whose exam names it.
    pub specialist: String,
    /// The value of each settable placeholder its `args` take (`scene`); empty when it takes none, or when it takes
    /// `{scene}` and has no scenes (it is not armed).
    pub args: BTreeMap<String, String>,
    /// Why it runs, sorted, at least one.
    pub reasons: Vec<Reason>,
    /// The slice prepares this run's specialist ([`preparing`]: a step `S<n>` of its charter track an owner act
    /// opened), its exam at the integration head leaves the item unarmed ([`armed`]), and neither a brief line nor
    /// the plan entry's `rebaseline` names it (docs/design/specialists.md §6.2): the run ends `not_armed` and counts
    /// toward nothing, neither the label nor a finding nor a block. An armed item, another specialist's item and
    /// every run of any other slice are always judged.
    pub preparation: bool,
}

impl SelectedRun {
    /// Whether this run makes its receipt a proof of the touched paths (`passed`, not `claimed`): it is selected
    /// because the diff touches a class's paths or the item's `affected_by`, and it is no run of the slice's own
    /// preparation, which ends `not_armed` and proves nothing ([`SelectedRun::preparation`]).
    pub fn covers(&self) -> bool {
        !self.preparation
            && self
                .reasons
                .iter()
                .any(|w| matches!(w, Reason::Class(_) | Reason::Affected))
    }
}

/// A brief's `proof:` line no exam at the integration head accepts, and why. The engine records it as a run that
/// ended `missing`, so a check the brief asked for is never dropped silently (BR011 refuses it at brief lint).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RefusedLine {
    pub line: ProofLine,
    pub why: String,
}

/// What a slice's proof step runs ([`select`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Selection {
    /// Every run, one per item and arguments, sorted by item, then by arguments.
    pub runs: Vec<SelectedRun>,
    /// The `proof:` lines it could not honour, in the brief's order.
    pub refused: Vec<RefusedLine>,
}

impl Selection {
    /// Whether nothing is selected: then the slice has no proof step and needs no receipt.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty() && self.refused.is_empty()
    }

    /// The items in report mode: each item a run is selected for because the plan entry rebaselines it
    /// ([`Reason::Rebaseline`]). Every run of such an item, whatever else selected it, counts toward no label.
    pub fn report(&self) -> BTreeSet<String> {
        self.runs
            .iter()
            .filter(|r| r.reasons.contains(&Reason::Rebaseline))
            .map(|r| r.item.clone())
            .collect()
    }
}

/// The runs of a slice's proof step (docs/design/specialists.md §7.3 step 3, §5.3), pure: from the integration
/// head's exams (`exams`, by specialist ID: those that parse there) and trusted config (`cfg`), every path the
/// slice's diff touches (both sides of a rename), the plan entry's class (`""` for none) and `rebaseline` items, and
/// the brief's `proof:` lines. R-SPEC-03 measures a receipt against it, so the engine (to run) and the merge (to
/// check that a receipt covers it) both call it with the same integration-head inputs.
///
/// - The required items of every exam class whose `paths` (the specialist's class in `caster.toml`) the diff
///   touches, and of every exam class named as the planner's class, whatever the diff touches: the planner's class
///   is a lower bound, never a replacement.
/// - Each item the plan entry rebaselines (specialists §6.5), whatever the diff touches, with its first scene, when
///   the exam of the specialist its name gives is there (an item it does not define is still listed, to end
///   `missing`) and the item is not quiet: its runs are in report mode ([`Selection::report`]).
/// - Every item whose `affected_by` the diff touches, whoever owns it, with its exam's `[regression] args`: one run
///   for each of its scenes they list. An item with no `affected_by` is affected by its specialist's `owns` and the
///   Head's (by any path, when `caster.toml` has no such specialist).
/// - Each `proof:` line, with its values; a line naming no item of an exam, a quiet item, a key other than
///   [`SCENE`], or a scene the item does not accept is refused ([`Selection::refused`]).
/// - The item each selected judge reads through `from`, and so on down the chain, so the artifacts it reads exist.
/// - Never a quiet item (`lease = "quiet"`, or in `[nightly]`): those run on the integration head at night.
///
/// An item that takes `{scene}` always runs with its first scene too; one with no scenes runs once with no value and
/// is not armed, so it fails. An item that takes no `{scene}` runs once, with no value. A path matches a glob as the
/// merge's charter scope matches one (`PathScope`: case ignored, the path read as Windows reads it); a glob ending in
/// `/` reads as `/**`, as an `owns` glob does, and a glob that does not compile matches every path, so a broken glob
/// runs more, never less.
///
/// `preparing` is the specialist whose own preparation the slice is ([`preparing`]), else `None`: each run of an item
/// of that specialist's exam that the exam leaves unarmed, which no brief line or rebaseline names, is marked
/// [`SelectedRun::preparation`]. It is still selected, so the receipt shows it `not_armed`; it fails nothing, and the
/// exemption ends item by item as the exam arms them (its exam slice merges).
pub fn select(
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    paths: &[String],
    class: &str,
    rebaseline: &[String],
    lines: &[ProofLine],
    preparing: Option<&str>,
) -> Selection {
    let mut runs = Runs::new();
    let planned = class.trim();
    let head_owns: &[String] = cfg.specialists.get(crate::owner::HEAD).map_or(&[], |s| &s.owns);
    for (specialist, exam) in exams {
        let section = cfg.specialists.get(specialist);
        let quiet = |name: &str| is_quiet(exam, name);
        for (name, c) in &exam.classes {
            let mut why = Vec::new();
            if section
                .and_then(|s| s.classes.get(name))
                .is_some_and(|k| touches(&k.paths, paths))
            {
                why.push(Reason::Class(name.clone()));
            }
            if !planned.is_empty() && name == planned {
                why.push(Reason::Planned(name.clone()));
            }
            for item in c.required.iter().filter(|i| !quiet(i)) {
                let args = exam.items.get(item).map(first_scene).unwrap_or_default();
                for w in &why {
                    runs.add(specialist, item, args.clone(), w.clone());
                }
            }
        }
        // `[regression] args` give every affected item its scenes; `[regression] items` does not narrow the affected
        // set (R-SPEC-03: every affected item), it names what a first exam over existing work measures (§6.2).
        let regression = exam.regression.args.get(SCENE).map_or(&[][..], Vec::as_slice);
        for (name, item) in exam.items.iter().filter(|(n, _)| !quiet(n)) {
            let affected = if item.affected_by.iter().any(|g| !g.trim().is_empty()) {
                touches(&item.affected_by, paths)
            } else {
                match section {
                    Some(s) => touches(&s.owns, paths) || touches(head_owns, paths),
                    // An exam of no configured specialist (`EX014`) has no `owns` to default to: any change moves it.
                    None => !paths.is_empty(),
                }
            };
            if !affected {
                continue;
            }
            runs.add(specialist, name, first_scene(item), Reason::Affected);
            if takes_scene(item) {
                for scene in regression.iter().filter(|s| item.scenes.contains(s)) {
                    runs.add(specialist, name, scene_arg(scene), Reason::Affected);
                }
            }
        }
    }
    for item in rebaseline.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
        let Some((specialist, exam)) = item
            .split_once('.')
            .and_then(|(s, _)| exams.get_key_value(s))
            .filter(|(_, e)| !is_quiet(e, item))
        else {
            continue;
        };
        let args = exam.items.get(item).map(first_scene).unwrap_or_default();
        runs.add(specialist, item, args, Reason::Rebaseline);
    }
    let mut refused = Vec::new();
    for line in lines {
        match brief_runs(exams, line) {
            Ok((specialist, all)) => {
                for args in all {
                    runs.add(&specialist, line.item.trim(), args, Reason::Brief);
                }
            }
            Err(why) => refused.push(RefusedLine {
                line: line.clone(),
                why,
            }),
        }
    }
    // The items selected judges read, down each `from` chain (`EX012` refuses a cycle; a seen set all the same).
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut todo: Vec<(String, String)> = runs.0.iter().map(|((i, _), (s, _))| (s.clone(), i.clone())).collect();
    while let Some((specialist, judge)) = todo.pop() {
        if !seen.insert(judge.clone()) {
            continue;
        }
        let Some(exam) = exams.get(&specialist) else {
            continue;
        };
        let from = exam.items.get(&judge).map(|i| i.from.trim()).unwrap_or_default();
        let Some(source) = exam.items.get(from).filter(|_| !is_quiet(exam, from)) else {
            continue;
        };
        runs.add(&specialist, from, first_scene(source), Reason::Feeds(judge.clone()));
        todo.push((specialist, from.to_string()));
    }
    let preparing = preparing.map(str::trim).filter(|p| !p.is_empty());
    Selection {
        runs: runs
            .0
            .into_iter()
            .map(|((item, args), (specialist, reasons))| {
                let preparation = preparing == Some(specialist.as_str())
                    && !reasons.contains(&Reason::Brief)
                    && !reasons.contains(&Reason::Rebaseline)
                    && exams
                        .get(&specialist)
                        .and_then(|e| e.items.get(&item))
                        .is_some_and(|i| !armed(i));
                SelectedRun {
                    item,
                    specialist,
                    args,
                    reasons: reasons.into_iter().collect(),
                    preparation,
                }
            })
            .collect(),
        refused,
    }
}

/// Whether `item` can pass: it has arguments, a threshold, and scenes when its `args` take `{scene}` (specialists
/// §3.3: an item without one of them is legal and not armed). The rule of `caster_formats::exam::not_armed`, which
/// the proof runner and the brief lint read and this crate cannot call; a caster-engine test holds the two to one
/// answer.
pub fn armed(item: &ExamItem) -> bool {
    item.args.split_ascii_whitespace().next().is_some()
        && !item.threshold.is_empty()
        && !(takes_scene(item) && item.scenes.is_empty())
}

/// The specialist whose own preparation slice `slice` is (docs/design/specialists.md §6.2), for [`select`]: a step
/// `S<n>` of the charter track the specialist's `charter` names ([`crate::config::charter_exempt`], the shape the
/// directory exemption reads) that an owner act opened for it ([`crate::owner::charter_opened`] over `events`, the
/// ledger's owner acts and `charter.opened` records, as the hooks and `CHARTER_SCOPE` require). `None` for every
/// other slice: a trial `T<n>`, a control `C<n>`, the bare track, a slice of another track, a charter step no owner
/// act opened.
pub fn preparing<'a>(cfg: &'a ProjectConfig, slice: &str, events: &[LedgerLine]) -> Option<&'a str> {
    let (specialist, _) = crate::config::charter_exempt(cfg, slice)?;
    crate::owner::charter_opened(events, slice, specialist).then_some(specialist)
}

/// The runs of the night job (docs/design/specialists.md §8), pure: every quiet item (in `[nightly]`, or `lease =
/// "quiet"`) of each exam of `exams` (the usable exams at the integration head), with its first scene and each scene
/// of its exam's `[regression] args` it accepts, as an affected item runs; then the item each selected judge reads
/// through `from`, down each chain, quiet or not. A `[nightly]` name the exam does not define is listed, and can
/// only end `missing` (the exam lint refuses it, `EX010`). Empty when no exam names a quiet item.
pub fn select_nightly(exams: &BTreeMap<String, Exam>) -> Selection {
    let mut runs = Runs::new();
    for (specialist, exam) in exams {
        let regression = exam.regression.args.get(SCENE).map_or(&[][..], Vec::as_slice);
        let mut names: BTreeSet<&str> = exam.nightly.items.iter().map(|n| n.trim()).collect();
        names.extend(
            exam.items
                .iter()
                .filter(|(_, i)| i.lease == Some(ExamLease::Quiet))
                .map(|(n, _)| n.as_str()),
        );
        for name in names.into_iter().filter(|n| !n.is_empty()) {
            let Some(item) = exam.items.get(name) else {
                runs.add(specialist, name, BTreeMap::new(), Reason::Nightly);
                continue;
            };
            runs.add(specialist, name, first_scene(item), Reason::Nightly);
            if takes_scene(item) {
                for scene in regression.iter().filter(|s| item.scenes.contains(s)) {
                    runs.add(specialist, name, scene_arg(scene), Reason::Nightly);
                }
            }
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut todo: Vec<(String, String)> = runs.0.iter().map(|((i, _), (s, _))| (s.clone(), i.clone())).collect();
    while let Some((specialist, judge)) = todo.pop() {
        if !seen.insert(judge.clone()) {
            continue;
        }
        let Some(exam) = exams.get(&specialist) else {
            continue;
        };
        let from = exam.items.get(&judge).map(|i| i.from.trim()).unwrap_or_default();
        let Some(source) = exam.items.get(from) else {
            continue;
        };
        runs.add(&specialist, from, first_scene(source), Reason::Feeds(judge.clone()));
        todo.push((specialist, from.to_string()));
    }
    Selection {
        runs: runs
            .0
            .into_iter()
            .map(|((item, args), (specialist, reasons))| SelectedRun {
                item,
                specialist,
                args,
                reasons: reasons.into_iter().collect(),
                preparation: false,
            })
            .collect(),
        refused: Vec::new(),
    }
}

/// The runs a specialist's first exam over existing work measures (docs/design/specialists.md §6.2), for its debt:
/// each item `[regression] items` lists that is not quiet, with its first scene and each `[regression] args` scene it
/// accepts (`Reason::Affected`, as a slice touching its `affected_by` runs it), then the items those judges read
/// through `from`, down each chain (`Reason::Feeds`). An item the list names that the exam does not define is left
/// out: there is nothing to run.
pub fn regression_runs(exam: &Exam, specialist: &str) -> Selection {
    let mut runs = Runs::new();
    let regression = exam.regression.args.get(SCENE).map_or(&[][..], Vec::as_slice);
    for name in &exam.regression.items {
        let Some(item) = exam.items.get(name).filter(|_| !is_quiet(exam, name)) else {
            continue;
        };
        runs.add(specialist, name, first_scene(item), Reason::Affected);
        if takes_scene(item) {
            for scene in regression.iter().filter(|s| item.scenes.contains(s)) {
                runs.add(specialist, name, scene_arg(scene), Reason::Affected);
            }
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut todo: Vec<String> = runs.0.keys().map(|(i, _)| i.clone()).collect();
    while let Some(judge) = todo.pop() {
        if !seen.insert(judge.clone()) {
            continue;
        }
        let from = exam.items.get(&judge).map(|i| i.from.trim()).unwrap_or_default();
        let Some(source) = exam.items.get(from).filter(|_| !is_quiet(exam, from)) else {
            continue;
        };
        runs.add(specialist, from, first_scene(source), Reason::Feeds(judge.clone()));
        todo.push(from.to_string());
    }
    Selection {
        runs: runs
            .0
            .into_iter()
            .map(|((item, args), (specialist, reasons))| SelectedRun {
                item,
                specialist,
                args,
                reasons: reasons.into_iter().collect(),
                preparation: false,
            })
            .collect(),
        refused: Vec::new(),
    }
}

/// A run's identity: its item and its arguments.
type RunKey = (String, BTreeMap<String, String>);

/// The runs being selected, by item and arguments, each with its specialist and reasons.
struct Runs(BTreeMap<RunKey, (String, BTreeSet<Reason>)>);

impl Runs {
    fn new() -> Self {
        Self(BTreeMap::new())
    }

    fn add(&mut self, specialist: &str, item: &str, args: BTreeMap<String, String>, why: Reason) {
        self.0
            .entry((item.to_string(), args))
            .or_insert_with(|| (specialist.to_string(), BTreeSet::new()))
            .1
            .insert(why);
    }
}

/// Whether `name` is a quiet item of `exam`: `lease = "quiet"`, or listed in `[nightly]`.
fn is_quiet(exam: &Exam, name: &str) -> bool {
    exam.nightly.items.iter().any(|n| n.trim() == name)
        || exam.items.get(name).is_some_and(|i| i.lease == Some(ExamLease::Quiet))
}

/// Whether `item`'s `args` take `{scene}`. The parse refused an exam whose placeholders do not read, so the text
/// says it exactly.
fn takes_scene(item: &ExamItem) -> bool {
    item.args.contains("{scene}")
}

fn scene_arg(scene: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(SCENE.to_string(), scene.to_string())])
}

/// The arguments every selection of `item` runs with: its first scene when it takes `{scene}` and has one; none
/// otherwise.
fn first_scene(item: &ExamItem) -> BTreeMap<String, String> {
    match item.scenes.first() {
        Some(s) if takes_scene(item) => scene_arg(s),
        _ => BTreeMap::new(),
    }
}

/// The specialist and the runs of a `proof:` line (its first scene, and the scene it names), or why no exam at the
/// integration head accepts it.
fn brief_runs(
    exams: &BTreeMap<String, Exam>,
    line: &ProofLine,
) -> Result<(String, Vec<BTreeMap<String, String>>), String> {
    let name = line.item.trim();
    let found = name
        .split_once('.')
        .and_then(|(s, _)| exams.get_key_value(s))
        .and_then(|(s, exam)| exam.items.get(name).map(|i| (s, exam, i)));
    let Some((specialist, exam, item)) = found else {
        return Err(format!("{name:?} is no item of an exam at the integration head"));
    };
    if is_quiet(exam, name) {
        return Err(format!("{name:?} is a quiet item: it runs at night, never per slice"));
    }
    let mut runs = vec![first_scene(item)];
    for (key, value) in &line.values {
        if key != SCENE {
            return Err(format!("{key:?} takes no value: only {SCENE:?} does"));
        }
        if !takes_scene(item) {
            return Err(format!("{name:?} takes no {{scene}}"));
        }
        if !item.scenes.contains(value) {
            return Err(format!("{value:?} is not one of the scenes of {name:?}"));
        }
        runs.push(scene_arg(value));
    }
    Ok((specialist.clone(), runs))
}

/// Whether the diff's `paths` touch one of `globs` ([`select`]'s matching).
fn touches(globs: &[String], paths: &[String]) -> bool {
    touched(globs, paths).is_some()
}

/// The first of `paths` one of `globs` holds, as [`select`] matches them: a glob ending in `/` reads as `/**`, and one
/// that does not compile holds every path.
fn touched<'a>(globs: &[String], paths: &'a [String]) -> Option<&'a str> {
    let first = paths.first()?;
    globs.iter().map(|g| g.trim()).filter(|g| !g.is_empty()).find_map(|g| {
        let glob = match g.strip_suffix('/') {
            Some(dir) => format!("{dir}/**"),
            None => g.to_string(),
        };
        match PathScope::new(&[glob]) {
            Ok(scope) => paths.iter().find(|p| scope.holds(p)).map(String::as_str),
            Err(_) => Some(first.as_str()),
        }
    })
}

// ───────────────────────────── the merge's check of a receipt (R-SPEC-03)

/// One run as a refusal names it: its item, then each value it took (`<item> scene=<value>`).
pub fn run_text(item: &str, args: &BTreeMap<String, String>) -> String {
    let mut s = item.trim().to_string();
    for (k, v) in args {
        s.push_str(&format!(" {k}={v}"));
    }
    s
}

/// The items of `rebaseline` (a plan entry's, trimmed, each once, docs/design/specialists.md §6.5) of which `receipt`,
/// the receipt that stands, holds no run that ran (a result other than `missing`), so it kept no candidate golden for
/// the owner to accept: every one of them without a receipt. A quiet item, an item the exam at the integration head
/// no longer defines, or one of an exam that cannot be used runs in no slice's proof job. The merge's
/// `REBASELINE_PENDING` and `next` read this one rule; which runs a receipt holds is the engine's (the plan entry
/// says which items are in report mode, never the receipt's mark).
pub fn rebaseline_unrun(rebaseline: &[String], receipt: Option<&Receipt>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in rebaseline.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
        let ran = receipt.is_some_and(|r| {
            r.items
                .iter()
                .any(|run| run.item.trim() == item && run.result != ItemResult::Missing)
        });
        if !ran && !out.iter().any(|o| o == item) {
            out.push(item.to_string());
        }
    }
    out
}

/// The name of the environment's re-measure (docs/design/specialists.md §6.5): the slice part of its proof step, the
/// `id` of its receipt and of its evidence directory, and the slice part of a noise-floor citation of it
/// (`remeasure@<sha8>`, `<sha8>` the integration head it ran on). No slice's: a citation of it counts only with the
/// receipt of the engine's done re-measure step (a receipt that counts, `caster_io::receipts::Receipts`), accepted or
/// not: it names a measurement of the noise, which the owner's accept of the goldens does not change.
pub const REMEASURE: &str = "remeasure";

/// The items whose `env_changed` stands (docs/design/specialists.md §6.5): every baseline item of a specialist whose
/// goldens' recorded fingerprint, `records` (specialist to the SHA-256 of the fingerprint its `env.toml` at the
/// integration head holds), differs from `digest`, the step's. A specialist with no record has none: its baseline
/// items are judged as every item is. Never a metric, static or simulation item. The engine marks a run so, and the
/// merge lets one through only when this gives its item.
pub fn env_changed(
    exams: &BTreeMap<String, Exam>,
    records: &BTreeMap<String, String>,
    digest: &str,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for exam in exams.values() {
        out.extend(
            exam.items
                .iter()
                .filter(|(name, i)| env_changed_item(name, i, records, digest))
                .map(|(name, _)| name.clone()),
        );
    }
    out
}

/// Whether the item `name`, defined `def`, is one [`env_changed`] gives: a baseline item whose specialist (its name's
/// part before the `.`) records another fingerprint digest in `records` than `digest`.
pub fn env_changed_item(name: &str, def: &ExamItem, records: &BTreeMap<String, String>, digest: &str) -> bool {
    let Some((specialist, _)) = name.trim().split_once('.') else {
        return false;
    };
    def.tier == Some(ExamTier::Baseline)
        && records
            .get(specialist)
            .is_some_and(|recorded| !recorded.trim().is_empty() && !recorded.trim().eq_ignore_ascii_case(digest.trim()))
}

/// What the environment's re-measure of one specialist runs ([`remeasure_runs`], docs/design/specialists.md §6.5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Remeasure {
    /// The runs, each a run of the specialist's exam (`Reason::Remeasure`, or `Reason::Feeds` for a judge's source),
    /// in this order: an item may run twice with the same arguments (a noise floor needs two values).
    pub selection: Selection,
    /// Each golden directory captured again, `golden/<name>`, with the run (by index) whose artifacts replace it.
    pub goldens: Vec<(String, usize)>,
    /// Each noise floor measured again: the item, the threshold's metric, the citation it holds, and its two runs.
    pub floors: Vec<RemeasureFloor>,
    /// Each golden directory not captured again, `golden/<name>`, and why.
    pub skipped: Vec<(String, String)>,
}

/// A noise floor the re-measure measures again ([`Remeasure::floors`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RemeasureFloor {
    pub item: String,
    pub metric: String,
    /// The citation the exam holds, `<slice>@<sha8>`.
    pub cited: String,
    /// The two runs of the item (by index), with the same arguments.
    pub runs: [usize; 2],
}

/// The runs of the environment's re-measure of `specialist` (docs/design/specialists.md §6.5), pure, from its exam
/// and the names of the golden directories the integration head holds under its `proof/golden/` (`dirs`):
///
/// - each directory `<item>` or `<item>@<scene>` whose item the exam defines: one run of it, with that scene when the
///   item takes `{scene}` and lists it, else its first scene; a directory naming no item, or a scene the item does
///   not take, is skipped with why (its golden stays as it is);
/// - each threshold of the exam's items that cites a noise floor: two runs of its item with its first scene, the
///   golden's run counting as one;
/// - the source each judge among them reads through `from`, down the chain, once each, with its first scene.
pub fn remeasure_runs(exam: &Exam, specialist: &str, dirs: &[String]) -> Remeasure {
    let mut out = Remeasure::default();
    let mut runs: Vec<SelectedRun> = Vec::new();
    let push = |runs: &mut Vec<SelectedRun>, item: &str, args: BTreeMap<String, String>, why: Reason| {
        runs.push(SelectedRun {
            item: item.to_string(),
            specialist: specialist.to_string(),
            args,
            reasons: vec![why],
            preparation: false,
        });
        runs.len() - 1
    };
    for dir in dirs {
        let name = dir.trim();
        let (item, scene) = match name.split_once('@') {
            Some((item, scene)) => (item, Some(scene)),
            None => (name, None),
        };
        let at = format!("golden/{name}");
        let Some(def) = exam.items.get(item) else {
            out.skipped
                .push((at, format!("{item} is no item of {specialist}'s exam")));
            continue;
        };
        let args = match scene {
            None => first_scene(def),
            Some(s) if takes_scene(def) && def.scenes.iter().any(|x| x == s) => scene_arg(s),
            Some(s) => {
                out.skipped.push((at, format!("{item} does not take the scene {s}")));
                continue;
            }
        };
        let i = match runs.iter().position(|r| r.item == item && r.args == args) {
            Some(i) => i,
            None => push(&mut runs, item, args, Reason::Remeasure),
        };
        out.goldens.push((at, i));
    }
    for (name, def) in &exam.items {
        for (metric, t) in &def.threshold {
            let Some(cited) = t.noise_floor.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
                continue;
            };
            let args = first_scene(def);
            let mut two: Vec<usize> = runs
                .iter()
                .enumerate()
                .filter(|(_, r)| &r.item == name && r.args == args)
                .map(|(i, _)| i)
                .take(2)
                .collect();
            while two.len() < 2 {
                two.push(push(&mut runs, name, args.clone(), Reason::Remeasure));
            }
            out.floors.push(RemeasureFloor {
                item: name.clone(),
                metric: metric.clone(),
                cited: cited.to_string(),
                runs: [two[0], two[1]],
            });
        }
    }
    // Each judge's sources, down `from`, once each: one new run per item at most, so the walk ends.
    let mut i = 0;
    while i < runs.len() {
        let judge = runs[i].item.clone();
        if let Some(source) = exam
            .items
            .get(&judge)
            .map(|d| d.from.trim().to_string())
            .filter(|f| !f.is_empty() && f != &judge)
            && let Some(sdef) = exam.items.get(&source)
        {
            let args = first_scene(sdef);
            if !runs.iter().any(|r| r.item == source && r.args == args) {
                push(&mut runs, &source, args, Reason::Feeds(judge));
            }
        }
        i += 1;
    }
    out.selection.runs = runs;
    out
}

/// What the receipt `r` lacks to pass `selection` (docs/design/specialists.md §7.1, §7.5, R-SPEC-03), each in words;
/// empty when it passes. A passing receipt holds every selected run (its item and arguments) ended `pass`, and no run
/// of its own ended otherwise: the selection is the merge's own, never the receipt's list, so a receipt that ran
/// fewer runs does not pass. Its label is `passed`, or `claimed` only when no run is selected for a class's paths or
/// an item's `affected_by` (the planner's class and the brief's lines alone: no exam covers the touched paths), as the
/// engine labels it; `claimed` never stands in where an exam covers the touched paths, and `failed` never passes. A
/// brief's `proof:` line no exam accepts ([`Selection::refused`]) never passes: the brief is fixed, not the proof.
///
/// A run of the slice's own preparation ([`SelectedRun::preparation`], the merge's selection deciding, never the
/// receipt's mark) must be in the receipt, and may end `not_armed`; it covers nothing ([`SelectedRun::covers`]), so a
/// receipt whose other runs leave the touched paths uncovered passes `claimed`, as the engine labels it.
pub fn shortfall(selection: &Selection, r: &Receipt) -> Vec<String> {
    shortfall_env(selection, r, &BTreeSet::new())
}

/// [`shortfall`] with the environment's hole (§6.5): a run of an item `env` holds ([`env_changed`], the merge's own
/// reading of the integration head) that ended `env_changed` neither passes nor counts as missing, and a receipt
/// labelled `claimed` stands when every run that counts passed but such runs, at least one. Any other run that ended
/// `env_changed` is a run that did not pass.
pub fn shortfall_env(selection: &Selection, r: &Receipt, env: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let excused = |run: &ReceiptItem| run.result == ItemResult::EnvChanged && env.contains(run.item.trim());
    let passes = |run: &ReceiptItem| run.result == ItemResult::Pass || excused(run);
    let refused = |item: &str| selection.refused.iter().any(|l| l.line.item.trim() == item);
    for l in &selection.refused {
        out.push(format!(
            "the brief's line `proof: {}` cannot run ({}); the brief is fixed on the integration branch",
            run_text(&l.line.item, &l.line.values),
            l.why
        ));
    }
    let same = |run: &ReceiptItem, s: &SelectedRun| run.item.trim() == s.item && run.args == s.args;
    for s in &selection.runs {
        let text = run_text(&s.item, &s.args);
        let mine: Vec<&ReceiptItem> = r.items.iter().filter(|run| same(run, s)).collect();
        let ended = |run: &&&ReceiptItem| !passes(run) && !(run.result == ItemResult::NotArmed && s.preparation);
        match mine.iter().find(ended) {
            _ if mine.is_empty() => out.push(format!("{text} did not run")),
            Some(run) => out.push(format!("{text} ended {}", run.result.as_str())),
            None => {}
        }
    }
    for run in r.items.iter().filter(|run| !passes(run)) {
        let item = run.item.trim();
        if refused(item) || selection.runs.iter().any(|s| same(run, s)) {
            continue;
        }
        out.push(format!("{} ended {}", run_text(item, &run.args), run.result.as_str()));
    }
    let covered = selection.runs.iter().any(SelectedRun::covers);
    // Only the environment's hole kept it from passing: every run that counts passed but those.
    let held = r.items.iter().any(|run| !run.report && excused(run))
        && r.items
            .iter()
            .filter(|run| !run.report && !run.preparation)
            .all(|run| run.result == ItemResult::Pass || excused(run));
    match r.label {
        ReceiptLabel::Passed => {}
        ReceiptLabel::Claimed if !covered || held => {}
        ReceiptLabel::Claimed => out.insert(
            0,
            "the receipt is labelled claimed, but an exam covers the touched paths".to_string(),
        ),
        _ if out.is_empty() => out.push(format!("the receipt is labelled {}", r.label.as_str())),
        _ => {}
    }
    out
}

/// The paths and globs an item's measurement depends on at the integration head, under `cfg` and `exams`: its
/// `affected_by` (undeclared: its specialist's `owns` and the Head's, any path for an exam of no configured
/// specialist, as [`select`] reads it), its own exam file and debt (`debt.toml`, §6.2), for a baseline item its
/// goldens' environment (`env.toml`, §6.5), its `instrument`, `uses`, `inputs` and `threshold_from` file, and
/// `caster.toml`. `None` when no exam at the integration head defines it.
fn depends(cfg: &ProjectConfig, exams: &BTreeMap<String, Exam>, name: &str) -> Option<Vec<String>> {
    let (specialist, _) = name.split_once('.')?;
    let item = exams.get(specialist)?.items.get(name)?;
    let mut out: Vec<String> = item
        .affected_by
        .iter()
        .filter(|g| !g.trim().is_empty())
        .cloned()
        .collect();
    if out.is_empty() {
        match cfg.specialists.get(specialist) {
            Some(s) => {
                out.extend(s.owns.iter().cloned());
                out.extend(
                    cfg.specialists
                        .get(crate::owner::HEAD)
                        .map_or(&[][..], |h| &h.owns)
                        .iter()
                        .cloned(),
                );
            }
            None => out.push("**".into()),
        }
    }
    out.push(format!("specialists/{specialist}/proof/exam.toml"));
    // A regression run that failed within the debt passed as debt (§6.2): a debt shrunk since no longer covers it.
    out.push(format!("specialists/{specialist}/proof/debt.toml"));
    // A baseline run judged against the goldens' environment (§6.5): an accepted re-measure closes its hole.
    if item.tier == Some(ExamTier::Baseline) {
        out.push(format!("specialists/{specialist}/proof/env.toml"));
    }
    out.push(item.instrument.clone());
    out.extend(item.uses.iter().cloned());
    out.extend(item.inputs.iter().cloned());
    out.extend(item.threshold_from.iter().map(|f| f.path.clone()));
    out.push(crate::config::PROJECT_FILE.to_string());
    Some(out)
}

/// Why the receipt `r`, measured on an older integration head, no longer stands for `selection` at the current one
/// (docs/design/specialists.md §7.5, `PROOF_STALE`), each in words; empty when it still stands. `moved` are the paths
/// the integration branch changed since the receipt's head. It is stale when a change since touches what one of its
/// runs depends on ([`depends`]: the cut's `affected_by`, and the exam, instrument, hand-off files and config the run
/// was read with), when an item it ran is in no exam at the current head, and when the selection now holds a run it
/// did not run (the brief or the plan changed since). A run a refused `proof:` line asked for is
/// [`shortfall`]'s. Only a proof job re-runs then: no lane commit, no new review.
pub fn stale(
    r: &Receipt,
    selection: &Selection,
    cfg: &ProjectConfig,
    exams: &BTreeMap<String, Exam>,
    moved: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let refused = |item: &str| selection.refused.iter().any(|l| l.line.item.trim() == item);
    for run in &r.items {
        let item = run.item.trim();
        if refused(item) || !seen.insert(item) {
            continue;
        }
        match depends(cfg, exams, item) {
            None => out.push(format!("{item} is in no exam at the integration head")),
            Some(globs) => {
                if let Some(p) = touched(&globs, moved) {
                    out.push(format!("{item} depends on {p}, which the integration branch changed"));
                }
            }
        }
    }
    for s in &selection.runs {
        if !r
            .items
            .iter()
            .any(|run| run.item.trim() == s.item && run.args == s.args)
        {
            out.push(format!(
                "{} is selected now and did not run",
                run_text(&s.item, &s.args)
            ));
        }
    }
    out
}

// ───────────────────────────── an exam at the integration head that cannot be used (EXAM_INVALID)

/// An exam at the integration head that cannot be used (docs/design/specialists.md §7.5, `EXAM_INVALID`): no exam to
/// its readers (not a regular file, too large, not parsing), or one that parses with lint findings ([`lint`]) against
/// the config committed there. An owner's commit puts one there, of the exam or of `caster.toml` (an `owns` that now
/// covers an item's `inputs`): no merge linted it against that config.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Unusable {
    /// Its parse, when it parses.
    pub exam: Option<Exam>,
    /// Why it cannot be used: why it is no exam, or each lint finding.
    pub problems: Vec<String>,
}

/// The exams of `read` that cannot be used under `cfg`, the config committed at the integration head, by specialist.
/// `read` is each specialist's exam there as the readers find it (`caster_state::proof::exams_read_at`, the merge's
/// `exams_read_at`): parsed, or why it is no exam. A parsed exam the lint finds nothing in is usable, and left out.
pub fn unusable(read: &BTreeMap<String, Result<Exam, String>>, cfg: &ProjectConfig) -> BTreeMap<String, Unusable> {
    let mut out = BTreeMap::new();
    for (specialist, r) in read {
        let u = match r {
            Err(why) => Unusable {
                exam: None,
                problems: vec![why.clone()],
            },
            Ok(exam) => {
                let found = lint(exam, cfg, specialist);
                if found.is_empty() {
                    continue;
                }
                Unusable {
                    exam: Some(exam.clone()),
                    problems: found.iter().map(ToString::to_string).collect(),
                }
            }
        };
        out.insert(specialist.clone(), u);
    }
    out
}

impl Unusable {
    /// What of a slice's work this exam, `specialist`'s at the integration head, guards, in words (the first found);
    /// `None` when it guards none of it. Fail closed but narrow: the work its front and its items would take part in
    /// through [`select`], read without trusting the exam's quiet marks, and nothing else:
    ///
    /// - a path of the slice's diff (`paths`) in one of the specialist's class paths in `cfg` (the integration head's
    ///   config), whether the exam has that class or not;
    /// - a path in an item's `affected_by`, an item that declares none affected by the specialist's `owns` and the
    ///   Head's (by any path when `cfg` has no such specialist), as [`select`] reads it; an exam that does not parse
    ///   by that default;
    /// - the plan entry's class (`class`) being one of the specialist's classes, in `cfg` or in the exam;
    /// - a brief's `proof:` line (`lines`) naming an item of the specialist.
    ///
    /// Paths match as [`select`] matches them.
    pub fn guards(
        &self,
        cfg: &ProjectConfig,
        specialist: &str,
        paths: &[String],
        class: &str,
        lines: &[ProofLine],
    ) -> Option<String> {
        let section = cfg.specialists.get(specialist);
        if let Some(s) = section {
            for (name, c) in &s.classes {
                if let Some(p) = touched(&c.paths, paths) {
                    return Some(format!("{p} is in the paths of {specialist}'s class {name}"));
                }
            }
        }
        let default = || -> Option<String> {
            match section {
                Some(s) => {
                    let head_owns: &[String] = cfg.specialists.get(crate::owner::HEAD).map_or(&[], |h| &h.owns);
                    touched(&s.owns, paths)
                        .or_else(|| touched(head_owns, paths))
                        .map(|p| format!("{p} is in {specialist}'s owns or the Head's, the default affected_by"))
                }
                None => paths.first().map(|p| {
                    format!("{p} changes, and {specialist} is no specialist of caster.toml: any change moves its items")
                }),
            }
        };
        match &self.exam {
            None => {
                if let Some(why) = default() {
                    return Some(why);
                }
            }
            Some(exam) => {
                for (name, item) in &exam.items {
                    let why = if item.affected_by.iter().any(|g| !g.trim().is_empty()) {
                        touched(&item.affected_by, paths).map(|p| format!("{p} is in the affected_by of {name}"))
                    } else {
                        default()
                    };
                    if why.is_some() {
                        return why;
                    }
                }
            }
        }
        let planned = class.trim();
        let theirs = section.is_some_and(|s| s.classes.contains_key(planned))
            || self.exam.as_ref().is_some_and(|e| e.classes.contains_key(planned));
        if !planned.is_empty() && theirs {
            return Some(format!("its plan entry's class {planned} is {specialist}'s"));
        }
        lines
            .iter()
            .map(|l| l.item.trim())
            .find(|item| item.split_once('.').is_some_and(|(s, _)| s == specialist))
            .map(|item| format!("its brief asks for {item}"))
    }
}

// ───────────────────────────── the kill table's trigger (§7.6)

/// The specialist directory whose kill table a change to `path` calls for (docs/design/specialists.md §7.6, lock 5 of
/// §7.7), as `path` spells it: `specialists/<dir>/proof/` then `exam.toml`, `rubric.toml`, `mutants.toml`, or a file
/// under `golden/` or `known-bad/`, each part read as Windows reads it ([`crate::config::windows_reading`]) and case
/// ignored. `None` for any other path. The engine's proof view (`next` and the proof step) and the merge's `RATCHET`
/// read a slice's diff through this one function, so a table the merge waits for is one the engine runs.
pub fn kill_table_dir(path: &str) -> Option<String> {
    let read = crate::config::windows_reading(path.trim().trim_start_matches("./").replace('\\', "/").as_str());
    let parts: Vec<&str> = read.split('/').collect();
    let [top, dir, proof, rest @ ..] = parts.as_slice() else {
        return None;
    };
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if !is(top, "specialists") || !is(proof, "proof") || dir.is_empty() {
        return None;
    }
    let hit = match rest {
        [file] => ["exam.toml", "rubric.toml", "mutants.toml"].iter().any(|f| is(file, f)),
        [first, more @ ..] if !more.is_empty() => is(first, "golden") || is(first, "known-bad"),
        _ => false,
    };
    hit.then(|| (*dir).to_string())
}

/// The paths of `paths` under the `[proof] instrument_paths` of `cfg`, matched as the merge's charter scope matches
/// them ([`PathScope`]). A slice that changes them together with exam data gets no kill table before the owner's
/// Allow can bind the new instruments (SP17.b): the merge refuses it `RATCHET`. A glob that does not compile counts
/// every path (fail closed).
pub fn instrument_changes(cfg: &ProjectConfig, paths: &[String]) -> Vec<String> {
    let globs: Vec<&str> = cfg
        .proof
        .instrument_paths
        .iter()
        .map(|g| g.trim())
        .filter(|g| !g.is_empty() && !g.starts_with("@ops/"))
        .collect();
    if globs.is_empty() {
        return Vec::new();
    }
    let scope = PathScope::new(&globs).ok();
    paths
        .iter()
        .filter(|p| scope.as_ref().is_none_or(|s| s.holds(p)))
        .cloned()
        .collect()
}

// ───────────────────────────── the engine's judgement

/// Whether a run's `value` meets its item's threshold (docs/design/specialists.md §7.3 step 7): the engine's
/// judgement, never the instrument's. `from_file` is the bound `threshold_from` names, read at the integration head
/// by the caller ([`threshold_value`]), `None` when the item has none. Returns the verdict and the comparison in words
/// (`palette_de 3.5, at most 2`); `Err` why the value cannot be judged: no threshold, more than one metric, a band
/// without both ends or with `threshold_from`, no direction, or a bound that is missing or not finite.
pub fn meets(item: &ExamItem, value: f64, from_file: Option<f64>) -> Result<(bool, String), String> {
    let (metric, _) = one_metric(item)?;
    if !value.is_finite() {
        return Err(format!("{metric} is not a finite number"));
    }
    let (metric, b) = bound(item, from_file)?;
    Ok((b.holds(value), format!("{metric} {value}, {}", b.words())))
}

/// An item's pass condition in words (`palette_de at most 2`, `score within 0 to 1`): the bound [`meets`] judges a
/// value by, for the owner's reads (`caster proof show`). `from_file` and the errors are [`meets`]'s.
pub fn threshold_words(item: &ExamItem, from_file: Option<f64>) -> Result<String, String> {
    let (metric, b) = bound(item, from_file)?;
    Ok(format!("{metric} {}", b.words()))
}

/// Whether a failing value `now` is no worse than the value `was` a debt over existing work records for the same run
/// (docs/design/specialists.md §6.2), under the bound [`meets`] judges by: for a band, no farther outside it; for a
/// bound with a direction, not farther in the failing direction. A value that is not finite, or a bound that does not
/// read, is worse. `from_file` is [`meets`]'s.
pub fn no_worse(item: &ExamItem, now: f64, was: f64, from_file: Option<f64>) -> bool {
    if !now.is_finite() || !was.is_finite() {
        return false;
    }
    match bound(item, from_file) {
        Ok((_, Bound::Within(min, max))) => {
            let off = |x: f64| (min - x).max(x - max).max(0.0);
            off(now) <= off(was)
        }
        Ok((_, Bound::AtMost(_))) => now <= was,
        Ok((_, Bound::AtLeast(_))) => now >= was,
        Err(_) => false,
    }
}

/// Whether run `i` of `selection` is a regression run (docs/design/specialists.md §6.2), which a debt over existing
/// work may excuse: selected only because the diff touches its item's `affected_by` (`Reason::Affected`), or to feed
/// judges every selected run of which is a regression run itself (`Reason::Feeds`). A run a class, a plan entry or a
/// brief line selects, a run feeding such a judge, and a run with no reason are absolute.
pub fn is_regression(selection: &Selection, i: usize) -> bool {
    fn go(sel: &Selection, i: usize, depth: usize) -> bool {
        let Some(run) = sel.runs.get(i) else {
            return false;
        };
        if run.reasons.is_empty() || depth > sel.runs.len() {
            return false;
        }
        run.reasons.iter().all(|why| match why {
            Reason::Affected => true,
            Reason::Feeds(judge) => {
                let judges: Vec<usize> = (0..sel.runs.len()).filter(|j| &sel.runs[*j].item == judge).collect();
                !judges.is_empty() && judges.into_iter().all(|j| go(sel, j, depth + 1))
            }
            _ => false,
        })
    }
    go(selection, i, 0)
}

/// The bound of an item's one metric ([`bound`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Bound {
    /// A band, both ends inclusive.
    Within(f64, f64),
    AtMost(f64),
    AtLeast(f64),
}

impl Bound {
    fn holds(self, v: f64) -> bool {
        match self {
            Self::Within(min, max) => (min..=max).contains(&v),
            Self::AtMost(b) => v <= b,
            Self::AtLeast(b) => v >= b,
        }
    }

    fn words(self) -> String {
        match self {
            Self::Within(min, max) => format!("within {min} to {max}"),
            Self::AtMost(b) => format!("at most {b}"),
            Self::AtLeast(b) => format!("at least {b}"),
        }
    }
}

/// The one metric of an item's threshold: `Err` when it has none or more than one.
fn one_metric(item: &ExamItem) -> Result<(&str, &ExamThreshold), String> {
    let mut metrics = item.threshold.iter();
    let (Some((metric, t)), None) = (metrics.next(), metrics.next()) else {
        return Err(if item.threshold.is_empty() {
            "it has no threshold".into()
        } else {
            "its threshold names more than one metric".into()
        });
    };
    Ok((metric.as_str(), t))
}

/// The metric of an item's threshold and its bound ([`meets`]'s rules): `Err` why it does not read.
fn bound(item: &ExamItem, from_file: Option<f64>) -> Result<(&str, Bound), String> {
    let (metric, t) = one_metric(item)?;
    if t.min.is_some() || t.max.is_some() {
        let (Some(min), Some(max)) = (t.min, t.max) else {
            return Err(format!("the band of {metric} lacks an end"));
        };
        if item.threshold_from.is_some() || !min.is_finite() || !max.is_finite() || min > max {
            return Err(format!("the band of {metric} does not read"));
        }
        return Ok((metric, Bound::Within(min, max)));
    }
    let bound = match (&item.threshold_from, from_file) {
        (Some(_), Some(b)) => b,
        (Some(f), None) => return Err(format!("its threshold_from {}#{} gave no number", f.path, f.key)),
        (None, _) => t
            .value
            .ok_or_else(|| format!("the threshold of {metric} has no value"))?,
    };
    if !bound.is_finite() {
        return Err(format!("the threshold of {metric} is not a finite number"));
    }
    match t.direction {
        Some(ThresholdDirection::LowerIsTighter) => Ok((metric, Bound::AtMost(bound))),
        Some(ThresholdDirection::HigherIsTighter) => Ok((metric, Bound::AtLeast(bound))),
        _ => Err(format!("the threshold of {metric} has no direction")),
    }
}

/// The number at the dotted `key` of a hand-off file's `text` (`threshold_from`, docs/design/specialists.md §3.3): a
/// `.toml` file read as TOML, a `.json` file as JSON, by `path`'s extension; an integer or a finite float. `Err` why
/// not: another extension, a file that does not parse, a key that names nothing, or a value that is no number.
pub fn threshold_value(path: &str, text: &str, key: &str) -> Result<f64, String> {
    let lower = path.to_ascii_lowercase();
    let root: serde_json::Value = if lower.ends_with(".toml") {
        let v: toml::Value = toml::from_str(text).map_err(|_| format!("{path} does not parse as TOML"))?;
        serde_json::to_value(v).map_err(|_| format!("{path} does not read as data"))?
    } else if lower.ends_with(".json") {
        serde_json::from_str(text).map_err(|_| format!("{path} does not parse as JSON"))?
    } else {
        return Err(format!("{path} is neither a .toml nor a .json file"));
    };
    let mut at = &root;
    for part in key.split('.') {
        at = at.get(part).ok_or_else(|| format!("{path} has no key {key}"))?;
    }
    at.as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{key} in {path} is not a finite number"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::{ProducedPath, SpecialistClass};

    /// The Head (which hands `src/core/limits.toml` to `alpha`, and `src/core/other.toml` to itself) and `alpha`
    /// (owns `src/alpha/**`, class `core`), with the instruments under `tools/proof/**`.
    fn cfg() -> ProjectConfig {
        let mut head = SpecialistSection::default();
        head.slices = vec!["H*".into()];
        head.charter = "HQ0".into();
        head.owns = vec!["src/core/**".into()];
        let mut handed = ProducedPath::default();
        handed.path = "src/core/limits.toml".into();
        handed.to = vec!["alpha".into()];
        let mut elsewhere = ProducedPath::default();
        elsewhere.path = "src/core/other.toml".into();
        elsewhere.to = vec!["head".into()];
        head.produces = vec![handed, elsewhere];
        let mut alpha = SpecialistSection::default();
        alpha.slices = vec!["ALP*".into()];
        alpha.charter = "ALP0".into();
        alpha.owns = vec!["src/alpha/**".into()];
        let mut core = SpecialistClass::default();
        core.paths = vec!["src/alpha/core/**".into()];
        alpha.classes.insert("core".into(), core);
        let mut c = ProjectConfig::default();
        c.specialists.insert("head".into(), head);
        c.specialists.insert("alpha".into(), alpha);
        c.proof.instrument_paths = vec!["tools/proof/**".into()];
        c
    }

    const GOOD: &str = r#"
[items."alpha.capture"]
kind        = "producer"
tier        = "baseline"
label       = "the capture equals the reference"
instrument  = "tools/proof/capture.py"
uses        = ["tools/proof/capture.py", "tools/proof/lib/**"]
args        = "--scene {scene} --out {out}"
scenes      = ["one"]
lease       = "display"
affected_by = ["src/alpha/**"]
threshold   = { mean_max = { value = 0.06, direction = "lower_is_tighter", noise_floor = "ALP0-S3@3f2a91c0" } }

[items."alpha.measure"]
kind        = "judge"
tier        = "metric"
instrument  = "tools/proof/measure.py"
from        = "alpha.capture"
inputs      = ["specialists/alpha/proof/data/levels.toml"]
args        = "--in {from}/frame.png --levels {input:0}"
threshold   = { delta = { min = 0.5, max = 2.0 } }

[items."alpha.soak"]
kind        = "producer"
tier        = "simulation"
instrument  = "tools/proof/soak.ps1"
lease       = "quiet"

[classes.core]
required     = ["alpha.capture", "alpha.measure"]
fail_to_pass = ["alpha.measure"]

[regression]
items = ["alpha.capture"]
args  = { scene = ["one"] }

[nightly]
items = ["alpha.soak"]
"#;

    fn exam(text: &str) -> Exam {
        toml::from_str(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    /// The findings of `text` for `alpha` under [`cfg`], as `(id, key)`.
    fn found(text: &str) -> Vec<(&'static str, String)> {
        lint(&exam(text), &cfg(), "alpha")
            .into_iter()
            .map(|f| (f.id, f.key))
            .collect()
    }

    /// `GOOD` with the first line of item `item` that starts with `from` replaced by `to` ("" drops it).
    fn with(item: &str, from: &str, to: &str) -> String {
        let start = GOOD.find(&format!("[items.\"{item}\"]")).expect("the item");
        let at = start
            + GOOD[start..]
                .find(&format!("\n{from}"))
                .unwrap_or_else(|| panic!("{from} in {item}"))
            + 1;
        let end = at + GOOD[at..].find('\n').expect("a line");
        format!("{}{to}{}", &GOOD[..at], &GOOD[end..])
    }

    /// Exactly one finding, `id` at `key`.
    fn one(text: &str, id: &str, key: &str) {
        assert_eq!(found(text), [(id, key.to_string())], "{text}");
    }

    fn ids(f: &[ExamFinding]) -> Vec<(&str, &str)> {
        f.iter().map(|f| (f.id, f.key.as_str())).collect()
    }

    #[test]
    fn exam_lint_keeps_unarmed_item_legal() {
        assert_eq!(found(GOOD), [], "the full exam is clean");
        // No threshold, no scenes, no label, no affected_by, a judge with no args: incomplete, legal, not armed.
        let skeleton = r#"
[items."alpha.capture"]
kind       = "producer"
tier       = "baseline"
instrument = "tools/proof/capture.py"
args       = "--scene {scene} --out {out}"
scenes     = []
threshold  = {}

[items."alpha.golden"]
kind       = "judge"
tier       = "metric"
instrument = "tools/proof/compare.py"
from       = "alpha.capture"

[classes.core]
required = ["alpha.capture", "alpha.golden"]
"#;
        assert_eq!(found(skeleton), []);
        // An empty exam of a specialist with no class, and of the Head; the Head's own items.
        let mut c = cfg();
        c.specialists.get_mut("alpha").expect("alpha").classes.clear();
        assert_eq!(lint(&Exam::default(), &c, "alpha"), []);
        assert_eq!(lint(&Exam::default(), &cfg(), "head"), []);
        let head =
            exam("[items.\"head.check\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"tools/proof/c.exe\"\n");
        assert_eq!(lint(&head, &cfg(), "head"), []);
        // An exam of no configured specialist says so.
        let f = lint(&Exam::default(), &cfg(), "beta");
        assert_eq!(ids(&f), [("EX014", "specialist")]);
        assert!(f[0].to_string().starts_with("EX014 specialist: "), "{}", f[0]);
    }

    #[test]
    fn exam_lint_refuses_severity_on_item() {
        for v in ["\"should\"", "\"must\"", "2"] {
            let text = with("alpha.capture", "label", &format!("severity = {v}"));
            one(&text, "EX001", r#"items."alpha.capture".severity"#);
        }
        // A missing kind or tier, and a name outside the specialist's.
        one(
            &with("alpha.capture", "kind", ""),
            "EX003",
            r#"items."alpha.capture".kind"#,
        );
        one(
            &with("alpha.measure", "tier", ""),
            "EX003",
            r#"items."alpha.measure".tier"#,
        );
        for bad in [
            "head.x",
            "alpha",
            "alpha.",
            "alpha.a.b",
            "alpha.X",
            "alpha.-x",
            "alphax.y",
            "beta.alpha.x",
        ] {
            let text = format!(
                "{GOOD}\n[items.\"{bad}\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"tools/proof/x.py\"\n"
            );
            one(&text, "EX002", &format!("items.{bad:?}"));
        }
    }

    #[test]
    fn exam_lint_refuses_instrument_outside_instrument_paths() {
        let key = r#"items."alpha.capture".instrument"#;
        let instrument = |p: &str| with("alpha.capture", "instrument", &format!("instrument = {p:?}"));
        for p in ["src/alpha/capture.py", "tools/capture.py", "capture.py"] {
            one(&instrument(p), "EX006", key);
        }
        // Case is the merge's: TOOLS/Proof is under tools/proof/** (and protected as such).
        assert_eq!(found(&instrument("TOOLS/Proof/c.py")), []);
        let uses = |list: &str| with("alpha.capture", "uses", &format!("uses = {list}"));
        let uses_1 = r#"items."alpha.capture".uses[1]"#;
        one(&uses("[\"tools/proof/capture.py\", \"tools/**\"]"), "EX006", uses_1);
        one(&uses("[\"tools/proof/capture.py\", \"src/alpha/**\"]"), "EX006", uses_1);
        // A spelling that could name another file is refused before any match: a `..` walking out of the
        // instrument paths, a backslash, a drive, a stream, a short name, a trailing dot or space, a device, a glob.
        for p in [
            "tools/proof/../../src/alpha/x.py",
            "./tools/proof/x.py",
            "/tools/proof/x.py",
            "tools\\proof\\x.py",
            "C:/tools/proof/x.py",
            "tools/proof/x.py::$DATA",
            "tools/PROOF~1/x.py",
            "tools/proof./x.py",
            "tools/proof/x.py ",
            "tools/proof//x.py",
            "tools/proof/con.py",
            "tools/proof/lpt1.py",
            "tools/proof/con .py",
            "tools/proof/COM¹.py",
            "tools/proof/conout$.py",
            "tools/proof/*.py",
        ] {
            one(&instrument(p), "EX004", key);
        }
        let uses_0 = r#"items."alpha.capture".uses[0]"#;
        for list in [
            "[\"tools/proof/../../src/**\"]",
            "[\"!tools/proof/x\"]",
            "[\"tools/proof/[\"]",
            "[\"\"]",
        ] {
            one(&uses(list), "EX004", uses_0);
        }
        // A trailing `/`, as an owns glob may have, reads as `/**`; two do not.
        let affected = |list: &str| with("alpha.capture", "affected_by", &format!("affected_by = {list}"));
        assert_eq!(found(&affected("[\"src/alpha/\"]")), []);
        one(
            &affected("[\"src/alpha//\"]"),
            "EX004",
            r#"items."alpha.capture".affected_by[0]"#,
        );
        one(
            &with("alpha.capture", "affected_by", "affected_by = [\"src/alpha/../**\"]"),
            "EX004",
            r#"items."alpha.capture".affected_by[0]"#,
        );
        // A tool chain glob holds no `?` or class, which the glob algebra would read generously.
        for list in ["[\"tools/proof/lib/?.py\"]", "[\"tools/proof/[ab].py\"]"] {
            one(&uses(list), "EX004", uses_0);
        }
        // The instrument paths read as the merge reads them: a trailing `/` protects nothing there, so it holds
        // nothing here; a glob the algebra cannot decide exactly covers files only, never a tool chain glob.
        let mut c = cfg();
        c.proof.instrument_paths = vec!["tools/proof/".into()];
        let f = lint(&exam(GOOD), &c, "alpha");
        let outside: Vec<&str> = f.iter().filter(|f| f.id == "EX006").map(|f| f.key.as_str()).collect();
        assert_eq!(
            outside,
            [
                r#"items."alpha.capture".instrument"#,
                r#"items."alpha.capture".uses[0]"#,
                r#"items."alpha.capture".uses[1]"#,
                r#"items."alpha.measure".instrument"#,
                r#"items."alpha.soak".instrument"#,
            ],
            "{f:?}"
        );
        assert_eq!(f.len(), outside.len(), "{f:?}");
        c.proof.instrument_paths = vec!["tools/pro?f/**".into()];
        assert_eq!(
            ids(&lint(&exam(GOOD), &c, "alpha")),
            [("EX006", r#"items."alpha.capture".uses[1]"#)]
        );
        // No instrument paths in the config: every instrument and tool chain glob is outside, and the message says
        // why.
        let mut c = cfg();
        c.proof.instrument_paths.clear();
        let f = lint(&exam(GOOD), &c, "alpha");
        assert!(f.iter().all(|f| f.id == "EX006"), "{f:?}");
        assert_eq!(f.len(), 5, "{f:?}");
        assert!(f[0].message.contains("caster.toml lists none"), "{}", f[0]);
    }

    #[test]
    fn exam_lint_refuses_unknown_instrument_extension() {
        let key = r#"items."alpha.capture".instrument"#;
        for p in [
            "tools/proof/capture",
            "tools/proof/capture.cmd",
            "tools/proof/capture.bat",
            "tools/proof/capture.PY",
            "tools/proof/capture.js",
            "tools/proof/.py",
            "tools/proof/capture.py.txt",
        ] {
            one(
                &with("alpha.capture", "instrument", &format!("instrument = {p:?}")),
                "EX005",
                key,
            );
        }
        one(&with("alpha.capture", "instrument", ""), "EX005", key);
        assert_eq!(runner_of("tools/proof/a.py"), Some(Runner::Python));
        assert_eq!(runner_of("tools/proof/a.ps1"), Some(Runner::PowerShell));
        assert_eq!(runner_of("tools/proof/a.sh"), Some(Runner::Shell));
        assert_eq!(runner_of("tools/proof/a.b.exe"), Some(Runner::Exe));
        assert_eq!(runner_of("tools/proof.py/a"), None);
    }

    #[test]
    fn exam_lint_refuses_threshold_without_direction() {
        let line = |t: &str| with("alpha.capture", "threshold", &format!("threshold = {{ {t} }}"));
        let key = r#"items."alpha.capture".threshold.mean_max"#;
        for t in [
            "mean_max = { value = 0.06 }",
            "mean_max = { direction = \"lower_is_tighter\" }",
            "mean_max = { value = 0.06, direction = \"lower_is_tighter\", max = 1.0 }",
            "mean_max = { min = 0.1 }",
            "mean_max = { min = 2.0, max = 1.0 }",
            "mean_max = { value = inf, direction = \"lower_is_tighter\" }",
            "mean_max = { value = nan, direction = \"higher_is_tighter\" }",
            "mean_max = { min = -inf, max = 1.0 }",
            "mean_max = {}",
        ] {
            one(&line(t), "EX008", key);
        }
        assert_eq!(found(&line("mean_max = { min = 1.0, max = 1.0 }")), []);
        assert_eq!(
            found(&line("mean_max = { value = 0, direction = \"higher_is_tighter\" }")),
            []
        );
        one(
            &line("a_max = { value = 1.0, direction = \"lower_is_tighter\" }, b_max = { min = 0.0, max = 1.0 }"),
            "EX008",
            r#"items."alpha.capture".threshold"#,
        );
        one(
            &line("Mean = { value = 1.0, direction = \"lower_is_tighter\" }"),
            "EX008",
            r#"items."alpha.capture".threshold.Mean"#,
        );
        // A noise floor cites a receipt: `<slice>@<sha8>`.
        for n in [
            "",
            "ALP0-S3",
            "ALP0-S3@3f2a91c",
            "ALP0-S3@3F2A91C0",
            "ALP0-S3@3f2a91c0aa",
            "@3f2a91c0",
            "no id@3f2a91c0",
        ] {
            let t = format!("mean_max = {{ value = 1.0, direction = \"lower_is_tighter\", noise_floor = {n:?} }}");
            one(&line(&t), "EX009", &format!("{key}.noise_floor"));
        }
        // threshold_from gives the value: the metric holds a direction and no value, and the file is trusted.
        let from = |t: &str, path: &str, k: &str| {
            line(t).replacen(
                "lease       = \"display\"",
                &format!("lease = \"display\"\nthreshold_from = {{ path = {path:?}, key = {k:?} }}"),
                1,
            )
        };
        let dir = "mean_max = { direction = \"lower_is_tighter\" }";
        assert_eq!(found(&from(dir, "src/core/limits.toml", "alpha.mean")), []);
        assert_eq!(
            found(&from(dir, "specialists/alpha/proof/data/limits.json", "mean")),
            []
        );
        let tf = r#"items."alpha.capture".threshold_from"#;
        let valued = "mean_max = { value = 1.0, direction = \"lower_is_tighter\" }";
        one(&from(valued, "src/core/limits.toml", "a"), "EX008", key);
        one(
            &from("mean_max = { min = 0.0, max = 1.0 }", "src/core/limits.toml", "a"),
            "EX008",
            key,
        );
        one(
            &from(dir, "src/core/limits.toml", "a..b"),
            "EX008",
            &format!("{tf}.key"),
        );
        one(&from(dir, "src/alpha/limits.toml", "a"), "EX007", &format!("{tf}.path"));
        one(&from(dir, "src/core/other.toml", "a"), "EX007", &format!("{tf}.path"));
        let no_metric = with(
            "alpha.capture",
            "threshold",
            "threshold_from = { path = \"src/core/limits.toml\", key = \"a\" }",
        );
        one(&no_metric, "EX008", tf);
    }

    #[test]
    fn exam_lint_refuses_quiet_item_in_required() {
        let required = GOOD.replace(
            "required     = [\"alpha.capture\", \"alpha.measure\"]",
            "required     = [\"alpha.capture\", \"alpha.measure\", \"alpha.soak\"]",
        );
        one(&required, "EX011", "classes.core.required");
        // Quiet by [nightly] alone, or by its lease alone.
        one(
            &required.replace("lease       = \"quiet\"", ""),
            "EX011",
            "classes.core.required",
        );
        let regression = GOOD.replace(
            "items = [\"alpha.capture\"]",
            "items = [\"alpha.capture\", \"alpha.soak\"]",
        );
        one(&regression, "EX011", "regression.items");
        one(
            &GOOD.replace("items = [\"alpha.soak\"]", "items = []"),
            "EX011",
            r#"items."alpha.soak".lease"#,
        );
        // Membership names items of the exam, and fail_to_pass is inside required.
        let ftp = |list: &str| GOOD.replace("fail_to_pass = [\"alpha.measure\"]", &format!("fail_to_pass = {list}"));
        let narrower = GOOD.replace(
            "required     = [\"alpha.capture\", \"alpha.measure\"]",
            "required     = [\"alpha.capture\"]",
        );
        one(&narrower, "EX010", "classes.core.fail_to_pass");
        let f = found(&ftp("[\"alpha.other\"]"));
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(
            f.iter()
                .all(|(id, k)| *id == "EX010" && k == "classes.core.fail_to_pass"),
            "{f:?}"
        );
        one(
            &GOOD.replace("items = [\"alpha.soak\"]", "items = [\"alpha.soak\", \"alpha.bench\"]"),
            "EX010",
            "nightly.items",
        );
        one(
            &GOOD.replace("items = [\"alpha.capture\"]", "items = [\"alpha.captur\"]"),
            "EX010",
            "regression.items",
        );
        // `from` names another item of the exam, and no chain comes back.
        let from_key = r#"items."alpha.measure".from"#;
        one(
            &with("alpha.measure", "from", "from = \"alpha.captur\""),
            "EX010",
            from_key,
        );
        one(
            &with("alpha.measure", "from", "from = \"alpha.measure\""),
            "EX012",
            from_key,
        );
        let cycle = with("alpha.capture", "label", "from = \"alpha.measure\"");
        assert_eq!(
            found(&cycle),
            [
                ("EX012", r#"items."alpha.capture".from"#.to_string()),
                ("EX012", from_key.to_string())
            ]
        );
    }

    #[test]
    fn exam_lint_refuses_config_class_without_exam_class() {
        let mut c = cfg();
        c.specialists
            .get_mut("alpha")
            .expect("alpha")
            .classes
            .insert("vfx".into(), SpecialistClass::default());
        assert_eq!(ids(&lint(&exam(GOOD), &c, "alpha")), [("EX013", "classes.vfx")]);
        // A typo of the class name is caught this way; an exam class the config no longer has is not refused.
        one(
            &GOOD.replace("[classes.core]", "[classes.cor]"),
            "EX013",
            "classes.core",
        );
        let extra = format!("{GOOD}\n[classes.retired]\nrequired = [\"alpha.capture\"]\n");
        assert_eq!(found(&extra), []);
    }

    #[test]
    fn exam_lint_accepts_input_handed_off_by_producer() {
        let input = |p: &str| with("alpha.measure", "inputs", &format!("inputs = [{p:?}]"));
        let key = r#"items."alpha.measure".inputs[0]"#;
        // Handed to alpha by the Head's produces, though not protected; or protected, outside alpha's owns.
        assert_eq!(found(&input("src/core/limits.toml")), []);
        assert_eq!(found(&input("SRC/Core/Limits.toml")), []);
        assert_eq!(found(&input("specialists/alpha/proof/data/levels.toml")), []);
        assert_eq!(found(&input("caster.toml")), []);
        // Produced for someone else, or not produced at all, and not protected.
        one(&input("src/core/other.toml"), "EX007", key);
        one(&input("src/core/config.toml"), "EX007", key);
        one(&input("docs/data.toml"), "EX007", key);
        // Inside alpha's own owns, in any case: refused, protected or handed off or not.
        one(&input("src/alpha/data/levels.toml"), "EX007", key);
        one(&input("Src/ALPHA/data.toml"), "EX007", key);
        let mut c = cfg();
        c.guard.protected_paths.push("src/alpha/data/**".into());
        c.specialists.get_mut("head").expect("head").produces[0].path = "src/alpha/shared.toml".into();
        for p in ["src/alpha/data/x.toml", "src/alpha/shared.toml"] {
            assert_eq!(ids(&lint(&exam(&input(p)), &c, "alpha")), [("EX007", key)], "{p}");
        }
        // An owns glob with a class the overlap algebra cannot decide still holds the files the merge would match.
        let mut c = cfg();
        c.specialists.get_mut("alpha").expect("alpha").owns = vec!["src/[a]lpha/**".into(), "src/beta/".into()];
        c.guard.protected_paths.push("src/**".into());
        for p in ["src/alpha/x.toml", "SRC/Alpha/x.toml", "src/beta/x.toml"] {
            assert_eq!(ids(&lint(&exam(&input(p)), &c, "alpha")), [("EX007", key)], "{p}");
        }
        // An input is one file, spelled plainly.
        one(&input("specialists/alpha/proof/data/*.toml"), "EX004", key);
        one(
            &input("specialists/alpha/proof/../../../src/alpha/x.toml"),
            "EX004",
            key,
        );
    }

    // ───────────────────────────── item selection

    /// `alpha`'s exam for the selection: a producer with three scenes on alpha's paths, a judge of it with no
    /// `affected_by`, a judge on the Head's stats, and two quiet items; class `core` requires the first two.
    const SEL: &str = r#"
[items."alpha.capture"]
kind        = "producer"
tier        = "baseline"
instrument  = "tools/proof/capture.py"
args        = "--scene {scene} --out {out}"
scenes      = ["one", "two", "three"]
affected_by = ["src/alpha/**"]
threshold   = { mean_max = { value = 0.06, direction = "lower_is_tighter" } }

[items."alpha.measure"]
kind        = "judge"
tier        = "metric"
instrument  = "tools/proof/measure.py"
from        = "alpha.capture"
args        = "--in {from}/frame.png"
threshold   = { delta = { min = 0.5, max = 2.0 } }

[items."alpha.stats"]
kind        = "judge"
tier        = "static"
instrument  = "tools/proof/stats.py"
args        = "--out {out}"
affected_by = ["src/core/stats/**"]
threshold   = { dps = { value = 100.0, direction = "higher_is_tighter" } }

[items."alpha.soak"]
kind        = "producer"
tier        = "simulation"
instrument  = "tools/proof/soak.ps1"
lease       = "quiet"

[items."alpha.bench"]
kind        = "producer"
tier        = "simulation"
instrument  = "tools/proof/bench.py"
affected_by = ["src/alpha/**"]

[classes.core]
required = ["alpha.capture", "alpha.measure"]

[regression]
items = ["alpha.capture"]
args  = { scene = ["two", "nine"] }

[nightly]
items = ["alpha.soak", "alpha.bench"]
"#;

    /// The Head's exam: one item with no `affected_by`.
    const HEAD_EXAM: &str = r#"
[items."head.check"]
kind       = "judge"
tier       = "static"
instrument = "tools/proof/check.exe"
args       = "--out {out}"
"#;

    fn exams() -> BTreeMap<String, Exam> {
        BTreeMap::from([("alpha".to_string(), exam(SEL)), ("head".to_string(), exam(HEAD_EXAM))])
    }

    fn sel_with(c: &ProjectConfig, ex: &BTreeMap<String, Exam>, paths: &[&str], class: &str) -> Selection {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        select(c, ex, &paths, class, &[], &[], None)
    }

    fn sel(paths: &[&str], class: &str) -> Selection {
        sel_with(&cfg(), &exams(), paths, class)
    }

    /// Each run as `(item, scene or "", reasons)`.
    fn runs(s: &Selection) -> Vec<(&str, &str, Vec<Reason>)> {
        s.runs
            .iter()
            .map(|r| {
                let scene = r.args.get(SCENE).map_or("", String::as_str);
                (r.item.as_str(), scene, r.reasons.clone())
            })
            .collect()
    }

    fn line(item: &str, values: &[(&str, &str)]) -> ProofLine {
        ProofLine {
            item: item.into(),
            values: values.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    #[test]
    fn affected_item_runs_for_foreign_owner() {
        // A change to the Head's paths runs alpha's item that declares them, as alpha's, and alpha's item that
        // declares nothing (the Head's owns are in its default), with the producer it reads; nothing of alpha's
        // class. The Head's own item runs by its default `affected_by`.
        let s = sel(&["src/core/stats/dps.rs"], "");
        assert_eq!(
            runs(&s),
            [
                ("alpha.capture", "one", vec![Reason::Feeds("alpha.measure".into())]),
                ("alpha.measure", "", vec![Reason::Affected]),
                ("alpha.stats", "", vec![Reason::Affected]),
                ("head.check", "", vec![Reason::Affected]),
            ]
        );
        let stats = &s.runs[2];
        assert_eq!(stats.specialist, "alpha");
        assert!(stats.args.is_empty() && s.refused.is_empty());
        // The path as Windows reads it, in any case: a trailing dot or a stream suffix changes nothing.
        for p in [
            "SRC/Core/Stats./dps.rs",
            "src/core/stats::$DATA/dps.rs",
            r"src\core\stats\dps.rs",
        ] {
            assert!(sel(&[p], "").runs.iter().any(|r| r.item == "alpha.stats"), "{p}");
        }
        // Outside every glob: nothing runs, and an empty diff runs nothing either.
        assert!(sel(&["docs/notes.md"], "").is_empty());
        assert!(sel(&[], "").is_empty());
        // A glob that does not compile runs its item for any diff, never none.
        let mut ex = exams();
        ex.get_mut("alpha")
            .expect("alpha")
            .items
            .get_mut("alpha.stats")
            .expect("stats")
            .affected_by = vec!["src/[core".into()];
        assert!(
            sel_with(&cfg(), &ex, &["docs/notes.md"], "")
                .runs
                .iter()
                .any(|r| r.item == "alpha.stats")
        );
    }

    #[test]
    fn planner_class_is_a_lower_bound_on_items() {
        let required = |why: Reason| {
            vec![
                (
                    "alpha.capture",
                    "one",
                    vec![why.clone(), Reason::Feeds("alpha.measure".into())],
                ),
                ("alpha.measure", "", vec![why]),
            ]
        };
        // The planner's class runs its required items whatever the diff touches.
        assert_eq!(
            runs(&sel(&["docs/notes.md"], "core")),
            required(Reason::Planned("core".into()))
        );
        // A class whose paths the diff touches runs whatever the planner's class says.
        let core = Reason::Class("core".into());
        let touched = sel(&["src/alpha/core/x.rs"], "other");
        for item in ["alpha.capture", "alpha.measure"] {
            let run = touched.runs.iter().find(|r| r.item == item).expect("selected");
            assert!(run.reasons.contains(&core), "{run:?}");
            assert!(!run.reasons.iter().any(|w| matches!(w, Reason::Planned(_))), "{run:?}");
        }
        // Both, when both hold (alpha's own paths move the item too).
        let both = sel(&["src/alpha/core/x.rs"], "core");
        let measure = both.runs.iter().find(|r| r.item == "alpha.measure").expect("measure");
        assert_eq!(
            measure.reasons,
            [core, Reason::Planned("core".into()), Reason::Affected]
        );
        // A class no exam has, or no exam at all, selects nothing: a project without exams has no proof step.
        assert!(sel(&["docs/notes.md"], "other").is_empty());
        assert!(sel_with(&cfg(), &BTreeMap::new(), &["src/alpha/core/x.rs"], "core").is_empty());
        // A class's required item the exam does not define is still listed, to end missing.
        let mut ex = exams();
        let class = ex
            .get_mut("alpha")
            .expect("alpha")
            .classes
            .get_mut("core")
            .expect("core");
        class.required.push("alpha.gone".into());
        let s = sel_with(&cfg(), &ex, &["docs/notes.md"], "core");
        assert!(s.runs.iter().any(|r| r.item == "alpha.gone" && r.args.is_empty()));
    }

    #[test]
    fn rebaseline_items_join_the_selection_in_report_mode() {
        let with = |paths: &[&str], items: &[&str]| {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            let items: Vec<String> = items.iter().map(|i| i.to_string()).collect();
            select(&cfg(), &exams(), &paths, "", &items, &[], None)
        };
        // A rebaselined item runs whatever the diff touches, with its first scene, and its judge's source with it.
        let s = with(&["docs/notes.md"], &["alpha.measure", " alpha.stats "]);
        assert_eq!(
            runs(&s),
            [
                ("alpha.capture", "one", vec![Reason::Feeds("alpha.measure".into())]),
                ("alpha.measure", "", vec![Reason::Rebaseline]),
                ("alpha.stats", "", vec![Reason::Rebaseline]),
            ]
        );
        assert_eq!(
            s.report().into_iter().collect::<Vec<_>>(),
            ["alpha.measure", "alpha.stats"],
            "the source a judge reads is no report item"
        );
        // Every run of a rebaselined item is in report mode, the regression scenes the diff selects included.
        let s = with(&["src/alpha/x.rs"], &["alpha.capture"]);
        let capture: Vec<(&str, Vec<Reason>)> = s
            .runs
            .iter()
            .filter(|r| r.item == "alpha.capture")
            .map(|r| (r.args.get(SCENE).map_or("", String::as_str), r.reasons.clone()))
            .collect();
        assert_eq!(
            capture,
            [
                (
                    "one",
                    vec![
                        Reason::Affected,
                        Reason::Feeds("alpha.measure".into()),
                        Reason::Rebaseline
                    ]
                ),
                ("two", vec![Reason::Affected]),
            ]
        );
        assert!(s.report().contains("alpha.capture"));
        // A quiet item, an item of no exam at the head and an empty name select nothing; one its exam does not
        // define is still listed, to end missing.
        assert!(with(&["docs/notes.md"], &["alpha.soak", "alpha.bench", "gamma.x", " "]).is_empty());
        let gone = with(&["docs/notes.md"], &["alpha.gone"]);
        assert_eq!(runs(&gone), [("alpha.gone", "", vec![Reason::Rebaseline])]);
    }

    #[test]
    fn regression_args_apply_to_affected_items() {
        // Affected (alpha's paths, not its class's): the first scene and each regression scene the item accepts.
        let s = sel(&["src/alpha/ui/x.rs"], "");
        let capture: Vec<_> = runs(&s).into_iter().filter(|r| r.0 == "alpha.capture").collect();
        assert_eq!(
            capture,
            [
                (
                    "alpha.capture",
                    "one",
                    vec![Reason::Affected, Reason::Feeds("alpha.measure".into())]
                ),
                ("alpha.capture", "two", vec![Reason::Affected]),
            ]
        );
        // Required only (the planner's class, nothing touched): the first scene alone.
        let s = sel(&["docs/notes.md"], "core");
        assert!(
            s.runs.iter().all(|r| r.args.get(SCENE).is_none_or(|v| v == "one")),
            "{s:?}"
        );
        // An item that takes no scene runs once, with no value.
        let s = sel(&["src/alpha/ui/x.rs"], "");
        let measure: Vec<_> = s.runs.iter().filter(|r| r.item == "alpha.measure").collect();
        assert_eq!(measure.len(), 1);
        assert!(measure[0].args.is_empty());
        // An item that takes {scene} and has none yet runs once with no value: not armed, it fails.
        let mut ex = exams();
        ex.get_mut("alpha")
            .expect("alpha")
            .items
            .get_mut("alpha.capture")
            .expect("capture")
            .scenes
            .clear();
        let s = sel_with(&cfg(), &ex, &["src/alpha/ui/x.rs"], "");
        let capture: Vec<_> = s.runs.iter().filter(|r| r.item == "alpha.capture").collect();
        assert_eq!(capture.len(), 1);
        assert!(capture[0].args.is_empty());
    }

    #[test]
    fn nightly_items_never_run_per_slice() {
        // `alpha.soak` (quiet, by default affected by alpha's owns) and `alpha.bench` (in [nightly], affected by
        // alpha's paths): neither runs on a diff that touches them, nor when a class or a brief names them.
        let quiet = |s: &Selection| s.runs.iter().any(|r| r.item == "alpha.soak" || r.item == "alpha.bench");
        assert!(!quiet(&sel(&["src/alpha/ui/x.rs"], "")));
        let mut ex = exams();
        let class = ex
            .get_mut("alpha")
            .expect("alpha")
            .classes
            .get_mut("core")
            .expect("core");
        class
            .required
            .extend(["alpha.soak".to_string(), "alpha.bench".to_string()]);
        let paths = vec!["src/alpha/core/x.rs".to_string()];
        let lines = [line("alpha.soak", &[]), line("alpha.bench", &[])];
        let s = select(&cfg(), &ex, &paths, "core", &[], &lines, None);
        assert!(!quiet(&s), "{s:?}");
        assert_eq!(s.refused.len(), 2);
        assert!(
            s.refused.iter().all(|r| r.why.contains("quiet item")),
            "{:?}",
            s.refused
        );
        // A judge reading a quiet item's artifacts does not pull it in.
        let mut ex = exams();
        ex.get_mut("alpha")
            .expect("alpha")
            .items
            .get_mut("alpha.measure")
            .expect("measure")
            .from = "alpha.soak".into();
        let s = sel_with(&cfg(), &ex, &["docs/notes.md"], "core");
        assert!(!quiet(&s), "{s:?}");
    }

    #[test]
    fn night_selection_runs_every_quiet_item_and_its_sources() {
        // `alpha.soak` (quiet lease and in [nightly]) and `alpha.bench` (in [nightly] only); nothing else of alpha's
        // or of the Head's exam runs at night.
        let runs = |s: &Selection| -> Vec<(String, Vec<Reason>)> {
            s.runs.iter().map(|r| (r.item.clone(), r.reasons.clone())).collect()
        };
        let s = select_nightly(&exams());
        assert_eq!(
            runs(&s),
            [
                ("alpha.bench".to_string(), vec![Reason::Nightly]),
                ("alpha.soak".to_string(), vec![Reason::Nightly])
            ]
        );
        assert!(s.refused.is_empty());
        // A quiet judge pulls in the item it reads, with its first scene; an item that takes `{scene}` runs its first
        // scene and each `[regression] args` scene it accepts, as an affected item does.
        let mut ex = exams();
        let alpha = ex.get_mut("alpha").expect("alpha");
        alpha.items.get_mut("alpha.measure").expect("measure").lease = Some(ExamLease::Quiet);
        alpha.nightly.items.push("alpha.measure".into());
        let s = select_nightly(&ex);
        let capture: Vec<&SelectedRun> = s.runs.iter().filter(|r| r.item == "alpha.capture").collect();
        assert_eq!(capture.len(), 1, "{s:?}");
        assert_eq!(capture[0].args, scene_arg("one"));
        assert_eq!(capture[0].reasons, [Reason::Feeds("alpha.measure".into())]);
        let mut ex = exams();
        let alpha = ex.get_mut("alpha").expect("alpha");
        alpha.nightly.items.push("alpha.capture".into());
        let s = select_nightly(&ex);
        let scenes: Vec<&str> = s
            .runs
            .iter()
            .filter(|r| r.item == "alpha.capture")
            .map(|r| r.args.get(SCENE).map_or("", String::as_str))
            .collect();
        assert_eq!(scenes, ["one", "two"], "{s:?}");
        // No quiet item: nothing runs at night.
        let mut ex = exams();
        let alpha = ex.get_mut("alpha").expect("alpha");
        alpha.nightly.items.clear();
        alpha.items.get_mut("alpha.soak").expect("soak").lease = None;
        assert!(select_nightly(&ex).is_empty());
    }

    #[test]
    fn undeclared_affected_by_defaults_to_owns_and_head() {
        // `alpha.measure` declares no affected_by: alpha's owns or the Head's move it, nothing else does.
        let measure = |paths: &[&str]| sel(paths, "").runs.iter().any(|r| r.item == "alpha.measure");
        assert!(measure(&["src/alpha/ui/x.rs"]));
        assert!(measure(&["src/core/x.rs"]));
        assert!(!measure(&["docs/notes.md"]));
        // The Head's item: its owns, twice over.
        let check = |paths: &[&str]| sel(paths, "").runs.iter().any(|r| r.item == "head.check");
        assert!(check(&["src/core/x.rs"]));
        assert!(!check(&["src/alpha/ui/x.rs"]));
        // An owns glob ending in `/` reads as `/**`, as it does everywhere else.
        let mut c = cfg();
        c.specialists.get_mut("alpha").expect("alpha").owns = vec!["src/alpha/".into()];
        let s = sel_with(&c, &exams(), &["src/alpha/deep/x.rs"], "");
        assert!(s.runs.iter().any(|r| r.item == "alpha.measure"));
        // An exam of a specialist `caster.toml` does not have: any change moves its undeclared items.
        let mut ex = exams();
        let orphan = ex.remove("alpha").expect("alpha");
        ex.insert("gamma".into(), orphan);
        let s = sel_with(&cfg(), &ex, &["docs/notes.md"], "");
        assert!(
            s.runs
                .iter()
                .any(|r| r.item == "alpha.measure" && r.specialist == "gamma"),
            "{s:?}"
        );
        // Declared, the default no longer applies.
        let mut ex = exams();
        ex.get_mut("alpha")
            .expect("alpha")
            .items
            .get_mut("alpha.measure")
            .expect("measure")
            .affected_by = vec!["assets/**".into()];
        let s = sel_with(&cfg(), &ex, &["src/core/x.rs"], "");
        assert!(!s.runs.iter().any(|r| r.item == "alpha.measure"), "{s:?}");
        // A declared glob ending in `/` reads as `/**` too.
        ex.get_mut("alpha")
            .expect("alpha")
            .items
            .get_mut("alpha.measure")
            .expect("measure")
            .affected_by = vec!["assets/".into()];
        let s = sel_with(&cfg(), &ex, &["assets/deep/x.png"], "");
        assert!(s.runs.iter().any(|r| r.item == "alpha.measure"), "{s:?}");
    }

    #[test]
    fn proof_lines_add_runs_and_refuse_what_no_exam_accepts() {
        let paths: Vec<String> = Vec::new();
        let lines = [
            line("alpha.capture", &[("scene", "three")]),
            line("alpha.stats", &[]),
            line("alpha.nothing", &[]),
            line("beta.capture", &[]),
            line("alpha.capture", &[("camera", "two")]),
            line("alpha.capture", &[("scene", "nine")]),
            line("alpha.stats", &[("scene", "one")]),
        ];
        let s = select(&cfg(), &exams(), &paths, "", &[], &lines, None);
        // A line runs its scene and the first one; an item that feeds a judge is not pulled in by the judge alone.
        assert_eq!(
            runs(&s),
            [
                ("alpha.capture", "one", vec![Reason::Brief]),
                ("alpha.capture", "three", vec![Reason::Brief]),
                ("alpha.stats", "", vec![Reason::Brief]),
            ]
        );
        let why: Vec<(&str, &str)> = s
            .refused
            .iter()
            .map(|r| (r.line.item.as_str(), r.why.as_str()))
            .collect();
        assert_eq!(why.len(), 5, "{why:?}");
        assert!(why[0].1.contains("no item of an exam") && why[1].1.contains("no item of an exam"));
        assert!(why[2].1.contains("takes no value") && why[3].1.contains("not one of the scenes"));
        assert!(why[4].1.contains("takes no {scene}"));
        // Refused lines alone still make a proof step: the brief asked for a check.
        let s = select(&cfg(), &exams(), &paths, "", &[], &lines[2..3], None);
        assert!(s.runs.is_empty() && !s.is_empty());
    }

    /// A regression run (§6.2) is one only `affected_by` selected, or one feeding judges that all are; a class, plan
    /// or brief run, a run feeding such a judge or no selected judge, and a run with no reason are absolute.
    #[test]
    fn selection_regression_runs_are_affected_or_feed_only_regression_judges() {
        let run = |item: &str, reasons: Vec<Reason>| SelectedRun {
            item: item.into(),
            specialist: "alpha".into(),
            args: BTreeMap::new(),
            reasons,
            preparation: false,
        };
        let feeds = |judge: &str| Reason::Feeds(judge.into());
        let s = Selection {
            runs: vec![
                run("alpha.capture", vec![Reason::Affected, feeds("alpha.measure")]),
                run("alpha.measure", vec![Reason::Affected]),
                run("alpha.shot", vec![feeds("alpha.grade")]),
                run("alpha.grade", vec![Reason::Class("core".into()), Reason::Affected]),
                run("alpha.planned", vec![Reason::Planned("core".into())]),
                run("alpha.asked", vec![Reason::Affected, Reason::Brief]),
                run("alpha.orphan", vec![feeds("alpha.gone")]),
                run("alpha.none", vec![]),
            ],
            refused: Vec::new(),
        };
        let got: Vec<bool> = (0..s.runs.len()).map(|i| is_regression(&s, i)).collect();
        assert_eq!(got, [true, true, false, false, false, false, false, false]);
        assert!(!is_regression(&s, s.runs.len()));
    }

    /// A failing value is no worse than the debt's (§6.2) by the bound `meets` judges by: the direction, the distance
    /// outside a band, the `threshold_from` bound; one that cannot be judged is worse.
    #[test]
    fn debt_value_no_worse_follows_the_bound_meets_judges_by() {
        let with = |t: ExamThreshold, from: bool| {
            let mut i = ExamItem::default();
            i.threshold.insert("de".into(), t);
            if from {
                let mut f = caster_contracts::proof::ThresholdFrom::default();
                f.path = "handoff/limits.toml".into();
                f.key = "palette.de".into();
                i.threshold_from = Some(f);
            }
            i
        };
        let mut lower = ExamThreshold::default();
        lower.value = Some(2.0);
        lower.direction = Some(ThresholdDirection::LowerIsTighter);
        assert!(no_worse(&with(lower.clone(), false), 3.0, 3.0, None));
        assert!(no_worse(&with(lower.clone(), false), 2.5, 3.0, None));
        assert!(!no_worse(&with(lower.clone(), false), 3.5, 3.0, None));
        assert!(no_worse(&with(lower.clone(), true), 2.5, 3.0, Some(1.0)));
        assert!(
            !no_worse(&with(lower, true), 2.5, 3.0, None),
            "no threshold_from number"
        );
        let mut higher = ExamThreshold::default();
        higher.value = Some(0.5);
        higher.direction = Some(ThresholdDirection::HigherIsTighter);
        assert!(no_worse(&with(higher.clone(), false), 0.4, 0.3, None));
        assert!(!no_worse(&with(higher, false), 0.2, 0.3, None));
        let mut band = ExamThreshold::default();
        band.min = Some(1.0);
        band.max = Some(3.0);
        let band = with(band, false);
        assert!(no_worse(&band, 3.5, 4.0, None));
        assert!(no_worse(&band, 0.5, 4.0, None), "half below beats one above");
        assert!(!no_worse(&band, 4.5, 4.0, None));
        assert!(!no_worse(&band, f64::NAN, 4.0, None));
        assert!(!no_worse(&ExamItem::default(), 1.0, 1.0, None), "no threshold");
    }

    #[test]
    fn engine_judges_values_by_direction_band_and_threshold_from() {
        let with = |t: ExamThreshold, from: bool| {
            let mut i = ExamItem::default();
            i.threshold.insert("de".into(), t);
            if from {
                let mut f = caster_contracts::proof::ThresholdFrom::default();
                f.path = "handoff/limits.toml".into();
                f.key = "palette.de".into();
                i.threshold_from = Some(f);
            }
            i
        };
        let mut lower = ExamThreshold::default();
        lower.value = Some(2.0);
        lower.direction = Some(ThresholdDirection::LowerIsTighter);
        assert_eq!(
            meets(&with(lower.clone(), false), 2.0, None),
            Ok((true, "de 2, at most 2".into()))
        );
        assert_eq!(meets(&with(lower.clone(), false), 2.5, None).map(|r| r.0), Ok(false));
        // `threshold_from` gives the bound; without its number the value cannot be judged.
        assert_eq!(meets(&with(lower.clone(), true), 2.5, Some(3.0)).map(|r| r.0), Ok(true));
        assert!(meets(&with(lower, true), 2.5, None).is_err());
        let mut band = ExamThreshold::default();
        band.min = Some(1.0);
        band.max = Some(3.0);
        assert_eq!(meets(&with(band.clone(), false), 3.0, None).map(|r| r.0), Ok(true));
        assert_eq!(meets(&with(band, false), 0.5, None).map(|r| r.0), Ok(false));
        assert!(meets(&ExamItem::default(), 1.0, None).is_err(), "no threshold");
        let mut none = ExamThreshold::default();
        none.value = Some(1.0);
        assert!(meets(&with(none.clone(), false), 1.0, None).is_err(), "no direction");
        // The bound in words is the one `meets` judges by (`proof show`).
        let mut higher = ExamThreshold::default();
        higher.value = Some(0.5);
        higher.direction = Some(ThresholdDirection::HigherIsTighter);
        assert_eq!(
            threshold_words(&with(higher.clone(), false), None),
            Ok("de at least 0.5".into())
        );
        assert_eq!(
            threshold_words(&with(higher, true), Some(0.75)),
            Ok("de at least 0.75".into())
        );
        let mut band = ExamThreshold::default();
        band.min = Some(1.0);
        band.max = Some(3.0);
        assert_eq!(threshold_words(&with(band, false), None), Ok("de within 1 to 3".into()));
        assert!(threshold_words(&with(none, false), None).is_err(), "no direction");

        assert_eq!(threshold_value("a.toml", "[palette]\nde = 3\n", "palette.de"), Ok(3.0));
        assert_eq!(
            threshold_value("a.json", r#"{"palette": {"de": 2.5}}"#, "palette.de"),
            Ok(2.5)
        );
        assert!(threshold_value("a.json", r#"{"palette": {"de": "2"}}"#, "palette.de").is_err());
        assert!(threshold_value("a.yaml", "de: 2", "de").is_err());
        assert!(threshold_value("a.toml", "x = 1", "palette.de").is_err());
    }

    // ───────────────────────────── the merge's check of a receipt

    /// A receipt holding every run of `s`, each ended `result`, labelled `passed`.
    fn receipt_of(s: &Selection, result: ItemResult) -> Receipt {
        let mut r = Receipt::default();
        r.label = ReceiptLabel::Passed;
        for run in &s.runs {
            let mut item = ReceiptItem::default();
            item.item = run.item.clone();
            item.args = run.args.clone();
            item.result = result;
            r.items.push(item);
        }
        r
    }

    #[test]
    fn merge_shortfall_names_what_keeps_a_receipt_from_passing() {
        let s = sel(&["src/core/stats/a.rs"], "");
        let mut r = receipt_of(&s, ItemResult::Pass);
        assert!(shortfall(&s, &r).is_empty(), "{:?}", shortfall(&s, &r));
        r.label = ReceiptLabel::Claimed;
        assert_eq!(
            shortfall(&s, &r),
            ["the receipt is labelled claimed, but an exam covers the touched paths"]
        );
        // No exam covers the touched paths: the planner's class alone selects, and `claimed` is the engine's label.
        let planned = sel(&["docs/readme.md"], "core");
        assert!(!planned.runs.is_empty());
        let mut claimed = receipt_of(&planned, ItemResult::Pass);
        claimed.label = ReceiptLabel::Claimed;
        assert!(shortfall(&planned, &claimed).is_empty());
        claimed.items[0].result = ItemResult::Crash;
        assert_eq!(
            shortfall(&planned, &claimed).len(),
            1,
            "{:?}",
            shortfall(&planned, &claimed)
        );
        r.label = ReceiptLabel::Failed;
        assert_eq!(shortfall(&s, &r), ["the receipt is labelled failed"]);
        r.label = ReceiptLabel::Passed;
        // The selection is the merge's: a run the receipt lacks, one that failed, and one of its own that did not pass.
        let mut fewer = r.clone();
        fewer.items.retain(|i| i.item != "alpha.stats");
        assert_eq!(shortfall(&s, &fewer), ["alpha.stats did not run"]);
        let mut failed = r.clone();
        failed
            .items
            .iter_mut()
            .find(|i| i.item == "alpha.stats")
            .unwrap()
            .result = ItemResult::Fail;
        assert_eq!(shortfall(&s, &failed), ["alpha.stats ended fail"]);
        let mut extra = r.clone();
        let mut other = ReceiptItem::default();
        other.item = "alpha.bench".into();
        other.result = ItemResult::NotArmed;
        extra.items.push(other);
        assert_eq!(shortfall(&s, &extra), ["alpha.bench ended not_armed"]);
        // A brief's line no exam accepts never passes, whatever the receipt holds for it.
        let lines = [line("alpha.soak", &[])];
        let with_line = select(
            &cfg(),
            &exams(),
            &["src/core/stats/a.rs".to_string()],
            "",
            &[],
            &lines,
            None,
        );
        let mut missing = ReceiptItem::default();
        missing.item = "alpha.soak".into();
        let mut r2 = r.clone();
        r2.items.push(missing);
        let why = shortfall(&with_line, &r2);
        assert_eq!(why.len(), 1, "{why:?}");
        assert!(why[0].contains("`proof: alpha.soak` cannot run"), "{why:?}");
    }

    /// A visual front's exam as its hire leaves it (specialists §6.2): a capture that takes `{scene}` with no
    /// scenes and no threshold, a judge of it with no arguments, both required by the class `core`, beside one armed
    /// item of the class.
    const SKELETON: &str = r#"
[items."alpha.capture"]
kind        = "producer"
tier        = "baseline"
instrument  = "tools/proof/capture.py"
args        = "--scene {scene} --out {out}"
scenes      = []
lease       = "display"

[items."alpha.golden"]
kind        = "judge"
tier        = "metric"
instrument  = "tools/proof/compare.py"
from        = "alpha.capture"

[items."alpha.lint"]
kind        = "judge"
tier        = "static"
instrument  = "tools/proof/lint.py"
args        = "--out {out}"
threshold   = { problems = { value = 1.0, direction = "lower_is_tighter" } }

[classes.core]
required = ["alpha.capture", "alpha.golden", "alpha.lint"]
"#;

    /// Each run of `s` as `(item, preparation)`.
    fn preparation(s: &Selection) -> Vec<(&str, bool)> {
        s.runs.iter().map(|r| (r.item.as_str(), r.preparation)).collect()
    }

    #[test]
    fn own_preparation_is_not_held_to_its_unarmed_items() {
        let ex = BTreeMap::from([
            ("alpha".to_string(), exam(SKELETON)),
            ("head".to_string(), exam(HEAD_EXAM)),
        ]);
        let paths = vec!["src/alpha/core/chart.rs".to_string()];
        let pick =
            |preparing: Option<&str>, lines: &[ProofLine]| select(&cfg(), &ex, &paths, "", &[], lines, preparing);
        // The class's paths touched in alpha's own preparation: its unarmed items are marked, the armed one is not.
        let own = pick(Some("alpha"), &[]);
        assert_eq!(
            preparation(&own),
            [("alpha.capture", true), ("alpha.golden", true), ("alpha.lint", false)]
        );
        assert!(
            own.runs
                .iter()
                .all(|r| r.reasons.contains(&Reason::Class("core".into())))
        );
        // The receipt the engine writes for it: the unarmed runs `not_armed`, the armed one passed, `passed`.
        let mut r = receipt_of(&own, ItemResult::Pass);
        for i in r.items.iter_mut().filter(|i| i.item != "alpha.lint") {
            i.result = ItemResult::NotArmed;
        }
        assert!(shortfall(&own, &r).is_empty(), "{:?}", shortfall(&own, &r));
        // Each unarmed run must still be in the receipt, and may end no worse than not armed.
        let mut fewer = r.clone();
        fewer.items.retain(|i| i.item != "alpha.golden");
        assert_eq!(shortfall(&own, &fewer), ["alpha.golden did not run"]);
        let mut crashed = r.clone();
        crashed.items[0].result = ItemResult::Crash;
        assert_eq!(shortfall(&own, &crashed), ["alpha.capture ended crash"]);
        // The armed item is judged as ever.
        let mut failed = r.clone();
        failed.items[2].result = ItemResult::Fail;
        assert_eq!(shortfall(&own, &failed), ["alpha.lint ended fail"]);

        // With every item of the class unarmed, nothing covers the touched paths: the receipt is `claimed`, and a
        // `passed` one is what it always was.
        let mut bare = exam(SKELETON);
        bare.items.remove("alpha.lint");
        bare.classes
            .get_mut("core")
            .expect("core")
            .required
            .retain(|i| i != "alpha.lint");
        let ex2 = BTreeMap::from([("alpha".to_string(), bare)]);
        let only = select(&cfg(), &ex2, &paths, "", &[], &[], Some("alpha"));
        assert_eq!(preparation(&only), [("alpha.capture", true), ("alpha.golden", true)]);
        assert!(!only.is_empty() && !only.runs.iter().any(SelectedRun::covers));
        let mut claimed = receipt_of(&only, ItemResult::NotArmed);
        claimed.label = ReceiptLabel::Claimed;
        assert!(
            shortfall(&only, &claimed).is_empty(),
            "{:?}",
            shortfall(&only, &claimed)
        );
        claimed.label = ReceiptLabel::Failed;
        assert_eq!(shortfall(&only, &claimed), ["the receipt is labelled failed"]);

        // Any other slice touching the same paths is held to every item: the unarmed runs fail it.
        for other in [None, Some("head"), Some("gamma")] {
            let s = pick(other, &[]);
            assert!(s.runs.iter().all(|r| !r.preparation), "{other:?}: {s:?}");
            let why = shortfall(&s, &r);
            assert_eq!(
                why,
                ["alpha.capture ended not_armed", "alpha.golden ended not_armed"],
                "{other:?}"
            );
        }
        // A run a brief line asks for, or the plan entry rebaselines, is never forgiven, even in the preparation.
        let asked = pick(Some("alpha"), &[line("alpha.golden", &[])]);
        assert_eq!(
            preparation(&asked),
            [("alpha.capture", true), ("alpha.golden", false), ("alpha.lint", false)]
        );
        let rebaselined = select(
            &cfg(),
            &ex,
            &paths,
            "",
            &["alpha.capture".to_string()],
            &[],
            Some("alpha"),
        );
        assert_eq!(
            preparation(&rebaselined),
            [("alpha.capture", false), ("alpha.golden", true), ("alpha.lint", false)]
        );
        // Once the exam arms an item (its exam slice merged), the preparation is judged on it.
        let mut armed_exam = exam(SKELETON);
        let threshold = armed_exam.items["alpha.lint"].threshold.clone();
        let capture = armed_exam.items.get_mut("alpha.capture").expect("capture");
        capture.scenes = vec!["one".into()];
        capture.threshold = threshold;
        let ex3 = BTreeMap::from([("alpha".to_string(), armed_exam)]);
        let later = select(&cfg(), &ex3, &paths, "", &[], &[], Some("alpha"));
        assert_eq!(
            preparation(&later),
            [("alpha.capture", false), ("alpha.golden", true), ("alpha.lint", false)]
        );
    }

    #[test]
    fn preparing_is_a_charter_step_an_owner_act_opened() {
        use caster_contracts::ledger::{ActKind, CharterOpened, Event, OwnerAct, Provenance, Source, TtyProvenance};
        let at = chrono::DateTime::from_timestamp(1_800_000_000, 0).expect("time");
        let mut hire = OwnerAct::default();
        hire.act = ActKind::Hire;
        hire.specialist = Some("alpha".into());
        hire.sha = Some("0123456789abcdef0123456789abcdef01234567".into());
        hire.provenance = Some(Provenance::Tty(TtyProvenance::default()));
        let record = |id: &str, specialist: &str| {
            let mut c = CharterOpened::default();
            c.id = id.into();
            c.specialist = specialist.into();
            c.act = serde_json::to_value(at)
                .expect("time")
                .as_str()
                .expect("text")
                .to_string();
            LedgerLine::new(at, Source::default(), Event::CharterOpened(c))
        };
        let ev = vec![
            LedgerLine::new(at, Source::default(), Event::OwnerAct(hire)),
            record("ALP0-S3", "alpha"),
            record("ALP0-T1", "alpha"),
        ];
        assert_eq!(preparing(&cfg(), "ALP0-S3", &ev), Some("alpha"));
        // Not opened, a trial, the bare track, another track, another specialist's charter, no ID at all.
        for slice in ["ALP0-S4", "ALP0-T1", "ALP0", "ALP1-S3", "HQ0-S3", ""] {
            assert_eq!(preparing(&cfg(), slice, &ev), None, "{slice}");
        }
        // The record alone opens nothing.
        assert_eq!(preparing(&cfg(), "ALP0-S3", &ev[1..]), None);
    }

    #[test]
    fn env_changed_excuses_only_baseline_runs_of_another_fingerprint() {
        // Only alpha.capture is a baseline item; the Head records nothing.
        let ex = exams();
        let records = BTreeMap::from([("alpha".to_string(), "aa".to_string())]);
        let env = env_changed(&ex, &records, "bb");
        assert_eq!(env, BTreeSet::from(["alpha.capture".to_string()]));
        assert!(env_changed(&ex, &records, "AA").is_empty(), "the same fingerprint");
        assert!(
            env_changed(&ex, &BTreeMap::new(), "bb").is_empty(),
            "no record, no hole"
        );
        let blank = BTreeMap::from([("alpha".to_string(), " ".to_string())]);
        assert!(env_changed(&ex, &blank, "bb").is_empty());
        // A diff on alpha's paths selects alpha.capture for its `affected_by`: an exam covers the touched paths.
        let s = sel(&["src/alpha/a.rs"], "");
        assert!(s.runs.iter().any(|r| r.item == "alpha.capture"), "{s:?}");
        let mut r = receipt_of(&s, ItemResult::Pass);
        for i in r.items.iter_mut().filter(|i| i.item == "alpha.capture") {
            i.result = ItemResult::EnvChanged;
        }
        r.label = ReceiptLabel::Claimed;
        assert!(
            shortfall_env(&s, &r, &env).is_empty(),
            "{:?}",
            shortfall_env(&s, &r, &env)
        );
        // Without the merge's own reading it is a run that did not pass, whatever the label.
        assert!(
            shortfall(&s, &r).iter().any(|w| w.contains("ended env_changed")),
            "{:?}",
            shortfall(&s, &r)
        );
        // A run of another tier never: the merge's reading does not hold it.
        let mut metric = r.clone();
        let mut other = ReceiptItem::default();
        other.item = "alpha.measure".into();
        other.result = ItemResult::EnvChanged;
        metric.items.push(other);
        assert_eq!(
            shortfall_env(&s, &metric, &env),
            [
                "the receipt is labelled claimed, but an exam covers the touched paths",
                "alpha.measure ended env_changed"
            ]
        );
        // A real failure beside the hole keeps the receipt from passing.
        let mut failed = r.clone();
        let mut fail = ReceiptItem::default();
        fail.item = "alpha.measure".into();
        fail.result = ItemResult::Fail;
        failed.items.push(fail);
        failed.label = ReceiptLabel::Failed;
        assert_eq!(shortfall_env(&s, &failed, &env), ["alpha.measure ended fail"]);
        // `claimed` with every run passed stays the planner's display label only.
        let mut claimed = receipt_of(&s, ItemResult::Pass);
        claimed.label = ReceiptLabel::Claimed;
        assert_eq!(
            shortfall_env(&s, &claimed, &env),
            ["the receipt is labelled claimed, but an exam covers the touched paths"]
        );
        // The citation of a re-measure's receipt lints clean; another lower-case word is no slice.
        let g = crate::ids::IdGrammar::from_cfg(&cfg().ids).unwrap();
        assert!(cites_receipt("remeasure@3f2a91c0", Some(&g)));
        assert!(!cites_receipt("remeasured@3f2a91c0", Some(&g)));
    }

    #[test]
    fn remeasure_runs_capture_goldens_and_noise_floors_again() {
        let text = SEL.replace(
            "threshold   = { delta = { min = 0.5, max = 2.0 } }",
            "threshold   = { delta = { value = 1.0, direction = \"lower_is_tighter\", noise_floor = \"ALP0-S3@3f2a91c0\" } }",
        );
        let e = exam(&text);
        let dirs: Vec<String> = ["alpha.capture", "alpha.capture@two", "alpha.capture@nine", "alpha.gone"]
            .iter()
            .map(|d| d.to_string())
            .collect();
        let r = remeasure_runs(&e, "alpha", &dirs);
        let runs: Vec<(&str, &str, Vec<Reason>)> = runs(&r.selection);
        assert_eq!(
            runs,
            [
                ("alpha.capture", "one", vec![Reason::Remeasure]),
                ("alpha.capture", "two", vec![Reason::Remeasure]),
                ("alpha.measure", "", vec![Reason::Remeasure]),
                ("alpha.measure", "", vec![Reason::Remeasure]),
            ],
            "the judge's source, alpha.capture with its first scene, runs already"
        );
        assert_eq!(
            r.goldens,
            [
                ("golden/alpha.capture".to_string(), 0),
                ("golden/alpha.capture@two".to_string(), 1)
            ]
        );
        assert_eq!(r.floors.len(), 1);
        assert_eq!(
            (
                r.floors[0].item.as_str(),
                r.floors[0].metric.as_str(),
                r.floors[0].cited.as_str(),
                r.floors[0].runs
            ),
            ("alpha.measure", "delta", "ALP0-S3@3f2a91c0", [2, 3])
        );
        let skipped: Vec<&str> = r.skipped.iter().map(|(d, _)| d.as_str()).collect();
        assert_eq!(skipped, ["golden/alpha.capture@nine", "golden/alpha.gone"]);
        // A judge's source is added when no golden runs it.
        let only = remeasure_runs(&e, "alpha", &[]);
        assert_eq!(
            runs_of(&only.selection),
            [("alpha.measure", ""), ("alpha.measure", ""), ("alpha.capture", "one")]
        );
    }

    /// Each run as `(item, scene or "")`.
    fn runs_of(s: &Selection) -> Vec<(&str, &str)> {
        s.runs
            .iter()
            .map(|r| (r.item.as_str(), r.args.get(SCENE).map_or("", String::as_str)))
            .collect()
    }

    #[test]
    fn merge_stale_reads_what_each_run_depends_on() {
        let s = sel(&["src/core/stats/a.rs"], "");
        let r = receipt_of(&s, ItemResult::Pass);
        let stale_by = |moved: &[&str]| {
            let moved: Vec<String> = moved.iter().map(|p| p.to_string()).collect();
            stale(&r, &s, &cfg(), &exams(), &moved)
        };
        assert!(stale_by(&[]).is_empty());
        assert!(stale_by(&["docs/readme.md", "notes/a.md"]).is_empty());
        for (moved, item) in [
            ("src/core/stats/b.rs", "alpha.stats"),
            ("specialists/alpha/proof/exam.toml", "alpha.stats"),
            ("tools/proof/stats.py", "alpha.stats"),
            ("tools/proof/capture.py", "alpha.capture"),
            ("src/alpha/lib.rs", "alpha.measure"),
            ("src/core/x.rs", "head.check"),
            ("caster.toml", "head.check"),
        ] {
            let why = stale_by(&["docs/readme.md", moved]);
            let want = format!("{item} depends on {moved}");
            assert!(why.iter().any(|w| w.contains(&want)), "{want}: {why:?}");
        }
        // An item no longer in an exam, and a run the selection holds now that the receipt did not run.
        let mut gone = exams();
        gone.get_mut("alpha").unwrap().items.remove("alpha.stats");
        let why = stale(&r, &s, &cfg(), &gone, &[]);
        assert!(
            why.iter()
                .any(|w| w == "alpha.stats is in no exam at the integration head"),
            "{why:?}"
        );
        let more = sel(&["src/core/stats/a.rs", "src/alpha/core/x.rs"], "");
        let why = stale(&r, &more, &cfg(), &exams(), &[]);
        assert!(
            why.iter().any(|w| w.ends_with("is selected now and did not run")),
            "{why:?}"
        );
    }

    #[test]
    fn unusable_head_exam_guards_its_front_and_its_items_only() {
        let c = cfg();
        // What the readers found at the head: alpha's exam lints clean, the Head's does not parse, gamma's parses but
        // the config has no gamma (EX014); then alpha's with an instrument outside `[proof] instrument_paths` (EX006).
        let outside = SEL.replace("tools/proof/stats.py", "src/alpha/stats.py");
        let read: BTreeMap<String, Result<Exam, String>> = BTreeMap::from([
            ("alpha".to_string(), Ok(exam(SEL))),
            ("head".to_string(), Err("does not parse: items = [".to_string())),
            ("gamma".to_string(), Ok(exam(HEAD_EXAM))),
        ]);
        let bad = unusable(&read, &c);
        assert_eq!(bad.keys().collect::<Vec<_>>(), ["gamma", "head"]);
        assert_eq!(bad["head"].exam, None);
        assert_eq!(bad["head"].problems, ["does not parse: items = ["]);
        assert!(bad["gamma"].problems.iter().any(|p| p.starts_with("EX014")), "{bad:?}");
        let lint_bad = unusable(&BTreeMap::from([("alpha".to_string(), Ok(exam(&outside)))]), &c);
        assert!(
            lint_bad["alpha"].problems.iter().any(|p| p.starts_with("EX006")),
            "{lint_bad:?}"
        );

        let guards = |u: &Unusable, specialist: &str, paths: &[&str], class: &str, lines: &[ProofLine]| {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            u.guards(&c, specialist, &paths, class, lines)
        };
        // An exam that does not parse guards by the default: the specialist's owns and the Head's.
        let head = &bad["head"];
        let why = guards(head, "head", &["docs/a.md", "src/core/x.rs"], "", &[]).expect("the Head's owns");
        assert!(
            why.contains("src/core/x.rs") && why.contains("default affected_by"),
            "{why}"
        );
        assert_eq!(guards(head, "head", &["docs/a.md"], "", &[]), None, "nothing else");
        let as_alpha = Unusable {
            exam: None,
            problems: vec!["does not parse".into()],
        };
        assert!(
            guards(&as_alpha, "alpha", &["src/alpha/ui/x.rs"], "", &[]).is_some(),
            "alpha's owns"
        );
        assert!(
            guards(&as_alpha, "alpha", &["src/core/y.rs"], "", &[]).is_some(),
            "and the Head's"
        );
        assert_eq!(guards(&as_alpha, "alpha", &["assets/z.png"], "", &[]), None);

        // A parsed exam guards by each item's affected_by (the default where it declares none) and its class paths.
        let alpha = &lint_bad["alpha"];
        let mut narrow = c.clone();
        narrow.specialists.get_mut("alpha").expect("alpha").owns = vec!["unused/**".into()];
        narrow.specialists.get_mut("head").expect("head").owns = vec!["unused-head/**".into()];
        let paths = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let why = alpha
            .guards(&narrow, "alpha", &paths(&["src/core/stats/a.rs"]), "", &[])
            .expect("alpha.stats's affected_by");
        assert!(why.contains("affected_by of alpha.stats"), "{why}");
        let why = alpha
            .guards(&narrow, "alpha", &paths(&["src/alpha/core/k.rs"]), "", &[])
            .expect("the class paths");
        assert!(why.contains("class core"), "{why}");
        assert_eq!(alpha.guards(&narrow, "alpha", &paths(&["docs/a.md"]), "", &[]), None);
        // Its front's planned work and a brief line naming its item, whatever the diff touches.
        let why = alpha
            .guards(&narrow, "alpha", &paths(&["docs/a.md"]), "core", &[])
            .expect("the plan class");
        assert!(why.contains("plan entry's class core"), "{why}");
        assert_eq!(
            alpha.guards(&narrow, "alpha", &paths(&["docs/a.md"]), "other", &[]),
            None
        );
        let why = alpha
            .guards(
                &narrow,
                "alpha",
                &paths(&["docs/a.md"]),
                "",
                &[line("alpha.stats", &[])],
            )
            .expect("the brief line");
        assert!(why.contains("its brief asks for alpha.stats"), "{why}");
        assert_eq!(
            alpha.guards(&narrow, "alpha", &paths(&["docs/a.md"]), "", &[line("head.check", &[])]),
            None
        );
        // An exam of no configured specialist: an undeclared item is moved by any change, as `select` reads it.
        assert!(guards(&bad["gamma"], "gamma", &["docs/a.md"], "", &[]).is_some());
        assert_eq!(guards(&bad["gamma"], "gamma", &[], "", &[]), None);
    }

    #[test]
    fn kill_table_dir_reads_exam_data_in_any_spelling() {
        for (path, dir) in [
            ("specialists/alpha/proof/exam.toml", Some("alpha")),
            ("specialists/alpha/proof/rubric.toml", Some("alpha")),
            ("specialists/alpha/proof/mutants.toml", Some("alpha")),
            ("specialists/alpha/proof/golden/alpha.shot/a.png", Some("alpha")),
            ("specialists/alpha/proof/known-bad/alpha.edge/thin.png", Some("alpha")),
            // Spelled otherwise, as Windows or a case-insensitive file system reads it.
            ("Specialists/Alpha/Proof/Exam.TOML", Some("Alpha")),
            (r"specialists\alpha\proof\known-bad\x\y", Some("alpha")),
            ("./specialists/alpha/proof/golden./g/a.png", Some("alpha")),
            ("specialists/alpha/proof/exam.toml.", Some("alpha")),
            // Not exam data: another file of the directory, a bare `golden` or `known-bad` file, another place.
            ("specialists/alpha/proof/notes.md", None),
            ("specialists/alpha/proof/golden", None),
            ("specialists/alpha/proof/known-bad", None),
            ("specialists/alpha/canon/exam.toml", None),
            ("src/specialists/alpha/proof/exam.toml", None),
            ("specialists/alpha/exam.toml", None),
        ] {
            assert_eq!(kill_table_dir(path).as_deref(), dir, "{path}");
        }
    }

    #[test]
    fn instrument_changes_fail_closed_on_a_bad_glob() {
        let mut c = cfg();
        c.proof.instrument_paths = vec!["tools/proof/**".into(), "@ops/x/**".into()];
        let paths = vec![
            "tools/proof/a.sh".to_string(),
            "src/a.rs".to_string(),
            "Tools/Proof/b.sh".to_string(),
        ];
        assert_eq!(instrument_changes(&c, &paths), ["tools/proof/a.sh", "Tools/Proof/b.sh"]);
        c.proof.instrument_paths = vec!["tools/[proof/**".into()];
        assert_eq!(
            instrument_changes(&c, &paths).len(),
            3,
            "a glob that does not compile counts every path"
        );
        c.proof.instrument_paths = Vec::new();
        assert!(instrument_changes(&c, &paths).is_empty());
    }

    fn noise_receipt(slice: &str, head: &str, runs: &[(&str, f64)]) -> Receipt {
        let mut r = Receipt::default();
        r.id = slice.into();
        r.lane_head = head.into();
        for (item, value) in runs {
            let mut run = ReceiptItem::default();
            run.item = (*item).into();
            run.value = Some(*value);
            r.items.push(run);
        }
        r
    }

    /// A noise floor names the receipts of one lane head of the cited slice, one of which measured the item vary:
    /// what the merge's ratchet and `lane commit` both read.
    #[test]
    fn noise_floor_problem_reads_one_lane_head_of_the_cited_slice() {
        let head = format!("abcdef12{}", "0".repeat(32));
        let measured = [noise_receipt(
            "A1-S1",
            &head,
            &[("a.x", 0.5), ("a.x", 0.6), ("a.y", 0.1)],
        )];
        assert_eq!(noise_floor_problem("A1-S1@abcdef12", "a.x", &measured), None);
        assert_eq!(
            noise_floor_problem("A1-S1@ABCDEF12", "a.x", &measured),
            None,
            "hex digits in any case"
        );
        let problem = |c: &str, item: &str, rs: &[Receipt]| noise_floor_problem(c, item, rs).unwrap_or_default();
        assert!(problem("A1-S2@abcdef12", "a.x", &measured).contains("cites no proof.ran receipt of A1-S2"));
        assert!(problem("A1-S1@abcdef13", "a.x", &measured).contains("cites no proof.ran receipt"));
        assert!(problem("A1-S1", "a.x", &measured).contains("is not <slice>@<sha8>"));
        assert!(problem("A1-S1@abcdef12", "a.y", &measured).contains("measured no variation of a.y"));
        // Digits that begin two lane heads of the slice's receipts count for neither.
        let other = format!("abcdef12{}", "1".repeat(32));
        let two = [
            measured[0].clone(),
            noise_receipt("A1-S1", &other, &[("a.x", 0.5), ("a.x", 0.7)]),
        ];
        assert!(problem("A1-S1@abcdef12", "a.x", &two).contains("begins more than one lane head"));
    }
}
