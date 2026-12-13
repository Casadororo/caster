//! The specialist templates (`templates/specialist/{visual,basic}/`, docs/design/specialists.md §6.1, §9.5): the
//! skeleton of a hired specialist's directory, its config block and its preparation, rendered from the values of a
//! hire draft. Nothing here writes: the hire act (SP9.c) does.
//!
//! A kind has these templates: `specialist.toml.j2` (the `[specialists.<id>]` block), `charter.md.j2` and
//! `standards.md.j2` (`canon/`), `exam.toml.j2` and `rubric.toml.j2` (`proof/`), and `slices.toml.j2` (the
//! preparation: the slices of the charter track with their `depends`, the instruments and operators the Head must
//! provide, and the evidence media). The `visual` kind prepares in five slices (research, canon, pipeline, exam,
//! rubric and playbook), its exam skeleton has capture and golden items, and it has `mutants.toml.j2` too; the
//! `basic` kind, for code fronts, in four (no pipeline slice, no goldens to accept) and its exam is the project's
//! tests and lints over the owned paths, with no lease, goldens or LFS. The rubric and mutant specs skeletons hold no
//! entry: their header gives the format the merge reads strictly, so the slice that writes them knows it.

use crate::{TemplateCtx, render};
use caster_contracts::config::SpecialistSection;
use caster_contracts::{CasterError, ErrorCode};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeSet;

/// The kinds of specialist template.
pub const SPECIALIST_KINDS: &[&str] = &["visual", "basic"];

/// The lenses a kind starts with when the draft names none.
fn default_lenses(kind: &str) -> &'static [&'static str] {
    match kind {
        "visual" => &["look", "readability", "correctness", "tests"],
        _ => &["correctness", "tests"],
    }
}

/// One slice of a specialist's preparation (`slices.toml`, `[[slice]]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PreparationSlice {
    /// `<TRACK>0-S<n>`.
    pub id: String,
    pub title: String,
    /// Earlier slices of the same track this one waits for.
    pub depends: Vec<String>,
    /// What the owner does at it: `none`, `answers`, `allow` or `allow, accept`.
    pub owner_act: String,
    /// What the slice must produce, as text for its brief.
    pub goal: String,
}

/// An instrument or operator the template needs under `[proof] instrument_paths`, written by the Head's charter
/// slices when the Head lacks it (`slices.toml`, `[[need]]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PreparationNeed {
    /// `instrument` or `operator`.
    pub kind: String,
    pub name: String,
    /// Where it lives, relative to the repository: a suggestion the Head's slice may move. The hire opens the Head's
    /// slice for it when nothing is there.
    pub path: String,
    pub purpose: String,
    /// The slice of the list that runs it first, which waits for the Head's slice; empty: none waits.
    pub needed_by: String,
}

/// A kind of evidence the front produces (`slices.toml`, `[[media]]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PreparationMedia {
    pub kind: String,
    /// False: the app cannot show it, so showing it is caster work the hire flags.
    pub shown_by_app: bool,
}

/// `slices.toml`: the preparation of a specialist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Preparation {
    pub slice: Vec<PreparationSlice>,
    pub need: Vec<PreparationNeed>,
    pub media: Vec<PreparationMedia>,
}

/// One file of the directory skeleton, relative to `specialists/<id>/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkeletonFile {
    pub path: String,
    pub content: String,
}

impl SkeletonFile {
    pub fn new(path: &str, content: String) -> Self {
        Self {
            path: path.to_string(),
            content,
        }
    }
}

/// A rendered template: the config block, the directory skeleton and the preparation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpecialistTemplate {
    pub kind: String,
    /// The `[specialists.<id>]` block, as it goes into `caster.toml`.
    pub config_block: String,
    /// `canon/charter.md`, `canon/standards.md`, `proof/exam.toml` and `proof/rubric.toml`, then the visual kind's
    /// `proof/mutants.toml`.
    pub files: Vec<SkeletonFile>,
    pub preparation: Preparation,
}

fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// Renders the template `kind` (`visual` or `basic`) for specialist `id` from the values of `section`: its name,
/// scope, owned paths, classes, lenses (the kind's when none), slice globs and charter track. The section needs a
/// `charter` (`<TRACK>0`); a missing `slices` is `<TRACK>*`. The result is not validated against a project: that
/// is `caster_core::config::validate`'s job on the config block.
pub fn specialist_template(
    kind: &str,
    id: &str,
    section: &SpecialistSection,
) -> Result<SpecialistTemplate, CasterError> {
    if !SPECIALIST_KINDS.contains(&kind) {
        return Err(usage(format!(
            "no specialist template named {kind:?}; the kinds are {}",
            SPECIALIST_KINDS.join(", ")
        )));
    }
    let charter = section.charter.trim();
    let track = charter.strip_suffix('0').filter(|t| !t.is_empty());
    let Some(track) = track else {
        return Err(usage(format!(
            "a specialist template needs a charter track ending in 0, not {:?}",
            section.charter
        )));
    };
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(usage(format!("{id:?} is not a specialist ID")));
    }
    let mut classes = Vec::new();
    for (name, c) in &section.classes {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(usage(format!(
                "the class name {name:?} is not a bare key (letters, digits, - and _)"
            )));
        }
        classes.push(json!({"name": name, "taste": c.taste, "sample": c.sample, "paths": c.paths}));
    }
    let lenses: Vec<String> = if section.lenses.is_empty() {
        default_lenses(kind).iter().map(|s| (*s).to_string()).collect()
    } else {
        section.lenses.clone()
    };
    let slice_globs: Vec<String> = if section.slices.is_empty() {
        vec![format!("{track}*")]
    } else {
        section.slices.clone()
    };
    let ctx = TemplateCtx::new()
        .with("id", json!(id))
        .with("name", json!(section.name))
        .with("scope", json!(section.scope))
        .with("charter", json!(charter))
        .with("slice_globs", json!(slice_globs))
        .with("owns", json!(section.owns))
        .with("lenses", json!(lenses))
        .with("produces", json!(section.produces))
        .with("classes", json!(classes));
    let file = |name: &str| render(&format!("specialist/{kind}/{name}.j2"), &ctx);
    let preparation = parse_preparation(&file("slices.toml")?, charter)?;
    let mut files = vec![
        SkeletonFile::new("canon/charter.md", file("charter.md")?),
        SkeletonFile::new("canon/standards.md", file("standards.md")?),
        SkeletonFile::new("proof/exam.toml", file("exam.toml")?),
        SkeletonFile::new("proof/rubric.toml", file("rubric.toml")?),
    ];
    if kind == "visual" {
        files.push(SkeletonFile::new("proof/mutants.toml", file("mutants.toml")?));
    }
    Ok(SpecialistTemplate {
        kind: kind.to_string(),
        config_block: file("specialist.toml")?,
        files,
        preparation,
    })
}

/// Parses a `slices.toml` and checks it against the charter track `charter` (`<TRACK>0`): at least one slice,
/// each ID `<charter>-S<n>` and unique, a title on each, and every `depends` naming an earlier slice, so the list
/// is a chain the engine can open in order; each need an instrument or an operator with a name, a plain path inside
/// the repository, and a `needed_by` that is empty or a slice of the list. `USAGE` otherwise.
pub fn parse_preparation(text: &str, charter: &str) -> Result<Preparation, CasterError> {
    let prep: Preparation = toml::from_str(text).map_err(|e| usage(format!("slices.toml does not parse: {e}")))?;
    if prep.slice.is_empty() {
        return Err(usage("slices.toml lists no slice"));
    }
    let prefix = format!("{charter}-S");
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for s in &prep.slice {
        let n = s.id.strip_prefix(&prefix).unwrap_or("");
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err(usage(format!(
                "slice {:?} is not an ID of the charter track {charter} ({prefix}<n>)",
                s.id
            )));
        }
        if s.title.trim().is_empty() {
            return Err(usage(format!("slice {} has no title", s.id)));
        }
        if let Some(bad) = s.depends.iter().find(|d| !seen.contains(d.as_str())) {
            return Err(usage(format!(
                "slice {} depends on {bad:?}, which is not an earlier slice of the list",
                s.id
            )));
        }
        if !seen.insert(s.id.as_str()) {
            return Err(usage(format!("slice {} is listed twice", s.id)));
        }
    }
    for n in &prep.need {
        if !matches!(n.kind.as_str(), "instrument" | "operator") || !one_line(&n.name) {
            return Err(usage(format!(
                "a need is an instrument or an operator with a name on one line, not {:?} {:?}",
                n.kind, n.name
            )));
        }
        if !plain_relative(&n.path) {
            return Err(usage(format!(
                "the path of need {:?} is not a plain path inside the repository: {:?}",
                n.name, n.path
            )));
        }
        if n.path
            .split('/')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("specialists"))
        {
            return Err(usage(format!(
                "the path of need {:?} is under specialists/, where no instrument lives: {:?}",
                n.name, n.path
            )));
        }
        if !n.needed_by.is_empty() && !seen.contains(n.needed_by.as_str()) {
            return Err(usage(format!(
                "need {:?} is needed by {:?}, which is not a slice of the list",
                n.name, n.needed_by
            )));
        }
    }
    Ok(prep)
}

/// A non-empty text on one line, with no control character.
fn one_line(s: &str) -> bool {
    !s.trim().is_empty() && !s.chars().any(char::is_control)
}

/// A `/`-separated path relative to the repository, with no empty, `.` or `..` segment, no `\` or `:`, and no control
/// character.
fn plain_relative(p: &str) -> bool {
    one_line(p)
        && p.split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != ".." && !seg.contains(['\\', ':']))
}
