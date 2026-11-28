//! The loader of a hire draft (`build/hire/<id>/`, docs/design/specialists.md §6.1): the values the hire act
//! (SP9.c) writes, read and checked, never written here.
//!
//! A draft directory holds
//!
//! - `hire.toml`: `template = "visual" | "basic"`;
//! - `specialist.toml`: the config block, exactly one `[specialists.<id>]` table with its classes;
//! - optionally `canon/charter.md`, `canon/standards.md`, `proof/exam.toml`, `research/dossier.md` and
//!   `slices.toml` (the preparation, in the format of `templates/specialist/<kind>/slices.toml.j2`).
//!
//! What the draft lacks comes from the template, rendered from the block (`caster_templates::specialist_template`);
//! the dossier is the draft's only. A draft file that is not a regular file, is not UTF-8 or is over
//! [`DRAFT_FILE_MAX_BYTES`] is refused, and so is a symlinked directory inside the draft: nothing outside the
//! draft is ever read.

use caster_contracts::config::{ConfigFinding, ProjectConfig, SpecialistSection};
use caster_contracts::{CasterError, ErrorCode};
use caster_core::config::validate;
use caster_templates::{Preparation, SkeletonFile, parse_preparation, specialist_template};
use std::path::Path;

/// The most bytes of one draft file.
pub const DRAFT_FILE_MAX_BYTES: u64 = 256 * 1024;

/// A hire draft, loaded and checked.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct HireDraft {
    pub id: String,
    /// `visual` or `basic`.
    pub template: String,
    /// The block as the draft wrote it, for the diff the owner sees.
    pub config_block: String,
    pub section: SpecialistSection,
    /// The directory skeleton, relative to `specialists/<id>/`: charter, standards and exam (the draft's, else the
    /// template's), then the dossier when the draft has one.
    pub files: Vec<SkeletonFile>,
    /// The paths of `files` the template supplied because the draft had none.
    pub from_template: Vec<String>,
    pub preparation: Preparation,
}

fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// The text of `rel` under `dir`, or `None` when it is absent.
fn read_optional(dir: &Path, rel: &str) -> Result<Option<String>, CasterError> {
    let mut path = dir.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        path.push(part);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(usage(format!("cannot read the draft file {rel}: {e}"))),
        };
        let last = i + 1 == parts.len();
        if (last && !meta.is_file()) || (!last && !meta.is_dir()) {
            return Err(usage(format!(
                "{rel} in the draft is not a regular file in a plain directory"
            )));
        }
        if last && meta.len() > DRAFT_FILE_MAX_BYTES {
            return Err(usage(format!(
                "{rel} in the draft is over {DRAFT_FILE_MAX_BYTES} bytes"
            )));
        }
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| usage(format!("cannot read the draft file {rel} as text: {e}")))
}

fn read_required(dir: &Path, rel: &str) -> Result<String, CasterError> {
    read_optional(dir, rel)?.ok_or_else(|| usage(format!("the draft has no {rel}")))
}

/// The keys of a table that `SpecialistSection` does not have.
fn unknown_section_keys(t: &toml::Table) -> Vec<String> {
    let known: Vec<String> = toml::Value::try_from(SpecialistSection::default())
        .ok()
        .and_then(|v| v.as_table().map(|t| t.keys().cloned().collect()))
        .unwrap_or_default();
    t.keys().filter(|k| !known.contains(k)).cloned().collect()
}

