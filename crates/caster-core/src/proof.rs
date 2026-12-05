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
//! | EX009 | a `noise_floor` that is not `<slice>@<sha8>` |
//! | EX010 | a class, `[regression]` or `[nightly]` entry or a `from` that names no item of the exam; a `fail_to_pass` item outside its class's `required` |
//! | EX011 | a quiet item (`lease = "quiet"` or in `[nightly]`) in a class or in `[regression]`; a `lease = "quiet"` item not in `[nightly]` |
//! | EX012 | a `from` that names its own item or closes a cycle |
//! | EX013 | a class of the specialist in `caster.toml` with no `[classes.<name>]` in the exam |
//! | EX014 | the exam's specialist is not in `caster.toml` |

use crate::config::{path_inside, paths_overlap, protected_paths};
use crate::ids::IdGrammar;
use caster_contracts::config::{ProjectConfig, SpecialistSection};
use caster_contracts::proof::{Exam, ExamItem, ExamLease, ExamThreshold};
use std::collections::BTreeSet;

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
    let slice_ok = !slice.is_empty() && !slice.contains(char::is_whitespace) && grammar.is_none_or(|g| g.is_id(slice));
    sha_ok && slice_ok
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
}
