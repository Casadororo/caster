//! The exam file, `specialists/<id>/proof/exam.toml` (`caster.exam/1`, docs/design/specialists.md §3.3), and the
//! argument grammar of a proof job (§7.3 step 5).
//!
//! [`parse`] is strict: a key no struct of `caster_contracts::proof` knows is an error at every level, so a typo
//! never drops a constraint, and so is the grammar of every item's arguments and of the values that fill them. What
//! needs the project's config (paths, classes, the ID grammar) is the lint's, `caster_core::proof::lint`.
//!
//! **Arguments.** An item's `args` is a template of words split on whitespace, with no quoting and no shell: each
//! word is literal text or holds placeholders, `{scene}`, `{out}`, `{from}`, `{input:N}` and `{seed}`. The engine
//! fills `{out}`, `{from}`, `{input:N}` and `{seed}`; only `{scene}` takes a value from outside the exam (a brief's
//! `proof:` line, `[regression] args`), and every such value passes [`arg_value_ok`], the one function the runner
//! and the brief lint share: no value starts with `-`, so none reads as an option.
//!
//! **Mutant specs.** [`parse_mutants`] reads `specialists/<id>/proof/mutants.toml` (§3.3) as strictly: `[[mutant]]`
//! tables, each an `item`, an operator `op`, the ranges of its `params` and the `golden` it starts from. The merge's
//! ratchet keeps every spec (§7.6); the kill table runs them (SP17).
//!
//! **Debt.** [`parse_debt`] reads `specialists/<id>/proof/debt.toml` (§6.2), the engine's record of what the
//! specialist's regression items failed on existing work, as strictly; [`render_debt`] writes it.
//!
//! **The goldens' environment.** [`parse_env`] reads `specialists/<id>/proof/env.toml` (§6.5), the engine's record of
//! the fingerprint the specialist's goldens were captured under, as strictly; [`render_env`] writes it.

use crate::{FormatError, invisible};
use caster_contracts::proof::{Debt, Exam, ExamItem, GoldenEnv, MutantRange, Mutants};

/// The placeholder keys a value from outside the exam may fill: a brief's `proof:` line and `[regression] args`.
pub const SETTABLE: &[&str] = &["scene"];

/// The most characters of an item's `label`.
pub const LABEL_MAX: usize = 200;

/// The largest exam a reader takes: 256 KiB, as a specialist's canon file.
pub const EXAM_MAX_BYTES: u64 = 256 * 1024;

/// The path of the specialist `id`'s exam: `specialists/<id>/proof/exam.toml`.
pub fn exam_path(id: &str) -> String {
    format!("specialists/{id}/proof/exam.toml")
}

/// The format [`parse_mutants`] reads, in a sentence, for the refusal of mutant specs that do not parse.
pub const MUTANTS_FORMAT: &str = "mutant specs are `[[mutant]]` tables, each with `item` (the exam item that must \
                                  fail the variant), `op` (an operator under `tools/proof/mutate/`, by its name \
                                  without extension), `golden` (a path under `proof/`) and `params` (`<name> = \
                                  [<low>, <high>]`), and no other key or table";

/// The path of the specialist `id`'s mutant specs: `specialists/<id>/proof/mutants.toml`.
pub fn mutants_path(id: &str) -> String {
    format!("specialists/{id}/proof/mutants.toml")
}

/// The path of the specialist `id`'s debt over existing work: `specialists/<id>/proof/debt.toml` (§6.2).
pub fn debt_path(id: &str) -> String {
    format!("specialists/{id}/proof/debt.toml")
}

/// The path of the record of the environment the specialist `id`'s goldens were captured in:
/// `specialists/<id>/proof/env.toml` (§6.5).
pub fn env_path(id: &str) -> String {
    format!("specialists/{id}/proof/env.toml")
}

/// The most characters of one path a `result.json` lists as `failing`.
pub const FAILING_PATH_MAX: usize = 400;

/// The most paths one `result.json`'s `failing` list may hold; a longer list is read as none.
pub const FAILING_MAX: usize = 2000;