/// Reads the draft of specialist `id` from `dir` (`build/hire/<id>/`). Writes nothing. `USAGE` for a draft that
/// is incomplete or malformed (no `hire.toml` or block, an unknown template, a block that does not hold exactly
/// `[specialists.<id>]`, a key the section does not have, no name or scope, a preparation that is not a chain of
/// the charter track); `NOT_FOUND` for a directory that does not exist. Whether the block is valid in a project
/// is [`validate_hire_draft`]'s question.
pub fn load_hire_draft(dir: &Path, id: &str) -> Result<HireDraft, CasterError> {
    if !dir.is_dir() {
        return Err(CasterError::new(
            ErrorCode::NotFound,
            format!("no hire draft at {}", dir.display()),
        ));
    }
    let hire: toml::Table = toml::from_str(&read_required(dir, "hire.toml")?)
        .map_err(|e| usage(format!("hire.toml does not parse: {e}")))?;
    if let Some(k) = hire.keys().find(|k| *k != "template") {
        return Err(usage(format!("hire.toml has an unknown key {k:?}")));
    }
    let template = hire
        .get("template")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| usage("hire.toml needs template = \"visual\" or \"basic\""))?
        .to_string();

    let config_block = read_required(dir, "specialist.toml")?;
    let mut block: toml::Table =
        toml::from_str(&config_block).map_err(|e| usage(format!("specialist.toml does not parse: {e}")))?;
    if let Some(k) = block.keys().find(|k| *k != "specialists") {
        return Err(usage(format!(
            "specialist.toml holds only [specialists.{id}], not {k:?}"
        )));
    }
    let Some(toml::Value::Table(mut specialists)) = block.remove("specialists") else {
        return Err(usage(format!("specialist.toml has no [specialists.{id}] table")));
    };
    if specialists.len() != 1 || !specialists.contains_key(id) {
        return Err(usage(format!(
            "specialist.toml must hold exactly [specialists.{id}], not {:?}",
            specialists.keys().collect::<Vec<_>>()
        )));
    }
    let Some(toml::Value::Table(raw)) = specialists.remove(id) else {
        return Err(usage(format!("specialists.{id} is not a table")));
    };
    let unknown = unknown_section_keys(&raw);
    if !unknown.is_empty() {
        return Err(usage(format!(
            "specialists.{id} has keys a specialist does not have: {}",
            unknown.join(", ")
        )));
    }
    let section: SpecialistSection = toml::Value::Table(raw)
        .try_into()
        .map_err(|e| usage(format!("specialists.{id} is not a specialist: {e}")))?;
    for (key, value) in [("name", &section.name), ("scope", &section.scope)] {
        if value.trim().is_empty() {
            return Err(usage(format!("specialists.{id}.{key} is empty: a hire needs one")));
        }
    }

    let rendered = specialist_template(&template, id, &section)?;
    let mut files = Vec::new();
    let mut from_template = Vec::new();
    for f in &rendered.files {
        match read_optional(dir, &f.path)? {
            Some(content) => files.push(SkeletonFile::new(&f.path, content)),
            None => {
                from_template.push(f.path.clone());
                files.push(f.clone());
            }
        }
    }
    if let Some(dossier) = read_optional(dir, "research/dossier.md")? {
        files.push(SkeletonFile::new("research/dossier.md", dossier));
    }
    let preparation = match read_optional(dir, "slices.toml")? {
        Some(text) => parse_preparation(&text, section.charter.trim())?,
        None => rendered.preparation,
    };
    Ok(HireDraft {
        id: id.to_string(),
        template,
        config_block,
        section,
        files,
        from_template,
        preparation,
    })
}

/// The findings of the project's validation (`CFG` checks, `CFG030`-`CFG035` among them) that hiring the draft
/// into `base` adds: the findings of `base` with the block in, less those `base` already had. Empty: the block is
/// valid there. `USAGE` when `base` already has a specialist of that ID (a hire never replaces one).
pub fn validate_hire_draft(draft: &HireDraft, base: &ProjectConfig) -> Result<Vec<ConfigFinding>, CasterError> {
    if base.specialists.contains_key(&draft.id) {
        return Err(usage(format!("{} is already a specialist of the project", draft.id)));
    }
    let before = validate(base);
    let mut after = base.clone();
    after.specialists.insert(draft.id.clone(), draft.section.clone());
    after.schema = after.schema.max(after.schema_needed());
    Ok(validate(&after).into_iter().filter(|f| !before.contains(f)).collect())
}
