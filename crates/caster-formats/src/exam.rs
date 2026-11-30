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

use crate::{FormatError, invisible};
use caster_contracts::proof::{Exam, ExamItem};

/// The placeholder keys a value from outside the exam may fill: a brief's `proof:` line and `[regression] args`.
pub const SETTABLE: &[&str] = &["scene"];

/// The most characters of an item's `label`.
pub const LABEL_MAX: usize = 200;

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

fn line_at(text: &str, offset: usize) -> u32 {
    let n = text[..offset.min(text.len())].matches('\n').count() + 1;
    u32::try_from(n).unwrap_or(u32::MAX)
}