/// A path an instrument lists as `failing` in its `result.json` (§6.2), as debt keeps it: `\` read as `/`, a leading
/// `./` dropped; `None` for one that is not a plain relative repository path (empty, absolute, a drive or stream
/// `:`, an empty, `.` or `..` part, an invisible character, or over [`FAILING_PATH_MAX`] characters).
pub fn failing_path(raw: &str) -> Option<String> {
    let p = raw.replace('\\', "/");
    let p = p.strip_prefix("./").unwrap_or(&p);
    let ok = !p.is_empty()
        && p.chars().count() <= FAILING_PATH_MAX
        && !p.starts_with('/')
        && !p.contains(':')
        && !p.chars().any(invisible)
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
    ok.then(|| p.to_string())
}

/// Reads `specialists/<id>/proof/debt.toml` (§6.2) strictly: an unknown key is an error with its line; then
/// `measured` is empty or a full lower-case SHA, and each `[[debt]]` names an item, takes values that pass
/// [`arg_value_ok`], gives a finite `value` if any, and lists `failing` paths as [`failing_path`] keeps them.
pub fn parse_debt(text: &str) -> Result<Debt, FormatError> {
    let debt: Debt = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| line_at(text, s.start)),
        message: e.message().trim().to_string(),
    })?;
    let mut problems = Vec::new();
    let sha =
        |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !debt.measured.is_empty() && !sha(&debt.measured) {
        problems.push("`measured` is not a full commit SHA".to_string());
    }
    if debt.step.chars().any(invisible) {
        problems.push("`step` holds an invisible character".to_string());
    }
    for (n, d) in debt.debt.iter().enumerate() {
        let at = format!("debt {}", n + 1);
        if d.item.trim().is_empty() || d.item.trim() != d.item || d.item.chars().any(invisible) {
            problems.push(format!("{at}: `item` names no exam item"));
        }
        if d.args.iter().any(|(k, v)| !arg_value_ok(k) || !arg_value_ok(v)) {
            problems.push(format!("{at}: an argument is not one plain value"));
        }
        if d.value.is_some_and(|v| !v.is_finite()) {
            problems.push(format!("{at}: `value` is not a finite number"));
        }
        if d.failing.iter().any(|p| failing_path(p).as_deref() != Some(p.as_str())) {
            problems.push(format!("{at}: a `failing` path is not a plain relative path"));
        }
    }
    if problems.is_empty() {
        Ok(debt)
    } else {
        Err(FormatError::Invalid(problems.join("; ")))
    }
}

/// `debt.toml`'s text for `debt`, which [`parse_debt`] reads back, under a comment that says who writes it.
pub fn render_debt(debt: &Debt) -> Result<String, FormatError> {
    let body = toml::to_string(debt).map_err(|e| FormatError::Invalid(format!("the debt does not serialise: {e}")))?;
    Ok(format!(
        "# Written by the caster engine (docs/design/specialists.md §6.2): the regression runs that failed on the\n\
         # integration head when this exam first merged. A slice may only remove entries or paths.\n{body}"
    ))
}

/// Reads `specialists/<id>/proof/env.toml` (§6.5) strictly: an unknown key is an error with its line; then `measured`
/// is a full lower-case SHA, `step` holds no invisible character, and each `golden` directory is `golden/<name>`, one
/// plain part under `golden/`.
pub fn parse_env(text: &str) -> Result<GoldenEnv, FormatError> {
    let env: GoldenEnv = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| line_at(text, s.start)),
        message: e.message().trim().to_string(),
    })?;
    let mut problems = Vec::new();
    let sha =
        |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !sha(&env.measured) {
        problems.push("`measured` is not a full commit SHA".to_string());
    }
    if env.step.chars().any(invisible) {
        problems.push("`step` holds an invisible character".to_string());
    }
    for d in &env.golden {
        let name = d.strip_prefix("golden/").unwrap_or_default();
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains(':')
            || name == "."
            || name == ".."
            || name.chars().any(invisible)
        {
            problems.push(format!("`golden` entry {d:?} is not golden/<name>"));
        }
    }
    if problems.is_empty() {
        Ok(env)
    } else {
        Err(FormatError::Invalid(problems.join("; ")))
    }
}

/// `env.toml`'s text for `env`, which [`parse_env`] reads back, under a comment that says who writes it.
pub fn render_env(env: &GoldenEnv) -> Result<String, FormatError> {
    let body = toml::to_string(env).map_err(|e| FormatError::Invalid(format!("the record does not serialise: {e}")))?;
    Ok(format!(
        "# Written by the caster engine (docs/design/specialists.md §6.5) on the owner's accept of a re-measure: the\n\
         # environment these goldens were captured in. No slice may change it.\n{body}"
    ))
}

/// A placeholder of an item's `args`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Placeholder {
    /// `{scene}`: one of the item's `scenes`.
    Scene,
    /// `{out}`: the fresh directory the item writes its artifacts and `result.json` into.
    Out,
    /// `{from}`: the artifact directory of the item `from` names.
    From,
    /// `{input:N}`: the item's `inputs[N]`.
    Input(usize),
    /// `{seed}`: a seed the engine draws and records.
    Seed,
}

impl Placeholder {
    /// The key a value from outside fills it by, for the settable ones ([`SETTABLE`]).
    pub fn key(self) -> Option<&'static str> {
        match self {
            Placeholder::Scene => Some("scene"),
            _ => None,
        }
    }
}

/// Whether `v` may fill a placeholder: `[a-z0-9][a-z0-9._=-]*` (BR011). Never empty, never a leading `-`, no space,
/// no path separator, no quote.
pub fn arg_value_ok(v: &str) -> bool {
    let b = v.as_bytes();
    b.first().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'=' | b'-'))
}

/// Why `value` may not fill the placeholder `key` of `item`, or `None` when it may: the key is not one of
/// [`settable`]'s for the item, the value fails [`arg_value_ok`], or a scene is not one of the item's `scenes`. The
/// one check of a value from outside the exam: the brief lint (BR011) and the proof runner both call it.
pub fn value_problem(item: &ExamItem, key: &str, value: &str) -> Option<String> {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    if !settable(item).contains(&key) {
        return Some(format!("it has no {{{}}} a value may set", cut(key, 40).escape_debug()));
    }
    if !arg_value_ok(value) {
        return Some(format!(
            "{key} {:?} is not a value ([a-z0-9][a-z0-9._=-]*)",
            cut(value, 80)
        ));
    }
    if key == "scene" && !item.scenes.iter().any(|s| s == value) {
        return Some(if item.scenes.is_empty() {
            format!("scene {value} is not one of its scenes (it has none yet)")
        } else {
            format!("scene {value} is not one of its scenes ({})", item.scenes.join(", "))
        });
    }
    None
}

/// Why an item cannot pass yet and is not run (the exam lint keeps such an item legal, docs/design/specialists.md
/// §3.3): no arguments, no threshold, or a `{scene}` with no `scenes`. `None` when it is armed. The proof runner
/// records such a run `not_armed`, which fails; the brief lint (BR011) refuses a `proof:` line that would run one.
pub fn not_armed(item: &ExamItem) -> Option<String> {
    if item.args.split_ascii_whitespace().next().is_none() {
        return Some("it has no arguments".into());
    }
    if item.threshold.is_empty() {
        return Some("it has no threshold".into());
    }
    let takes_scene = placeholders(&item.args).is_ok_and(|ps| ps.contains(&Placeholder::Scene));
    if takes_scene && item.scenes.is_empty() {
        return Some("it takes {scene} and has no scenes".into());
    }
    None
}

/// Whether `name` is an item of the specialist `specialist`'s exam as the exam lint names one (EX002,
/// `caster_core::proof`): `<specialist>.<name>`, the name of `a-z`, `0-9`, `_` and `-`, starting with a letter or a
/// digit, so it is one plain word wherever it is written.
pub fn is_item_name(name: &str, specialist: &str) -> bool {
    !specialist.is_empty()
        && name
            .strip_prefix(specialist)
            .and_then(|r| r.strip_prefix('.'))
            .is_some_and(|r| {
                r.bytes()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                    && r.bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
            })
}

/// The specialist an item name names, when it is `<specialist>.<name>` with a specialist part of `a-z`, `0-9` and
/// `-` starting with a letter and a name [`is_item_name`] takes; `None` for any other text.
pub fn item_specialist(name: &str) -> Option<&str> {
    let (specialist, _) = name.split_once('.')?;
    let ok = specialist.bytes().next().is_some_and(|c| c.is_ascii_lowercase())
        && specialist
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    (ok && is_item_name(name, specialist)).then_some(specialist)
}

/// The items `class` requires in `exam`, the exam of `specialist`, in the class's order, a repeat once. `None` when
/// the exam has no such class, or when the class names an item the exam does not define or one [`is_item_name`]
/// refuses: an exam that cannot be used lists nothing, rather than some of its items. The engine's contract block
/// and the brief lint (BR010) read the class's items through it.
pub fn required<'e>(exam: &'e Exam, specialist: &str, class: &str) -> Option<Vec<(&'e str, &'e ExamItem)>> {
    let of = exam.classes.get(class)?;
    let mut out: Vec<(&'e str, &'e ExamItem)> = Vec::new();
    for name in &of.required {
        let item = exam.items.get(name).filter(|_| is_item_name(name, specialist))?;
        if !out.iter().any(|(n, _)| *n == name.as_str()) {
            out.push((name.as_str(), item));
        }
    }
    Some(out)
}

/// Every placeholder of an `args` template, in order, or what is wrong with it: a `{` with no `}`, a `}` with no
/// `{`, a name that is no placeholder, or an `{input:N}` whose `N` is not a decimal index.
pub fn placeholders(args: &str) -> Result<Vec<Placeholder>, String> {
    let mut out = Vec::new();
    let mut rest = args;
    loop {
        let open = rest.find('{');
        let close = rest.find('}');
        match (open, close) {
            (None, None) => return Ok(out),
            (None, Some(_)) => return Err("a `}` closes no placeholder".into()),
            (Some(o), Some(c)) if c < o => return Err("a `}` closes no placeholder".into()),
            (Some(o), _) => {
                let after = &rest[o + 1..];
                let end = after
                    .find(['{', '}'])
                    .filter(|&e| after.as_bytes()[e] == b'}')
                    .ok_or("a `{` opens no placeholder")?;
                let name = &after[..end];
                out.push(match name {
                    "scene" => Placeholder::Scene,
                    "out" => Placeholder::Out,
                    "from" => Placeholder::From,
                    "seed" => Placeholder::Seed,
                    _ => match name.strip_prefix("input:") {
                        Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.len() <= 4 => {
                            Placeholder::Input(n.parse().map_err(|_| format!("{{{name}}} is no placeholder"))?)
                        }
                        _ => return Err(format!("{{{name}}} is no placeholder")),
                    },
                });
                rest = &after[end + 1..];
            }
        }
    }
}

/// The placeholder keys a value from outside the exam may set for `item`: those of [`SETTABLE`] its `args` holds.
/// Empty for an item whose `args` does not parse.
pub fn settable(item: &ExamItem) -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = placeholders(&item.args)
        .unwrap_or_default()
        .into_iter()
        .filter_map(Placeholder::key)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// Parses an exam. A TOML error, an unknown key or a value of the wrong type is [`FormatError::Syntax`] with its
/// line; then the grammar ([`grammar`]) is [`FormatError::Invalid`] naming every problem, one per `; `.
pub fn parse(text: &str) -> Result<Exam, FormatError> {
    let exam: Exam = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| line_at(text, s.start)),
        message: e.message().trim().to_string(),
    })?;
    let problems = grammar(&exam);
    if problems.is_empty() {
        Ok(exam)
    } else {
        Err(FormatError::Invalid(problems.join("; ")))
    }
}

/// The grammar problems of a parsed exam, each naming its key: an `args` whose placeholders do not parse, an
/// `{input:N}` past the item's `inputs`, a `{from}` with no `from`, a word of `args` with a control character, a
/// `label` that is not one line of visible text of at most [`LABEL_MAX`] characters, a scene that fails
/// [`arg_value_ok`], and a `[regression] args` key outside [`SETTABLE`] or a value that fails [`arg_value_ok`].
pub fn grammar(exam: &Exam) -> Vec<String> {
    let mut out = Vec::new();
    for (name, item) in &exam.items {
        let key = |field: &str| format!("items.{name:?}.{field}");
        match placeholders(&item.args) {
            Err(e) => out.push(format!("{}: {e}", key("args"))),
            Ok(ps) => {
                for p in ps {
                    match p {
                        Placeholder::Input(n) if n >= item.inputs.len() => out.push(format!(
                            "{}: {{input:{n}}} names no input (the item has {})",
                            key("args"),
                            item.inputs.len()
                        )),
                        Placeholder::From if item.from.trim().is_empty() => {
                            out.push(format!("{}: {{from}} needs the item's `from`", key("args")))
                        }
                        _ => {}
                    }
                }
            }
        }
        if item.args.chars().any(|c| invisible(c) && !c.is_ascii_whitespace()) {
            out.push(format!("{}: a control or invisible character", key("args")));
        }
        if item.label.chars().any(invisible) || item.label.chars().count() > LABEL_MAX {
            out.push(format!(
                "{}: one line of visible text, at most {LABEL_MAX} characters",
                key("label")
            ));
        }
        for s in item.scenes.iter().filter(|s| !arg_value_ok(s)) {
            out.push(format!(
                "{}: {s:?} is not a value ([a-z0-9][a-z0-9._=-]*)",
                key("scenes")
            ));
        }
    }
    for (k, values) in &exam.regression.args {
        if !SETTABLE.contains(&k.as_str()) {
            out.push(format!(
                "regression.args.{k}: not a placeholder a value may set ({})",
                SETTABLE.join(", ")
            ));
        }
        for v in values.iter().filter(|v| !arg_value_ok(v)) {
            out.push(format!(
                "regression.args.{k}: {v:?} is not a value ([a-z0-9][a-z0-9._=-]*)"
            ));
        }
    }
    out
}

/// Parses mutant specs. A TOML error, an unknown key or a value of the wrong type is [`FormatError::Syntax`] with its
/// line; then every spec needs an `item`, an `op` named `[a-z0-9][a-z0-9_-]*`, a `golden` that is a plain relative
/// path (`crate::rubric::golden_ok`), and parameters named `[a-z][a-z0-9_]*` whose ranges are finite with the low
/// end first, each problem [`FormatError::Invalid`], one per `; `.
pub fn parse_mutants(text: &str) -> Result<Mutants, FormatError> {
    let mutants: Mutants = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| line_at(text, s.start)),
        message: e.message().trim().to_string(),
    })?;
    let word = |w: &str, first: fn(u8) -> bool, rest: fn(u8) -> bool| {
        w.bytes().next().is_some_and(first) && w.bytes().all(rest)
    };
    let mut problems = Vec::new();
    for (n, m) in mutants.mutant.iter().enumerate() {
        let at = format!("mutant {}", n + 1);
        if m.item.trim().is_empty() || m.item.chars().any(invisible) {
            problems.push(format!("{at}: `item` names no exam item"));
        }
        let lower_or_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        if !word(&m.op, lower_or_digit, |b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
        }) {
            problems.push(format!("{at}: `op` is not an operator name ([a-z0-9][a-z0-9_-]*)"));
        }
        if !crate::rubric::golden_ok(&m.golden) {
            problems.push(format!("{at}: `golden` is not a plain relative path"));
        }
        for (name, range) in &m.params {
            if !word(
                name,
                |b| b.is_ascii_lowercase(),
                |b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_',
            ) {
                problems.push(format!("{at}: parameter {name:?} is not a name ([a-z][a-z0-9_]*)"));
            }
            let ordered = match range {
                MutantRange::Int([a, b]) => a <= b,
                MutantRange::Float([a, b]) => a.is_finite() && b.is_finite() && a <= b,
                _ => false,
            };
            if !ordered {
                problems.push(format!("{at}: parameter {name} is not a finite range, low end first"));
            }
        }
    }
    if problems.is_empty() {
        Ok(mutants)
    } else {
        Err(FormatError::Invalid(problems.join("; ")))
    }
}

fn line_at(text: &str, offset: usize) -> u32 {
    let n = text[..offset.min(text.len())].matches('\n').count() + 1;
    u32::try_from(n).unwrap_or(u32::MAX)
}
